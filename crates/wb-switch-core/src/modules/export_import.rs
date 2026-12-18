//! 账号导出/导入：解析导入文件、按 uid 去重合并、计数。
//!
//! 纯逻辑（`parse_accounts_json` / `merge_import_records` / `select_export_records`）
//! 不依赖文件系统，便于无 UI 环境单测；`export_accounts` / `import_accounts`
//! 负责读写账号库（`~/.wb-switch/accounts.json`）。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::modules::{account, config};

/// 导出记录内附带的来源元数据键：记录导出设备与时间，导入端据此提示跨设备风险。
/// 仅存在于导出文件中，导入合并前剥离，不进入账号库。
const BACKUP_META_KEY: &str = "backupMeta";
const BACKUP_META_VERSION: i64 = 1;

/// 本机设备标识文件：首次导出时生成，供导入端判断备份是否来自其他设备。
pub fn device_id_file() -> PathBuf {
    config::store_dir().join("device_id")
}

fn read_device_id_at(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let id = text.trim();
    if id.is_empty()
        || id.len() > 64
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    Some(id.to_string())
}

/// 读取或生成设备标识（写入失败时仍返回新生成的标识，仅本次导出可用）。
pub fn device_id_at(path: &Path) -> String {
    if let Some(id) = read_device_id_at(path) {
        return id;
    }
    let id = uuid::Uuid::new_v4().to_string();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, &id);
    id
}

/// 给导出记录附上来源元数据（设备标识 + 导出时间 + 版本 + 是否含凭据）。
fn attach_backup_meta(
    records: &mut [Value],
    device_id: &str,
    exported_at: i64,
    includes_tokens: bool,
) {
    for record in records {
        if let Some(obj) = record.as_object_mut() {
            obj.insert(
                BACKUP_META_KEY.to_string(),
                json!({
                    "version": BACKUP_META_VERSION,
                    "deviceId": device_id,
                    "exportedAt": exported_at,
                    "includesTokens": includes_tokens,
                }),
            );
        }
    }
}

fn strip_backup_meta(mut item: Value) -> Value {
    if let Some(obj) = item.as_object_mut() {
        obj.remove(BACKUP_META_KEY);
    }
    item
}

/// 判断备份来源与当前设备的关系：
/// - all local：全部带元数据且设备一致；
/// - other：存在来自其他设备（或本机尚无标识无法确认）的记录；
/// - unknown：旧版本导出的文件没有元数据。
///
/// 混合来源时按 `other` 保守处理。
fn classify_source_device(records: &[Value], local_device: Option<&str>) -> &'static str {
    let mut has_meta = false;
    let mut other = false;
    for record in records {
        let Some(device) = record
            .get(BACKUP_META_KEY)
            .and_then(|meta| meta.get("deviceId"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        has_meta = true;
        if local_device != Some(device) {
            other = true;
        }
    }
    if !has_meta {
        "unknown"
    } else if other {
        "other"
    } else {
        "local"
    }
}

fn existing_local_uids(accounts: &[Value]) -> HashSet<String> {
    accounts
        .iter()
        .filter_map(|acc| account::get_str(acc, "uid"))
        .collect()
}

/// 导入结果计数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImportResult {
    /// 成功合入账号库的数量（含覆盖与新增）。
    pub imported: usize,
    /// 未导入的数量（缺凭据 / 索引越界）。
    pub skipped: usize,
    /// 其中覆盖了同 uid 本地账号的数量。
    pub overwritten: usize,
}

/// 解析导出/导入文件文本：必须是 JSON 数组，且每项为 JSON 对象。
///
/// 失败时返回带位置的明确错误文案（非法 JSON / 非数组 / 元素不是对象）。
pub fn parse_accounts_json(text: &str) -> Result<Vec<Value>, String> {
    if text.trim().is_empty() {
        return Err("文件内容为空".to_string());
    }
    let parsed: Value =
        serde_json::from_str(text).map_err(|e| format!("文件不是合法的 JSON：{e}"))?;
    let array = parsed
        .as_array()
        .ok_or_else(|| "文件内容应为 JSON 数组（账号列表）".to_string())?;
    for (index, item) in array.iter().enumerate() {
        if !item.is_object() {
            return Err(format!("文件第 {} 项不是合法的账号对象", index + 1));
        }
    }
    Ok(array.clone())
}

/// 生成导入文件的脱敏预览（含文件内索引，不含 token）。
///
/// 展示字段（uid/nickname/email）一律走 `account::display_value` 折叠，与账号
/// 列表接口同口径：WorkBuddy 5.6 加密信封等对象/数组不得漏进前端渲染路径，
/// 否则会被当作 React 子节点渲染导致整树卸载（issue #100）。
/// `encrypted` 标记 access_token 为加密信封：可导入，但仅切换可用。
pub fn preview_accounts(text: &str) -> Result<Value, String> {
    let local_device = read_device_id_at(&device_id_file());
    let local_uids = existing_local_uids(&account::load_accounts());
    preview_accounts_with(text, local_device.as_deref(), &local_uids)
}

/// 纯函数版本（单测注入本机设备标识与本地已有 uid 集合，不触碰真实状态目录）。
pub fn preview_accounts_with(
    text: &str,
    local_device: Option<&str>,
    local_uids: &HashSet<String>,
) -> Result<Value, String> {
    let array = parse_accounts_json(text)?;
    let source_device = classify_source_device(&array, local_device);
    let items: Vec<Value> = array
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let uid = account::display_value(item, "uid");
            let existing = uid.as_str().is_some_and(|uid| local_uids.contains(uid));
            json!({
                "index": index,
                "uid": uid,
                "nickname": account::display_value(item, "nickname"),
                "email": account::display_value(item, "email"),
                "hasToken": account::secret_value(item, "access_token").is_some(),
                "encrypted": account::is_envelope(item, "access_token"),
                "existing": existing,
            })
        })
        .collect();
    Ok(json!({
        "accounts": items,
        "total": array.len(),
        "sourceDevice": source_device,
    }))
}

