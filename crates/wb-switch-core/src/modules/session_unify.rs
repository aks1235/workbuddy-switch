//! 统一账号模式：切号关进程阶段把所有会话与项目分组统一过户到目标账号，
//! 并自动把目标账号的个人记忆目录联接（junction）到共享主目录。
//!
//! 与「复制 / 关联同步」的区别：不新建 session_id、不复制 JSONL 正文，直接把存量
//! `sessions` 行的 `user_id` 与 `space_id` 指向目标账号及目标账号自己的 `spaces` 空间，
//! 保证任意 N 个账号切换时只有一份会话，且一次启动即生效（无需二次重启或外部监听）。

use rusqlite::types::Value as SqlValue;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::session::{open_db, table_exists};
use super::variant::WbVariant;

const BACKUP_TIMEOUT: Duration = Duration::from_secs(30);
const BACKUP_PAGES_PER_STEP: i32 = 256;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnifyDbStats {
    pub spaces_created: usize,
    pub sessions_rehomed: usize,
}

/// 切号链路入口：在 WorkBuddy 已关闭时调用。
pub fn unify_for_switch(target_uid: &str, variant: WbVariant) -> Result<Value, String> {
    let data_root = variant.data_root();
    let backup_dir = crate::modules::config::store_dir().join("backups");
    let db_path = data_root.join("workbuddy.db");
    let db_stats = unify_db_at(&db_path, &backup_dir, target_uid)?;
    let memory_linked = align_personal_memory_dir(&data_root, target_uid)?;
    Ok(json!({
        "spaces_created": db_stats.spaces_created,
        "sessions_rehomed": db_stats.sessions_rehomed,
        "memory_dir_linked": memory_linked,
    }))
}

#[derive(Clone, Debug)]
struct SpaceInfo {
    id: String,
    user_id: String,
    name: String,
    folder: Option<String>,
    device_id: Option<String>,
}

fn has_column(conn: &Connection, table: &str, column: &str) -> bool {
    conn.prepare(&format!("PRAGMA table_info({table})"))
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([], |row| row.get::<_, String>(1))
                .ok()
                .map(|iter| iter.flatten().any(|n| n == column))
        })
        .unwrap_or(false)
}

fn norm_key(text: &str) -> String {
    text.trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn space_active_clause(conn: &Connection, table: &str) -> String {
    if has_column(conn, table, "deleted_at") {
        format!("({table}.deleted_at IS NULL OR {table}.deleted_at < 0)")
    } else {
        "1=1".to_string()
    }
}

fn load_spaces(conn: &Connection, active_only: bool) -> Result<Vec<SpaceInfo>, String> {
    if !table_exists(conn, "spaces") {
        return Ok(Vec::new());
    }
    let active = if active_only {
        space_active_clause(conn, "spaces")
    } else {
        "1=1".to_string()
    };
    // 兼容老库没有 create_folder_path / primary_folder_path / device_id / created_at 的情况：
    // 缺失列用 NULL 占位。
    let has_device_col = has_column(conn, "spaces", "device_id");
    let has_created = has_column(conn, "spaces", "created_at");
    let select_sql = format!(
        "SELECT id, user_id, name, {} AS cf, {} AS pf, {} AS dev FROM spaces WHERE {active} ORDER BY {}",
        if has_column(conn, "spaces", "create_folder_path") {
            "create_folder_path"
        } else {
            "NULL"
        },
        if has_column(conn, "spaces", "primary_folder_path") {
            "primary_folder_path"
        } else {
            "NULL"
        },
        if has_device_col { "device_id" } else { "NULL" },
        if has_created {
            "created_at ASC, rowid ASC"
        } else {
            "rowid ASC"
        }
    );
    let mut stmt = conn
        .prepare(&select_sql)
        .map_err(|e| format!("读取 spaces 失败：{e}"))?;
    let rows = stmt
        .query_map([], |row| {
            let folder = row
                .get::<_, Option<String>>(3)?
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    row.get::<_, Option<String>>(4)
                        .ok()
                        .flatten()
                        .filter(|s| !s.trim().is_empty())
                });
            Ok(SpaceInfo {
                id: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                user_id: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                name: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                folder,
                device_id: row.get::<_, Option<String>>(5)?,
            })
        })
        .map_err(|e| format!("读取 spaces 行失败：{e}"))?;
    Ok(rows.filter_map(Result::ok).collect())
}

