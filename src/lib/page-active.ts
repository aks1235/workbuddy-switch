import { createContext, useContext } from "react";

/**
 * 当前路由页面是否处于激活（可见）状态。
 *
 * `KeepAliveOutlet` 会把非当前页以 `display:none` 隐藏但保持挂载；页面内的定时器、
 * 轮询与事件监听应通过本 context 在隐藏时暂停，避免在后台持续请求或触发更新。
 * 默认 `true`：页面脱离 keep-alive 渲染（测试、独立复用时）保持原有行为。
 */
export const PageActiveContext = createContext(true);

export function usePageActive(): boolean {
  return useContext(PageActiveContext);
}
