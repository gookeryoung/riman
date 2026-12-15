#!/usr/bin/env node
// 文档门禁：只做「可机械判定」的那几件事，**只报不改**（不提供 --fix）。
//
// 为什么不做 --fix：自动改写会让文档漂移变成「门禁帮我改的」，
// 改动来源消失后没人再对内容负责。报给人 / agent 显式处理。
//
// 规则（任一不满足即退出 1）：
//   link   —— 相对链接指向的文件必须存在
//   anchor —— `file.md#小节` 的锚点必须在该文件里真的存在
//   table  —— 表格每行列数必须与表头一致（AGENTS / CONSTRAINTS 全靠表格承载，
//             列数错位是最难肉眼发现、后果最直接的一类错误）
//   ref    —— 正文里的 `H<n>` / `ADR NNNN` 引用必须能在台账 / ADR 目录里找到
//   size   —— 单文件体积上限
//
// 只读放行：docs/releases/**（历史快照）、docs/benchmarks/** 不参与 link / ref 判定。
//
// 用法：node scripts/check-docs.mjs [--quiet]
// 退出码：0 通过 / 1 有问题 / 2 用法错误
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const quiet = process.argv.slice(2).includes("--quiet");
const log = (msg) => {
  if (!quiet) console.log(msg);
};

/** 校验范围：README + docs 下的全部 Markdown（node_modules / 构建产物天然在 docs 外）。 */
const MAX_BYTES = {
  default: 32 * 1024,
  "AGENTS.md": 12 * 1024,
  "docs/CONSTRAINTS.md": 16 * 1024,
};

/** 体积判定只对「人会整读」的文档生效；ADR 与需求卡按单份上限。 */
const SKIP_REF = [
  /^docs\/releases\//,
  /^docs\/benchmarks\//,
  /^apps\//,
  /^node_modules\//,
];

const problems = [];
const fail = (file, rule, msg) => problems.push(`${file}  [${rule}] ${msg}`);

// ---------------------------------------------------------------- 收集文件

function walk(dir, out = []) {
  if (!existsSync(dir)) return out;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === "node_modules" || entry.name.startsWith(".")) continue;
    const abs = join(dir, entry.name);
    if (entry.isDirectory()) walk(abs, out);
    else if (entry.name.endsWith(".md")) out.push(abs);
  }
  return out;
}

const targets = [
  join(root, "README.md"),
  ...walk(join(root, "docs")),
  join(root, "AGENTS.md"),
].filter((p) => existsSync(p));

// ---------------------------------------------------------------- 解析已有资产

/** 台账里定义的 H 编号。 */
const constraintIds = new Set();
const ledger = join(root, "docs/CONSTRAINTS.md");
if (existsSync(ledger)) {
  for (const m of readFileSync(ledger, "utf8").matchAll(/^\|\s*(H\d+)\s*\|/gm)) {
    constraintIds.add(m[1]);
  }
}

/** 已存在的 ADR 编号（缺失时 ref 规则自动跳过，便于渐进落地）。 */
const adrDir = join(root, "docs/adr");
const adrIds = new Set();
if (existsSync(adrDir)) {
  for (const name of readdirSync(adrDir)) {
    const m = /^(\d{4})-/.exec(name);
    if (m) adrIds.add(m[1]);
  }
}

/** 已存在的规格书编号（S0001 起）。同 ADR，编号是引用主键。 */
const specDir = join(root, "docs/specs");
const specIds = new Set();
if (existsSync(specDir)) {
  for (const name of readdirSync(specDir)) {
    const m = /^(\d{4})-[a-z0-9-]+\.md$/.exec(name);
    if (m) specIds.add(m[1]);
  }
}

// ---------------------------------------------------------------- 逐文件校验

