import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";

import * as api from "@/lib/api";
import { usePageActive } from "@/lib/page-active";

/**
 * 仅在主窗口可见且当前路由页面处于激活状态时按间隔执行回调；隐藏或页面被 keep-alive
 * 切走时暂停，恢复可见/激活时立即执行一次。
 *
 * 可见性来源与 `use-credit-auto-refresh` 一致：浏览器 `visibilitychange` +
 * Tauri `main-window-visible`（后者覆盖 Tauri 窗口的显示/隐藏不触发前者的情形）；
 * 路由激活状态来自 `KeepAliveOutlet` 提供的 `PageActiveContext`，避免已被隐藏但仍挂载的
 * 页面在后台继续轮询。
 *
 * 轻量模式会销毁主窗口（前端随之卸载），本 hook 的定时器在卸载时清理；退出轻量模式后
 * 窗口重建、重新挂载时会立即执行一次，因此无需额外处理窗口销毁场景。
 *
 * `callback` 用 ref 持有：调用方每次渲染传入新的闭包（例如最新的账号列表）不会重启定时器，
 * 定时器触发时用的是最新闭包。`enabled`、`active` 变化会重启定时器并立即执行一次。
 */
export function useVisibleInterval(callback: () => void, intervalMs: number, enabled = true): void {
  const callbackRef = useRef(callback);
  callbackRef.current = callback;
  const enabledRef = useRef(enabled);
  enabledRef.current = enabled;
  const active = usePageActive();

  useEffect(() => {
    if (!active) return;
    let timer: number | undefined;
    let cancelled = false;
    const visible = () => document.visibilityState !== "hidden";
    const stop = () => {
      if (timer !== undefined) {
        window.clearInterval(timer);
        timer = undefined;
      }
    };
    const start = () => {
      stop();
      if (!enabledRef.current || !visible()) return;
      callbackRef.current();
      timer = window.setInterval(() => {
        if (enabledRef.current) callbackRef.current();
      }, intervalMs);
    };

    start();
    const onVisibility = () => {
      if (visible()) start();
      else stop();
    };
    document.addEventListener("visibilitychange", onVisibility);

    let unlisten: (() => void) | undefined;
    if (!api.isWebui()) {
      void listen<boolean>("main-window-visible", (event) => {
        if (event.payload) start();
        else stop();
      }).then((fn) => {
        // 注册是异步的：effect 可能在 resolve 前就已完成清理（快速切换页面）时立即退订。
        if (cancelled) fn();
        else unlisten = fn;
      });
    }

    return () => {
      cancelled = true;
      stop();
      document.removeEventListener("visibilitychange", onVisibility);
      unlisten?.();
    };
  }, [intervalMs, enabled, active]);
}
