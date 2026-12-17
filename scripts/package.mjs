#!/usr/bin/env node
// Windows / Linux 两平台打包脚本（ADR 0009 P0 / D1 交付矩阵 / D2 体积预算）。
//
// 为什么把「打包」从文档搬进脚本：
//   交付矩阵写「Windows 出 NSIS + 便携 zip、Linux 出 AppImage + deb」，
//   如果只写在文档里，每次发版都要靠人记得两个平台各跑什么命令、产物叫什么名字。
//   名字一变，用户升级脚本和下载页链接就一起坏。
//
// 口径：
//   平台与产物名由 planFor() 唯一决定，CI 用 `--dry-run` 就能校验两平台计划；
//   真实构建时按计划调 `tauri build`，把产物归集到 dist/ 并核对 H1 体积预算。
//   版本来自 VERSION（见 scripts/version.mjs），构建前先校验落点一致。
//
// 用法：
//   node scripts/package.mjs --dry-run                 # 只打印计划（无需 apps/desktop）
//   node scripts/package.mjs                           # 当前平台真实打包
//   node scripts/package.mjs --os linux --arch arm64   # 指定目标（仅计划用途）
//   node scripts/package.mjs --out dist --dry-run
//
// 退出码：0 成功 / 1 构建失败、产物缺失或超预算 / 2 用法错误
import {
  closeSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  readdirSync,
  readSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { homedir, tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { spawnSync } from "node:child_process";
import { pathToFileURL } from "node:url";
import { ROOT, inspect, problemsOf } from "./version.mjs";

/** H1：安装包体积上限（MB）。未列出的产物只记录体积，不设门槛。 */
export const BUDGET_MB = { nsis: 25, appimage: 35 };

/** Node 的 process.platform 与本仓的交付平台名不是一一对应，只在此处翻译。 */
const OS_ALIAS = { win32: "windows", linux: "linux" };

/**
 * 交付矩阵的唯一实现：目标平台 + 架构 + 版本 → 打包命令与产物清单。
 * 产物名格式 `RimSort-<version>-<os>-<arch>[-setup].<ext>`，改这里等于改下载页契约。
 */
export function planFor({ os, arch, version }) {
  if (!["windows", "linux"].includes(os)) {
    throw new Error(`不支持的平台：${os}（只支持 windows / linux）`);
  }
  if (!["x64", "arm64"].includes(arch)) {
    throw new Error(`不支持的架构：${arch}（只支持 x64 / arm64）`);
  }
  const base = `RimSort-${version}-${os}-${arch}`;

  if (os === "windows") {
    return {
      os,
      arch,
      bundles: ["nsis"],
      artifacts: [
        { kind: "nsis", bundleDir: "nsis", ext: ".exe", name: `${base}-setup.exe`, budgetMb: BUDGET_MB.nsis },
        // 便携版不是 tauri 的 bundle，由本脚本从 target/release 打 zip。
        { kind: "portable", bundleDir: null, ext: ".zip", name: `${base}-portable.zip`, budgetMb: null },
      ],
    };
  }

  if (os === "linux") {
    return {
      os,
      arch,
      bundles: ["appimage", "deb"],
      artifacts: [
        { kind: "appimage", bundleDir: "appimage", ext: ".AppImage", name: `${base}.AppImage`, budgetMb: BUDGET_MB.appimage },
        { kind: "deb", bundleDir: "deb", ext: ".deb", name: `${base}.deb`, budgetMb: null },
      ],
    };
  }

  throw new Error(`不支持的平台：${os}（只支持 windows / linux）`);
}

export function currentTarget(platform = process.platform, cpu = process.arch) {
  const os = OS_ALIAS[platform];
  if (!os) throw new Error(`当前平台 ${platform} 不在交付矩阵内`);
  if (cpu !== "x64" && cpu !== "arm64") throw new Error(`当前架构 ${cpu} 不在交付矩阵内`);
  return { os, arch: cpu };
}

/** 体积换算统一用 MiB，比按 1000 进制更严；超预算宁可早报警。 */
export function megabytes(bytes) {
  return bytes / 1024 / 1024;
}

export function budgetVerdict(bytes, budgetMb) {
  const mb = megabytes(bytes);
  return { mb, over: typeof budgetMb === "number" && mb > budgetMb };
}

export function formatMb(mb) {
  return `${mb.toFixed(1)} MB`;
}

/** 终端表格按显示宽度对齐：中文占两列，直接 padEnd 会让列歪掉。 */
const WIDE = /[\u1100-\u115F\u2E80-\uA4CF\uAC00-\uD7A3\uF900-\uFAFF\uFE30-\uFE6F\uFF00-\uFF60\uFFE0-\uFFE6]/;

export function padDisplay(text, width) {
  let used = 0;
  for (const ch of text) used += WIDE.test(ch) ? 2 : 1;
  return text + " ".repeat(Math.max(0, width - used));
}

/** 打包命令：优先走 package.json 的 tauri 脚本，其次本地已安装的 CLI。 */
export function buildCommand(pkg) {
  if (pkg?.scripts?.tauri) return { cmd: "npm", args: ["run", "tauri", "build", "--"] };
  const hasCli = Object.keys(pkg?.devDependencies ?? {}).includes("@tauri-apps/cli");
  if (hasCli) return { cmd: "npx", args: ["--no-install", "tauri", "build"] };
  return null;
}

function readJson(file) {
  return JSON.parse(readFileSync(file, "utf8"));
}

function newestWithExt(dir, ext) {
  if (!existsSync(dir)) return null;
  const hits = readdirSync(dir)
    .filter((n) => n.endsWith(ext))
    .map((n) => join(dir, n))
    .filter((p) => statSync(p).isFile())
    .sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs);
  return hits[0] ?? null;
}

/**
 * Windows 上 npm / npx 是 .cmd，Node 18.20 起不经 shell 直接 spawn 会失败；
 * 其余命令（powershell 的参数里带空格与引号）必须原样传参，不能被 shell 再拼一次。
 */
function run(cmd, args, cwd, { shell = cmd === "npm" || cmd === "npx" } = {}) {
  const printable = [cmd, ...args].join(" ");
  console.log(`\n$ ${printable}`);
  const result = spawnSync(cmd, args, { cwd, stdio: "inherit", shell });
  if (result.status !== 0) {
    throw new Error(`命令失败（退出码 ${result.status ?? "?"}）：${printable}`);
  }
}

function printPlan(plan, outDir) {
  console.log(`打包计划：${plan.os} / ${plan.arch}`);
  console.log(`  bundler  ${plan.bundles.join("、")}`);
  console.log(`  输出目录 ${outDir}`);
  for (const a of plan.artifacts) {
    const budget = typeof a.budgetMb === "number" ? `≤ ${a.budgetMb} MB` : "仅记录体积";
    const from = a.bundleDir ? `bundle/${a.bundleDir}/*${a.ext}` : "target/release → zip（README + LICENSE）";
    console.log(`  ${padDisplay(a.name, 48)} ${padDisplay(budget, 12)} ← ${from}`);
  }
}

/**
 * 产物目录不能写死成 `target/`：本仓把 CARGO_TARGET_DIR 指到了工作区外（见 `.cargo/config.toml`），
 * 写死会让「构建成功但脚本找不到包」。问 cargo 要真实路径，顺带兼容 CI 的自定义缓存目录。
 */
let cachedMetadata = null;

function tauriMetadata() {
  if (cachedMetadata) return cachedMetadata;
  const manifest = join(ROOT, "apps/desktop/src-tauri/Cargo.toml");
  const result = spawnSync(
    "cargo",
    ["metadata", "--no-deps", "--format-version", "1", "--manifest-path", manifest],
    { cwd: ROOT, encoding: "utf8", shell: process.platform === "win32" },
  );
  if (result.status !== 0 || !result.stdout) {
    throw new Error(`cargo metadata 失败：${(result.stderr || "").trim() || "无输出"}`);
  }
  cachedMetadata = JSON.parse(result.stdout);
  return cachedMetadata;
}

function tauriTargetDir() {
  return tauriMetadata().target_directory;
}

function tauriReleaseDir() {
  return join(tauriTargetDir(), "release");
}

/**
 * 桌面壳的 bin 名（来自 cargo metadata，`--no-deps` 只剩桌面壳自己）。
 *
 * 不能拿 productName 猜 exe 名：Windows 文件系统大小写不敏感，productName 是 `RimSort`，
 * 而同一 target 目录里还有 CLI 的 `rimsort.exe`——`existsSync("RimSort.exe")` 会命中它，
 * 便携 zip 于是把命令行程序当成桌面壳打了进去（0.1.0 实测 zip 里的 RimSort.exe 只有 3.6 MB）。
 */
export function desktopBinNames(meta) {
  const pkg = meta?.packages?.[0];
  return (pkg?.targets ?? [])
    .filter((target) => Array.isArray(target.kind) && target.kind.includes("bin"))
    .map((target) => target.name);
}

/**
 * 便携包里除 exe 之外必须带的随包文本。许可从仓库根拷，不在 packaging/ 留副本，
 * 避免两处 GPL 正文漂移；说明进 zip 后必须叫 README.txt（用户第一眼找的名字）。
 */
export function portablePlan() {
  return [
    { from: "packaging/windows/portable/README.txt", to: "README.txt" },
    { from: "LICENSE.md", to: "LICENSE.txt" },
  ];
}

function makePortableZip(artifact, outFile) {
  const release = tauriReleaseDir();
  const binNames = desktopBinNames(tauriMetadata());
  const exe = binNames
    .map((name) => join(release, process.platform === "win32" ? `${name}.exe` : name))
    .find((candidate) => existsSync(candidate));
  if (!exe) {
    throw new Error(
      `找不到桌面壳 exe（${release}）：期望 ${binNames.join(" / ") || "（cargo metadata 里没有 bin target）"}——先确认 tauri build 成功`,
    );
  }

  // 先拼 staging 目录再整目录压缩：直接压多个绝对路径会把目录层级带进 zip。
  const staging = join(ROOT, "target/portable-staging");
  rmSync(staging, { recursive: true, force: true });
  mkdirSync(staging, { recursive: true });
  cpSync(exe, join(staging, exe.split(/[\\/]/).pop()));

  for (const extra of ["resources", "WebView2Loader.dll", "steam_api64.dll"]) {
    const p = join(release, extra);
    if (existsSync(p)) cpSync(p, join(staging, extra), { recursive: true });
  }
  for (const item of portablePlan()) {
    const source = join(ROOT, item.from);
    if (!existsSync(source)) throw new Error(`便携包缺少随包文件：${item.from}`);
    cpSync(source, join(staging, item.to));
  }

  run("powershell", [
    "-NoProfile",
    "-Command",
    `Compress-Archive -Path '${staging.replace(/'/g, "''")}\\*' -DestinationPath '${outFile.replace(/'/g, "''")}' -Force`,
  ], ROOT);
  return artifact;
}

/**
 * Linux 产物口径（ADR 0009 D2 / H1，docs/development.md §1）：Linux 依赖系统 WebKitGTK，
 * 安装包不随包携带 WebKitGTK、JavaScriptCore 与 ICU。Tauri 的 linuxdeploy 默认会把它们
 * 一起打进 AppDir（0.1.0 实测 82.52 MiB，超出 35 MB 预算），重打前按文件名剔除。
 */
export function shouldTrimAppImageEntry(relativePath) {
  const parts = relativePath.split(/[\\/]+/).filter(Boolean);
  const base = parts[parts.length - 1] ?? "";
  if (parts.includes("webkit2gtk-4.1")) return true;
  if (/^(libwebkit2gtk-4\.1|libjavascriptcoregtk-4\.1)\.so(\.|$)/.test(base)) return true;
  if (/^libicu[a-z0-9]*\.so(\.|$)/.test(base)) return true;
  if (/^(WebKit2|WebKit2WebExtension|JavaScriptCore)-4\.1\.typelib$/.test(base)) return true;
  return false;
}

function collectTrimmable(dir, prefix, hits) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
    if (shouldTrimAppImageEntry(rel)) {
      hits.push(rel);
      continue;
    }
    if (entry.isDirectory()) collectTrimmable(full, rel, hits);
  }
}