/** 去掉围栏代码块，避免把代码里的 | 和 [ ] 当成表格 / 链接。 */
function stripFences(text) {
  const lines = text.split(/\r?\n/);
  const out = [];
  let inFence = false;
  for (const line of lines) {
    if (/^\s*(```|~~~)/.test(line)) {
      inFence = !inFence;
      out.push("");
      continue;
    }
    out.push(inFence ? "" : line);
  }
  return out;
}

/** 收集标题，生成锚点候选（GitHub 风格：小写、去标点、空格转连字符）。 */
function anchorsOf(text) {
  const set = new Set();
  for (const line of text.split(/\r?\n/)) {
    const m = /^#{1,6}\s+(.*)$/.exec(line);
    if (!m) continue;
    const slug = m[1]
      .trim()
      .toLowerCase()
      .replace(/`/g, "")
      .replace(/[^\p{L}\p{N}\s-]/gu, "")
      .replace(/\s+/g, "-");
    set.add(slug);
  }
  return set;
}

const anchorCache = new Map();
function anchorsFor(abs) {
  if (!anchorCache.has(abs)) {
    anchorCache.set(abs, existsSync(abs) ? anchorsOf(readFileSync(abs, "utf8")) : new Set());
  }
  return anchorCache.get(abs);
}

for (const abs of targets) {
  const rel = relative(root, abs).replace(/\\/g, "/");
  const text = readFileSync(abs, "utf8");
  const bytes = Buffer.byteLength(text, "utf8");
  const lines = stripFences(text);

  const skipRef = SKIP_REF.some((re) => re.test(rel));

  // --- size
  const limit = MAX_BYTES[rel] ?? MAX_BYTES.default;
  if (bytes > limit) {
    fail(
      rel,
      "size",
      `${(bytes / 1024).toFixed(1)} KB 超过上限 ${(limit / 1024).toFixed(0)} KB——先拆文件，再谈放宽上限`,
    );
  }

  // --- table：每行列数必须与表头一致
  let headerCells = null;
  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i].trim();
    if (!line.startsWith("|")) {
      headerCells = null;
      continue;
    }
    const cells = line.replace(/^\|/, "").replace(/\|$/, "").split("|").length;
    if (headerCells === null) {
      headerCells = cells;
      continue;
    }
    if (cells !== headerCells) {
      fail(rel, "table", `第 ${i + 1} 行有 ${cells} 列，表头是 ${headerCells} 列`);
    }
  }

  if (skipRef) continue;

  // --- link / anchor
  for (const m of text.matchAll(/\[[^\]]*\]\(([^)\s]+)\)/g)) {
    const target = m[1];
    if (/^(https?:|mailto:|#|\/)/.test(target)) continue;
    if (target.startsWith("<")) continue;
    const [pathPart, anchor] = target.split("#");
    const absTarget = pathPart ? resolve(dirname(abs), pathPart) : abs;
    if (pathPart && !existsSync(absTarget)) {
      fail(rel, "link", `链接目标不存在：${target}`);
      continue;
    }
    if (anchor && absTarget.endsWith(".md") && existsSync(absTarget)) {
      const anchors = anchorsFor(absTarget);
      if (anchors.size > 0 && !anchors.has(anchor.toLowerCase())) {
        fail(rel, "anchor", `锚点不存在：${target}`);
      }
    }
  }

  // --- ref：H# 与 ADR NNNN 的悬空引用
  if (constraintIds.size > 0) {
    for (const m of text.matchAll(/\bH(\d+)\b/g)) {
      const id = `H${m[1]}`;
      if (!constraintIds.has(id)) {
        fail(rel, "ref", `引用了台账里不存在的约束 ${id}`);
      }
    }
  }
  if (adrIds.size > 0) {
    for (const m of text.matchAll(/\bADR\s*(\d{4})\b/g)) {
      if (!adrIds.has(m[1])) {
        fail(rel, "ref", `引用了不存在的 ADR ${m[1]}`);
      }
    }
  }
  if (specIds.size > 0) {
    for (const m of text.matchAll(/\bS(\d{4})\b/g)) {
      if (!specIds.has(m[1])) {
        fail(rel, "ref", `引用了不存在的规格书 S${m[1]}`);
      }
    }
  }
}

// ---------------------------------------------------------------- 规格书自身

// 每份规格书必须有「规格编号」行，且与该文件名的编号一致。
// 编号是引用主键，两者不一致时所有 `Sxxxx` 引用都会指向错的文件。
if (existsSync(specDir)) {
  for (const name of readdirSync(specDir)) {
    const m = /^(\d{4})-[a-z0-9-]+\.md$/.exec(name);
    if (!m) continue;
    const rel = `docs/specs/${name}`;
    const text = readFileSync(join(specDir, name), "utf8");
    const declared = /规格编号：S(\d{4})/.exec(text);
    if (!declared) {
      fail(rel, "spec", `缺少「规格编号：S${m[1]}」行`);
    } else if (declared[1] !== m[1]) {
      fail(rel, "spec", `文件名编号 ${m[1]} 与正文规格编号 S${declared[1]} 不一致`);
    }
  }
}

// ---------------------------------------------------------------- 收尾

log(`文档门禁: 检查 ${targets.length} 个文件（link / anchor / table / ref / size）`);

if (problems.length > 0) {
  for (const p of problems) console.log(`[fail] ${p}`);
  console.log(`\n共 ${problems.length} 处问题。只报不改：请显式修改后重跑。`);
  process.exit(1);
}

log("文档门禁通过。");
process.exit(0);
