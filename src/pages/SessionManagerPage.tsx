import { useEffect, useMemo, useRef, useState } from "react";
import { Folder, Loader2, MessagesSquare, RefreshCw, Search, Sparkle, Trash2 } from "lucide-react";

import { SessionCwdRepairDialog } from "@/components/session-cwd-repair-dialog";
import { SessionResidualCleanupDialog } from "@/components/session-residual-cleanup-dialog";
import { SessionManagerTree, smFolderLabel, smGroupKey } from "@/components/session-manager-tree";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { displayName } from "@/lib/account-display";
import * as api from "@/lib/api";
import type { AccountMeta, Session, SessionGroupClient, WbVariant } from "@/lib/types";
import { accountVariant, variantLabel } from "@/lib/variant";
import { useAccountsStore } from "@/stores/accounts";

/**
 * 会话管理页：以账号为维度总览会话的任务 / 空间分布。
 *
 * 数据复用 `listAccountSessions`，会话树使用页面专用的 `SessionManagerTree`
 * （与切号弹框的勾选树完全独立，便于后续在树行上集成修复入口），不新增后端接口；
 * 目录修复入口复用 `SessionCwdRepairDialog`，空间残留清理复用 `SessionResidualCleanupDialog`。顶部按后端返回的 `cwdStatus` 做
 * 「全部 / 目录正常 / 目录失效」分段筛选（缺失与异常合并为"失效"，两者都需修复），
 * 计数与列表口径一致。
 */

type CwdFilter = "all" | "normal" | "invalid";

const CWD_FILTERS: { key: CwdFilter; label: string }[] = [
  { key: "all", label: "全部" },
  { key: "normal", label: "目录正常" },
  { key: "invalid", label: "目录失效" },
];