/** 就地从 AppDir 删除应交给系统提供的库与 typelib，返回被删除的相对路径。 */
export function trimAppImageDir(appDir) {
  const hits = [];
  collectTrimmable(appDir, "", hits);
  for (const rel of hits) rmSync(join(appDir, ...rel.split("/")), { recursive: true, force: true });
  return hits;
}

/** 解包 Tauri 产出的 AppImage 到临时 AppDir（不依赖 FUSE，也不需要 Tauri 保留中间目录）。 */
function extractAppImage(appImage) {
  const workDir = mkdtempSync(join(tmpdir(), "rimsort-appimage-"));
  const result = spawnSync(appImage, ["--appimage-extract"], { cwd: workDir, encoding: "utf8" });
  if (result.status !== 0 || !existsSync(join(workDir, "squashfs-root"))) {
    rmSync(workDir, { recursive: true, force: true });
    const detail = (result.stderr || "").trim().split("\n").slice(-3).join(" ");
    throw new Error(`解包 AppImage 失败（退出码 ${result.status ?? "?"}）：${detail || "未生成 squashfs-root"}`);
  }
  return {
    appDir: join(workDir, "squashfs-root"),
    cleanup: () => rmSync(workDir, { recursive: true, force: true }),
  };
}

function executableOnPath(name) {
  for (const dir of (process.env.PATH ?? "").split(delimiter)) {
    if (!dir) continue;
    const candidate = join(dir, name);
    if (existsSync(candidate)) return candidate;
  }
  return null;
}

