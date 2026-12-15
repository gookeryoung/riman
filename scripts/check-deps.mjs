#!/usr/bin/env node
// 依赖方向门禁（ADR 0001 D6 / H4）：把「谁可以依赖谁」从 review 记忆变成可执行断言。
//
// 为什么需要它：
//   分层一旦只写在文档里，漂移方式是「某次顺手 use 了上层 crate」——编译能过、
//   单测也过，直到有人想在没有 UI 的环境里复用领域层才发现拿不下来。
//   这里读 `cargo metadata`，只看工作区内 crate 之间的边，以及领域层被禁的运行时栈。
//
// 校验项（任一不满足即退出 1）：
//   1. 工作区成员必须是已知 crate（新增 crate 要同步本文件与 ADR 0001）
//   2. 每条工作区内依赖边必须落在 ALLOWED 里（方向单一）
//   3. 每个 crate 不得直接依赖 BANNED 里的运行时栈
//
// 用法：node scripts/check-deps.mjs [--quiet]
// 退出码：0 通过 / 1 违反 / 2 用法错误
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const quiet = process.argv.slice(2).includes("--quiet");
const log = (msg) => {
  if (!quiet) console.log(msg);
};

/** 允许的依赖方向：key 依赖 value 里的 crate。 */
const ALLOWED = {
  "rimsort-core": [],
  "rimsort-integrations": ["rimsort-core"],
  "rimsort-server": ["rimsort-core", "rimsort-integrations"],
  "rimsort-cli": ["rimsort-core", "rimsort-integrations", "rimsort-server"],
};

/** 各层被禁止直接依赖的运行时栈（S0001 §2）。 */
const BANNED = {
  "rimsort-core": ["tauri", "axum", "reqwest", "tokio", "hyper", "tower"],
  "rimsort-integrations": ["tauri", "axum"],
  "rimsort-server": ["tauri"],
  "rimsort-cli": ["tauri"],
};

const problems = [];
const fail = (msg) => problems.push(msg);

if (!existsSync(join(root, "Cargo.toml"))) {
  console.log("没有 Cargo.toml：工作区尚未建立，跳过依赖方向校验。");
  process.exit(0);
}

let metadata;
try {
  const cargo = process.env.CARGO || "cargo";
  const raw = execFileSync(cargo, ["metadata", "--no-deps", "--format-version", "1"], {
    cwd: root,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  metadata = JSON.parse(raw);
} catch (error) {
  console.error(`[fail] 跑不动 cargo metadata：${error.message}`);
  process.exit(1);
}

const packages = new Map(metadata.packages.map((pkg) => [pkg.name, pkg]));
const members = new Set(
  (metadata.workspace_members ?? []).map((id) => {
    const pkg = metadata.packages.find((candidate) => candidate.id === id);
    return pkg ? pkg.name : id;
  }),
);

for (const name of members) {
  if (!(name in ALLOWED)) {
    fail(`新增了工作区成员 ${name}，但 scripts/check-deps.mjs 里没有它的依赖规则`);
  }
}

let edges = 0;
for (const name of members) {
  const pkg = packages.get(name);
  if (!pkg) continue;
  const allowed = new Set(ALLOWED[name] ?? []);
  const banned = new Set(BANNED[name] ?? []);

  for (const dep of pkg.dependencies ?? []) {
    const depName = dep.name;
    if (members.has(depName)) {
      edges += 1;
      if (!allowed.has(depName)) {
        fail(`${name} 不允许依赖 ${depName}（允许：${[...allowed].join(", ") || "无"}）`);
      }
      continue;
    }
    if (banned.has(depName)) {
      fail(`${name} 直接依赖了被禁止的 ${depName}（S0001 §2）`);
    }
  }
}

// 目录名与 crate 名一致，避免「同名包出现在两个目录」这种漂移。
for (const name of members) {
  const pkg = packages.get(name);
  if (!pkg) continue;
  const dir = pkg.manifest_path.replace(/\\/g, "/").replace(/\/Cargo\.toml$/, "");
  if (!dir.startsWith(root.replace(/\\/g, "/"))) {
    fail(`${name} 的 manifest 不在本仓内：${pkg.manifest_path}`);
  }
  const expected = join(root, "crates", name.replace(/^rimsort-/, ""));
  if (name.startsWith("rimsort-") && !existsSync(expected)) {
    fail(`${name} 的目录不在 crates/${name.replace(/^rimsort-/, "")}`);
  }
}

// 领域层禁止的运行时栈还要看「是不是通过 workspace 依赖间接带进来」吗？
// 不需要：间接依赖由 Cargo 自己保证方向，这一层查的是「直接 use 了谁」。
const cargoToml = readFileSync(join(root, "Cargo.toml"), "utf8");
// 按数组解析，不按字面串匹配：exclude 里还会排 steamworks-ffi 这类窄例外。
const excludeMatch = cargoToml.match(/^\s*exclude\s*=\s*\[([^\]]*)\]/m);
const excluded = excludeMatch
  ? [...excludeMatch[1].matchAll(/"([^"]+)"/g)].map((match) => match[1])
  : [];
if (!excluded.includes("apps/desktop/src-tauri")) {
  fail("Cargo.toml 的 workspace.exclude 必须包含 apps/desktop/src-tauri（tauri 不进工作区）");
}

log(`依赖方向校验: ${members.size} 个 crate / ${edges} 条工作区内依赖边`);

if (problems.length > 0) {
  for (const problem of problems) console.log(`[fail] ${problem}`);
  process.exit(1);
}
log("依赖方向校验通过。");
process.exit(0);