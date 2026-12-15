#!/usr/bin/env node
// 版本号单一来源（ADR 0009 P0）。
//
// 为什么需要它：
//   版本号一旦散落在 Cargo.toml、package.json、tauri.conf.json 三处，
//   发版就变成「靠人记得改全」。漏改一处的表现是「装完显示旧版本」，
//   而当时所有门禁都是绿的——这类错误没有任何自动信号。
//
// 口径：
//   VERSION 是唯一真源（一行 `X.Y.Z`），其余文件都是派生物。
//   `make version` 只读校验：任一落点与 VERSION 不一致即退出 1。
//   `make bump V=X.Y.Z` 先改 VERSION，再同步落点，最后复校。
//
// 用法：
//   node scripts/version.mjs            # 打印版本 + 校验落点
//   node scripts/version.mjs --print    # 只打印版本号（供脚本取值）
//   node scripts/version.mjs --check    # 只校验，成功时一行结论
//   node scripts/version.mjs --json     # 机器可读
//   node scripts/version.mjs bump X.Y.Z # 升版并同步落点
//
// 退出码：0 一致 / 1 有漂移或缺真源 / 2 用法错误
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/** semver 的宽松口径：允许 `-rc.1` 这类预发布后缀，不接受 `v` 前缀与构建元数据。 */
export const SEMVER_RE = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z.-]+)?$/;

/**
 * 版本落点。`kind` 决定读法与写法：
 *   cargo —— 取 `[workspace.package]`（没有则 `[package]`）里的 `version = "…"`；
 *            `version.workspace = true` 视为继承，不单独校验。
 *   json  —— 取顶层 `version` 字段。
 * 文件尚未建立时跳过（P2 之前没有 apps/desktop），不算漂移。
 */
export const SINKS = [
  { path: "Cargo.toml", kind: "cargo" },
  { path: "apps/desktop/package.json", kind: "json" },
  { path: "apps/desktop/src-tauri/tauri.conf.json", kind: "json" },
  { path: "apps/desktop/src-tauri/Cargo.toml", kind: "cargo" },
];

export function parseVersion(text) {
  const value = String(text ?? "").trim();
  if (!SEMVER_RE.test(value)) {
    throw new Error(`版本号不是 X.Y.Z（可带 -pre 后缀）：${JSON.stringify(value)}`);
  }
  return value;
}

export function readVersion(root = ROOT) {
  const file = join(root, "VERSION");
  if (!existsSync(file)) {
    throw new Error(`缺少 ${file}：版本号的唯一真源，内容应是一行 X.Y.Z`);
  }
  return parseVersion(readFileSync(file, "utf8"));
}

/** 从 Cargo.toml 文本里取版本；返回 null 表示没有可校验的 version 行。 */
export function readCargoVersion(text) {
  let section = "";
  let candidate = null;
  for (const line of text.split(/\r?\n/)) {
    const heading = /^\s*\[([^\]]+)\]\s*$/.exec(line);
    if (heading) {
      section = heading[1].trim();
      continue;
    }
    if (!candidate && section === "workspace.package") {
      const m = /^\s*version\s*=\s*"([^"]*)"/.exec(line);
      if (m) {
        candidate = { section, version: m[1] };
        continue;
      }
    }
    if (!candidate && section === "package") {
      if (/^\s*version\.workspace\s*=\s*true/.test(line)) {
        return { section, inherited: true };
      }
      const m = /^\s*version\s*=\s*"([^"]*)"/.exec(line);
      if (m) candidate = { section, version: m[1] };
    }
  }
  return candidate;
}

/** 把 Cargo.toml 里对应小节的 version 行改写为新值。 */
export function rewriteCargoVersion(text, next) {
  const lines = text.split(/\r?\n/);
  let section = "";
  for (let i = 0; i < lines.length; i += 1) {
    const heading = /^\s*\[([^\]]+)\]\s*$/.exec(lines[i]);
    if (heading) {
      section = heading[1].trim();
      continue;
    }
    if (section !== "workspace.package" && section !== "package") continue;
    const m = /^(\s*)version\s*=\s*"[^"]*"/.exec(lines[i]);
    if (m) {
      lines[i] = `${m[1]}version = "${next}"`;
      return lines.join("\n");
    }
  }
  return null;
}

