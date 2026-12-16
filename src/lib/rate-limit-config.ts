/** 设置页保存限额配置后广播的自定义事件。 */
export const RATE_LIMIT_CONFIG_CHANGED_EVENT = "wb-switch:rate-limit-config-changed";

/**
 * 通知已挂载的账号页同步「限额监听」开关。
 *
 * 账号页被 keep-alive 缓存后不会重新挂载；仅靠切回时重新读取配置，会在重新读取完成前
 * 用旧开关触发一轮轮询。保存成功即广播，可让隐藏中的账号页立刻更新状态。
 */
export function notifyRateLimitConfigChanged(detail: { enabled: boolean }): void {
  window.dispatchEvent(new CustomEvent(RATE_LIMIT_CONFIG_CHANGED_EVENT, { detail }));
}
