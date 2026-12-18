#!/usr/bin/env python3
"""从 docs/CHANGELOG.md 提取指定版本的更新日志，供 GitHub Release 正文使用。

用法：
    python scripts/extract-changelog.py v0.1.67 [--root DIR] [--skip-version-check]
    python scripts/extract-changelog.py --self-test

规则：
- 版本标题固定为二级标题：`## [v0.1.67] - 2026-12-18`（日期可省略）；
- 正文从标题下一行开始，到下一个二级标题（`## `）或文件末尾结束；
- 标题缺失、重复、正文为空，或 tag 与 src-tauri/Cargo.toml 版本不一致时以非零状态退出。
"""

from __future__ import annotations

import argparse
import re
import sys
import tempfile
from pathlib import Path

HEADING_RE = re.compile(r"^##\s+\[v?([^\]\s]+)\]\s*(?:-\s*(\d{4}-\d{2}-\d{2}))?\s*$")
ANY_H2_RE = re.compile(r"^##\s+")
CARGO_VERSION_RE = re.compile(r'^version\s*=\s*"([^"]+)"', re.MULTILINE)


def normalize_version(value: str) -> str:
    return value.strip().lstrip("v")


def extract_section(changelog: str, tag: str) -> str:
    target = normalize_version(tag)
    if not target:
        raise ValueError("tag 不能为空")
    text = changelog.replace("\r\n", "\n").replace("\r", "\n").lstrip("\ufeff")
    lines = text.split("\n")
    matches = [
        index
        for index, line in enumerate(lines)
        if (match := HEADING_RE.match(line)) and normalize_version(match.group(1)) == target
    ]
    if not matches:
        raise ValueError(
            f"未找到版本 {tag} 的标题，期望格式：## [v{target}] - YYYY-MM-DD"
        )
    if len(matches) > 1:
        raise ValueError(f"版本 {tag} 的标题出现了 {len(matches)} 次，请只保留一处")
    start = matches[0] + 1
    end = len(lines)
    for index in range(start, len(lines)):
        if ANY_H2_RE.match(lines[index]):
            end = index
            break
    body = "\n".join(lines[start:end]).strip("\n")
    if not body.strip():
        raise ValueError(f"版本 {tag} 的正文为空")
    return body


def read_cargo_version(root: Path) -> str:
    cargo = root / "src-tauri" / "Cargo.toml"
    try:
        text = cargo.read_text(encoding="utf-8")
    except OSError as error:
        raise ValueError(f"无法读取 {cargo}：{error}") from error
    match = CARGO_VERSION_RE.search(text)
    if not match:
        raise ValueError(f"无法从 {cargo} 读取版本号")
    return normalize_version(match.group(1))


def resolve_notes(root: Path, tag: str, skip_version_check: bool = False) -> str:
    changelog_path = root / "docs" / "CHANGELOG.md"
    try:
        changelog = changelog_path.read_text(encoding="utf-8")
    except OSError as error:
        raise ValueError(f"无法读取 {changelog_path}：{error}") from error
    if not skip_version_check:
        cargo_version = read_cargo_version(root)
        tag_version = normalize_version(tag)
        if cargo_version != tag_version:
            raise ValueError(
                f"tag {tag} 与 src-tauri/Cargo.toml 版本 {cargo_version} 不一致"
            )
    return extract_section(changelog, tag)


def _self_test() -> None:
    sample = """# 更新日志

## [未发布]

（草稿）

## [v0.1.67] - 2026-12-18

本版本为**测试版本**。

### 新增

- 条目一

### 修复

- 条目二

## [v0.1.66] - 2026-12-18

旧版本正文
"""
    expected = (
        "本版本为**测试版本**。\n\n### 新增\n\n- 条目一\n\n### 修复\n\n- 条目二"
    )
    assert extract_section(sample, "v0.1.67") == expected
    assert extract_section(sample, "0.1.67") == expected
    assert extract_section(sample, "v0.1.66") == "旧版本正文"

    for bad_tag, needle in [
        ("v9.9.9", "未找到版本"),
        ("v0.1.65", "未找到版本"),
    ]:
        try:
            extract_section(sample, bad_tag)
        except ValueError as error:
            assert needle in str(error), error
        else:
            raise AssertionError(f"应当报错：{bad_tag}")

    duplicate = sample + "\n## [v0.1.67] - 2026-12-19\n\n重复\n"
    try:
        extract_section(duplicate, "v0.1.67")
    except ValueError as error:
        assert "出现了 2 次" in str(error), error
    else:
        raise AssertionError("重复标题应当报错")

    empty = "# 更新日志\n\n## [v0.1.67] - 2026-12-18\n\n## [v0.1.66] - 2026-12-18\n\n旧版本\n"
    try:
        extract_section(empty, "v0.1.67")
    except ValueError as error:
        assert "正文为空" in str(error), error
    else:
        raise AssertionError("空正文应当报错")

    with tempfile.TemporaryDirectory() as raw:
        root = Path(raw)
        (root / "docs").mkdir()
        (root / "src-tauri").mkdir()
        (root / "docs" / "CHANGELOG.md").write_text(sample, encoding="utf-8")
        (root / "src-tauri" / "Cargo.toml").write_text(
            '[package]\nname = "demo"\nversion = "0.1.67"\n', encoding="utf-8"
        )
        assert resolve_notes(root, "v0.1.67") == expected
        try:
            resolve_notes(root, "v0.1.66")
        except ValueError as error:
            assert "不一致" in str(error), error
        else:
            raise AssertionError("版本不一致应当报错")
        assert resolve_notes(root, "v0.1.66", skip_version_check=True) == "旧版本正文"
    print("extract-changelog: self-test ok")


def main() -> int:
    parser = argparse.ArgumentParser(description="提取 docs/CHANGELOG.md 中指定版本的更新日志")
    parser.add_argument("tag", nargs="?", help="发布 tag，例如 v0.1.67")
    parser.add_argument(
        "--root",
        default=str(Path(__file__).resolve().parent.parent),
        help="仓库根目录（默认脚本所在仓库）",
    )
    parser.add_argument("--skip-version-check", action="store_true", help="跳过与 Cargo.toml 的版本校验")
    parser.add_argument("--self-test", action="store_true", help="运行内置自测")
    args = parser.parse_args()

    if args.self_test:
        _self_test()
        return 0
    if not args.tag:
        parser.error("需要提供 tag，或使用 --self-test")

    try:
        notes = resolve_notes(Path(args.root), args.tag, args.skip_version_check)
    except ValueError as error:
        print(f"extract-changelog: {error}", file=sys.stderr)
        return 1
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    sys.stdout.write(notes + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