/// 仅账号信息导出/导入允许携带的展示字段。
/// 按 uid 合并更新；`variant` 仅用于新建占位账号，不覆盖本机已有账号的档位。
const METADATA_EXPORT_FIELDS: [&str; 7] = [
    "nickname",
    "email",
    "enterpriseName",
    "enterpriseId",
    "note",
    "displayField",
    "variant",
];
const METADATA_IMPORT_FIELDS: [&str; 6] = [
    "nickname",
    "email",
    "enterpriseName",
    "enterpriseId",
    "note",
    "displayField",
];

/// 仅账号信息占位账号的 `needs_relogin_reason`：明确提示需要扫码补登录态。
const METADATA_PLACEHOLDER_REASON: &str = "仅导入账号信息，请扫码登录";

/// 将源记录的标量展示字段复制到目标对象；null / 对象 / 数组跳过，避免加密信封
/// 或空值覆盖本地展示字段（信封进入前端渲染路径会触发 React error #31）。
fn copy_metadata_fields(item: &Value, target: &mut serde_json::Map<String, Value>, keys: &[&str]) {
    for key in keys {
        let Some(value) = item.get(*key) else {
            continue;
        };
        if value.is_null() || value.is_object() || value.is_array() {
            continue;
        }
        target.insert((*key).to_string(), value.clone());
    }
}

/// 生成仅含账号信息的单条导出记录（白名单字段，绝不包含任何凭据 / 登录态 / 时间戳）。
fn metadata_export_record(record: &Value) -> Result<Value, String> {
    let uid = account::get_str(record, "uid")
        .ok_or_else(|| "所选账号缺少 uid，无法仅导出账号信息".to_string())?;
    let mut obj = serde_json::Map::new();
    obj.insert("uid".to_string(), Value::String(uid));
    copy_metadata_fields(record, &mut obj, &METADATA_EXPORT_FIELDS);
    Ok(Value::Object(obj))
}

/// 纯函数：按 id 选出导出记录，并可按需剥离全部登录凭据。
fn prepare_export_records(
    accounts: &[Value],
    ids: &[String],
    include_tokens: bool,
) -> Result<Vec<Value>, String> {
    let records = select_export_records(accounts, ids)?;
    if include_tokens {
        return Ok(records);
    }
    records.iter().map(metadata_export_record).collect()
}

/// 单条导入记录的合并动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MergeOutcome {
    /// 追加为新账号。
    Appended,
    /// 覆盖同 uid 的本地账号（保留导入记录原样）。
    Overwritten,
    /// 缺少可导入凭据（缺失 / 空串 / 普通对象），跳过。
    Skipped,
}

/// 仅导入账号信息：按 uid 更新本机已有账号的展示字段（含备注 / 显示选择），
/// 不覆盖任何凭据 / 快照 / 时间戳；本机不存在的 uid 新建为待登录占位账号
/// （无 token、`needs_relogin = true`），待各端扫码登录补全。
fn merge_metadata_only(accounts: &mut Vec<Value>, item: &Value) -> MergeOutcome {
    let item = strip_backup_meta(item.clone());
    let Some(uid) = account::get_str(&item, "uid") else {
        return MergeOutcome::Skipped;
    };
    if let Some(existing) = accounts
        .iter_mut()
        .find(|a| account::get_str(a, "uid").as_deref() == Some(uid.as_str()))
    {
        let Some(obj) = existing.as_object_mut() else {
            return MergeOutcome::Skipped;
        };
        copy_metadata_fields(&item, obj, &METADATA_IMPORT_FIELDS);
        return MergeOutcome::Overwritten;
    }
    // 本机不存在的账号：只落地展示信息，建立待扫码登录的占位记录。
    let mut obj = serde_json::Map::new();
    obj.insert(
        "id".to_string(),
        Value::String(uuid::Uuid::new_v4().to_string()),
    );
    obj.insert("uid".to_string(), Value::String(uid));
    copy_metadata_fields(&item, &mut obj, &METADATA_EXPORT_FIELDS);
    obj.insert("createdAt".to_string(), json!(config::now_ms()));
    obj.insert("needs_relogin".to_string(), json!(true));
    obj.insert(
        "needs_relogin_reason".to_string(),
        Value::String(METADATA_PLACEHOLDER_REASON.to_string()),
    );
    accounts.push(Value::Object(obj));
    MergeOutcome::Appended
}

