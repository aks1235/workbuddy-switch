import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { SessionManagerTree, smGroupKey } from "./session-manager-tree";
import type { Session } from "@/lib/types";

function session(overrides: Partial<Session> = {}): Session {
  return {
    id: "s1",
    title: "示例任务",
    cwd: "D:\\projects\\demo-app",
    updatedAt: 1,
    hasHistory: true,
    isPlayground: false,
    ...overrides,
  };
}

describe("SessionManagerTree 空间分组", () => {
  it("空间会话按数据库空间名分组，与 WorkBuddy 侧栏一致", () => {
    const s = session({ spaceId: "sp-demo", spaceName: "示例空间" });
    expect(smGroupKey(s)).toBe("space:sp-demo");
    const html = renderToStaticMarkup(
      createElement(SessionManagerTree, {
        sessions: [s],
        expanded: new Set(["task", "space", "space:sp-demo"]),
        onToggleExpanded: () => {},
      }),
    );
    expect(html).toContain("折叠文件夹 示例空间");
    // 分组标题用数据库空间名，不再用 cwd 末段 demo-app。
    expect(html).not.toContain("折叠文件夹 demo-app");
  });

  it("缺空间信息时回退 cwd 目录分组", () => {
    const s = session();
    expect(smGroupKey(s)).toBe("D:\\projects\\demo-app");
    const html = renderToStaticMarkup(
      createElement(SessionManagerTree, {
        sessions: [s],
        expanded: new Set([
          "task",
          "space",
          "D:\\projects\\demo-app",
        ]),
        onToggleExpanded: () => {},
      }),
    );
    expect(html).toContain("折叠文件夹 demo-app");
  });
});
