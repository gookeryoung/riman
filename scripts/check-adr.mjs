#!/usr/bin/env node
// ADR 落地状态校验：把「已落地」从一句自我声明变成可证伪的断言。
//
// 为什么需要它：
//   规格书与 ADR 的失效方式不是「写得不准」，而是「悄悄漂掉」——
//   代码已经改了、删了、或压根没写，而落地表还停在「已落地」。
//   这种文档比没有文档更危险，因为它会让人停止核实。
//
// 校验项（任一不满足即退出 1）：
//   1. Status 只能是 Proposed / Accepted / Implemented；不出现 Superseded / Deprecated
//   2. 存在「落地状态」小节，且表头为 | 期 | 状态 | 代码落点 | 测试 | 提交 |
//   3. 「状态」只能是 未开始 / 进行中 / 已落地 / 未采用
//   4. 标「已落地」的期：代码落点里的反引号路径必须真实存在
//   5. 标「已落地」的期：「提交」列不能是「—」（必须能指到一次提交）
//   6. Status=Implemented 时不允许存在「进行中」的期
//   7. 全部期都不是「进行中」且无「未开始」时，Status 应为 Implemented（否则告警）
//   8. 存在「交接」小节，且有「当前阶段」与「下一步」
//   9. 文件名形如 NNNN-<topic>.md，编号不重复，标题里的编号与文件名一致
//
// 用法：node scripts/check-adr.mjs [--quiet]
// 退出码：0 通过 / 1 有问题 / 2 用法错误
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const quiet = process.argv.slice(2).includes("--quiet");
const adrDir = join(root, "docs/adr");
const log = (m) => {
  if (!quiet) console.log(m);
};

const VALID_STATUS = new Set(["Proposed", "Accepted", "Implemented"]);
const RETIRED_STATUS = new Set(["Superseded", "Deprecated"]);
const VALID_PHASE = new Set(["未开始", "进行中", "已落地", "未采用"]);
const SKIP = new Set(["README.md", "TEMPLATE.md"]);

const problems = [];
const warnings = [];
const fail = (f, m) => problems.push(`${f}: ${m}`);
const warn = (f, m) => warnings.push(`${f}: ${m}`);

if (!existsSync(adrDir)) {
  console.log("没有 docs/adr 目录，跳过。");
  process.exit(0);
}

const files = readdirSync(adrDir).filter((n) => n.endsWith(".md") && !SKIP.has(n));

// --- 9. 编号：格式、唯一、与标题一致
// 重号一次只会让两份 ADR 互相冒充，且引用点看不出错；这里在入口处拦住。
const byNumber = new Map();
for (const name of files) {
  const m = /^(\d{4})-.+\.md$/.exec(name);
  if (!m) {
    fail(`docs/adr/${name}`, "文件名应为 NNNN-<topic>.md（四位数字）");
    continue;
  }
  const num = m[1];
  if (byNumber.has(num)) {
    fail(`docs/adr/${name}`, `编号 ${num} 重复：${byNumber.get(num)} 与 ${name}`);
  } else {
    byNumber.set(num, name);
  }
  const title = /^#\s*ADR\s+(\d{1,4})\s*[:：]/.exec(readFileSync(join(adrDir, name), "utf8"));
  if (title && title[1].padStart(4, "0") !== num) {
    fail(`docs/adr/${name}`, `标题编号 ADR ${title[1]} 与文件名 ${num} 不一致`);
  }
}

