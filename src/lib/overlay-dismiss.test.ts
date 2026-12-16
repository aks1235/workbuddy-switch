import { beforeEach, describe, expect, it } from "vitest";

import { closeAllOverlays, registerOverlayCloser, resetOverlayClosers } from "./overlay-dismiss";

describe("closeAllOverlays", () => {
  beforeEach(() => {
    resetOverlayClosers();
  });

  it("按后开先关的顺序关闭全部浮层", () => {
    const calls: string[] = [];
    registerOverlayCloser(() => calls.push("dialog"));
    registerOverlayCloser(() => calls.push("menu"));

    closeAllOverlays();

    expect(calls).toEqual(["menu", "dialog"]);
  });

  it("已注销的关闭回调不再执行", () => {
    const calls: string[] = [];
    const unregister = registerOverlayCloser(() => calls.push("closed"));
    unregister();

    closeAllOverlays();

    expect(calls).toEqual([]);
  });

  it("关闭过程中被注销的后续回调会被跳过", () => {
    const calls: string[] = [];
    let unregisterFirst: (() => void) | undefined;
    unregisterFirst = registerOverlayCloser(() => calls.push("first"));
    registerOverlayCloser(() => {
      calls.push("second");
      // 模拟先关闭的浮层触发了另一个浮层的卸载，使其回调被注销。
      unregisterFirst?.();
    });

    closeAllOverlays();

    expect(calls).toEqual(["second"]);
  });

  it("同一回调只登记一次也能正常关闭", () => {
    const calls: string[] = [];
    registerOverlayCloser(() => calls.push("first"));
    registerOverlayCloser(() => calls.push("second"));

    closeAllOverlays();
    closeAllOverlays();

    expect(calls).toEqual(["second", "first", "second", "first"]);
  });
});