/**
 * 找 appimagetool：优先环境变量与 PATH；否则从 Tauri 缓存的 linuxdeploy AppImage 里解出
 * 自带的 appimagetool（与 Tauri 自己打包用的是同一个，不额外下载工具）。
 *
 * Tauri 2.13 的缓存布局：`~/.cache/tauri/linuxdeploy-<commit>-<arch>/linuxdeploy-<commit>-<arch>.AppImage`；
 * 旧版/手工预置的 `~/.cache/tauri/linuxdeploy*.AppImage` 也兼容，取最新修改的一份。
 */
function cachedAppImagesMatching(tauriCache, pattern) {
  if (!existsSync(tauriCache)) return [];
  const hits = [];
  for (const entry of readdirSync(tauriCache, { withFileTypes: true })) {
    const full = join(tauriCache, entry.name);
    if (entry.isFile() && pattern.test(entry.name)) {
      hits.push(full);
    } else if (entry.isDirectory() && entry.name.startsWith("linuxdeploy")) {
      for (const child of readdirSync(full)) {
        if (pattern.test(child)) hits.push(join(full, child));
      }
    }
  }
  return hits.sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs);
}

function extractToolAppImage(appImage) {
  const workDir = mkdtempSync(join(tmpdir(), "rimsort-appimagetool-"));
  const result = spawnSync(appImage, ["--appimage-extract"], { cwd: workDir, encoding: "utf8" });
  if (result.status !== 0 || !existsSync(join(workDir, "squashfs-root"))) {
    rmSync(workDir, { recursive: true, force: true });
    return null;
  }
  return { workDir, root: join(workDir, "squashfs-root") };
}

