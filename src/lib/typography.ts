/**
 * 页面内容区的语义排版口径（唯一来源）。
 *
 * 页面头部（标题 28px / 副标题 14px）由 components/page-layout 的 PageHeader 统一；
 * 这里约束页面内容区：
 * - 区块/分组标题、卡片/列表条目标题、会话详情主标题：14px semibold
 * - 表单项/设置项标签：14px medium
 * - 说明/次要文字：12px，正常不透明度、20px 行高
 *
 * 以下数据与辅助信息不在此列，保留各自现有规格：
 * 表格单元格、图表刻度与提示、日志、徽标（chips）、会话详情内的 11px 密集元数据。
 *
 * 后续按页面微调时优先修改对应角色，避免再次在各组件里手写字号类名。
 */
export const SECTION_TITLE = "text-sm font-semibold leading-5";
export const ITEM_TITLE = "text-sm font-semibold leading-5";
export const FIELD_LABEL = "text-sm font-medium leading-5";
export const ITEM_DESC = "text-xs leading-5 text-muted-foreground";
/** 详情面板主标题：与区块/条目标题同一规格，保留独立角色便于后续单独微调。 */
export const DETAIL_TITLE = "text-sm font-semibold leading-5";
