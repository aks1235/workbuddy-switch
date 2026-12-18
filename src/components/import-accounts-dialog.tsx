import { useEffect, useRef, useState } from "react";
import { FileUp, Loader2 } from "lucide-react";

import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import * as api from "@/lib/api";
import { DEFAULT_VARIANT, variantLabel } from "@/lib/variant";
import type { ImportBackupSourceDevice, ImportPreviewAccount, WbVariant } from "@/lib/types";

interface Props {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** 导入完成后回调（参数为导入结果计数，附所选账号中的加密凭据数与是否仅信息模式）。 */
  onImported?: (result: {
    imported: number;
    skipped: number;
    overwritten: number;
    encrypted: number;
    metadataOnly: boolean;
  }) => void;
  /** 当前档位；仅用于文案，导入结果按文件内各账号自身的档位归类。 */
  variant?: WbVariant;
}

/**
 * 导入预览账号展示名（脱敏展示：昵称/邮箱/uid）。
 * 只接受字符串：旧后端可能把信封对象透传进来，渲染对象会触发 React error #31（白屏）。
 */
function previewLabel(a: ImportPreviewAccount): string {
  const asLabel = (v: unknown) => (typeof v === "string" ? v : "");
  return asLabel(a.nickname) || asLabel(a.email) || asLabel(a.uid) || `第 ${a.index + 1} 项`;
}