/** 后端细分状态映射到三段筛选：missing / abnormal 都归入"失效"。 */
function filterOf(session: Session): CwdFilter {
  const status = session.cwdStatus ?? "normal";
  return status === "normal" ? "normal" : "invalid";
}
export default function SessionManagerPage() {
  const accounts = useAccountsStore((state) => state.accounts);
  const [accountId, setAccountId] = useState("");
  const [client, setClient] = useState<SessionGroupClient>("workbuddy");
  const [sessions, setSessions] = useState<Session[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [keyword, setKeyword] = useState("");
  const [cwdFilter, setCwdFilter] = useState<CwdFilter>("all");
  const [expanded, setExpanded] = useState<Set<string>>(new Set(["task", "space"]));
  const [cwdRepairOpen, setCwdRepairOpen] = useState(false);
  const [residualOpen, setResidualOpen] = useState(false);
  const requestId = useRef(0);
  /** 进入搜索前的展开状态快照，清空搜索后还原，避免搜索改动用户的折叠偏好。 */
  const expandedBeforeSearch = useRef<Set<string> | null>(null);

  const workbuddyAccounts = accounts;
  const currentAccount = workbuddyAccounts.find((item) => item.id === accountId) ?? null;
  const variant: WbVariant = accountVariant(currentAccount);

  async function load() {
    if (!currentAccount) return;
    const id = ++requestId.current;
    setLoading(true);
    setError("");
    try {
      const result = await api.listAccountSessions(currentAccount.id, client);
      if (requestId.current !== id) return;
      setSessions(
        result.sessions.map((session) => ({
          ...session,
          cwd: session.cwd ?? "",
          cwdStatus: session.cwdStatus ?? "normal",
        })),
      );
    } catch (err) {
      if (requestId.current !== id) return;
      setSessions([]);
      setError(api.asError(err));
    } finally {
      if (requestId.current === id) setLoading(false);
    }
  }

  // 首次 loading 稳定后再拉数据：账号库就绪前 accounts 为空，避免误触发一次空请求。
  useEffect(() => {
    if (workbuddyAccounts.length > 0 && !accountId) {
      setAccountId(workbuddyAccounts[0].id);
      return;
    }
    if (currentAccount) void load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [accountId, client, workbuddyAccounts.length, currentAccount?.uid]);

  function resetSearchExpansion() {
    expandedBeforeSearch.current = null;
    setKeyword("");
    setExpanded(new Set(["task", "space"]));
  }

  function changeAccount(id: string) {
    requestId.current += 1;
    setAccountId(id);
    setSessions([]);
    setError("");
    setCwdFilter("all");
    setCwdRepairOpen(false);
    setResidualOpen(false);
    resetSearchExpansion();
    setLoading(false);
  }

  function changeClient(next: SessionGroupClient) {
    requestId.current += 1;
    setClient(next);
    setSessions([]);
    setError("");
    setCwdFilter("all");
    setCwdRepairOpen(false);
    setResidualOpen(false);
    resetSearchExpansion();
    setLoading(false);
  }

  // 搜索先过滤一次：分段计数的口径与下方列表完全一致（都基于当前搜索结果）。
  const searched = useMemo(() => {
    const text = keyword.trim().toLowerCase();
    if (!text) return sessions;
    return sessions.filter(
      (session) =>
        session.title.toLowerCase().includes(text) ||
        session.cwd.toLowerCase().includes(text) ||
        (session.spaceName ?? "").toLowerCase().includes(text),
    );
  }, [sessions, keyword]);

  const cwdCounts = useMemo(() => {
    const counts: Record<CwdFilter, number> = { all: searched.length, normal: 0, invalid: 0 };
    for (const session of searched) counts[filterOf(session)] += 1;
    return counts;
  }, [searched]);

  const filtered = useMemo(
    () => (cwdFilter === "all" ? searched : searched.filter((s) => filterOf(s) === cwdFilter)),
    [searched, cwdFilter],
  );

  // 搜索命中后自动展开命中项：空间会话展开其所属文件夹（及 space 分类），
  // 任务会话展开 task 分类。保证用户能直接看到匹配的会话，而不是只看到折叠的目录行。
  // 进入搜索时记下折叠快照，清空搜索后还原，不破坏用户手动的折叠偏好。
  useEffect(() => {
    const searching = keyword.trim().length > 0;
    if (!searching) {
      if (expandedBeforeSearch.current) {
        setExpanded(expandedBeforeSearch.current);
        expandedBeforeSearch.current = null;
      }
      return;
    }
    if (!expandedBeforeSearch.current) {
      expandedBeforeSearch.current = new Set(expanded);
    }
    // 分组键与 SessionManagerTree.smGroupKey 一致：优先数据库空间，否则 cwd 或 "__none__"。
    const needed = new Set<string>();
    for (const session of filtered) {
      if (session.isPlayground) {
        needed.add("task");
      } else {
        needed.add("space");
        needed.add(smGroupKey(session));
      }
    }
    setExpanded((prev) => {
      if ([...needed].every((key) => prev.has(key))) return prev;
      const next = new Set(prev);
      for (const key of needed) next.add(key);
      return next;
    });
    // expanded 故意不入依赖：只在搜索词/结果变化时同步展开，避免与用户手动折叠互相打断。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [keyword, filtered]);

  function toggleExpanded(key: string) {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  }

  const noAccount = workbuddyAccounts.length === 0;

  return (
    <div className="mx-auto w-full max-w-[1180px] min-w-0 px-6 py-8 sm:px-8 sm:py-9">
      <header className="mb-6">
        <div className="flex min-w-0 flex-wrap items-start justify-between gap-4">
          <div className="min-w-0">
            <h1 className="text-[28px] font-semibold tracking-tight">会话管理</h1>
            <p className="mt-2 max-w-2xl text-sm leading-6 text-muted-foreground">
              按账号总览会话的任务与空间分布，查看工作目录状态、修复挂在旧目录的会话，清理已删会话的空间残留。
            </p>
          </div>
          <div className="flex max-w-full flex-wrap items-center justify-end gap-2">
            <Button
              variant="outline"
              size="sm"
              className="shrink-0"
              onClick={() => void load()}
              disabled={loading || !currentAccount}
            >
              <RefreshCw className={loading ? "animate-spin" : undefined} />
              刷新
            </Button>
            <Button
              size="sm"
              className="shrink-0 bg-brand text-brand-foreground hover:bg-brand/90"
              onClick={() => setCwdRepairOpen(true)}
              disabled={client !== "workbuddy" || !currentAccount || !api.isDesktop()}
              title={
                !api.isDesktop()
                  ? "该功能仅桌面版可用：需要直接读写本机 WorkBuddy 客户端数据"
                  : client !== "workbuddy"
                    ? "目录修复仅适用于 WorkBuddy 客户端（插件/IDE 会话无工作目录字段）"
                    : "检测并修复当前账号仍挂在旧工作区目录的会话"
              }
            >
              <Sparkle />
              修复会话目录
            </Button>
            <Button
              variant="destructive"
              size="sm"
              className="shrink-0"
              onClick={() => setResidualOpen(true)}
              disabled={client !== "workbuddy" || !currentAccount || !api.isDesktop()}
              title={
                !api.isDesktop()
                  ? "该功能仅桌面版可用：需要直接扫描并删除本机 WorkBuddy 客户端数据"
                  : client !== "workbuddy"
                    ? "空间残留清理仅适用于 WorkBuddy 客户端"
                    : "列出已删除但磁盘仍保留的会话产物与孤立文件，并彻底清理"
              }
            >
              <Trash2 />
              清理空间残留
            </Button>
          </div>
        </div>

        <div className="mt-5 flex min-w-0 flex-wrap items-center gap-3">
          <Select value={accountId} onValueChange={changeAccount} disabled={noAccount}>
            <SelectTrigger
              aria-label="选择账号"
              className="h-9 min-w-0 max-w-[320px] flex-1 bg-background"
            >
              <SelectValue placeholder="暂无账号" />
            </SelectTrigger>
            <SelectContent>
              {workbuddyAccounts.map((account: AccountMeta) => (
                <SelectItem key={account.id} value={account.id}>
                  {displayName(account)} · {variantLabel(accountVariant(account))}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Tabs
            value={client}
            onValueChange={(value) => changeClient(value as SessionGroupClient)}
          >
            <TabsList aria-label="会话客户端">
              <TabsTrigger value="workbuddy">WorkBuddy</TabsTrigger>
              <TabsTrigger value="vscodeExt">CodeBuddy 插件</TabsTrigger>
              <TabsTrigger value="codebuddyIde">CodeBuddy IDE</TabsTrigger>
            </TabsList>
          </Tabs>
        </div>
      </header>

      <div className="mb-4 flex flex-wrap items-center gap-3">
        <Tabs value={cwdFilter} onValueChange={(value) => setCwdFilter(value as CwdFilter)}>
          <TabsList aria-label="按目录状态筛选会话">
            {CWD_FILTERS.map((filter) => (
              <TabsTrigger key={filter.key} value={filter.key}>
                {filter.label} <span className="tabular-nums">{cwdCounts[filter.key]}</span>
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
        <div className="ml-auto flex w-full max-w-[280px] items-center gap-2">
          <div className="relative flex-1">
            <Search className="absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground" />
            <Input
              value={keyword}
              onChange={(event) => setKeyword(event.target.value)}
              placeholder="搜索会话标题、空间或目录"
              aria-label="搜索会话"
              className="h-9 pl-8 text-sm"
            />
          </div>
        </div>
      </div>

      {error ? (
        <div className="rounded-lg border border-destructive/40 bg-destructive/5 px-4 py-3 text-sm text-destructive">
          {error}
        </div>
      ) : loading ? (
        <div className="flex min-h-[240px] items-center justify-center gap-2 text-sm text-muted-foreground">
          <Loader2 className="size-4 animate-spin" />
          正在读取会话…
        </div>
      ) : noAccount || !currentAccount ? (
        <div className="flex min-h-[240px] flex-col items-center justify-center gap-2 text-sm text-muted-foreground">
          <MessagesSquare className="size-6" />
          暂无账号，请先在「账号管理」添加账号。
        </div>
      ) : filtered.length === 0 ? (
        <div className="flex min-h-[240px] flex-col items-center justify-center gap-2 text-sm text-muted-foreground">
          <Folder className="size-6" />
          {keyword.trim()
            ? "没有匹配的会话。"
            : cwdFilter !== "all"
              ? `没有「${CWD_FILTERS.find((f) => f.key === cwdFilter)?.label}」的会话。`
              : "该账号下没有可展示的会话。"}
        </div>
      ) : (
        <section className="min-w-0 rounded-xl border border-border bg-card p-4">
          <SessionManagerTree
            sessions={filtered}
            expanded={expanded}
            onToggleExpanded={toggleExpanded}
            renderTrailing={(session) =>
              session.isPlayground ? (
                <span className="text-xs text-muted-foreground">任务</span>
              ) : (
                <span className="flex max-w-[220px] shrink-0 items-center gap-1.5 text-xs text-muted-foreground">
                  {session.cwd.trim() ? (
                    <span className="truncate" title={session.cwd}>
                      {smFolderLabel(session.cwd)}
                    </span>
                  ) : (
                    <span>未关联目录</span>
                  )}
                </span>
              )
            }
            className="max-h-[min(36rem,65vh)] overflow-y-auto pr-1"
          />
        </section>
      )}

      <SessionCwdRepairDialog
        open={cwdRepairOpen}
        onOpenChange={setCwdRepairOpen}
        variant={variant}
        uid={currentAccount?.uid}
        accountLabel={
          currentAccount
            ? `${displayName(currentAccount)} · ${variantLabel(variant)}`
            : undefined
        }
        onRepaired={() => void load()}
      />
      <SessionResidualCleanupDialog
        open={residualOpen}
        onOpenChange={setResidualOpen}
        variant={variant}
        uid={currentAccount?.uid}
        accountLabel={
          currentAccount
            ? `${displayName(currentAccount)} · ${variantLabel(variant)}`
            : undefined
        }
        onCleaned={() => void load()}
      />
    </div>
  );
}
