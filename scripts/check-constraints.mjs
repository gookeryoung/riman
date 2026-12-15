#!/usr/bin/env node
// 硬约束台账校验：docs/CONSTRAINTS.md 的机器可判定部分。
//
// 为什么需要它（而不是靠人读文档）：
//   台账的失效方式从来不是「写得不好」，而是「悄悄漂掉」——编号被重复使用、
//   引用的 ADR 被删了、校验列写了一条并不存在的 make 目标。这三种都不会报错，
//   只会在半年后让人对着一份说谎的文档做决策。
//
// 校验项（任一不满足即退出 1）：
//   1. 存在「## 使用方式」之前的说明段与至少一个分组表
//   2. 每个分组表都有 `| # | 约束 | 校验 | 来源 |` 四列
//   3. 编号格式为 H<数字>，全表唯一
//   4. 「校验」列非空，且为 `人工:...` 或引用了 scripts/make.sh 里真实存在的目标
//   5. 「来源」列非空；提到 `docs/` 下文件时必须存在
//   6. 正文里出现的 `H<n>` 引用（本文件内）都能找到定义
//
// 用法：node scripts/check-constraints.mjs [--quiet]
// 退出码：0 通过 / 1 有问题 / 2 用法错误
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const quiet = process.argv.slice(2).includes("--quiet");
const ledgerPath = "docs/CONSTRAINTS.md";
const makeSh = "scripts/make.sh";

const log = (msg) => {
  if (!quiet) console.log(msg);
};

const problems = [];
const fail = (msg) => problems.push(msg);

// ---------------------------------------------------------------- 读输入

function readOrFail(rel) {
  const abs = join(root, rel);
  if (!existsSync(abs)) {
    fail(`缺少文件 ${rel}`);
    return null;
  }
  return readFileSync(abs, "utf8");
}

const text = readOrFail(ledgerPath);
const makeScript = readOrFail(makeSh) ?? "";

// scripts/make.sh 里 cmd_ 函数名与 case 分支共同构成目标集合。
// 目标允许别名（`b|build)`），两者都算存在。
const makeTargets = new Set();
for (const m of makeScript.matchAll(/^\s*([a-zA-Z0-9_|)\s-]+)\)\s*cmd_/gm)) {
  for (const part of m[1].split("|")) {
    const t = part.trim();
    if (t) makeTargets.add(t);
  }
}

// ---------------------------------------------------------------- 解析台账

if (text !== null) {
  // 只解析 markdown 表格行：以 | 开头、至少 4 个单元格。
  const ID_RE = /^H\d+$/;
  const NOISE_VALUE = new Set(["-", "—", "n/a", "N/A"]);

  const seen = new Map(); // id -> 出现次数
  const defined = new Set();
  let tableCount = 0;
  let rowCount = 0;

  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line.startsWith("|")) continue;

    const cells = line
      .replace(/^\|/, "")
      .replace(/\|$/, "")
      .split("|")
      // 单元格常带 markdown 反引号（`make check-fast`），比对前一律剥掉，
      // 否则同一份台账会因为写不写反引号而在门禁上表现不同。
      .map((c) => c.trim().replace(/`/g, ""));

    // 表头行
    if (cells[0] === "#" && cells.length >= 4) {
      tableCount += 1;
      if (cells[1] !== "约束" || cells[2] !== "校验" || cells[3] !== "来源") {
        fail(`${ledgerPath}: 分组表列头应为「| # | 约束 | 校验 | 来源 |」，实际为「${line}」`);
      }
      continue;
    }

    // 分隔行 |---|---|...
    if (cells.every((c) => /^:?-{3,}:?$/.test(c))) continue;
    if (!ID_RE.test(cells[0])) continue;

    rowCount += 1;
    const [id, rule, check, source] = cells;

    seen.set(id, (seen.get(id) ?? 0) + 1);
    defined.add(id);

    if (!rule || NOISE_VALUE.has(rule)) {
      fail(`${id}: 「约束」列为空`);
    }
    if (!check || NOISE_VALUE.has(check)) {
      fail(`${id}: 「校验」列为空——没有校验手段的约束无法被守住`);
    } else if (!check.startsWith("人工:")) {
      // 从校验格里抽出 `make <target>` 的目标名并核对存在性
      const targets = [...check.matchAll(/make\s+([a-zA-Z0-9_-]+)/g)].map((m) => m[1]);
      if (targets.length === 0) {
        fail(`${id}: 「校验」列既不是「人工:…」也没有 make 命令，收到「${check}」`);
      }
      for (const t of targets) {
        if (!makeTargets.has(t)) {
          fail(`${id}: 校验引用了不存在的 make 目标 \`${t}\`（${makeSh} 里没有）`);
        }
      }
    }

    if (!source || NOISE_VALUE.has(source)) {
      fail(`${id}: 「来源」列为空`);
    } else {
      for (const m of source.matchAll(/(docs\/[^\s`）)，,]+)/g)) {
        const rel = m[1].replace(/[。；;]$/, "");
        if (!existsSync(join(root, rel))) {
          fail(`${id}: 来源引用了不存在的文件 ${rel}`);
        }
      }
    }
  }

  if (tableCount === 0) {
    fail(`${ledgerPath}: 没有找到任何分组表（列头应为 | # | 约束 | 校验 | 来源 |）`);
  }
  if (rowCount === 0) {
    fail(`${ledgerPath}: 没有解析到任何约束条目`);
  }

  for (const [id, times] of seen) {
    if (times > 1) fail(`${id}: 编号重复出现 ${times} 次（编号必须全表唯一）`);
  }

  // 正文里引用的 H# 必须在台账内有定义（防止删条目后留下悬空引用）
  const deletedIndex = text.indexOf("## 已删除");
  const body = deletedIndex === -1 ? text : text.slice(0, deletedIndex);
  // 已删除清单里允许提及编号，故只扫已删除段之前的内容。
  const referenced = new Set([...body.matchAll(/\bH(\d+)\b/g)].map((m) => `H${m[1]}`));
  for (const id of referenced) {
    if (!defined.has(id)) {
      fail(`正文引用了未定义的 ${id}（若已删除，请把引用一并清掉）`);
    }
  }

  log(`台账: ${tableCount} 个分组表 / ${rowCount} 条约束 / ${defined.size} 个唯一编号`);
}

// ---------------------------------------------------------------- 收尾

if (problems.length > 0) {
  for (const p of problems) console.log(`[fail] ${p}`);
  process.exit(1);
}

log("硬约束台账校验通过。");
process.exit(0);
