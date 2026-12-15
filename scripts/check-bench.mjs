#!/usr/bin/env node
// 基准回归检查（ADR 0009 D7）：把本次结果和 docs/benchmarks/baseline.json 比。
//
// 两条判定，分开算：
// - 超 H3 预算 → 失败。预算（2000 模组扫描 ≤ 2 s、单次排序 ≤ 300 ms）是绝对值，
//   任何平台都该判；
// - 相对基线退化超过容差（默认 20%）→ 失败。但只在「同平台」时判：不同 CPU /
//   CI 机型之间绝对值不可比，硬比会把门禁变成噪音（误报一次，之后所有人都会跳过它）。
//
// 用法：
//   node scripts/check-bench.mjs
//   node scripts/check-bench.mjs --results target/bench --baseline docs/benchmarks/baseline.json
//   node scripts/check-bench.mjs --tolerance 0.3 --force
//
// 退出码：0 通过 / 1 有指标不过 / 2 输入缺失或损坏。
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");

function usage(message) {
  if (message) console.error(message);
  console.error(
    "用法：node scripts/check-bench.mjs [--results <dir>] [--baseline <file>] [--tolerance 0.2] [--force]",
  );
  process.exit(2);
}

function parseArgs(argv) {
  const options = {
    results: join(ROOT, "target/bench"),
    baseline: join(ROOT, "docs/benchmarks/baseline.json"),
    tolerance: 0.2,
    force: false,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    switch (arg) {
      case "--results":
        options.results = resolve(argv[++index] ?? "");
        break;
      case "--baseline":
        options.baseline = resolve(argv[++index] ?? "");
        break;
      case "--tolerance": {
        const value = Number(argv[++index]);
        if (!Number.isFinite(value) || value < 0) usage("--tolerance 需要一个非负小数");
        options.tolerance = value;
        break;
      }
      case "--force":
        options.force = true;
        break;
      case "-h":
      case "--help":
        usage();
        break;
      default:
        usage(`未知参数：${arg}`);
    }
  }
  return options;
}

function readJson(path, label) {
  if (!existsSync(path)) usage(`找不到${label}：${path}`);
  try {
    return JSON.parse(readFileSync(path, "utf8"));
  } catch (error) {
    usage(`${label}不是合法 JSON（${path}）：${error.message}`);
  }
}

// 一次 `make bench` 会写多个 kind 的 JSON（sort / scan），这里合并成一个按名字索引的表。
function loadResults(dir) {
  if (!existsSync(dir)) usage(`找不到基准结果目录：${dir}（先跑 make bench）`);
  const files = readdirSync(dir).filter((name) => name.endsWith(".json"));
  if (files.length === 0) usage(`${dir} 里没有 *.json（先跑 make bench）`);
  const metrics = new Map();
  let platform = null;
  for (const file of files) {
    const result = readJson(join(dir, file), `基准结果 ${file}`);
    if (result.schema !== 1) usage(`${file} 的 schema 不是 1（当前 ${result.schema}）`);
    platform ??= result.platform;
    for (const metric of result.metrics ?? []) {
      metrics.set(metric.name, { ...metric, kind: result.kind, file });
    }
  }
  return { metrics, platform, files };
}

function loadBaseline(path) {
  const baseline = readJson(path, "基准基线");
  if (baseline.schema !== 1) usage(`基线 schema 不是 1（当前 ${baseline.schema}）`);
  const metrics = new Map();
  for (const metric of baseline.metrics ?? []) metrics.set(metric.name, metric);
  return { baseline, metrics };
}

function percent(delta) {
  const sign = delta > 0 ? "+" : "";
  return `${sign}${(delta * 100).toFixed(1)}%`;
}

const options = parseArgs(process.argv.slice(2));
const results = loadResults(options.results);
const { baseline, metrics: baseMetrics } = loadBaseline(options.baseline);

const samePlatform = results.platform === baseline.platform;
const compareRegression = samePlatform || options.force;

