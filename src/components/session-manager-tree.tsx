import type { ReactNode } from "react";
import { ChevronDown, ChevronRight, Folder, File } from "lucide-react";

import { Badge } from "@/components/ui/badge";
import { cwdFolderLabel, sessionGroupKey, sessionGroupLabel } from "@/lib/session-grouping";
import type { Session } from "@/lib/types";

/**
 * 「会话管理」页专用会话树（独立于切号弹框的 `session-tree.tsx`）。
 *
 * - 只读总览：没有勾选框，不做任何选择动作；行悬停高亮仅用于扫读定位；
 * - 字号与弹框一致（14px），行高与缩进略宽，便于浏览任务 / 空间层级；
 * - 行尾 `renderTrailing` 展示目录状态；后续修复目录入口可直接挂在这里，
 *   不会影响切号弹框 / 关联会话页的勾选逻辑。
 */

export type SMFolderGroup = { key: string; label: string; sessions: Session[] };
export type SMKindGroup = {
  key: "task" | "space";
  label: string;
  count: number;
  sessions: Session[];
  folders?: SMFolderGroup[];
};

/** 正文大小格式化：B / KB / MB / GB；无正文返回空串。 */
export function smContentSizeLabel(bytes: number | undefined): string {
  if (!bytes || bytes <= 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

/** WorkBuddy 侧栏文件夹名：cwd 最后一段。 */
export function smFolderLabel(cwd: string): string {
  return cwdFolderLabel(cwd);
}

/** 空间会话的分组键：优先按数据库空间（与 WorkBuddy 侧栏一致），缺空间信息时回退规范化 cwd。 */
export function smGroupKey(session: Session): string {
  return sessionGroupKey(session);
}

/** 按工作目录/所属空间分组，顺序跟会话一样按最近活动排。 */
function groupByFolder(sessions: Session[]): SMFolderGroup[] {
  const groups = new Map<string, SMFolderGroup>();
  const ordered: SMFolderGroup[] = [];
  for (const session of sessions) {
    const key = smGroupKey(session);
    let group = groups.get(key);
    if (!group) {
      group = { key, label: sessionGroupLabel(session, key), sessions: [] };
      groups.set(key, group);
      ordered.push(group);
    }
    group.sessions.push(session);
  }
  return ordered;
}

/** 对齐 WorkBuddy 侧栏：任务（playground）平铺，空间按所属空间分组（旧数据回退目录）。 */
function buildTree(sessions: Session[]): SMKindGroup[] {
  const tasks = sessions.filter((s) => s.isPlayground);
  const spaces = sessions.filter((s) => !s.isPlayground);
  const groups: SMKindGroup[] = [];
  if (tasks.length > 0) {
    groups.push({ key: "task", label: "任务", count: tasks.length, sessions: tasks });
  }
  if (spaces.length > 0) {
    groups.push({
      key: "space",
      label: "空间",
      count: groupByFolder(spaces).length,
      sessions: spaces,
      folders: groupByFolder(spaces),
    });
  }
  return groups;
}

function Row({
  session,
  indentClass,
  trailing,
}: {
  session: Session;
  indentClass: string;
  trailing?: (session: Session) => ReactNode;
}) {
  return (
    <div
      className={`flex items-center gap-3 rounded-md py-2.5 pr-3 transition-colors hover:bg-accent/50 ${indentClass}`}
    >
      <File aria-hidden="true" className="size-4 shrink-0 text-muted-foreground" />
      <span className="min-w-0 flex-1 truncate text-sm leading-5" title={session.title}>
        {session.title}
      </span>
      {(() => {
        // 仅当后端给出 contentSize 时展示正文徽标：插件/IDE 会话没有该字段，
        // 不能与「0 字节」混为一谈（否则每行都会误显示「无内容」）。
        if (typeof session.contentSize !== "number") return null;
        const size = smContentSizeLabel(session.contentSize);
        const huge = session.contentSize >= 100 * 1024 * 1024;
        return (
          <Badge
            variant="outline"
            className={`shrink-0 text-xs tabular-nums ${
              !size
                ? "border-dashed border-muted-foreground/60 text-foreground"
                : huge
                  ? "border-orange-500/50 font-medium text-orange-500"
                  : ""
            }`}
            title={
              size
                ? huge
                  ? `正文 ${size}，占用较大，可考虑清理`
                  : `正文 ${size}`
                : "无正文文件"
            }
          >
            {size || "无内容"}
          </Badge>
        );
      })()}
      {trailing?.(session)}
    </div>
  );
}

export function SessionManagerTree({
  sessions,
  expanded,
  onToggleExpanded,
  renderTrailing,
  className,
}: {
  sessions: Session[];
  expanded: Set<string>;
  onToggleExpanded: (key: string) => void;
  /** 行尾附加内容（目录状态 / 修复入口），缺省不渲染。 */
  renderTrailing?: (session: Session) => ReactNode;
  className?: string;
}) {
  return (
    <div className={className}>
      {buildTree(sessions).map((kind) => {
        const kindOpen = expanded.has(kind.key);
        return (
          <div key={kind.key} className="mb-0.5">
            <div className="sticky top-0 z-10 flex items-center gap-2 rounded-md bg-background px-2 py-1.5">
              <button
                type="button"
                className="flex min-w-0 flex-1 cursor-pointer items-center gap-1.5 rounded px-1.5 py-1 text-left transition-colors hover:bg-accent/50"
                onClick={() => onToggleExpanded(kind.key)}
                aria-expanded={kindOpen}
                aria-label={`${kindOpen ? "折叠" : "展开"}${kind.label}`}
              >
                <span className="min-w-0 flex-1 truncate text-sm font-medium leading-5">
                  {kind.label}
                  <span className="ml-1 font-normal text-muted-foreground">({kind.count})</span>
                </span>
                {kindOpen ? (
                  <ChevronDown className="size-4 shrink-0 text-muted-foreground" />
                ) : (
                  <ChevronRight className="size-4 shrink-0 text-muted-foreground" />
                )}
              </button>
            </div>
            {kindOpen &&
              kind.key === "task" &&
              kind.sessions.map((s) => (
                <Row key={s.id} session={s} indentClass="pl-8" trailing={renderTrailing} />
              ))}
            {kindOpen &&
              kind.folders?.map((folder) => {
                const folderOpen = expanded.has(folder.key);
                return (
                  <div key={folder.key}>
                    <div className="flex items-center gap-2 px-2 py-1.5 pl-8">
                      <button
                        type="button"
                        className="flex min-w-0 flex-1 cursor-pointer items-center gap-2 rounded px-1.5 py-1 text-left transition-colors hover:bg-accent/50"
                        onClick={() => onToggleExpanded(folder.key)}
                        aria-expanded={folderOpen}
                        aria-label={`${folderOpen ? "折叠" : "展开"}文件夹 ${folder.label}`}
                      >
                        <Folder className="size-4 shrink-0 text-muted-foreground" />
                        <span className="min-w-0 flex-1 truncate text-sm leading-5">{folder.label}</span>
                        {folderOpen ? (
                          <ChevronDown className="size-4 shrink-0 text-muted-foreground" />
                        ) : (
                          <ChevronRight className="size-4 shrink-0 text-muted-foreground" />
                        )}
                      </button>
                    </div>
                    {folderOpen &&
                      folder.sessions.map((s) => (
                        <Row key={s.id} session={s} indentClass="pl-14" trailing={renderTrailing} />
                      ))}
                  </div>
                );
              })}
          </div>
        );
      })}
    </div>
  );
}