/** 从 markdown 表格行里拆出单元格，剥掉反引号。 */
const cellsOf = (line) =>
  line.replace(/^\|/, "").replace(/\|$/, "").split("|").map((c) => c.trim().replace(/`/g, "").replace(/\*\*/g, ""));

/** 取两个标题之间的正文。 */
function section(text, heading) {
  const re = new RegExp(`^##\\s+${heading}.*$`, "m");
  const m = re.exec(text);
  if (!m) return null;
  const start = m.index + m[0].length;
  const rest = text.slice(start);
  const next = /^##\s+/m.exec(rest);
  return next ? rest.slice(0, next.index) : rest;
}

let checked = 0;

for (const name of files) {
  const rel = `docs/adr/${name}`;
  const text = readFileSync(join(adrDir, name), "utf8");

  // --- 1. Status
  const statusM = /^Status:\s*(\w+)/m.exec(text);
  if (!statusM) {
    fail(rel, "缺少 Status 行");
  } else {
    const st = statusM[1];
    if (RETIRED_STATUS.has(st)) {
      fail(rel, `Status=${st}：作废的 ADR 应直接删除，不保留`);
    } else if (!VALID_STATUS.has(st)) {
      fail(rel, `Status=${st} 不合法（只允许 Proposed / Accepted / Implemented）`);
    }
  }
  const status = statusM?.[1];

  // --- 2. 落地状态表
  const land = section(text, "落地状态");
  if (land === null) {
    fail(rel, "缺少「## 落地状态」小节");
    continue;
  }

  const rows = [];
  let sawHeader = false;
  for (const raw of land.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line.startsWith("|")) continue;
    const cells = cellsOf(line);
    if (/^-{3,}$/.test(cells[0])) continue;
    if (cells[0] === "期") {
      sawHeader = true;
      if (cells.length < 5 || cells[1] !== "状态" || cells[2] !== "代码落点"
          || cells[3] !== "测试" || cells[4] !== "提交") {
        fail(rel, "落地状态表头应为 | 期 | 状态 | 代码落点 | 测试 | 提交 |");
      }
      continue;
    }
    rows.push(cells);
  }
  if (!sawHeader) {
    fail(rel, "落地状态表缺表头（| 期 | 状态 | 代码落点 | 测试 | 提交 |）");
    continue;
  }
  if (rows.length === 0) fail(rel, "落地状态表没有任何期");

  let hasInProgress = false;
  let hasNotStarted = false;

  for (const [phase, state, code, , commit] of rows) {
    if (!VALID_PHASE.has(state)) {
      fail(rel, `${phase}: 状态「${state}」不合法（只允许 未开始 / 进行中 / 已落地 / 未采用）`);
      continue;
    }
    if (state === "进行中") hasInProgress = true;
    if (state === "未开始") hasNotStarted = true;

    if (state === "已落地") {
      checked += 1;
      // --- 4. 代码落点必须存在
      const paths = [...(code ?? "").matchAll(/([A-Za-z0-9_./-]+\.(?:json|mjs|svelte|toml|yaml|rs|md|ts|ps1|sh|yml|js))/g)]
        .map((m) => m[1])
        .filter((p) => p.includes("/"));
      if (paths.length === 0) {
        fail(rel, `${phase}: 已落地但代码落点里没有可校验的路径`);
      }
      for (const p of paths) {
        if (!existsSync(join(root, p))) fail(rel, `${phase}: 代码落点不存在 ${p}`);
      }
      // --- 5. 提交列不能是 —
      if (!commit || commit === "—" || commit === "-") {
        fail(rel, `${phase}: 已落地但「提交」列为空，应填 commit sha`);
      }
    }
  }

  // --- 6/7. Status 与期状态一致性
  if (status === "Implemented" && hasInProgress) {
    fail(rel, "Status=Implemented 但仍有「进行中」的期");
  }
  const allLandedOrDropped = rows.length > 0 && rows.every((r) => r[1] === "已落地" || r[1] === "未采用");
  if (status === "Accepted" && allLandedOrDropped) {
    warn(rel, "全部期已落地或未采用，但 Status 仍是 Accepted，考虑改为 Implemented");
  }
  if (status === "Proposed" && (rows.some((r) => r[1] === "已落地"))) {
    warn(rel, "Status=Proposed 但已有「已落地」的期");
  }

  // --- 8. 交接小节
  const hand = section(text, "交接");
  if (hand === null) {
    fail(rel, "缺少「## 交接」小节");
  } else {
    if (!/当前阶段/.test(hand)) fail(rel, "交接小节缺「当前阶段」");
    if (!/下一步/.test(hand)) fail(rel, "交接小节缺「下一步」");
  }
}

log(`ADR 落地校验: ${files.length} 份 ADR / ${checked} 个「已落地」期`);

if (warnings.length > 0 && !quiet) {
  for (const w of warnings) console.log(`[warn] ${w}`);
}
if (problems.length > 0) {
  for (const p of problems) console.log(`[fail] ${p}`);
  process.exit(1);
}
log("ADR 落地校验通过。");
process.exit(0);