console.log("基准回归检查");
console.log(`  结果   ${options.results}（${results.files.length} 个文件）`);
console.log(
  `  基线   ${options.baseline}（${baseline.platform}，${baseline.recorded_at ?? "未记录日期"}）`,
);
console.log(
  `  容差   ${(options.tolerance * 100).toFixed(0)}%${compareRegression ? "" : "（本次不判）"}`,
);
if (!samePlatform) {
  console.log(
    `  注意   平台不同（基线 ${baseline.platform}，本次 ${results.platform}），`
      + "跨平台绝对值不可比：只判 H3 预算，相对退化加 --force 才判。",
  );
}

const failures = [];
const rows = [];
const seen = new Set();

for (const [name, metric] of [...results.metrics.entries()].sort(([a], [b]) => a.localeCompare(b))) {
  seen.add(name);
  const base = baseMetrics.get(name);
  const budget = metric.budget_ms ?? base?.budget_ms ?? null;
  const overBudget = budget !== null && metric.median_ms > budget;
  const delta = base && base.median_ms > 0 ? (metric.median_ms - base.median_ms) / base.median_ms : null;
  const regressed = compareRegression && delta !== null && delta > options.tolerance;

  if (overBudget) {
    failures.push(`${name} ${metric.median_ms.toFixed(2)} ms 超预算 ${budget.toFixed(0)} ms（H3）`);
  }
  if (regressed) {
    failures.push(
      `${name} 相对基线退化 ${percent(delta)}（> ${(options.tolerance * 100).toFixed(0)}%）：`
        + `${base.median_ms.toFixed(2)} → ${metric.median_ms.toFixed(2)} ms`,
    );
  }
  if (!base) {
    failures.push(`${name} 在基线里没有记录：新增指标先跑 make bench 并更新基线`);
  }

  rows.push({
    name,
    now: metric.median_ms,
    base: base?.median_ms ?? null,
    delta,
    budget,
    overBudget,
    regressed,
  });
}

// 基线里有、这次没跑到的指标：说明基准覆盖面缩了（删了 bench 或名字改了），同样算不通过。
for (const name of baseMetrics.keys()) {
  if (!seen.has(name)) failures.push(`${name} 这次没有产出：基准名字改了还是被删了？`);
}

// 中文按两格宽算，否则表头和数字列会错位（String.prototype.length 只数码点）。
function displayWidth(text) {
  let total = 0;
  for (const char of text) {
    const code = char.codePointAt(0);
    const wide = code >= 0x1100
      && (code <= 0x115f
        || (code >= 0x2e80 && code <= 0xa4cf)
        || (code >= 0xac00 && code <= 0xd7a3)
        || (code >= 0xf900 && code <= 0xfaff)
        || (code >= 0xfe30 && code <= 0xfe6f)
        || (code >= 0xff00 && code <= 0xff60)
        || (code >= 0xffe0 && code <= 0xffe6));
    total += wide ? 2 : 1;
  }
  return total;
}

function padLeft(text, target) {
  return " ".repeat(Math.max(0, target - displayWidth(text))) + text;
}

function padRight(text, target) {
  return text + " ".repeat(Math.max(0, target - displayWidth(text)));
}

const nameWidth = Math.max(...rows.map((row) => displayWidth(row.name)), 20);
console.log("");
console.log(
  `  ${padRight("指标", nameWidth)}  ${padLeft("本次", 9)}  ${padLeft("基线", 9)}  ${padLeft("变化", 8)}  预算`,
);
for (const row of rows) {
  const now = `${row.now.toFixed(2)} ms`;
  const base = row.base === null ? "—" : `${row.base.toFixed(2)} ms`;
  const delta = row.delta === null ? "—" : percent(row.delta);
  const budget = row.budget === null ? "仅记录" : row.overBudget ? "OVER" : "ok";
  console.log(
    `  ${padRight(row.name, nameWidth)}  ${padLeft(now, 9)}  ${padLeft(base, 9)}  ${padLeft(delta, 8)}  ${budget}`,
  );
}

if (failures.length > 0) {
  console.log("\n不通过：");
  for (const failure of failures) console.log(`  - ${failure}`);
  console.log("\n要么修根因，要么按 ADR 0009 D7 在评审里说明并更新基线；不要调大容差把它藏起来。");
  process.exit(1);
}

console.log("\n基准通过：预算内，且没有超过容差的退化。");