/**
 * 找 appimagetool：优先环境变量与 PATH；否则从 Tauri 缓存的工具 AppImage 里解出。
 *
 * 首选 `linuxdeploy-plugin-appimage`：它自带 appimagetool 及其依赖的
 * desktop-file-validate / mksquashfs（`appimagetool-prefix/usr/bin`，需挂到 PATH）。
 * 回退到 linuxdeploy AppImage 自带的 appimagetool（此时构建机需要系统提供
 * desktop-file-validate / mksquashfs，GitHub ubuntu runner 与 release.yml 已装）。
 *
 * Tauri 2.13 的缓存布局：`~/.cache/tauri/linuxdeploy-<commit>-<arch>/linuxdeploy-<commit>-<arch>.AppImage`
 * 与 `~/.cache/tauri/linuxdeploy-plugin-appimage-<arch>/linuxdeploy-plugin-appimage.AppImage`；
 * 也兼容旧版 / 手工预置的 `~/.cache/tauri/linuxdeploy*.AppImage`。
 */
function resolveAppImageTool() {
  const explicit = process.env.APPIMAGETOOL;
  if (explicit) {
    if (!existsSync(explicit)) throw new Error(`APPIMAGETOOL 指向的文件不存在：${explicit}`);
    return { tool: explicit, pathPrefix: null, cleanup: () => {} };
  }
  const onPath = executableOnPath("appimagetool");
  if (onPath) return { tool: onPath, pathPrefix: null, cleanup: () => {} };

  const cacheRoot = process.env.XDG_CACHE_HOME || join(homedir(), ".cache");
  const tauriCache = join(cacheRoot, "tauri");

  const plugin = cachedAppImagesMatching(tauriCache, /^linuxdeploy-plugin-appimage.*\.AppImage$/)[0];
  if (plugin) {
    const extracted = extractToolAppImage(plugin);
    if (extracted) {
      const prefixBin = join(extracted.root, "appimagetool-prefix/usr/bin");
      const tool = [
        join(prefixBin, "appimagetool"),
        join(extracted.root, "usr/bin/appimagetool"),
      ].find(existsSync);
      if (tool) {
        return {
          tool,
          pathPrefix: existsSync(join(prefixBin, "desktop-file-validate")) ? prefixBin : null,
          cleanup: () => rmSync(extracted.workDir, { recursive: true, force: true }),
        };
      }
      rmSync(extracted.workDir, { recursive: true, force: true });
    }
  }

  const linuxdeploy = cachedAppImagesMatching(tauriCache, /^linuxdeploy-(?!plugin).*\.AppImage$/)[0];
  if (!linuxdeploy) {
    throw new Error(
      `找不到 appimagetool：${tauriCache} 下没有 linuxdeploy*.AppImage（先让 Tauri 完成一次 appimage 打包，或设置 APPIMAGETOOL）`,
    );
  }
  const extracted = extractToolAppImage(linuxdeploy);
  const prefixBin = extracted ? join(extracted.root, "plugins/linuxdeploy-plugin-appimage/appimagetool-prefix/usr/bin") : null;
  const tool = extracted
    ? [
      prefixBin && join(prefixBin, "appimagetool"),
      join(extracted.root, "plugins/linuxdeploy-plugin-appimage/usr/bin/appimagetool"),
    ].filter(Boolean).find(existsSync)
    : null;
  if (!tool) {
    if (extracted) rmSync(extracted.workDir, { recursive: true, force: true });
    throw new Error("linuxdeploy AppImage 里找不到 appimagetool：确认 Tauri 缓存未被清理，或设置 APPIMAGETOOL");
  }
  return {
    tool,
    pathPrefix: prefixBin && existsSync(join(prefixBin, "desktop-file-validate")) ? prefixBin : null,
    cleanup: () => rmSync(extracted.workDir, { recursive: true, force: true }),
  };
}

