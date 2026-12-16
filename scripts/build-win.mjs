#!/usr/bin/env node
// Windows 专用构建脚本：替代 macOS 专用的 `build:app`（POSIX 前缀语法在 cmd 下不可用，
// 且 `--bundles app` / codesign / fix-app.sh 仅 macOS 有意义）。
//
// 两种模式：
//   - 便携版（默认）：`tauri build [--debug] --no-bundle`，只编译出 exe 不打安装包
//     不涉及 updater 签名，无需注入签名环境变量：
//       · `target/<profile>/agent-studio-runtime.exe`，
//       · `target/<profile>/wb-switch-rust.exe` 
//   - 安装版：`tauri build [--debug] --bundles <nsis|msi>`，先编译出 exe 再打安装包
//     并生成 updater 签名；此模式才注入签名环境变量：
//       · 私钥：`TAURI_SIGNING_PRIVATE_KEY`（内容或存在的路径）→
//         `TAURI_SIGNING_PRIVATE_KEY_FILE` → `~/.wb-switch/wb-switch-updater.key`；
//       · 密码：`TAURI_SIGNING_PRIVATE_KEY_PASSWORD` →
//         `~/.wb-switch/wb-switch-updater.key.password`（仅本机，不进仓库）。
//
//     注意：便携版的账号与配置数据仍保存在 ~/.wb-switch，不会随 exe 所在目录移动。
//
// 用法：node scripts/build-win.mjs [--debug] [--no-bundle | --bundles nsis|msi] [--force]
//   --force 强制重装 vendor/agent-companion 的 npm 依赖（否则按缓存戳跳过）。
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");

if (process.platform !== "win32") {
  console.warn("[build-win] 当前不是 Windows，将按同样参数调用 tauri build（仅适合调试脚本）。");
}

const rawArgs = process.argv.slice(2);
const debug = rawArgs.includes("--debug");
const forceNpmCi = rawArgs.includes("--force");
const noBundleFlag = rawArgs.includes("--no-bundle");
const bundleIndex = rawArgs.indexOf("--bundles");
const bundleArg = bundleIndex >= 0 ? rawArgs[bundleIndex + 1] : undefined;

const bundleRequested = bundleIndex >= 0;
if (noBundleFlag && bundleRequested) {
  console.error("[build-win] --no-bundle 与 --bundles 不能同时使用");
  process.exit(1);
}
if (bundleRequested && (!bundleArg || bundleArg.startsWith("--"))) {
  console.error("[build-win] --bundles 缺少参数（例：nsis / msi）");
  process.exit(1);
}
// 两个模式参数都不给时默认便携版，避免误触发打包/签名。
const bundleMode = bundleRequested;

// Tauri 接受的内容：minisign 文本（含 "untrusted comment:"）或其 base64 编码
// （本仓库密钥文件即 base64 单行，开头固定为 dW50cnVzdGVkIGNvbW1lbnQ6）。
// 系统环境变量里若误填了 shell 命令替换（如 "$(cat ...)"），在这里被识别并回退到密钥文件。
const isKeyContent = (value) => {
  const trimmed = value.trim();
  return (
    trimmed.includes("untrusted comment:") ||
    trimmed.startsWith("dW50cnVzdGVkIGNvbW1lbnQ6")
  );
};

function resolveSigningEnv() {
  const keyFile =
    process.env.TAURI_SIGNING_PRIVATE_KEY_FILE ??
    join(homedir(), ".wb-switch", "wb-switch-updater.key");
  let key = process.env.TAURI_SIGNING_PRIVATE_KEY?.trim();
  // 也允许直接给出密钥文件路径：统一读成内容后再传给 Tauri CLI。
  if (key && !isKeyContent(key)) {
    if (existsSync(key)) {
      key = readFileSync(key, "utf8").trim();
    } else {
      console.warn(
        `[build-win] 忽略无效的 TAURI_SIGNING_PRIVATE_KEY（不是 minisign 密钥内容或存在的路径）：${JSON.stringify(key.slice(0, 60))}`
      );
      key = undefined;
    }
  }
  if (!key) {
    if (!existsSync(keyFile)) {
      console.error(`[build-win] 找不到更新签名私钥：${keyFile}`);
      console.error(
        "[build-win] 请先生成/放置私钥，或用 TAURI_SIGNING_PRIVATE_KEY_FILE / TAURI_SIGNING_PRIVATE_KEY 指定。"
      );
      process.exit(1);
    }
    key = readFileSync(keyFile, "utf8").trim();
  }

  // 密码不回退到硬编码默认值：本地密钥改过密码后静默签名失败更难排查。
  const passwordFile = join(homedir(), ".wb-switch", "wb-switch-updater.key.password");
  let password = process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD?.trim();
  if (!password && existsSync(passwordFile)) {
    password = readFileSync(passwordFile, "utf8").trim();
  }
  if (!password) {
    console.error("[build-win] 缺少签名私钥密码。");
    console.error(
      `[build-win] 请设置环境变量 TAURI_SIGNING_PRIVATE_KEY_PASSWORD，或写入 ${passwordFile}（仅本机保存）。`
    );
    process.exit(1);
  }

  return {
    TAURI_SIGNING_PRIVATE_KEY: key,
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: password,
  };
}

const cli = join(root, "node_modules", "@tauri-apps", "cli", "tauri.js");
if (!existsSync(cli)) {
  console.error(`[build-win] 未找到本地 Tauri CLI：${cli}\n请先执行 npm ci / npm install。`);
  process.exit(1);
}

const tauriArgs = ["build", ...(debug ? ["--debug"] : [])];
let signingEnv = {};
if (bundleMode) {
  tauriArgs.push("--bundles", bundleArg);
  signingEnv = resolveSigningEnv();
} else {
  tauriArgs.push("--no-bundle");
}

console.log(`[build-win] tauri ${tauriArgs.join(" ")}`);

// --force 透传给 beforeBuildCommand（`npm run build:desktop` → prepare-agent-companion.mjs）：
// Tauri CLI 不识别该参数，所以不能放进 tauriArgs，改用环境变量传递。
if (forceNpmCi) {
  console.log("[build-win] --force：将强制重装 vendor/agent-companion 的 npm 依赖");
}

const result = spawnSync(process.execPath, [cli, ...tauriArgs], {
  cwd: root,
  stdio: "inherit",
  env: {
    ...process.env,
    ...signingEnv,
    ...(forceNpmCi ? { WB_FORCE_NPM_CI: "1" } : {}),
  },
});

if (result.error) {
  console.error(`[build-win] 启动 Tauri CLI 失败：${result.error.message}`);
  process.exit(1);
}
if (result.status !== 0) {
  console.error(`[build-win] tauri build 退出码 ${result.status}`);
}
process.exit(result.status ?? 1);
