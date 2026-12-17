import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AlertTriangle, CheckCircle2, HardDrive, Loader2, RefreshCw, Trash2 } from "lucide-react";
import { toast } from "sonner";

import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import * as api from "@/lib/api";
import type {
  ResidualCleanResult,
  ResidualScanReport,
  ResidualSession,
  WbVariant,
} from "@/lib/types";


/** 残留原因文案（未知取值原样展示，后端新增类型时不至于空白）。 */
export function residualReasonLabel(reason: string): string {
  switch (reason) {
    case "deletedSession":
      return "已删除会话";
    case "orphanFiles":
      return "孤立文件";
    default:
      return reason || "残留";
  }
}

/** 会话产物类型文案。 */
export function residualArtifactLabel(kind: string): string {
  switch (kind) {
    case "body":
      return "正文";
    case "rollback":
      return "回滚日志";
    case "dir":
      return "子目录";
    case "sidecar":
      return "关联文件";
    default:
      return kind || "文件";
  }
}

/** 残留体积格式化：与页面其它体积展示一致（1024 进制）。 */
export function residualSizeLabel(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

/** 选中项的数量与合计体积（清理前展示用）。 */
export function residualSelectionSummary(
  items: ResidualSession[],
  selected: ReadonlySet<string>,
): { count: number; bytes: number } {
  let count = 0;
  let bytes = 0;
  for (const item of items) {
    if (!selected.has(item.sessionId)) continue;
    count += 1;
    bytes += item.totalBytes;
  }
  return { count, bytes };
}

function formatTime(ms: number): string {
  const date = new Date(ms);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/**
 * 空间残留清理弹框：列出当前档位、当前账号下已删除但磁盘仍保留的会话产物，
 * 以及数据库无记录的孤立产物，按勾选彻底删除磁盘文件（不改数据库）。
 *
 * 只服务桌面宿主：需要直接扫描并删除本机 WorkBuddy 数据文件，webui / 演示模式不提供。
 */
export function SessionResidualCleanupDialog({
  open,
  onOpenChange,
  variant,
  uid,
  accountLabel,
  onCleaned,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** 由页面选中账号决定；面板内不再切换档位，避免扫错数据根。 */
  variant: WbVariant;
  /** 选中账号的 uid；传入时只列出归属该账号的已删除会话（孤立产物始终列出）。 */
  uid?: string | null;
  accountLabel?: string;
  /** 清理成功后的回调（供页面刷新会话列表等）。 */
  onCleaned?: () => void;
}) {
  const [report, setReport] = useState<ResidualScanReport | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [loading, setLoading] = useState(false);
  const [cleaning, setCleaning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<ResidualCleanResult | null>(null);
  const [confirmOpen, setConfirmOpen] = useState(false);
  const scanSeq = useRef(0);

  const available = api.isDesktop();

  const load = useCallback(async () => {
    const seq = ++scanSeq.current;
    setLoading(true);
    setError(null);
    try {
      const data = await api.scanSessionResiduals(variant, uid);
      if (scanSeq.current !== seq) return;
      setReport(data);
      setSelected(new Set());
    } catch (e) {
      if (scanSeq.current !== seq) return;
      setReport(null);
      setSelected(new Set());
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      if (scanSeq.current === seq) setLoading(false);
    }
  }, [variant, uid]);

  useEffect(() => {
    if (!open || !available) return;
    scanSeq.current += 1;
    setReport(null);
    setSelected(new Set());
    setResult(null);
    setError(null);
    setConfirmOpen(false);
    void load();
  }, [open, available, load]);

  const items = report?.items ?? [];
  const selectedItems = useMemo(
    () => items.filter((item) => selected.has(item.sessionId)),
    [items, selected],
  );
  const summary = useMemo(() => residualSelectionSummary(items, selected), [items, selected]);
  const allChecked = items.length > 0 && selected.size === items.length;
  const someChecked = selected.size > 0 && selected.size < items.length;

  function toggleSelection(sessionId: string, checked: boolean) {
    setSelected((prev) => {
      const next = new Set(prev);
      if (checked) next.add(sessionId);
      else next.delete(sessionId);
      return next;
    });
  }

  async function runClean() {
    if (selected.size === 0 || cleaning) return;
    const ids = [...selected];
    setCleaning(true);
    setConfirmOpen(false);
    try {
      const data = await api.cleanSessionResiduals(variant, ids, uid);
      setResult(data);
      onCleaned?.();
      if (data.errors.length === 0) {
        toast.success(
          `已清理 ${data.removedSessions} 项残留，释放 ${residualSizeLabel(data.freedBytes)}`,
        );
      } else {
        toast.error(
          `已清理 ${data.removedSessions} 项，但 ${data.errors.length} 项存在失败，请查看详情`,
        );
      }
      await load();
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      setError(message);
      toast.error(message);
    } finally {
      setCleaning(false);
    }
  }

  return (
    <>
      <Dialog
        open={open}
        onOpenChange={(next) => {
          if (!cleaning) onOpenChange(next);
        }}
      >
        <DialogContent
          className="max-h-[85vh] overflow-y-auto sm:max-w-3xl"
          onInteractOutside={(e) => e.preventDefault()}
        >
          <DialogHeader>
            <DialogTitle>清理空间残留</DialogTitle>
            <DialogDescription>
              清理当前账号已删除会话在磁盘上的残留文件，不改动 WorkBuddy 数据库。
            </DialogDescription>
          </DialogHeader>

          {!available ? (
            <div
              role="alert"
              className="rounded-lg border border-destructive/30 bg-destructive/5 p-3 text-sm text-destructive"
            >
              该功能仅桌面版可用：需要直接扫描并删除本机 WorkBuddy 客户端数据。
            </div>
          ) : (
            <>
              <div className="flex flex-wrap items-center gap-2">
                <Badge variant="secondary" className="text-xs">
                  当前账号：{accountLabel ?? (uid ? `未知账号 ${uid.slice(0, 8)}…` : "未指定")}
                </Badge>
                {!uid && (
                  <span className="text-xs text-muted-foreground">未指定账号，将扫描全库残留</span>
                )}
                <Button
                  variant="outline"
                  size="sm"
                  className="ml-auto"
                  onClick={() => void load()}
                  disabled={loading || cleaning}
                >
                  {loading ? <Loader2 className="animate-spin" /> : <RefreshCw />}
                  重新扫描
                </Button>
              </div>

              <p className="text-xs text-muted-foreground">
                建议先退出 WorkBuddy
                再清理，避免正在使用的文件被占用；只删除已删除会话与数据库无记录的孤立产物，不影响活跃会话。孤立产物无法归属账号，列表中始终会列出。
              </p>

              {report?.workbuddyRunning && (
                <div
                  role="status"
                  className="flex items-start gap-2 rounded-lg border border-amber-500/40 bg-amber-500/5 p-3 text-xs text-muted-foreground"
                >
                  <AlertTriangle className="mt-0.5 size-4 shrink-0 text-amber-600" />
                  <span>
                    检测到 WorkBuddy
                    正在运行，部分残留文件可能被占用；如清理失败，退出 WorkBuddy 后重试即可，不影响继续清理。
                  </span>
                </div>
              )}

              {error && (
                <div
                  role="alert"
                  className="rounded-lg border border-destructive/30 p-3 text-sm text-destructive"
                >
                  {error}
                </div>
              )}

              {result && (
                <div
                  role="status"
                  className={
                    result.errors.length === 0
                      ? "rounded-lg border border-emerald-500/30 bg-emerald-500/5 p-3 text-sm"
                      : "rounded-lg border border-amber-500/40 bg-amber-500/5 p-3 text-sm"
                  }
                >
                  <p className="flex items-center gap-2 font-medium">
                    {result.errors.length === 0 ? (
                      <CheckCircle2 className="size-4" />
                    ) : (
                      <AlertTriangle className="size-4" />
                    )}
                    清理完成
                  </p>
                  <ul className="mt-2 space-y-1 text-muted-foreground">
                    <li>
                      清理会话：{result.removedSessions} 项 · 删除产物：{result.removedArtifacts} 个 ·
                      释放空间：{residualSizeLabel(result.freedBytes)}
                      {result.removedEmptyDirs.length > 0
                        ? ` · 回收空工作区：${result.removedEmptyDirs.length} 个`
                        : ""}
                    </li>
                    {result.errors.length > 0 && (
                      <li className="text-destructive">
                        失败 {result.errors.length} 项（可重启 WorkBuddy 或检查文件占用后重试）：
                        <ul className="mt-1 space-y-0.5 break-all">
                          {result.errors.map((item) => (
                            <li key={item.sessionId}>
                              {item.sessionId.slice(0, 8)}…：{item.message}
                            </li>
                          ))}
                        </ul>
                      </li>
                    )}
                  </ul>
                </div>
              )}

              {loading && !report ? (
                <div className="flex min-h-[180px] items-center justify-center gap-2 text-sm text-muted-foreground">
                  <Loader2 className="size-4 animate-spin" />
                  正在扫描残留会话…
                </div>
              ) : report && items.length === 0 ? (
                <div className="flex flex-col items-center gap-2 rounded-lg border border-border py-10 text-center">
                  <CheckCircle2 className="size-8 text-emerald-500" />
                  <p className="text-sm">
                    {uid ? "当前账号没有发现可清理的残留会话。" : "没有发现可清理的残留会话。"}
                  </p>
                  <p className="max-w-md text-xs text-muted-foreground">
                    已扫描 {report.projectsDir}
                  </p>
                </div>
              ) : report ? (
                <>
                  <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground">
                    <HardDrive className="size-4 shrink-0" />
                    <span>
                      共{" "}
                      <span className="font-medium text-foreground tabular-nums">
                        {items.length}
                      </span>{" "}
                      项残留，占用{" "}
                      <span className="font-medium text-foreground tabular-nums">
                        {residualSizeLabel(report.totalBytes)}
                      </span>
                    </span>
                    <span>·</span>
                    <span>
                      已选{" "}
                      <span className="font-medium text-foreground tabular-nums">
                        {summary.count}
                      </span>{" "}
                      项（{residualSizeLabel(summary.bytes)}）
                    </span>
                  </div>

                  <div className="flex items-center gap-2 rounded-md border border-border bg-muted/30 px-3 py-2">
                    <Checkbox
                      checked={allChecked ? true : someChecked ? "indeterminate" : false}
                      onCheckedChange={(checked) =>
                        setSelected(
                          checked === true
                            ? new Set(items.map((item) => item.sessionId))
                            : new Set(),
                        )
                      }
                      disabled={cleaning}
                      aria-label="全选残留会话"
                    />
                    <span className="text-xs text-muted-foreground">全选</span>
                    <span className="ml-auto text-xs text-muted-foreground">
                      按体积从大到小排列
                    </span>
                  </div>

                  <div className="max-h-[min(24rem,45vh)] space-y-2 overflow-y-auto pr-1">
                    {items.map((item) => {
                      const title = item.title || "（无标题会话）";
                      return (
                        <div
                          key={item.sessionId}
                          className="flex items-start gap-3 rounded-lg border border-border p-3"
                        >
                          <Checkbox
                            checked={selected.has(item.sessionId)}
                            onCheckedChange={(checked) =>
                              toggleSelection(item.sessionId, checked === true)
                            }
                            disabled={cleaning}
                            aria-label={`选择残留会话 ${title}`}
                            className="mt-0.5"
                          />
                          <div className="min-w-0 flex-1">
                            <div className="flex flex-wrap items-center gap-2">
                              <span className="min-w-0 flex-1 truncate text-sm font-medium" title={title}>
                                {title}
                              </span>
                              <Badge
                                variant={
                                  item.reason === "deletedSession" ? "secondary" : "outline"
                                }
                                className="text-[11px]"
                              >
                                {residualReasonLabel(item.reason)}
                              </Badge>
                              {item.spaceName && (
                                <Badge variant="outline" className="text-[11px]">
                                  {item.spaceDeleted ? "已删空间 · " : "空间 · "}
                                  {item.spaceName}
                                </Badge>
                              )}
                              <span className="shrink-0 text-sm font-medium tabular-nums">
                                {residualSizeLabel(item.totalBytes)}
                              </span>
                            </div>
                            <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground">
                              <span className="font-mono" title={item.sessionId}>
                                {item.sessionId.slice(0, 8)}…
                              </span>
                              {!item.uid && <span>无归属记录</span>}
                              {item.workspaces.length > 0 && (
                                <span
                                  className="truncate"
                                  title={item.workspaces.join("、")}
                                >
                                  工作区：{item.workspaces.join("、")}
                                </span>
                              )}
                              {item.modifiedAt && (
                                <span>修改于 {formatTime(item.modifiedAt)}</span>
                              )}
                              {item.deletedAt && (
                                <span>删除于 {formatTime(item.deletedAt)}</span>
                              )}
                            </div>
                            <div className="mt-2 flex flex-wrap gap-1.5">
                              {item.artifacts.map((artifact) => (
                                <span
                                  key={artifact.path}
                                  title={artifact.path}
                                  className="rounded bg-muted px-1.5 py-0.5 text-[11px] text-muted-foreground"
                                >
                                  {residualArtifactLabel(artifact.kind)}{" "}
                                  {residualSizeLabel(artifact.bytes)}
                                </span>
                              ))}
                            </div>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </>
              ) : null}
            </>
          )}

          <DialogFooter className="gap-2">
            <Button
              variant="outline"
              onClick={() => onOpenChange(false)}
              disabled={cleaning}
            >
              取消
            </Button>
            <Button
              variant="destructive"
              onClick={() => setConfirmOpen(true)}
              disabled={!available || cleaning || loading || summary.count === 0}
              title={
                summary.count === 0 ? "请先勾选要清理的残留会话" : "彻底删除选中残留会话的磁盘产物"
              }
            >
              {cleaning ? <Loader2 className="animate-spin" /> : <Trash2 />}
              {cleaning
                ? "清理中…"
                : summary.count > 0
                  ? `清理选中 ${summary.count} 项`
                  : "清理选中"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <AlertDialog open={confirmOpen} onOpenChange={setConfirmOpen}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>彻底删除 {summary.count} 项残留会话？</AlertDialogTitle>
            <AlertDialogDescription>
              将从本机磁盘删除以下会话的残留产物，合计约 {residualSizeLabel(summary.bytes)}。
              删除后无法恢复；不会影响 WorkBuddy 中仍活跃的会话，也不修改数据库。
            </AlertDialogDescription>
          </AlertDialogHeader>
          {selectedItems.length > 0 && (
            <ul className="max-h-36 space-y-1 overflow-y-auto rounded-md border border-border p-2 text-xs">
              {selectedItems.slice(0, 5).map((item) => (
                <li key={item.sessionId} className="flex items-center justify-between gap-2">
                  <span className="min-w-0 truncate" title={item.sessionId}>
                    {item.title || "（无标题会话）"}
                  </span>
                  <span className="shrink-0 tabular-nums text-muted-foreground">
                    {residualSizeLabel(item.totalBytes)}
                  </span>
                </li>
              ))}
              {selectedItems.length > 5 && (
                <li className="text-muted-foreground">…另有 {selectedItems.length - 5} 项</li>
              )}
            </ul>
          )}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={cleaning}>取消</AlertDialogCancel>
            <AlertDialogAction
              disabled={cleaning}
              onClick={(event) => {
                event.preventDefault();
                void runClean();
              }}
            >
              {cleaning ? <Loader2 className="animate-spin" /> : <Trash2 />}
              确认彻底删除
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

export default SessionResidualCleanupDialog;