/**
 * 重打时显式复用原 AppImage 的 runtime 段（`--appimage-offset` 是 runtime 字节数）：
 * 不传 `--runtime-file` 时 appimagetool 会去 GitHub 现下 runtime，离线构建会卡住失败。
 */
function extractAppImageRuntime(appImage, dir) {
  const result = spawnSync(appImage, ["--appimage-offset"], { encoding: "utf8" });
  const offset = Number.parseInt((result.stdout ?? "").trim(), 10);
  if (result.status !== 0 || !Number.isInteger(offset) || offset <= 0) {
    const detail = (result.stderr || "").trim();
    throw new Error(`无法读取 AppImage runtime 偏移（${appImage}）：${detail || "无输出"}`);
  }
  const buffer = Buffer.alloc(offset);
  const fd = openSync(appImage, "r");
  try {
    readSync(fd, buffer, 0, offset, 0);
  } finally {
    closeSync(fd);
  }
  const runtimeFile = join(dir, "runtime");
  writeFileSync(runtimeFile, buffer);
  return runtimeFile;
}

function repackAppImage(appDir, outFile, arch, runtimeFile) {
  const { tool, pathPrefix, cleanup } = resolveAppImageTool();
  try {
    const archName = arch === "x64" ? "x86_64" : arch === "arm64" ? "aarch64" : arch;
    const args = [...(runtimeFile ? ["--runtime-file", runtimeFile] : []), appDir, outFile];
    console.log(`\n$ ${tool} ${args.join(" ")}`);
    const env = { ...process.env, ARCH: archName, NO_STRIP: "1" };
    if (pathPrefix) env.PATH = `${pathPrefix}${delimiter}${process.env.PATH ?? ""}`;
    const result = spawnSync(tool, args, { cwd: ROOT, stdio: "inherit", env });
    if (result.status !== 0) throw new Error(`appimagetool 重打失败（退出码 ${result.status ?? "?"}）`);
  } finally {
    cleanup();
  }
}