/// 纯函数：把一条导入记录合并进账号列表。
///
/// 按 uid 去重：同 uid 覆盖（保留导入记录原样）；uid 缺失或无法匹配则追加。
/// 凭据判定与采集口径一致（`account::secret_value`）：非空明文串或
/// `$wbEncrypted` 加密信封均可入库，缺失 / 空串 / 普通对象跳过。
/// `include_tokens = false` 时只做展示字段合并（见 `merge_metadata_only`）。
fn merge_import_record(
    accounts: &mut Vec<Value>,
    item: &Value,
    include_tokens: bool,
) -> MergeOutcome {
    if !include_tokens {
        return merge_metadata_only(accounts, item);
    }
    let item = &strip_backup_meta(item.clone());
    if account::secret_value(item, "access_token").is_none() {
        return MergeOutcome::Skipped;
    }
    if let Some(uid) = account::get_str(item, "uid").as_deref() {
        if let Some(existing) = accounts
            .iter_mut()
            .find(|a| account::get_str(a, "uid").as_deref() == Some(uid))
        {
            let mut replaced = item.clone();
            // 本地展示字段（备注 / 显示选择）：备份未携带时保留本地值；
            // 备份自带则以备份为准（导入即恢复用户当时的展示配置）。
            if let Some(obj) = replaced.as_object_mut() {
                for key in ["note", "displayField"] {
                    if !obj.contains_key(key) {
                        if let Some(v) = existing.get(key) {
                            obj.insert(key.to_string(), v.clone());
                        }
                    }
                }
            }
            // 账号库不允许出现无 id 记录（删除按 id、列表 key、导出选择都依赖
            // id）：优先保留本地 id；本地也是无 id 的历史脏数据时补一个。
            if account::get_str(&replaced, "id").is_none() {
                replaced["id"] = account::get_str(existing, "id")
                    .map(Value::String)
                    .unwrap_or_else(|| Value::String(uuid::Uuid::new_v4().to_string()));
            }
            *existing = replaced;
            return MergeOutcome::Overwritten;
        }
    }
    // 追加同样必须带 id：缺 id 的记录在刷新回写时无法被按 id 覆盖，会被
    // 反复追加副本（issue #111）。
    let mut appended = item.clone();
    if account::get_str(&appended, "id").is_none() {
        appended["id"] = Value::String(uuid::Uuid::new_v4().to_string());
    }
    accounts.push(appended);
    MergeOutcome::Appended
}

/// 纯函数：解析文件文本并按选中索引把记录合并进账号列表，返回计数。
///
/// 不做文件读写，便于单测。索引越界视为跳过。
pub fn merge_import_records(
    accounts: &mut Vec<Value>,
    text: &str,
    indexes: &[usize],
) -> Result<ImportResult, String> {
    merge_import_records_with(accounts, text, indexes, true)
}

/// 同 `merge_import_records`，可指定是否导入凭据：`include_tokens = false` 时
/// 按 uid 更新/新建账号的展示信息（含备注、显示选择），保留本地 token / 快照 / 时间戳；
/// 本机不存在的账号新建为待扫码登录的占位记录。
pub fn merge_import_records_with(
    accounts: &mut Vec<Value>,
    text: &str,
    indexes: &[usize],
    include_tokens: bool,
) -> Result<ImportResult, String> {
    let array = parse_accounts_json(text)?;
    let mut result = ImportResult::default();
    for &index in indexes {
        match array.get(index) {
            None => result.skipped += 1,
            Some(item) => match merge_import_record(accounts, item, include_tokens) {
                MergeOutcome::Appended => result.imported += 1,
                MergeOutcome::Overwritten => {
                    result.imported += 1;
                    result.overwritten += 1;
                }
                MergeOutcome::Skipped => result.skipped += 1,
            },
        }
    }
    Ok(result)
}

/// 导入：读账号库 → 合并 → 写回，返回计数。
pub fn import_accounts(text: &str, indexes: &[usize]) -> Result<ImportResult, String> {
    import_accounts_with(text, indexes, true)
}

/// 同 `import_accounts`，可指定是否导入凭据（见 `merge_import_records_with`）。
pub fn import_accounts_with(
    text: &str,
    indexes: &[usize],
    include_tokens: bool,
) -> Result<ImportResult, String> {
    let mut accounts = account::load_accounts();
    let result = merge_import_records_with(&mut accounts, text, indexes, include_tokens)?;
    account::save_accounts(&accounts).map_err(|e| format!("保存账号库失败：{e}"))?;
    Ok(result)
}

/// 纯函数：从账号列表中挑出 id 命中的完整记录（含 token）。
pub fn select_export_records(accounts: &[Value], ids: &[String]) -> Result<Vec<Value>, String> {
    let ids: Vec<&str> = ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if ids.is_empty() {
        return Err("请先选择要导出的账号".to_string());
    }
    let mut exported: Vec<Value> = Vec::new();
    for id in ids {
        if let Some(acc) = accounts
            .iter()
            .find(|a| a.get("id").and_then(|v| v.as_str()) == Some(id))
        {
            exported.push(acc.clone());
        }
    }
    if exported.is_empty() {
        return Err("未找到要导出的账号".to_string());
    }
    Ok(exported)
}

/// 导出：按账号 id 列表返回完整记录（含 token 与来源元数据）。
pub fn export_accounts(ids: &[String]) -> Result<Vec<Value>, String> {
    export_accounts_with(ids, true)
}

/// 同 `export_accounts`，`include_tokens = false` 时只导出账号信息。
pub fn export_accounts_with(ids: &[String], include_tokens: bool) -> Result<Vec<Value>, String> {
    let mut records = prepare_export_records(&account::load_accounts(), ids, include_tokens)?;
    attach_backup_meta(
        &mut records,
        &device_id_at(&device_id_file()),
        config::now_ms(),
        include_tokens,
    );
    Ok(records)
}

/// 导出文件名白名单：只允许 `wb-switch-accounts-YYYY-MM-DD.json` 这类由前端生成的文件名。
fn validate_export_file_name(file_name: &str) -> Result<(), String> {
    let name = file_name.trim();
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || !name.ends_with(".json")
    {
        return Err("导出文件名不合法".to_string());
    }
    Ok(())
}

/// 校验导出目标路径：必须是绝对路径且以 `.json` 结尾（保存对话框产物）。
fn validate_export_path(path: &str) -> Result<(), String> {
    let p = Path::new(path.trim());
    if !p.is_absolute() {
        return Err("导出路径必须是绝对路径".to_string());
    }
    if !p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("json"))
        .unwrap_or(false)
    {
        return Err("导出文件名必须以 .json 结尾".to_string());
    }
    Ok(())
}

