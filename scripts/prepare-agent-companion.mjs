import crypto from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const root = path.resolve(import.meta.dirname, '..');
const companion = path.join(root, 'vendor/agent-companion');
const output = path.join(companion, 'dist-embed');
const rawArgs = process.argv.slice(2);
const cliForce = rawArgs.includes('--force');
// build-win.mjs 通过环境变量透传 --force（Tauri CLI 不认识该参数，不能走 argv）。
const force = cliForce || process.env.WB_FORCE_NPM_CI === '1';
const forceReason = cliForce ? '--force' : 'WB_FORCE_NPM_CI=1';
const positional = rawArgs.filter((arg) => arg !== '--force');
const mode = positional[0];

if (positional.length !== 1 || !['dev', 'build', 'copy'].includes(mode)) {
  throw new Error('Usage: node scripts/prepare-agent-companion.mjs <dev|build|copy> [--force]');
}

// 依赖缓存戳放在 node_modules 内：`npm ci` 会清空该目录，旧戳随之失效；
// 只有 npm ci 成功后才写入，因此中途失败（如 Windows 的 ENOTEMPTY）不会留下假成功标记。
const stampPath = path.join(companion, 'node_modules', '.wb-ci-stamp');
const npmCachePath = path.join(companion, 'node_modules', '.package-lock.json');

const dependencyFingerprint = async () => {
  const hash = async (file) =>
    crypto.createHash('sha256').update(await fs.readFile(file)).digest('hex');
  return {
    lock: await hash(path.join(companion, 'package-lock.json')),
    pkg: await hash(path.join(companion, 'package.json')),
    node: process.version,
    platform: process.platform,
    arch: process.arch,
  };
};

/** 判断 vendor/agent-companion 的已装依赖能否复用；--force 永远重装。 */
const checkNpmCiCache = async (fingerprint) => {
  if (force) return { fresh: false, reason: forceReason };
  try {
    const stamp = JSON.parse(await fs.readFile(stampPath, 'utf8'));
    const same = (keys) => keys.every((key) => stamp[key] === fingerprint[key]);
    if (!same(Object.keys(fingerprint))) {
      return { fresh: false, reason: 'package-lock/package.json 或 Node 平台环境变化' };
    }
    await fs.access(npmCachePath);
    await fs.access(path.join(companion, 'node_modules', 'vite', 'package.json'));
    return { fresh: true };
  } catch {
    return { fresh: false, reason: '缺少缓存戳或 node_modules 不完整' };
  }
};

const version = JSON.parse(await fs.readFile(path.join(root, 'vendor/agent-companion.version.json'), 'utf8'));
if (!/^[0-9a-f]{40}$/.test(version.revision) || version.interfaceVersion !== 1) {
  throw new Error('Invalid pinned Agent Companion version manifest');
}
console.log(`Agent Companion source: ${version.revision}, host interface: ${version.interfaceVersion}`);

const target = process.env.AGENT_COMPANION_TARGET
  || execFileSync('rustc', ['-vV'], { encoding: 'utf8' }).match(/^host: (.+)$/m)?.[1];
if (!target) throw new Error('Could not determine Rust target; set AGENT_COMPANION_TARGET');
const suffix = target.includes('windows') ? '.exe' : '';

if (mode !== 'copy') {
  // The archived source carries its own lockfiles, keeping the plugin, UI and
  // runtime on one revision. A clean checkout has no installed dependencies.
  // Windows 的 npm 是 .cmd，Node 20+ 禁止直接 spawn（EINVAL），必须经 shell 解析。
  const shell = process.platform === 'win32';
  const fingerprint = await dependencyFingerprint();
  const cache = await checkNpmCiCache(fingerprint);
  if (cache.fresh) {
    console.log('依赖与锁文件一致，跳过 npm ci（--force 可强制重装）');
  } else {
    console.log(`执行 npm ci（${cache.reason}）`);
    execFileSync('npm', ['ci'], { cwd: companion, stdio: 'inherit', shell });
    await fs.writeFile(stampPath, `${JSON.stringify(fingerprint, null, 2)}\n`);
  }
  execFileSync('npm', ['run', 'build:embed'], { cwd: companion, stdio: 'inherit', shell });
  execFileSync('cargo', [
    'build', '--release', '--locked', '--manifest-path', path.join(companion, 'Cargo.toml'),
    '-p', 'agent-studio-runtime', '--target', target,
  ], { cwd: root, stdio: 'inherit', env: { ...process.env, CARGO_TARGET_DIR: path.join(root, 'target') } });
  const binaries = path.join(root, 'src-tauri/binaries');
  await fs.mkdir(binaries, { recursive: true });
  await fs.copyFile(
    path.join(root, 'target', target, 'release', `agent-studio-runtime${suffix}`),
    path.join(binaries, `agent-studio-runtime-${target}${suffix}`),
  );
}

for (const page of ['desktop.html', 'desktop-settings.html']) {
  await fs.access(path.join(output, page));
}
if (mode === 'copy' || mode === 'dev') {
  const destination = mode === 'dev'
    ? path.join(root, 'public/companion')
    : path.join(root, 'dist/companion');
  await fs.rm(destination, { recursive: true, force: true });
  await fs.mkdir(path.dirname(destination), { recursive: true });
  await fs.cp(output, destination, { recursive: true });
  console.log(`Agent Companion assets copied to ${path.relative(root, destination)}/`);
}