fn find_matching_target_space<'a>(
    targets: &'a [SpaceInfo],
    source: &SpaceInfo,
) -> Option<&'a SpaceInfo> {
    let source_name = source.name.trim();
    if !source_name.is_empty() {
        if let Some(hit) = targets.iter().find(|t| t.name.trim() == source_name) {
            return Some(hit);
        }
    }
    if let Some(folder) = source
        .folder
        .as_deref()
        .map(norm_key)
        .filter(|s| !s.is_empty())
    {
        if let Some(hit) = targets
            .iter()
            .find(|t| t.folder.as_deref().map(norm_key).as_deref() == Some(folder.as_str()))
        {
            return Some(hit);
        }
    }
    None
}

fn target_device_id(targets: &[SpaceInfo]) -> Option<String> {
    targets.iter().find_map(|t| t.device_id.clone())
}

/// 按源空间行的动态列交集克隆一条目标账号的空间记录（新 id、新 user_id）。
fn clone_space_for_target(
    tx: &Connection,
    source_id: &str,
    target_uid: &str,
    device_id: Option<&str>,
) -> Result<String, String> {
    let mut stmt = tx
        .prepare("SELECT * FROM spaces WHERE id = ?1 LIMIT 1")
        .map_err(|e| e.to_string())?;
    let cols: Vec<String> = stmt
        .column_names()
        .into_iter()
        .map(str::to_string)
        .collect();
    let mut q = stmt.query([source_id]).map_err(|e| e.to_string())?;
    let row = q
        .next()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "源空间行不存在".to_string())?;
    let mut values: Vec<(String, SqlValue)> = Vec::new();
    for (idx, name) in cols.iter().enumerate() {
        let val: SqlValue = row.get(idx).unwrap_or(SqlValue::Null);
        values.push((name.clone(), val));
    }
    drop(q);
    drop(stmt);

    let new_id = uuid::Uuid::new_v4().to_string();
    for (name, val) in &mut values {
        match name.as_str() {
            "id" => *val = SqlValue::Text(new_id.clone()),
            "user_id" => *val = SqlValue::Text(target_uid.to_string()),
            "deleted_at" => *val = SqlValue::Integer(-1),
            "device_id" => {
                if let Some(dev) = device_id {
                    *val = SqlValue::Text(dev.to_string());
                }
            }
            _ => {}
        }
    }
    let col_list = values
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let placeholders = (1..=values.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!("INSERT INTO spaces ({col_list}) VALUES ({placeholders})");
    tx.execute(
        &sql,
        rusqlite::params_from_iter(values.into_iter().map(|(_, v)| v)),
    )
    .map_err(|e| format!("创建目标空间失败：{e}"))?;
    Ok(new_id)
}