/** 导入账号弹框：选 JSON 文件 → 后端解析预览 → 勾选账号 → 导入合并。 */
export function ImportAccountsDialog({
  open,
  onOpenChange,
  onImported,
  variant = DEFAULT_VARIANT,
}: Props) {
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [fileName, setFileName] = useState("");
  const [fileText, setFileText] = useState("");
  const [preview, setPreview] = useState<ImportPreviewAccount[]>([]);
  const [sourceDevice, setSourceDevice] = useState<ImportBackupSourceDevice>("unknown");
  const [metadataOnly, setMetadataOnly] = useState(false);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [parsing, setParsing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    if (open) {
      setFileName("");
      setFileText("");
      setPreview([]);
      setSourceDevice("unknown");
      setMetadataOnly(false);
      setSelected(new Set());
      setParsing(false);
      setBusy(false);
      setError("");
    }
  }, [open]);

  function chooseFile() {
    fileInputRef.current?.click();
  }

  function onFileChange(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    // 清空 value，允许再次选择同一文件
    e.target.value = "";
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      const text = String(reader.result ?? "");
      setFileName(file.name);
      setFileText(text);
      setParsing(true);
      setError("");
      api
        .previewImportAccounts(text)
        .then((res) => {
          setPreview(res.accounts);
          setSourceDevice(res.sourceDevice ?? "unknown");
          // 不含任何 token 的备份（仅账号信息导出）自动走仅账号信息模式，避免完整导入全部跳过。
          setMetadataOnly(res.accounts.length > 0 && res.accounts.every((a) => !a.hasToken));
          setSelected(new Set(res.accounts.map((a) => a.index)));
        })
        .catch((err) => {
          setPreview([]);
          setSourceDevice("unknown");
          setMetadataOnly(false);
          setSelected(new Set());
          setError(api.asError(err));
        })
        .finally(() => setParsing(false));
    };
    reader.readAsText(file);
  }

  const allSelected = preview.length > 0 && selected.size === preview.length;
  /** 文件内没有任何登录凭据：只能按仅账号信息模式导入。 */
  const metadataOnlyFile = preview.length > 0 && preview.every((a) => !a.hasToken);

  function toggleAll() {
    setSelected(allSelected ? new Set() : new Set(preview.map((a) => a.index)));
  }

  function toggle(index: number) {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(index)) next.delete(index);
      else next.add(index);
      return next;
    });
  }

  async function doImport() {
    if (busy || parsing || !fileText || selected.size === 0) return;
    setBusy(true);
    setError("");
    try {
      // 所选账号中的加密凭据数：随导入结果上报，供宿主附加能力限制提醒。
      const encrypted = preview.filter((a) => selected.has(a.index) && a.encrypted).length;
      const res = await api.importAccounts(fileText, [...selected], !metadataOnly);
      onImported?.({ ...res, encrypted, metadataOnly });
      onOpenChange(false);
    } catch (e) {
      setError(api.asError(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="min-w-0 overflow-x-hidden">
        <DialogHeader>
          <DialogTitle>导入账号</DialogTitle>
          <DialogDescription>
            选择 JSON 文件，勾选要导入的账号。
            {variant === "ai" &&
              `备份中的国内版与国际版账号按各自档位归类，不随当前${variantLabel(variant)}改变。`}
          </DialogDescription>
        </DialogHeader>

        <input
          ref={fileInputRef}
          type="file"
          accept=".json,application/json"
          className="hidden"
          onChange={onFileChange}
        />

        <div className="flex items-center gap-2">
          <Button variant="outline" onClick={chooseFile} disabled={busy}>
            <FileUp />
            选择文件
          </Button>
          {fileName && <span className="truncate text-xs text-muted-foreground">{fileName}</span>}
        </div>

        {!parsing && metadataOnlyFile && (
          <Alert>
            <AlertDescription>
              该文件只包含账号信息（不含登录凭据），将按「仅导入账号信息」模式导入：更新或新建账号的展示信息与备注，不覆盖本机登录态；新建账号需扫码登录。
            </AlertDescription>
          </Alert>
        )}

        {!parsing && preview.length > 0 && sourceDevice !== "local" && !metadataOnlyFile && (
          <Alert>
            <AlertDescription>
              {sourceDevice === "other"
                ? "该文件来自另一台设备。跨设备同时使用同一账号会互相吊销登录态，建议勾选下方「仅导入账号信息」，各设备分别扫码登录。"
                : "无法确认该文件的来源设备。若曾在其他电脑导入过同一账号，跨设备同时使用会互相吊销登录态；建议勾选下方「仅导入账号信息」，各设备分别扫码登录。"}
            </AlertDescription>
          </Alert>
        )}

        {!parsing && preview.length > 0 && sourceDevice !== "local" && !metadataOnlyFile && (
          <label className="flex cursor-pointer items-start gap-2 text-xs text-muted-foreground">
            <input
              type="checkbox"
              className="mt-0.5 size-4 shrink-0 accent-primary"
              checked={metadataOnly}
              onChange={(e) => setMetadataOnly(e.target.checked)}
            />
            <span>
              仅导入账号信息（不含登录凭据）：更新或新建账号的展示信息与备注，不覆盖本机登录态；新建账号需扫码登录。
            </span>
          </label>
        )}

        {parsing && (
          <div className="flex items-center gap-2 py-4 text-sm text-muted-foreground">
            <Loader2 className="animate-spin" /> 正在解析…
          </div>
        )}

        {!parsing && preview.length > 0 && (
          <>
            <div className="flex items-center justify-between text-sm">
              <span className="text-muted-foreground">
                共 {preview.length} 个账号，已选 {selected.size} 个
              </span>
              <button type="button" className="cursor-pointer text-primary hover:underline" onClick={toggleAll}>
                {allSelected ? "取消全选" : "全选"}
              </button>
            </div>
            <div className="max-h-56 space-y-1 overflow-y-auto pr-1">
              {preview.map((a) => (
                <label
                  key={a.index}
                  className="flex cursor-pointer items-center gap-3 rounded-md border px-3 py-2 hover:bg-accent/50"
                >
                  <input
                    type="checkbox"
                    className="size-4 accent-primary"
                    checked={selected.has(a.index)}
                    onChange={() => toggle(a.index)}
                  />
                  <span className="min-w-0 flex-1 truncate text-sm">{previewLabel(a)}</span>
                  {a.encrypted ? (
                    <Badge variant="secondary">加密凭据</Badge>
                  ) : (
                    !a.hasToken && (
                      <Badge variant="outline">{metadataOnly ? "仅账号信息" : "缺少凭据"}</Badge>
                    )
                  )}
                  {a.existing ? (
                    <Badge variant="outline">本机已有</Badge>
                  ) : (
                    <Badge variant="outline">新账号</Badge>
                  )}
                </label>
              ))}
            </div>
          </>
        )}

        {error && (
          <Alert variant="destructive">
            <AlertDescription>{error}</AlertDescription>
          </Alert>
        )}

        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)} disabled={busy}>
            取消
          </Button>
          <Button onClick={doImport} disabled={busy || parsing || selected.size === 0}>
            {busy ? "导入中…" : "导入勾选账号"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
