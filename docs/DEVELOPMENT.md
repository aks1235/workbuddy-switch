# 开发指南

## 环境要求

Node.js ≥ 20、Rust stable、macOS（或 Windows/Linux）。

## 开发命令

```bash
npm install
npm run tauri dev        # 开发模式
npm run build:app        # 构建 debug .app（含前端资源补丁）
npm run build:app:release  # 构建 release .app + 签名更新包
```

## 发布新版本

签名密钥（自动更新用）存放于 `~/.wb-switch/wb-switch-updater.key`，构建脚本与 CI 都通过
`TAURI_SIGNING_PRIVATE_KEY` 注入。

**正常发版走 CI**：把版本号改好后打 `v*` tag 并推送，`.github/workflows/build.yml` 会构建四个平台的桌面 App、生成更新清单并上传到 GitHub Release。手动触发（workflow_dispatch）只上传 Artifacts、不建 Release，适合试装包。

需要本地复现同样的产物时：

1. `npm run build:app:release` 生成 `.app.tar.gz` + `.sig`（Windows NSIS 构建会额外生成当前版本的 `*_x64-setup.exe` + `.exe.sig`）。CI 会先清掉 `target/**/release/bundle`，避免 cargo cache 把旧安装包带进 Release。
2. macOS：`UPDATE_OS=macos UPDATE_ARCH=aarch64 sh scripts/gen-update-json.sh` 生成 `latest-macos-aarch64.json`；Intel 用 `UPDATE_ARCH=x86_64`
3. Windows：`UPDATE_OS=windows UPDATE_ARCH=x86_64 sh scripts/gen-update-json.sh` 生成 `latest-windows-x86_64.json`
4. `python3 scripts/merge-update-manifests.py <产物目录>` 合并为 `latest.json`，并把 Windows 平台项写入 `latest-macos-x86_64.json`（兼容已安装的 Windows 客户端）
5. 将安装包、签名更新包、`latest*.json` 一并上传到 GitHub Release

### CI 与仓库设置

CI 只需要两个 secret（Settings → Secrets and variables → Actions）：

| 名称 | 用途 |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | Tauri 更新包签名私钥内容 |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | 私钥口令（无口令也要建空值） |

GitHub Pages 部署与 npm 发布均已移除，不再需要 `NPM_TOKEN`、`PUBLISH_NPM` / `PUBLISH_APP` 变量或 Pages 环境。更新源地址在 `src-tauri/tauri.conf.json`、`crates/wb-switch-core/src/modules/update.rs` 的 `GITHUB_OWNER`、`src/lib/update.ts` 三处保持一致。

### npm 版（webui）发布（已停止）

CI 不再发布 npm（`build.yml` 只产桌面 App），下面是需要手动发布时的旧流程：

1. 本地编译 server 二进制：`cargo build -p wb-switch-server --release`
2. `sh scripts/gen-platform-packages.sh <版本>` 生成平台包，把二进制复制到各包 `bin/`
3. `cd npm && npm publish`（包名 `workbuddy-switch`，postinstall 按平台从 Release 下载二进制）

## 目录结构

```
src-tauri/
  src/
    commands.rs      # Tauri command 薄包装（对应 Python 版 HTTP API）
    modules/         # 已抽离到 crates/wb-switch-core（三宿主复用）
crates/
  wb-switch-core/    # 核心逻辑：account/auth_file/oauth/process/switch/session/checkin/refresh/update/config
  wb-switch-server/  # HTTP server + CLI：axum API + rust-embed 前端
src/                 # 前端：components/pages/lib（api.ts 双通道：Tauri invoke / HTTP fetch）
npm/                 # npm 包：package.json + bin + scripts/install.js
```

## 隐私注意事项

- 仓库不提交本地数据（accounts.json、认证文件、密钥、token 由 `.gitignore` 排除）
- 发布前用 `git grep` 扫描 token 模式（`ghp_`/`npm_`/`gho_` 等）
