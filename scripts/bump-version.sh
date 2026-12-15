#!/bin/bash
# 统一 bump 版本：usage: sh scripts/bump-version.sh 0.1.5
set -e
V=$1
[ -z "$V" ] && echo "用法: sh scripts/bump-version.sh <新版本>" && exit 1
cd "$(dirname "$0")/.."
perl -pi -e "s/\"version\": \"[0-9.]+\"/\"version\": \"$V\"/" package.json src-tauri/tauri.conf.json npm/package.json
perl -pi -e "s/^version = \"[0-9.]+\"/version = \"$V\"/" src-tauri/Cargo.toml crates/wb-switch-core/Cargo.toml crates/wb-switch-server/Cargo.toml
# 平台包 package.json
for f in npm/platform/*/package.json; do
  perl -pi -e "s/\"version\": \"[0-9.]+\"/\"version\": \"$V\"/" "$f"
done
# 主包 optionalDependencies 引用版本（用 node 解析 JSON，避免 perl 正则误伤）
node -e "
const fs = require('fs');
const p = 'npm/package.json';
const j = JSON.parse(fs.readFileSync(p));
for (const k of Object.keys(j.optionalDependencies || {})) j.optionalDependencies[k] = '$V';
fs.writeFileSync(p, JSON.stringify(j, null, 2) + '\n');
"
# Cargo.lock：workspace 包的版本由 cargo 写进锁文件，不同步的话下次构建会留下未提交的改动，
# 还会让 CI 的 cargo 缓存 key（hashFiles('**/Cargo.lock')）在发版后立刻失效。
# Windows check-out 是 CRLF，正则必须兼容 \r\n。
perl -0777 -pi -e "s/(\[\[package\]\]\r?\nname = \"(?:wb-switch-core|wb-switch-server|wb-switch-rust)\"\r?\nversion = \")[^\"]+/\${1}$V/g" Cargo.lock
for p in wb-switch-core wb-switch-server wb-switch-rust; do
  grep -A1 "^name = \"$p\"" Cargo.lock | grep -q "^version = \"$V\"" \
    || { echo "Cargo.lock 未同步 $p" >&2; exit 1; }
done
# package-lock.json：根包版本（npm ci 不校验根版本，但与 package.json 保持一致更干净）
node -e "
const fs = require('fs');
const p = 'package-lock.json';
const j = JSON.parse(fs.readFileSync(p));
j.version = '$V';
if (j.packages && j.packages['']) j.packages[''].version = '$V';
fs.writeFileSync(p, JSON.stringify(j, null, 2) + '\n');
"
echo "所有版本已同步为 $V（含平台包、optionalDependencies、Cargo.lock、package-lock.json）"