/** 读取每个落点，返回 { path, state, actual }；state: ok / drift / absent / inherited / broken。 */
export function inspect(root = ROOT) {
  const expected = readVersion(root);
  const rows = [{ path: "VERSION", state: "ok", actual: expected }];

  for (const sink of SINKS) {
    const file = join(root, sink.path);
    if (!existsSync(file)) {
      rows.push({ path: sink.path, state: "absent", actual: null });
      continue;
    }
    const text = readFileSync(file, "utf8");
    if (sink.kind === "cargo") {
      const found = readCargoVersion(text);
      if (!found) {
        rows.push({ path: sink.path, state: "broken", actual: "缺少 version 行" });
      } else if (found.inherited) {
        rows.push({ path: sink.path, state: "inherited", actual: "继承 workspace" });
      } else {
        rows.push({ path: sink.path, state: found.version === expected ? "ok" : "drift", actual: found.version });
      }
      continue;
    }
    try {
      const version = JSON.parse(text).version;
      if (typeof version !== "string") throw new Error("no version");
      rows.push({ path: sink.path, state: version === expected ? "ok" : "drift", actual: version });
    } catch {
      rows.push({ path: sink.path, state: "broken", actual: "不是带 version 字段的 JSON" });
    }
  }

  return { expected, rows };
}

/** 只返回真正的漂移（absent / inherited 不算问题）。 */
export function problemsOf(rows) {
  return rows.filter((r) => r.state === "drift" || r.state === "broken");
}

/** 升版：写 VERSION，再同步所有已存在的落点。返回被改动的文件列表。 */
export function bump(root, next) {
  const value = parseVersion(next);
  const changed = [];
  writeFileSync(join(root, "VERSION"), `${value}\n`, "utf8");
  changed.push("VERSION");

  for (const sink of SINKS) {
    const file = join(root, sink.path);
    if (!existsSync(file)) continue;
    const text = readFileSync(file, "utf8");

    if (sink.kind === "cargo") {
      const rewritten = rewriteCargoVersion(text, value);
      if (rewritten === null || rewritten === text) continue;
      writeFileSync(file, rewritten, "utf8");
      changed.push(sink.path);
      continue;
    }

    const json = JSON.parse(text);
    if (json.version === value) continue;
    json.version = value;
    writeFileSync(file, `${JSON.stringify(json, null, 2)}\n`, "utf8");
    changed.push(sink.path);
  }

  return { version: value, changed };
}

// ---------------------------------------------------------------- CLI

const LABEL = {
  ok: "ok  ",
  drift: "DRIFT",
  absent: "skip",
  inherited: "继承",
  broken: "BAD ",
};

function printTable({ expected, rows }) {
  console.log(`版本 ${expected}（来源：VERSION）`);
  for (const row of rows) {
    console.log(`  ${LABEL[row.state] ?? row.state.padEnd(5)} ${row.path.padEnd(40)} ${row.actual ?? "未建立"}`);
  }
}

function usage() {
  console.error("用法：node scripts/version.mjs [--print|--check|--json] | bump X.Y.Z");
}

function main(argv) {
  const args = argv.slice(2);
  const command = args.find((a) => !a.startsWith("-")) ?? "";

  if (args.includes("-h") || args.includes("--help")) {
    usage();
    return 0;
  }

  if (command === "bump") {
    const next = args[args.indexOf("bump") + 1] ?? process.env.V ?? "";
    if (!next) {
      usage();
      return 2;
    }
    const { version, changed } = bump(ROOT, next);
    console.log(`版本 → ${version}`);
    for (const file of changed) console.log(`  改写 ${file}`);
    const report = inspect();
    printTable(report);
    const problems = problemsOf(report.rows);
    if (problems.length > 0) {
      console.error(`\n升版后仍有 ${problems.length} 处不一致。`);
      return 1;
    }
    console.log("\n版本落点一致。");
    return 0;
  }

  let report;
  try {
    report = inspect(ROOT);
  } catch (error) {
    console.error(`[fail] ${error.message}`);
    return 1;
  }

  if (args.includes("--print")) {
    console.log(report.expected);
    return 0;
  }

  if (args.includes("--json")) {
    console.log(JSON.stringify(report, null, 2));
    return problemsOf(report.rows).length > 0 ? 1 : 0;
  }

  if (!args.includes("--check")) printTable(report);

  const problems = problemsOf(report.rows);
  if (problems.length > 0) {
    for (const p of problems) {
      console.error(`[fail] ${p.path} 是 ${p.actual}，VERSION 是 ${report.expected}`);
    }
    console.error("\n版本号必须只有一处真源：改 VERSION，再按上面清单同步。");
    return 1;
  }

  if (args.includes("--check")) console.log(`版本一致：${report.expected}`);
  else console.log("\n版本落点一致。");
  return 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exit(main(process.argv));
}