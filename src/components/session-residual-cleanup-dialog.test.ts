import { describe, expect, it } from "vitest";

import {
  residualArtifactLabel,
  residualReasonLabel,
  residualSelectionSummary,
  residualSizeLabel,
} from "./session-residual-cleanup-dialog";
import type { ResidualSession } from "@/lib/types";

function item(sessionId: string, totalBytes: number): ResidualSession {
  return {
    sessionId,
    reason: "deletedSession",
    title: "示例任务",
    uid: "uid-a",
    spaceId: "sp-demo",
    spaceName: "示例空间",
    spaceDeleted: true,
    cwd: "D:\\projects\\demo-app",
    deletedAt: 1797472571033,
    workspaces: ["d-projects-demo-app"],
    totalBytes,
    modifiedAt: 1797472571000,
    artifacts: [],
  };
}

describe("空间残留清理弹框辅助函数", () => {
  it("残留原因与产物类型有中文文案，未知取值原样回退", () => {
    expect(residualReasonLabel("deletedSession")).toBe("已删除会话");
    expect(residualReasonLabel("orphanFiles")).toBe("孤立文件");
    expect(residualReasonLabel("futureReason")).toBe("futureReason");
    expect(residualArtifactLabel("body")).toBe("正文");
    expect(residualArtifactLabel("rollback")).toBe("回滚日志");
    expect(residualArtifactLabel("dir")).toBe("子目录");
    expect(residualArtifactLabel("sidecar")).toBe("关联文件");
    expect(residualArtifactLabel("unknownKind")).toBe("unknownKind");
  });

  it("体积格式化覆盖 0 / B / KB / MB / GB", () => {
    expect(residualSizeLabel(0)).toBe("0 B");
    expect(residualSizeLabel(512)).toBe("512 B");
    expect(residualSizeLabel(1024)).toBe("1.0 KB");
    expect(residualSizeLabel(5 * 1024 * 1024)).toBe("5.0 MB");
    expect(residualSizeLabel(1_610_612_736)).toBe("1.50 GB");
  });

  it("只累计选中项的条数与体积", () => {
    const items = [item("s1", 1000), item("s2", 2000), item("s3", 3000)];
    const summary = residualSelectionSummary(items, new Set(["s1", "s3"]));
    expect(summary).toEqual({ count: 2, bytes: 4000 });
    expect(residualSelectionSummary(items, new Set())).toEqual({ count: 0, bytes: 0 });
  });
});
