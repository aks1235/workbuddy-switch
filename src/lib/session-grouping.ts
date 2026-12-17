import type { Session } from "@/lib/types";

/**
 * 会话树分组统一口径（切号弹窗、新增关联会话、会话管理页共用）：
 * - 空间会话优先按数据库空间（spaceId）分组，标题用数据库空间名，与 WorkBuddy 侧栏一致；
 * - 缺空间信息时回退到规范化后的 cwd（统一分隔符、去尾部斜杠）；
 * - 只有任务（playground）不参与空间分组。
 */

/** 分组用 cwd 键：统一斜杠方向并去掉末尾分隔符；空目录归入 `__none__`。 */
export function normalizeCwdKey(cwd: string): string {
  const normalized = cwd.trim().replace(/\\/g, "/");
  if (!normalized) return "__none__";
  const trimmed = normalized.replace(/\/+$/, "");
  return trimmed || "/";
}

/** 空间会话的分组键：优先数据库空间，缺空间信息时回退规范化 cwd。 */
export function sessionGroupKey(session: Session): string {
  const spaceId = session.spaceId?.trim();
  const spaceName = session.spaceName?.trim();
  if (!session.isPlayground && spaceId && spaceName) {
    return `space:${spaceId}`;
  }
  return normalizeCwdKey(session.cwd);
}

/** cwd 文件夹名：路径最后一段。 */
export function cwdFolderLabel(cwd: string): string {
  const normalized = cwd.trim().replace(/[\\/]+$/, "");
  if (!normalized) return "未分组";
  const parts = normalized.split(/[\\/]/);
  return parts[parts.length - 1] || normalized;
}

/** 分组标题：空间组用数据库空间名，其余用 cwd 末段 / 未分组。 */
export function sessionGroupLabel(session: Session, key: string): string {
  if (key === "__none__") return "未分组";
  if (key.startsWith("space:")) return session.spaceName?.trim() || "未命名空间";
  return cwdFolderLabel(session.cwd);
}