/** 把 Tauri 产出的 AppImage 裁剪掉随包 WebKitGTK / JavaScriptCore / ICU 后重打到 outFile。 */
function trimAndRepackAppImage(source, outFile, arch) {
  const { appDir, cleanup } = extractAppImage(source);
  try {
    const trimmed = trimAppImageDir(appDir);
    if (trimmed.length === 0) {
      // 布局变化或 Tauri 以后默认不再随包 WebKitGTK：保留原产物，交给 H1 体积判定。
      console.log("\nAppImage 未包含随包 WebKitGTK / JavaScriptCore / ICU，直接使用 Tauri 产物。");
      cpSync(source, outFile);
      return;
    }
    console.log(`\nAppImage 裁剪：移除 ${trimmed.length} 项随包系统库（Linux 依赖系统 WebKitGTK）`);
    // 解包出来的 AppDir 保留包内目录模式（本地 umask 077 时是 0700），appimagetool
    // 会以「其他用户不可读」拒绝打包；按它的建议统一补成 a+rX。
    const chmod = spawnSync("chmod", ["-R", "a+rX", appDir], { encoding: "utf8" });
    if (chmod.status !== 0) {
      throw new Error(`修正 AppDir 权限失败：${(chmod.stderr || "").trim() || "无输出"}`);
    }
    const runtimeFile = extractAppImageRuntime(source, dirname(appDir));
    repackAppImage(appDir, outFile, arch, runtimeFile);
  } finally {
    cleanup();
  }
}

function collect(plan, outDir) {
  const results = [];
  for (const artifact of plan.artifacts) {
    const target = join(outDir, artifact.name);
    if (artifact.kind === "portable") {
      makePortableZip(artifact, target);
    } else {
      const source = newestWithExt(join(tauriReleaseDir(), "bundle", artifact.bundleDir), artifact.ext);
      if (!source) throw new Error(`tauri 没有产出 ${artifact.kind} 包（找 ${artifact.ext}）：检查 --bundles 与构建日志`);
      if (artifact.kind === "appimage") {
        trimAndRepackAppImage(source, target, plan.arch);
      } else {
        cpSync(source, target);
      }
    }
    const { mb, over } = budgetVerdict(statSync(target).size, artifact.budgetMb);
    results.push({ name: artifact.name, mb, budgetMb: artifact.budgetMb, over });
  }
  return results;
}

