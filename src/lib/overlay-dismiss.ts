import { useCallback, useEffect, useRef, useState } from "react";

type OpenChangeHandler = (open: boolean) => void;

/** Radix 浮层 Root 共有的受控 / 非受控状态属性。 */
export interface OverlayRootProps {
  open?: boolean;
  defaultOpen?: boolean;
  onOpenChange?: OpenChangeHandler;
}

/**
 * 打开中的浮层关闭回调登记表。
 *
 * 页面 keep-alive 后，路由切走只会把页面 `display:none` 隐藏，组件不会卸载；
 * Radix 浮层的 Portal 挂载在 `document.body` 上，也不会随页面一起隐藏。
 * 若切换路由时恰好有弹层打开（历史回退、键盘导航或程序化跳转），遮罩与焦点锁
 * 会继续覆盖新页面。各 UI 基础组件的 Root 通过 `useOverlayRoot` 在打开期间登记，
 * 路由变化时由 `closeAllOverlays` 统一关闭。
 */
const closers = new Set<() => void>();

/** 登记一个关闭回调，返回注销函数。 */
export function registerOverlayCloser(closer: () => void): () => void {
  closers.add(closer);
  return () => {
    closers.delete(closer);
  };
}

/**
 * 关闭当前所有打开的浮层。
 *
 * 按后开先关的顺序：嵌套浮层（如 Dialog 内展开的 DropdownMenu / Select）先关内层
 * 再关外层，与 Radix 逐层 Esc 关闭的顺序一致。
 */
export function closeAllOverlays(): void {
  for (const close of Array.from(closers).reverse()) {
    // 前一个浮层关闭后可能已连带卸载并注销后一个回调，跳过失效项。
    if (closers.has(close)) close();
  }
}

/** 清空登记表（仅测试使用）。 */
export function resetOverlayClosers(): void {
  closers.clear();
}

/**
 * 统一接管 Radix 浮层 Root 的 open 状态，使路由切换时可以强制关闭：
 * - 受控调用方（传了 `open`）沿用其值，关闭时只通知 `onOpenChange(false)`，
 *   由调用方决定是否落定（例如忙碌中的确认框仍可拒绝关闭）；
 * - 非受控调用方由内部 state 维护，关闭时同时更新 state 并通知 `onOpenChange`。
 */
export function useOverlayRoot({
  open: controlledOpen,
  defaultOpen = false,
  onOpenChange,
}: OverlayRootProps): { open: boolean; onOpenChange: OpenChangeHandler } {
  const [uncontrolledOpen, setUncontrolledOpen] = useState(defaultOpen);
  const open = controlledOpen ?? uncontrolledOpen;
  const isControlled = controlledOpen !== undefined;
  const controlledRef = useRef(isControlled);
  controlledRef.current = isControlled;
  const onOpenChangeRef = useRef(onOpenChange);
  onOpenChangeRef.current = onOpenChange;

  const handleOpenChange = useCallback((next: boolean) => {
    if (!controlledRef.current) setUncontrolledOpen(next);
    onOpenChangeRef.current?.(next);
  }, []);

  useEffect(() => {
    if (!open) return;
    return registerOverlayCloser(() => {
      if (!controlledRef.current) setUncontrolledOpen(false);
      onOpenChangeRef.current?.(false);
    });
  }, [open]);

  return { open, onOpenChange: handleOpenChange };
}