fn snapshot_db(source: &Path, backup_dir: &Path) -> Result<Option<PathBuf>, String> {
    use rusqlite::backup::{Backup, StepResult};

    if !source.is_file() {
        return Ok(None);
    }
    std::fs::create_dir_all(backup_dir).map_err(|e| format!("创建备份目录失败：{e}"))?;
    let ts = chrono_like_timestamp_ms();
    let dest = backup_dir.join(format!("workbuddy-unify-{ts}.db"));
    let src = open_db(source, false).ok_or_else(|| "无法打开会话数据库做备份".to_string())?;
    {
        let mut dst = Connection::open(&dest).map_err(|e| format!("创建备份数据库失败：{e}"))?;
        let backup =
            Backup::new(&src, &mut dst).map_err(|e| format!("初始化数据库热备份失败：{e}"))?;
        let deadline = Instant::now() + BACKUP_TIMEOUT;
        loop {
            match backup.step(BACKUP_PAGES_PER_STEP) {
                Ok(StepResult::Done) => break,
                Ok(StepResult::Busy) | Ok(StepResult::Locked) => {
                    if Instant::now() >= deadline {
                        return Err("数据库热备份超时（数据库被占用）".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(_) => {}
                Err(error) => return Err(format!("数据库热备份失败：{error}")),
            }
        }
    }
    Ok(Some(dest))
}

fn chrono_like_timestamp_ms() -> String {
    // 毫秒时间戳字符串即可保证唯一，无需额外时区依赖。
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    format!("{ms}")
}

/// 数据库统一过户的可测实现。调用方必须保证 WorkBuddy 已停止写入。
pub(crate) fn unify_db_at(
    db_path: &Path,
    backup_dir: &Path,
    target_uid: &str,
) -> Result<UnifyDbStats, String> {
    let target_uid = target_uid.trim();
    if target_uid.is_empty() {
        return Err("目标账号 uid 为空，无法统一会话归属".to_string());
    }
    if !db_path.is_file() {
        return Err(format!("会话数据库不存在：{}", db_path.display()));
    }
    let mut conn = open_db(db_path, false).ok_or_else(|| "无法打开会话数据库".to_string())?;
    if !table_exists(&conn, "sessions") || !has_column(&conn, "sessions", "user_id") {
        return Err("会话数据库缺少 sessions.user_id 结构，已停止过户".to_string());
    }

    // 写事务之前先做一次包含 WAL 的热备份；幂等重跑时开销也很小（毫秒级）。
    let backup_path = snapshot_db(db_path, backup_dir)?;

    let tx = conn
        .transaction()
        .map_err(|e| format!("开启统一过户事务失败：{e}"))?;
    let mut stats = UnifyDbStats::default();

    let has_spaces = table_exists(&tx, "spaces")
        && has_column(&tx, "spaces", "id")
        && has_column(&tx, "spaces", "user_id");
    // old_space_id -> target_space_id（仅含属于目标账号的映射结果）
    let mut space_map: HashMap<String, String> = HashMap::new();
    let mut target_spaces: Vec<SpaceInfo> = Vec::new();

    if has_spaces {
        let all_spaces = load_spaces(&tx, true)?;
        for sp in all_spaces.iter().filter(|s| s.user_id == target_uid) {
            if !sp.id.is_empty() {
                space_map.insert(sp.id.clone(), sp.id.clone());
            }
        }
        target_spaces = all_spaces
            .iter()
            .filter(|s| s.user_id == target_uid)
            .cloned()
            .collect();

        let dev = target_device_id(&target_spaces);
        for source in all_spaces.iter().filter(|s| s.user_id != target_uid) {
            if let Some(existing) = find_matching_target_space(&target_spaces, source) {
                space_map.insert(source.id.clone(), existing.id.clone());
                continue;
            }
            let new_id = clone_space_for_target(&tx, &source.id, target_uid, dev.as_deref())?;
            stats.spaces_created += 1;
            let cloned = SpaceInfo {
                id: new_id.clone(),
                user_id: target_uid.to_string(),
                name: source.name.clone(),
                folder: source.folder.clone(),
                device_id: source.device_id.clone(),
            };
            space_map.insert(source.id.clone(), new_id);
            target_spaces.push(cloned);
        }
    }

    // 读取全部未删除会话，逐条重挂 user_id / space_id（space_id 仅在本账号拥有或已映射时写入）。
    let has_deleted = has_column(&tx, "sessions", "deleted_at");
    let has_space_col = has_column(&tx, "sessions", "space_id");
    let has_cwd_col = has_column(&tx, "sessions", "cwd");
    let has_pg_col = has_column(&tx, "sessions", "is_playground");
    let where_alive = if has_deleted {
        "WHERE deleted_at IS NULL"
    } else {
        ""
    };
    let select_sql = format!(
        "SELECT id, user_id, {}, {}, {} FROM sessions {where_alive}",
        if has_space_col { "space_id" } else { "NULL" },
        if has_cwd_col { "cwd" } else { "NULL" },
        if has_pg_col { "is_playground" } else { "0" }
    );
    struct SessionRow {
        id: String,
        user_id: String,
        space_id: Option<String>,
        cwd: Option<String>,
        is_playground: i64,
    }
    let sessions: Vec<SessionRow> = {
        let mut stmt = tx
            .prepare(&select_sql)
            .map_err(|e| format!("读取 sessions 失败：{e}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(SessionRow {
                    id: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    user_id: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    space_id: row
                        .get::<_, Option<String>>(2)?
                        .filter(|s| !s.trim().is_empty()),
                    cwd: row
                        .get::<_, Option<String>>(3)?
                        .filter(|s| !s.trim().is_empty()),
                    is_playground: row.get::<_, Option<i64>>(4)?.unwrap_or(0),
                })
            })
            .map_err(|e| format!("读取 sessions 行失败：{e}"))?;
        rows.filter_map(Result::ok).collect()
    };

    for s in sessions {
        if s.id.is_empty() {
            continue;
        }
        let desired_space: Option<String> = if has_spaces {
            s.space_id
                .as_deref()
                .and_then(|id| space_map.get(id.trim()).cloned())
                .or_else(|| {
                    // space_id 为空或无法映射时，按 cwd 精确匹配目标账号项目文件夹。
                    let cwd_key = s.cwd.as_deref().map(norm_key).filter(|c| !c.is_empty())?;
                    target_spaces
                        .iter()
                        .find(|t| {
                            t.folder.as_deref().map(norm_key).as_deref() == Some(cwd_key.as_str())
                        })
                        .map(|t| t.id.clone())
                })
        } else {
            None
        };

        let need_update = s.user_id != target_uid
            || (has_space_col && s.space_id != desired_space)
            || (has_pg_col && desired_space.is_some() && s.is_playground != 0);
        if !need_update {
            continue;
        }

        if has_space_col {
            if desired_space.is_some() && has_pg_col {
                tx.execute(
                    "UPDATE sessions SET user_id = ?1, space_id = ?2, is_playground = 0 WHERE id = ?3",
                    rusqlite::params![target_uid, desired_space, s.id],
                )
            } else {
                tx.execute(
                    "UPDATE sessions SET user_id = ?1, space_id = ?2 WHERE id = ?3",
                    rusqlite::params![target_uid, desired_space, s.id],
                )
            }
        } else {
            tx.execute(
                "UPDATE sessions SET user_id = ?1 WHERE id = ?2",
                rusqlite::params![target_uid, s.id],
            )
        }
        .map_err(|e| format!("过户会话 {} 失败：{e}", s.id))?;
        stats.sessions_rehomed += 1;
    }

    tx.commit()
        .map_err(|e| format!("提交统一过户事务失败：{e}"))?;
    if stats.spaces_created == 0 && stats.sessions_rehomed == 0 {
        // 幂等空跑时清掉这次未产生任何改动的备份，避免每次切号堆积空备份文件。
        if let Some(path) = backup_path {
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(stats)
}

// ---------------------------------------------------------------------------
// 个人记忆目录自动联接（junction）
// ---------------------------------------------------------------------------

/// Windows `read_link` 对 junction 返回 `\\?\C:\...` 形式路径，mklink 不识别该前缀，需剥离。
fn clean_link_target(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(rest.to_string());
        }
    }
    path
}

fn is_reparse_dir(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(windows)]
    {
        // FILE_ATTRIBUTE_REPARSE_POINT (0x400)：同时覆盖 NTFS junction 与 symlink。
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn dir_mtime(path: &Path) -> u128 {
    std::fs::metadata(path.join("MEMORY.md"))
        .or_else(|_| std::fs::metadata(path))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn create_dir_junction(link: &Path, target: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let output = std::process::Command::new("cmd")
            .arg("/c")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .map_err(|e| format!("执行 mklink /J 失败：{e}"))?;
        if !output.status.success() || !link.is_dir() {
            return Err(format!(
                "创建目录联接失败：{}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(target, link).map_err(|e| format!("创建符号链接失败：{e}"))
    }
}

/// 把 target 目录中 canonical 里尚不存在的文件复制过去（绝不覆盖 canonical 已有文件）。
fn copy_missing_files(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    let entries = std::fs::read_dir(from).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let src = entry.path();
        let dst = to.join(entry.file_name());
        let ft = entry.file_type().map_err(|e| e.to_string())?;
        if ft.is_dir() {
            copy_missing_files(&src, &dst)?;
        } else if ft.is_file() && !dst.exists() {
            std::fs::copy(&src, &dst).map_err(|e| format!("补齐记忆文件失败：{e}"))?;
        }
    }
    Ok(())
}

/// 将 `user-<target_uid>-personal` 对齐到共享个人记忆主目录。
/// 已是联接时直接跳过；真实目录先补缺复制、再改名备份（.bak-unify-*）后建联接，绝不删除数据。
pub(crate) fn align_personal_memory_dir(
    data_root: &Path,
    target_uid: &str,
) -> Result<bool, String> {
    let target_uid = target_uid.trim();
    if target_uid.is_empty() {
        return Ok(false);
    }
    let target_dir = data_root.join(format!("user-{target_uid}-personal"));
    if is_reparse_dir(&target_dir) {
        return Ok(false);
    }

    // 找共享主目录：优先取其它 junction 指向的真实目录，其次取最近修改的非联接个人目录。
    let entries: Vec<PathBuf> = std::fs::read_dir(data_root)
        .map_err(|e| format!("读取数据目录失败：{e}"))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("user-") && n.ends_with("-personal") && !n.contains(".bak"))
                .unwrap_or(false)
        })
        .collect();

    let mut canonical: Option<PathBuf> = None;
    for entry in &entries {
        if is_reparse_dir(entry) {
            if let Ok(link_target) = std::fs::read_link(entry) {
                let link_target = clean_link_target(link_target);
                let resolved = if link_target.is_absolute() {
                    link_target
                } else {
                    data_root.join(link_target)
                };
                if resolved.is_dir() && !is_reparse_dir(&resolved) && resolved != target_dir {
                    canonical = Some(resolved);
                    break;
                }
            }
        }
    }
    if canonical.is_none() {
        let mut candidates: Vec<PathBuf> = entries
            .iter()
            .filter(|p| p.is_dir() && !is_reparse_dir(p) && **p != target_dir)
            .cloned()
            .collect();
        candidates.sort_by_key(|p| std::cmp::Reverse(dir_mtime(p)));
        canonical = candidates.into_iter().next();
    }

    // 目标账号自己也还没有目录且找不到其它主目录时，不强行创建。
    let Some(canonical) = canonical else {
        return Ok(false);
    };

    if !target_dir.exists() {
        create_dir_junction(&target_dir, &canonical)?;
        return Ok(true);
    }

    // 目标为真实目录：补缺文件 -> 改名备份 -> 建联接（失败时回滚目录名）。
    copy_missing_files(&target_dir, &canonical)?;
    let backup_name = format!(
        "user-{target_uid}-personal.bak-unify-{}",
        chrono_like_timestamp_ms()
    );
    let backup_path = data_root.join(backup_name);
    std::fs::rename(&target_dir, &backup_path)
        .map_err(|e| format!("备份原个人目录失败，未做联接：{e}"))?;
    if let Err(error) = create_dir_junction(&target_dir, &canonical) {
        let _ = std::fs::rename(&backup_path, &target_dir);
        return Err(error);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempUnifyDir(PathBuf);

    impl TempUnifyDir {
        fn new() -> Self {
            let root = std::env::temp_dir()
                .join(format!("wb-switch-unify-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&root).unwrap();
            Self(root)
        }
    }

    impl Drop for TempUnifyDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn create_test_db(path: &Path, with_spaces: bool) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (
                id TEXT PRIMARY KEY, user_id TEXT, space_id TEXT, cwd TEXT,
                title TEXT, is_playground INTEGER DEFAULT 0, deleted_at INTEGER
            );",
        )
        .unwrap();
        if with_spaces {
            conn.execute_batch(
                "CREATE TABLE spaces (
                    id TEXT PRIMARY KEY, user_id TEXT, device_id TEXT, name TEXT,
                    primary_folder_path TEXT, create_folder_path TEXT, pinned INTEGER DEFAULT 0,
                    sort_order INTEGER, status TEXT, transport TEXT, source_kind TEXT,
                    deleted_at INTEGER, created_at INTEGER, updated_at INTEGER
                );",
            )
            .unwrap();
        }
    }

    #[test]
    fn unify_rehomes_all_sessions_maps_spaces_and_is_idempotent() {
        let dir = TempUnifyDir::new();
        let db = dir.0.join("workbuddy.db");
        create_test_db(&db, true);

        {
            let conn = Connection::open(&db).unwrap();
            // 源账号 u-a 的空间：octopus、PPT翻译；目标 u-b 只有 octopus。
            conn.execute_batch(
                "INSERT INTO spaces (id, user_id, device_id, name, create_folder_path, source_kind, deleted_at, created_at, updated_at)
                 VALUES
                 ('sp-a-oct', 'u-a', 'dev-a', 'octopus', 'C:\\Work\\octopus', 'seed', -1, 1, 1),
                 ('sp-a-ppt', 'u-a', 'dev-a', 'PPT翻译', 'C:\\Work\\spaces\\ppt-folder', 'user', -1, 2, 2),
                 ('sp-b-oct', 'u-b', 'dev-b', 'octopus', 'C:\\Work\\octopus', 'seed', -1, 1, 1);
                INSERT INTO sessions (id, user_id, space_id, cwd, title, is_playground, deleted_at)
                 VALUES
                 ('s-1', 'u-a', 'sp-a-ppt', 'C:\\other\\cwd', 'ppt 临时会话', 1, NULL),
                 ('s-2', 'u-a', NULL, 'C:\\Work\\octopus\\', 'cwd 散会话', 1, NULL),
                 ('s-3', 'u-a', 'sp-a-oct', 'C:\\Work\\octopus', '已删除会话', 0, 12345),
                 ('s-4', 'u-b', 'sp-b-oct', 'C:\\Work\\octopus', '目标已有会话', 0, NULL),
                 ('s-5', 'u-a', NULL, 'C:\\nowhere', '无项目临时会话', 1, NULL);",
            )
            .unwrap();
        }

        let backup_dir = dir.0.join("backups");
        let stats = unify_db_at(&db, &backup_dir, "u-b").unwrap();
        assert_eq!(stats.spaces_created, 1, "只应补建目标缺失的 PPT翻译 分组");
        // s-3 已软删不应被动；s-4 已是目标且空间一致不应被改 → 改 s-1, s-2, s-5 共 3 条。
        assert_eq!(stats.sessions_rehomed, 3);

        let conn = Connection::open(&db).unwrap();
        let uids: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT user_id FROM sessions WHERE id IN ('s-1','s-2','s-4','s-5')")
                .unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .flatten()
                .collect()
        };
        assert_eq!(uids, vec!["u-b"; 4]);

        // 软删行保持原属主与原 space_id 不动。
        let deleted_uid: String = conn
            .query_row("SELECT user_id FROM sessions WHERE id='s-3'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(deleted_uid, "u-a");

        // s-1 映射到 u-b 名下的 PPT翻译，且 is_playground 清 0。
        let (s1_space, s1_pg): (Option<String>, i64) = conn
            .query_row(
                "SELECT space_id, is_playground FROM sessions WHERE id='s-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let b_ppt_id: String = conn
            .query_row(
                "SELECT id FROM spaces WHERE user_id='u-b' AND name='PPT翻译'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(s1_space.as_deref(), Some(b_ppt_id.as_str()));
        assert_eq!(s1_pg, 0);

        // s-2 按 cwd 匹配到 u-b 的 octopus（忽略末尾斜杠），且清掉 playground。
        let s2_space: Option<String> = conn
            .query_row("SELECT space_id FROM sessions WHERE id='s-2'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(s2_space.as_deref(), Some("sp-b-oct"));

        // s-5 无项目可归属：space_id 保持 NULL，is_playground 保持 1 留在最近。
        let (s5_space, s5_pg): (Option<String>, i64) = conn
            .query_row(
                "SELECT space_id, is_playground FROM sessions WHERE id='s-5'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(s5_space, None);
        assert_eq!(s5_pg, 1);

        // 确实产生了非空热备份文件且可独立打开。
        let backups: Vec<_> = std::fs::read_dir(&backup_dir).unwrap().flatten().collect();
        assert_eq!(backups.len(), 1);
        let _bak_conn = Connection::open(backups[0].path()).unwrap();

        // 幂等：再跑一次不再改任何行、不新增分组。
        drop(conn);
        let second = unify_db_at(&db, &backup_dir, "u-b").unwrap();
        assert_eq!(
            second,
            UnifyDbStats {
                spaces_created: 0,
                sessions_rehomed: 0
            }
        );
        assert_eq!(
            std::fs::read_dir(&backup_dir).unwrap().count(),
            1,
            "空跑备份应自动清理"
        );
    }

    #[test]
    fn unify_without_spaces_table_still_rehomes_user_id() {
        let dir = TempUnifyDir::new();
        let db = dir.0.join("workbuddy.db");
        create_test_db(&db, false);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "INSERT INTO sessions (id, user_id, space_id, cwd, title, is_playground, deleted_at) VALUES ('s1', 'u-old', 'sp-old', 'C:\\w', 't', 0, NULL)",
                [],
            )
            .unwrap();
        }
        let stats = unify_db_at(&db, &dir.0.join("backups"), "u-new").unwrap();
        assert_eq!(stats.sessions_rehomed, 1);
        let conn = Connection::open(&db).unwrap();
        let uid: String = conn
            .query_row("SELECT user_id FROM sessions WHERE id='s1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(uid, "u-new");
    }

    #[test]
    fn personal_memory_dir_aligns_to_canonical_without_overwriting() {
        let dir = TempUnifyDir::new();
        let canonical = dir.0.join("user-u-main-personal");
        std::fs::create_dir_all(&canonical).unwrap();
        std::fs::write(canonical.join("MEMORY.md"), "main-memory").unwrap();

        let other = dir.0.join("user-u-second-personal");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("MEMORY.md"), "other-memory").unwrap();
        std::fs::write(other.join("EXTRA.md"), "extra-only").unwrap();

        assert!(align_personal_memory_dir(&dir.0, "u-second").unwrap());
        assert!(is_reparse_dir(&other));
        // canonical 自己的 MEMORY.md 未被覆盖，other 独有的 EXTRA.md 补齐了。
        assert_eq!(
            std::fs::read_to_string(canonical.join("MEMORY.md")).unwrap(),
            "main-memory"
        );
        assert_eq!(
            std::fs::read_to_string(other.join("EXTRA.md")).unwrap(),
            "extra-only"
        );
        // 再次调用幂等跳过。
        assert!(!align_personal_memory_dir(&dir.0, "u-second").unwrap());
        // 第三个全新账号（连目录都没有）也直接建联接。
        assert!(align_personal_memory_dir(&dir.0, "u-third").unwrap());
        assert_eq!(
            std::fs::read_to_string(dir.0.join("user-u-third-personal/MEMORY.md")).unwrap(),
            "main-memory"
        );
    }
}
