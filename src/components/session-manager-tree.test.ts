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
    expect(smGroupKey(s)).toBe("D:/projects/demo-app");
    const html = renderToStaticMarkup(
      createElement(SessionManagerTree, {
        sessions: [s],
        expanded: new Set(["task", "space", "D:/projects/demo-app"]),
        onToggleExpanded: () => {},
      }),
    );
    expect(html).toContain("折叠文件夹 demo-app");
  });

  it("同空间的多条会话即使 cwd 分隔符不同也归为一组", () => {
    const a = session({
      id: "s1",
      cwd: "D:\\projects\\demo-app",
      spaceId: "sp-demo",
      spaceName: "示例空间",
    });
    const b = session({
      id: "s2",
      cwd: "D:/projects/demo-app/",
      spaceId: "sp-demo",
      spaceName: "示例空间",
    });
    expect(smGroupKey(a)).toBe(smGroupKey(b));
    const html = renderToStaticMarkup(
      createElement(SessionManagerTree, {
        sessions: [a, b],
        expanded: new Set(["task", "space", "space:sp-demo"]),
        onToggleExpanded: () => {},
      }),
    );
    expect(html.match(/折叠文件夹 示例空间/g)).toHaveLength(1);
  });

  it("任务与空间子节点前均展示文件图标", () => {
    const task = session({ id: "t1", title: "任务会话", isPlayground: true });
    const space = session({
      id: "s1",
      title: "空间会话",
      spaceId: "sp-demo",
      spaceName: "示例空间",
    });
    const html = renderToStaticMarkup(
      createElement(SessionManagerTree, {
        sessions: [task, space],
        expanded: new Set(["task", "space", "space:sp-demo"]),
        onToggleExpanded: () => {},
      }),
    );
    expect(html.match(/lucide-file/g)).toHaveLength(2);
    // 逐行断言：会话行保留扫读悬停高亮，但不带 cursor-pointer（整行不可点击）。
    const rows = [...html.matchAll(/<div class="([^"]*)"><svg[^>]*lucide-file/g)];
    expect(rows).toHaveLength(2);
    for (const [, className] of rows) {
      expect(className).toContain("hover:bg-accent/50");
      expect(className).not.toContain("cursor-pointer");
    }
    expect(html).toContain("任务会话");
    expect(html).toContain("空间会话");
  });
});
