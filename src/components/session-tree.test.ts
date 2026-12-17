import { describe, expect, it } from "vitest";

import { buildSessionTree, groupSessionsByFolder, sessionFolderLabel } from "./session-tree";
import { smGroupKey } from "./session-manager-tree";
import { normalizeCwdKey, sessionGroupKey } from "@/lib/session-grouping";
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

describe("会话树空间分组口径", () => {
  it("同空间且 cwd 分隔符不同时归为一组，标题用数据库空间名", () => {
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

    const groups = groupSessionsByFolder([a, b]);
    expect(groups).toHaveLength(1);
    expect(groups[0].key).toBe("space:sp-demo");
    expect(groups[0].label).toBe("示例空间");
    expect(groups[0].sessions.map((item) => item.id)).toEqual(["s1", "s2"]);

    const tree = buildSessionTree([a, b]);
    expect(tree).toHaveLength(1);
    expect(tree[0].count).toBe(1);
    expect(tree[0].folders).toHaveLength(1);
  });

  it("不同空间即使目录和文件夹名相同也保持独立分组", () => {
    const a = session({ id: "s1", spaceId: "sp-a", spaceName: "示例空间 A" });
    const b = session({ id: "s2", spaceId: "sp-b", spaceName: "示例空间 B" });

    const groups = groupSessionsByFolder([a, b]);
    expect(groups.map((group) => group.key)).toEqual(["space:sp-a", "space:sp-b"]);
    expect(groups.map((group) => group.label)).toEqual(["示例空间 A", "示例空间 B"]);
  });

  it("缺空间信息时回退 cwd，分隔符与尾斜杠差异合并为同一文件夹", () => {
    const a = session({ id: "s1", cwd: "D:\\projects\\demo-app" });
    const b = session({ id: "s2", cwd: "D:/projects/demo-app/" });

    const groups = groupSessionsByFolder([a, b]);
    expect(groups).toHaveLength(1);
    expect(groups[0].key).toBe("D:/projects/demo-app");
    expect(groups[0].label).toBe("demo-app");
  });

  it("空 cwd 归入未分组", () => {
    const a = session({ id: "s1", cwd: "   " });
    const groups = groupSessionsByFolder([a]);
    expect(groups).toHaveLength(1);
    expect(groups[0].key).toBe("__none__");
    expect(groups[0].label).toBe("未分组");
  });

  it("切号弹窗与会话管理页使用同一分组键", () => {
    const s = session({
      cwd: "D:\\projects\\demo-app",
      spaceId: "sp-demo",
      spaceName: "示例空间",
    });
    expect(sessionGroupKey(s)).toBe(smGroupKey(s));
  });

  it("cwd 键规范化保留根路径并统一分隔符", () => {
    expect(normalizeCwdKey("D:\\projects\\demo-app\\")).toBe("D:/projects/demo-app");
    expect(normalizeCwdKey("/Users/demo/project/")).toBe("/Users/demo/project");
    expect(normalizeCwdKey("/")).toBe("/");
    expect(normalizeCwdKey("")).toBe("__none__");
    expect(sessionFolderLabel("D:/projects/demo-app/")).toBe("demo-app");
  });
});