/// 纯函数：把记录数组写入指定目录下的 JSON 文件，返回完整路径。
pub fn write_records_to_file(
    dir: &Path,
    records: &[Value],
    file_name: &str,
) -> Result<String, String> {
    validate_export_file_name(file_name)?;
    let content = serde_json::to_string_pretty(records).map_err(|e| e.to_string())?;
    let path = dir.join(file_name);
    crate::modules::config::atomic_write(&path, &content)
        .map_err(|e| format!("写入导出文件失败：{e}"))?;
    Ok(path.to_string_lossy().into_owned())
}

/// 导出：按账号 id 列表把完整记录写入用户选择的路径（保存对话框产物），返回该路径。
pub fn export_accounts_to_path(ids: &[String], path: &str) -> Result<String, String> {
    export_accounts_to_path_with(ids, path, true)
}

/// 同 `export_accounts_to_path`，`include_tokens = false` 时只导出账号信息。
pub fn export_accounts_to_path_with(
    ids: &[String],
    path: &str,
    include_tokens: bool,
) -> Result<String, String> {
    validate_export_path(path)?;
    let mut records = prepare_export_records(&account::load_accounts(), ids, include_tokens)?;
    attach_backup_meta(
        &mut records,
        &device_id_at(&device_id_file()),
        config::now_ms(),
        include_tokens,
    );
    let path_buf = PathBuf::from(path.trim());
    let content = serde_json::to_string_pretty(&records).map_err(|e| e.to_string())?;
    crate::modules::config::atomic_write(&path_buf, &content)
        .map_err(|e| format!("写入导出文件失败：{e}"))?;
    Ok(path_buf.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(
        id: &str,
        uid: Option<&str>,
        nickname: &str,
        email: Option<&str>,
        token: bool,
    ) -> Value {
        json!({
            "id": id,
            "uid": uid,
            "nickname": nickname,
            "email": email,
            "access_token": if token { format!("token-{id}") } else { String::new() },
            "createdAt": 1,
        })
    }

    #[test]
    fn parse_rejects_empty_invalid_and_non_array() {
        assert!(parse_accounts_json("").is_err());
        assert!(parse_accounts_json("not json").is_err());
        assert!(parse_accounts_json(r#"{ "a": 1 }"#).is_err());
    }

    #[test]
    fn parse_rejects_non_object_element() {
        let err = parse_accounts_json(r#"[{ "uid": "u1" }, 42]"#).unwrap_err();
        assert!(err.contains("第 2 项"), "错误应带位置：{err}");
    }

    #[test]
    fn parse_accepts_object_array() {
        let parsed = parse_accounts_json(r#"[{ "uid": "u1" }, {}]"#).unwrap();
        assert_eq!(parsed.len(), 2);
    }

    #[test]
    fn merge_overwrites_same_uid_preserving_imported_record() {
        let mut accounts = vec![record("local", Some("u1"), "旧名称", None, true)];
        let text = r#"[{ "id": "imported", "uid": "u1", "nickname": "新名称", "access_token": "tok-new" }]"#;
        let result = merge_import_records(&mut accounts, text, &[0]).unwrap();
        assert_eq!(result.imported, 1);
        assert_eq!(result.overwritten, 1);
        assert_eq!(result.skipped, 0);
        assert_eq!(accounts.len(), 1, "同 uid 应覆盖而不是新增");
        assert_eq!(accounts[0]["id"], "imported", "覆盖保留导入记录原样");
        assert_eq!(accounts[0]["nickname"], "新名称");
        assert_eq!(accounts[0]["access_token"], "tok-new");
    }

    #[test]
    fn merge_preserves_local_id_when_imported_record_has_none() {
        let mut accounts = vec![record("local-id", Some("u1"), "旧名称", None, true)];
        let text = r#"[{ "uid": "u1", "nickname": "新名称", "access_token": "tok" }]"#;
        let result = merge_import_records(&mut accounts, text, &[0]).unwrap();
        assert_eq!(result.imported, 1);
        assert_eq!(result.overwritten, 1);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0]["id"], "local-id", "导入记录缺 id 时保留本地 id");
        assert_eq!(accounts[0]["nickname"], "新名称");
        assert_eq!(accounts[0]["access_token"], "tok");
    }

    #[test]
    fn merge_appends_when_uid_missing_or_unmatched() {
        let mut accounts = vec![record("local", Some("u1"), "甲", None, true)];
        let text = r#"[
            { "id": "n1", "nickname": "无uid", "access_token": "t1" },
            { "id": "n2", "uid": "u-other", "nickname": "uid不匹配", "access_token": "t2" }
        ]"#;
        let result = merge_import_records(&mut accounts, text, &[0, 1]).unwrap();
        assert_eq!(result.imported, 2);
        assert_eq!(result.overwritten, 0);
        assert_eq!(accounts.len(), 3);
    }

    #[test]
    fn merge_skips_missing_token() {
        let mut accounts: Vec<Value> = vec![];
        let text = r#"[{ "id": "no-token", "uid": "u9", "nickname": "缺token" }]"#;
        let result = merge_import_records(&mut accounts, text, &[0]).unwrap();
        assert_eq!(result.imported, 0);
        assert_eq!(result.skipped, 1);
        assert!(accounts.is_empty(), "缺 token 的记录不得进入账号库");
    }

    /// 回归 issue #100：加密信封凭据按采集口径放行，且导入后原样保留（不落空串）。
    #[test]
    fn merge_imports_envelope_token_as_is() {
        let mut accounts: Vec<Value> = vec![];
        let text = r#"[{
            "id": "env-1",
            "uid": "u-env",
            "nickname": {"$wbEncrypted": 1, "envelope": "nick"},
            "access_token": {"$wbEncrypted": 1, "envelope": "a"},
            "refresh_token": {"$wbEncrypted": 1, "envelope": "r"}
        }]"#;
        let result = merge_import_records(&mut accounts, text, &[0]).unwrap();

        assert_eq!(result.imported, 1, "信封凭据应计入 imported");
        assert_eq!(result.skipped, 0);
        assert_eq!(accounts.len(), 1);
        assert_eq!(
            accounts[0]["access_token"],
            json!({"$wbEncrypted": 1, "envelope": "a"}),
            "信封凭据必须原样保留"
        );
        assert_eq!(accounts[0]["refresh_token"]["envelope"], "r");
    }

    /// 空串与普通对象（非信封）仍按无凭据处理：预览「缺少 token」、导入计 skipped。
    #[test]
    fn merge_still_skips_blank_and_plain_object_token() {
        let mut accounts: Vec<Value> = vec![];
        let text = r#"[
            { "id": "blank", "uid": "u-blank", "access_token": "   " },
            { "id": "object", "uid": "u-object", "access_token": { "token": "t" } }
        ]"#;
        let result = merge_import_records(&mut accounts, text, &[0, 1]).unwrap();

        assert_eq!(result.imported, 0);
        assert_eq!(result.skipped, 2);
        assert!(accounts.is_empty(), "空串 / 普通对象不得进入账号库");
    }

    #[test]
    fn merge_counts_out_of_range_index_as_skipped() {
        let mut accounts: Vec<Value> = vec![];
        let result =
            merge_import_records(&mut accounts, r#"[{ "access_token": "t" }]"#, &[5]).unwrap();
        assert_eq!(result.imported, 0);
        assert_eq!(result.skipped, 1);
    }

    #[test]
    fn merge_deduplicates_within_file() {
        let mut accounts: Vec<Value> = vec![];
        let text = r#"[
            { "id": "f1", "uid": "u9", "access_token": "t1" },
            { "id": "f2", "uid": "u9", "access_token": "t2" }
        ]"#;
        let result = merge_import_records(&mut accounts, text, &[0, 1]).unwrap();
        assert_eq!(result.imported, 2);
        assert_eq!(result.overwritten, 1);
        assert_eq!(accounts.len(), 1, "文件内重复 uid 也不得产生重复账号");
        assert_eq!(accounts[0]["id"], "f2");
    }

    /// 回归 issue #111：导入记录缺 id 时必须补一个，否则刷新回写会反复追加副本。
    #[test]
    fn merge_generates_id_for_imported_record_without_id() {
        let mut accounts: Vec<Value> = vec![];
        let text = r#"[{ "uid": "u-new", "nickname": "无id", "access_token": "t1" }]"#;
        let result = merge_import_records(&mut accounts, text, &[0]).unwrap();

        assert_eq!(result.imported, 1);
        assert_eq!(accounts.len(), 1);
        assert!(
            accounts[0]["id"]
                .as_str()
                .is_some_and(|id| !id.trim().is_empty()),
            "追加入库的记录必须带 id"
        );
    }

    /// 本地同 uid 记录也是无 id 的历史脏数据时，覆盖后同样要补 id。
    #[test]
    fn merge_generates_id_when_neither_imported_nor_local_record_has_one() {
        let mut accounts = vec![json!({
            "uid": "u1",
            "nickname": "旧名称",
            "access_token": "t-old",
        })];
        let text = r#"[{ "uid": "u1", "nickname": "新名称", "access_token": "t-new" }]"#;
        let result = merge_import_records(&mut accounts, text, &[0]).unwrap();

        assert_eq!(result.overwritten, 1);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0]["nickname"], "新名称");
        assert!(
            accounts[0]["id"]
                .as_str()
                .is_some_and(|id| !id.trim().is_empty()),
            "本地也无 id 时覆盖后必须补 id"
        );
    }

    #[test]
    fn merge_repairs_empty_local_id_when_imported_record_has_no_id() {
        let mut accounts = vec![json!({
            "id": "  ",
            "uid": "u1",
            "access_token": "t-old",
        })];
        let text = r#"[{ "uid": "u1", "access_token": "t-new" }]"#;

        let result = merge_import_records(&mut accounts, text, &[0]).unwrap();

        assert_eq!(result.overwritten, 1);
        assert_eq!(accounts.len(), 1);
        assert!(account::get_str(&accounts[0], "id").is_some());
        assert_eq!(accounts[0]["access_token"], "t-new");
    }

    #[test]
    fn export_requires_selection() {
        let accounts = vec![record("a1", Some("u1"), "甲", None, true)];
        assert!(select_export_records(&accounts, &[]).is_err());
        assert!(select_export_records(&accounts, &["missing".to_string()]).is_err());
    }

    #[test]
    fn export_returns_full_records_with_tokens() {
        let accounts = vec![
            record("a1", Some("u1"), "甲", Some("a@b.c"), true),
            record("a2", Some("u2"), "乙", None, true),
        ];
        let exported =
            select_export_records(&accounts, &["a1".to_string(), "missing".to_string()]).unwrap();
        assert_eq!(exported.len(), 1);
        assert_eq!(exported[0]["id"], "a1");
        assert_eq!(exported[0]["access_token"], "token-a1");
    }

    #[test]
    fn exported_records_roundtrip_import() {
        let accounts = vec![json!({
            "id": "a1",
            "uid": "u1",
            "nickname": "甲",
            "email": "a@b.c",
            "access_token": "tok-1",
            "refresh_token": "ref-1",
            "auth_raw": { "k": "v" },
            "createdAt": 1,
        })];
        let exported = select_export_records(&accounts, &["a1".to_string()]).unwrap();
        let text = serde_json::to_string(&exported).unwrap();
        let mut target: Vec<Value> = vec![];
        let result = merge_import_records(&mut target, &text, &[0]).unwrap();
        assert_eq!(result.imported, 1);
        assert_eq!(target.len(), 1);
        assert_eq!(
            target[0]["access_token"], "tok-1",
            "round-trip 保留 access_token"
        );
        assert_eq!(target[0]["refresh_token"], "ref-1");
        assert_eq!(target[0]["auth_raw"]["k"], "v");
    }

    #[test]
    fn preview_exposes_only_desensitized_fields() {
        let text = r#"[{
            "id": "a1",
            "uid": "u1",
            "nickname": "小明",
            "email": "x@y.z",
            "access_token": "SECRET"
        }]"#;
        let preview = preview_accounts_with(text, None, &HashSet::new()).unwrap();
        assert_eq!(preview["total"], 1);
        assert_eq!(preview["accounts"][0]["index"], 0);
        assert_eq!(preview["accounts"][0]["uid"], "u1");
        assert_eq!(preview["accounts"][0]["nickname"], "小明");
        assert_eq!(preview["accounts"][0]["email"], "x@y.z");
        assert_eq!(preview["accounts"][0]["hasToken"], true);
        assert!(
            preview["accounts"][0].get("access_token").is_none(),
            "预览不得泄露 token"
        );
    }

    /// 回归 issue #100：预览的对象字段必须折叠为 null（防 React error #31 白屏），
    /// 信封凭据标记 encrypted，明文凭据不标记。
    #[test]
    fn preview_folds_object_fields_and_marks_envelope_token() {
        let text = r#"[
            {
                "id": "env-1",
                "uid": "u-env",
                "nickname": {"$wbEncrypted": 1, "envelope": "nick"},
                "email": {"$wbEncrypted": 1, "envelope": "mail"},
                "access_token": {"$wbEncrypted": 1, "envelope": "a"}
            },
            {
                "id": "plain-1",
                "uid": "u-plain",
                "nickname": "明文昵称",
                "email": "x@y.z",
                "access_token": "SECRET"
            }
        ]"#;
        let preview = preview_accounts_with(text, None, &HashSet::new()).unwrap();

        assert_eq!(preview["total"], 2);
        let env = &preview["accounts"][0];
        assert_eq!(env["uid"], "u-env");
        assert!(
            env["nickname"].is_null(),
            "信封 nickname 必须折叠为 null，不得透传对象"
        );
        assert!(
            env["email"].is_null(),
            "信封 email 必须折叠为 null，不得透传对象"
        );
        assert_eq!(env["hasToken"], true, "信封凭据应视为有凭据");
        assert_eq!(env["encrypted"], true, "信封凭据应标记 encrypted");
        assert!(env.get("access_token").is_none(), "预览不得泄露 token");

        let plain = &preview["accounts"][1];
        assert_eq!(plain["nickname"], "明文昵称");
        assert_eq!(plain["email"], "x@y.z");
        assert_eq!(plain["hasToken"], true);
        assert_eq!(plain["encrypted"], false, "明文凭据不得误标 encrypted");
    }

    #[test]
    fn export_file_name_rejects_traversal_and_non_json() {
        assert!(validate_export_file_name("../../etc/passwd.json").is_err());
        assert!(validate_export_file_name("a/b.json").is_err());
        assert!(validate_export_file_name("a\\b.json").is_err());
        assert!(validate_export_file_name("out.txt").is_err());
        assert!(validate_export_file_name("").is_err());
        assert!(validate_export_file_name("wb-switch-accounts-2026-08-21.json").is_ok());
    }

    #[test]
    fn export_path_validation() {
        assert!(
            validate_export_path("relative/out.json").is_err(),
            "必须绝对路径"
        );
        // 绝对路径的形态按平台不同（Windows 需盘符或 UNC 前缀），fixture 必须取自
        // 当前平台：写死 `/tmp/...` 会在 Windows 上被判为相对路径而误报。
        let dir = std::env::temp_dir();
        let txt = dir.join("out.txt").to_string_lossy().to_string();
        let upper = dir.join("out.JSON").to_string_lossy().to_string();
        let json = dir.join("out.json").to_string_lossy().to_string();
        assert!(validate_export_path(&txt).is_err(), "必须 .json");
        assert!(validate_export_path(&upper).is_ok(), "扩展名不区分大小写");
        assert!(validate_export_path(&json).is_ok());
    }

    #[test]
    fn export_accounts_to_file_writes_json_with_tokens() {
        let dir = std::env::temp_dir();
        let file_name = format!(
            "wb-switch-accounts-test-{}.json",
            uuid::Uuid::new_v4().simple()
        );
        let records = vec![record("a1", Some("u1"), "甲", None, true)];
        let path = write_records_to_file(&dir, &records, &file_name).unwrap();
        let written: Vec<Value> =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(written.len(), 1);
        assert_eq!(written[0]["access_token"], "token-a1", "导出文件保留 token");
    }

    #[test]
    fn write_records_to_file_rejects_bad_name() {
        let dir = std::env::temp_dir();
        let records = vec![record("a1", Some("u1"), "甲", None, true)];
        assert!(write_records_to_file(&dir, &records, "../escape.json").is_err());
        assert!(write_records_to_file(&dir, &records, "no-ext").is_err());
    }

    /// 导入备份：记录未携带本地展示字段（备注 / 显示选择）时保留本地值。
    #[test]
    fn merge_preserves_local_display_fields_when_absent() {
        let mut local = record("local", Some("u1"), "旧名称", None, true);
        local["note"] = json!("本地备注");
        local["displayField"] = json!("note");
        let mut accounts = vec![local];

        let text = r#"[{ "uid": "u1", "nickname": "新名称", "access_token": "tok-new" }]"#;
        merge_import_records(&mut accounts, text, &[0]).unwrap();
        assert_eq!(accounts[0]["note"], "本地备注");
        assert_eq!(accounts[0]["displayField"], "note");
        assert_eq!(accounts[0]["nickname"], "新名称");
    }

    /// 导入备份：记录自带展示字段时以导入为准（导入即恢复当时的展示配置）。
    #[test]
    fn merge_uses_imported_display_fields_when_present() {
        let mut local = record("local", Some("u1"), "旧名称", None, true);
        local["note"] = json!("本地备注");
        local["displayField"] = json!("note");
        let mut accounts = vec![local];

        let text = r#"[{ "uid": "u1", "nickname": "新名称", "access_token": "tok-new",
            "note": "备份备注", "displayField": "phone" }]"#;
        merge_import_records(&mut accounts, text, &[0]).unwrap();
        assert_eq!(accounts[0]["note"], "备份备注");
        assert_eq!(accounts[0]["displayField"], "phone");
    }

    #[test]
    fn device_id_at_generates_persistent_safe_identifier() {
        let dir = std::env::temp_dir().join(format!(
            "wb-switch-device-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let path = dir.join("device_id");
        let first = device_id_at(&path);
        let second = device_id_at(&path);
        assert_eq!(first, second, "同一路径应复用已生成的设备标识");
        assert!(!first.trim().is_empty());
        assert_eq!(read_device_id_at(&path).as_deref(), Some(first.as_str()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_meta_detects_other_device_and_is_stripped_on_import() {
        let mut records = vec![record("a1", Some("u1"), "甲", None, true)];
        attach_backup_meta(&mut records, "device-a", 123, true);
        assert_eq!(classify_source_device(&records, Some("device-a")), "local");
        assert_eq!(classify_source_device(&records, Some("device-b")), "other");
        assert_eq!(
            classify_source_device(&records, None),
            "other",
            "本机尚无设备标识时无法确认来源，按其他设备保守提示"
        );
        assert_eq!(
            classify_source_device(&[record("a2", Some("u2"), "乙", None, true)], Some("x")),
            "unknown"
        );

        let text = serde_json::to_string(&records).unwrap();
        let mut target: Vec<Value> = vec![];
        merge_import_records(&mut target, &text, &[0]).unwrap();
        assert_eq!(target.len(), 1);
        assert!(
            target[0].get(BACKUP_META_KEY).is_none(),
            "来源元数据不得写入账号库"
        );
        assert_eq!(target[0]["access_token"], "token-a1");
    }

    #[test]
    fn metadata_only_import_updates_display_fields_and_creates_placeholder() {
        let mut local = record("local", Some("u1"), "旧名称", Some("old@x.y"), true);
        local["refresh_token"] = json!("local-rt");
        local["refreshedAt"] = json!(500);
        local["note"] = json!("本地旧备注");
        local["displayField"] = json!("nickname");
        local["workbuddy_auth"] = json!({"account": {"uid": "u1"}});
        let mut accounts = vec![local];

        let text = serde_json::to_string(&vec![
            json!({
                "id": "imp-1", "uid": "u1", "nickname": "新名称", "email": "new@x.y",
                "note": "同步备注", "displayField": "note", "variant": "ai",
                "access_token": "imported-at", "refresh_token": "imported-rt", "refreshedAt": 999,
                "backupMeta": {"version": 1, "deviceId": "device-b", "exportedAt": 1}
            }),
            json!({
                "uid": "u-new", "nickname": "新账号", "email": "new@x.y",
                "enterpriseName": "示例企业", "note": "新备注", "displayField": "note",
                "variant": "ai", "backupMeta": {"version": 1, "deviceId": "device-b"}
            }),
            json!({
                "nickname": "缺少 uid 的脏记录",
                "backupMeta": {"version": 1, "deviceId": "device-b"}
            }),
        ])
        .unwrap();

        let result = merge_import_records_with(&mut accounts, &text, &[0, 1, 2], false).unwrap();
        assert_eq!(result.imported, 2, "已有账号更新 + 新账号建立占位记录");
        assert_eq!(result.overwritten, 1);
        assert_eq!(result.skipped, 1, "缺少 uid 的记录应跳过");
        assert_eq!(accounts.len(), 2);

        assert_eq!(accounts[0]["nickname"], "新名称");
        assert_eq!(accounts[0]["email"], "new@x.y");
        assert_eq!(accounts[0]["note"], "同步备注");
        assert_eq!(accounts[0]["displayField"], "note");
        assert!(
            accounts[0].get("variant").is_none(),
            "仅账号信息导入不得改动已有账号档位"
        );
        assert_eq!(
            accounts[0]["access_token"], "token-local",
            "本地 token 不得被覆盖"
        );
        assert_eq!(accounts[0]["refresh_token"], "local-rt");
        assert_eq!(accounts[0]["refreshedAt"], 500);
        assert!(accounts[0].get("workbuddy_auth").is_some());

        let placeholder = &accounts[1];
        assert!(account::get_str(placeholder, "id").is_some());
        assert_eq!(placeholder["uid"], "u-new");
        assert_eq!(placeholder["nickname"], "新账号");
        assert_eq!(placeholder["email"], "new@x.y");
        assert_eq!(placeholder["enterpriseName"], "示例企业");
        assert_eq!(placeholder["note"], "新备注");
        assert_eq!(placeholder["displayField"], "note");
        assert_eq!(placeholder["variant"], "ai");
        assert_eq!(placeholder["needs_relogin"], true);
        assert_eq!(
            placeholder["needs_relogin_reason"],
            METADATA_PLACEHOLDER_REASON
        );
        assert!(placeholder.get("access_token").is_none());
        assert!(placeholder.get("refresh_token").is_none());
        assert!(placeholder.get("workbuddy_auth").is_none());
        assert!(placeholder.get("backupMeta").is_none());
    }

    #[test]
    fn metadata_export_strips_all_credentials_and_keeps_presentation_fields() {
        let accounts = vec![json!({
            "id": "a1",
            "uid": "u1",
            "nickname": "甲",
            "email": "a@b.c",
            "enterpriseName": "示例企业",
            "enterpriseId": "ent-1",
            "note": "示例备注",
            "displayField": "note",
            "variant": "ai",
            "access_token": "tok-secret",
            "refresh_token": "ref-secret",
            "token_type": "Bearer",
            "expiresAt": 999,
            "refreshExpiresAt": 999,
            "refreshedAt": 123,
            "createdAt": 1,
            "auth_raw": {"secret": "x"},
            "profile_raw": {"secret": "y"},
            "workbuddy_auth": {"auth": {"accessToken": "z"}},
            "needs_relogin": true,
            "needs_relogin_reason": "旧错误"
        })];
        let exported = prepare_export_records(&accounts, &["a1".to_string()], false).unwrap();
        assert_eq!(exported.len(), 1);
        let record = &exported[0];
        assert_eq!(record["uid"], "u1");
        assert_eq!(record["nickname"], "甲");
        assert_eq!(record["email"], "a@b.c");
        assert_eq!(record["enterpriseName"], "示例企业");
        assert_eq!(record["enterpriseId"], "ent-1");
        assert_eq!(record["note"], "示例备注");
        assert_eq!(record["displayField"], "note");
        assert_eq!(record["variant"], "ai");
        for key in [
            "access_token",
            "refresh_token",
            "token_type",
            "expiresAt",
            "refreshExpiresAt",
            "refreshedAt",
            "createdAt",
            "auth_raw",
            "profile_raw",
            "workbuddy_auth",
            "needs_relogin",
            "needs_relogin_reason",
        ] {
            assert!(record.get(key).is_none(), "仅账号信息导出不得包含 {key}");
        }
        let text = serde_json::to_string(&exported).unwrap();
        assert!(!text.contains("tok-secret"));
        assert!(!text.contains("ref-secret"));
    }

    #[test]
    fn metadata_export_rejects_record_without_uid() {
        let accounts = vec![record("a1", None, "无 uid", None, true)];
        let err = prepare_export_records(&accounts, &["a1".to_string()], false).unwrap_err();
        assert!(err.contains("uid"), "{err}");
    }

    #[test]
    fn metadata_export_import_roundtrip_creates_scan_ready_account() {
        let source = vec![json!({
            "id": "a1",
            "uid": "u1",
            "nickname": "示例账号",
            "email": "demo@example.com",
            "note": "示例备注",
            "displayField": "note",
            "variant": "ai",
            "access_token": "secret"
        })];
        let mut exported = prepare_export_records(&source, &["a1".to_string()], false).unwrap();
        attach_backup_meta(&mut exported, "device-a", 1, false);
        assert_eq!(exported[0]["backupMeta"]["includesTokens"], false);

        let text = serde_json::to_string(&exported).unwrap();
        let mut target: Vec<Value> = vec![];
        let preview = preview_accounts_with(&text, Some("device-b"), &HashSet::new()).unwrap();
        assert_eq!(preview["accounts"][0]["hasToken"], false);
        assert_eq!(preview["accounts"][0]["existing"], false);

        let result = merge_import_records_with(&mut target, &text, &[0], false).unwrap();
        assert_eq!(result.imported, 1);
        assert_eq!(result.overwritten, 0);
        assert_eq!(target.len(), 1);
        assert_eq!(target[0]["uid"], "u1");
        assert_eq!(target[0]["nickname"], "示例账号");
        assert_eq!(target[0]["note"], "示例备注");
        assert_eq!(target[0]["variant"], "ai");
        assert_eq!(target[0]["needs_relogin"], true);
        assert!(target[0].get("access_token").is_none());

        // 扫码登录后按 uid 命中占位记录并补全凭据，保留本地备注与 createdAt。
        let _ = account::upsert_collected_account(
            &mut target,
            json!({
                "id": "new-id",
                "uid": "u1",
                "nickname": "示例账号",
                "email": "demo@example.com",
                "access_token": "fresh-at",
                "refresh_token": "fresh-rt",
                "variant": "ai",
                "refreshedAt": 100,
                "createdAt": 100,
                "relogin": true
            }),
        );
        assert_eq!(target.len(), 1);
        assert_eq!(target[0]["access_token"], "fresh-at");
        assert_eq!(target[0]["note"], "示例备注");
        assert!(target[0].get("needs_relogin").is_none());
    }

    #[test]
    fn preview_reports_source_device_and_existing_accounts() {
        let records = vec![
            json!({
                "uid": "u-local", "nickname": "本地",
                "access_token": "t1",
                "backupMeta": {"version": 1, "deviceId": "device-a"}
            }),
            json!({
                "uid": "u-only-remote", "nickname": "远端",
                "access_token": "t2",
                "backupMeta": {"version": 1, "deviceId": "device-b"}
            }),
        ];
        let text = serde_json::to_string(&records).unwrap();
        let local_uids: HashSet<String> = ["u-local".to_string()].into_iter().collect();
        let preview = preview_accounts_with(&text, Some("device-a"), &local_uids).unwrap();
        assert_eq!(preview["total"], 2);
        assert_eq!(
            preview["sourceDevice"], "other",
            "混合来源按其他设备保守提示"
        );
        assert_eq!(preview["accounts"][0]["existing"], true);
        assert_eq!(preview["accounts"][1]["existing"], false);
        assert!(preview["accounts"][0].get("access_token").is_none());
    }
}