function printSummary(results) {
  console.log("\n产物");
  let failed = false;
  for (const r of results) {
    const budget = typeof r.budgetMb === "number" ? `/ ≤ ${r.budgetMb} MB` : "/ 仅记录";
    const verdict = r.over ? "OVER" : "ok  ";
    if (r.over) failed = true;
    console.log(`  ${verdict} ${padDisplay(r.name, 46)} ${formatMb(r.mb).padStart(9)} ${budget}`);
  }
  if (failed) console.error("\n有产物超出 H1 体积预算：先减依赖或按 ADR 0009 调整预算，不要直接发版。");
  return failed;
}

function parseArgs(argv) {
  const opts = { dryRun: false, out: "dist", os: null, arch: null };
  for (let i = 0; i < argv.length; i += 1) {
    const a = argv[i];
    if (a === "--dry-run") opts.dryRun = true;
    else if (a === "--out") opts.out = argv[++i];
    else if (a === "--os") opts.os = argv[++i];
    else if (a === "--arch") opts.arch = argv[++i];
    else if (a === "-h" || a === "--help") opts.help = true;
    else throw new Error(`未知参数：${a}`);
  }
  return opts;
}

function main(argv) {
  let opts;
  try {
    opts = parseArgs(argv);
  } catch (error) {
    console.error(error.message);
    return 2;
  }
  if (opts.help) {
    console.log("用法：node scripts/package.mjs [--dry-run] [--os windows|linux] [--arch x64|arm64] [--out dist]");
    return 0;
  }

  let plan;
  try {
    const report = inspect(ROOT);
    const problems = problemsOf(report.rows);
    if (problems.length > 0) {
      for (const p of problems) console.error(`[fail] ${p.path} 是 ${p.actual}，VERSION 是 ${report.expected}`);
      console.error("版本落点不一致：先 make version 对齐，再打包（否则用户装完看到旧版本号）。");
      return 1;
    }
    const target = opts.os || opts.arch
      ? { os: opts.os ?? currentTarget().os, arch: opts.arch ?? currentTarget().arch }
      : currentTarget();
    plan = planFor({ ...target, version: report.expected });
  } catch (error) {
    console.error(`[fail] ${error.message}`);
    return 1;
  }

  const outDir = join(ROOT, opts.out);
  printPlan(plan, opts.out);

  if (opts.dryRun) {
    console.log("\n--dry-run：只校验计划，不构建。");
    return 0;
  }

  try {
    const appDir = join(ROOT, "apps/desktop");
    const pkgFile = join(appDir, "package.json");
    if (!existsSync(pkgFile)) {
      throw new Error("apps/desktop 尚未建立：桌面壳属于 S0005 的 P2，先落壳再打包");
    }
    if (!existsSync(join(appDir, "src-tauri"))) {
      throw new Error("apps/desktop/src-tauri 尚未建立：Tauri 壳未接入，无法产出安装包");
    }
    const pkg = readJson(pkgFile);
    const build = buildCommand(pkg);
    if (!build) throw new Error("apps/desktop/package.json 没有 tauri 脚本或 @tauri-apps/cli 依赖");

    if (!existsSync(join(appDir, "node_modules"))) run("npm", ["ci"], appDir);
    run(build.cmd, [...build.args, "--bundles", plan.bundles.join(",")], appDir);

    mkdirSync(outDir, { recursive: true });
    const results = collect(plan, outDir);
    const failed = printSummary(results);
    return failed ? 1 : 0;
  } catch (error) {
    console.error(`\n[fail] ${error.message}`);
    return 1;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exit(main(process.argv.slice(2)));
}