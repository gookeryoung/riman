// 版本号单一来源的单元测试（ADR 0009 P0）。
//
// 这些断言守的是「发版时版本号不会只改一半」：VERSION 变了、某个落点没跟上，
// make version 必须红；bump 必须把所有落点改到同一个值且不动无关内容。
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { bump, inspect, parseVersion, problemsOf, readCargoVersion, readVersion, rewriteCargoVersion } from "../version.mjs";

function fixture(files) {
  const root = mkdtempSync(join(tmpdir(), "rimsort-version-"));
  for (const [rel, content] of Object.entries(files)) {
    const abs = join(root, rel);
    mkdirSync(dirname(abs), { recursive: true });
    writeFileSync(abs, content, "utf8");
  }
  return root;
}

const CARGO = `[workspace]
members = ["crates/core"]

[workspace.package]
version = "0.1.0"
edition = "2024"

[profile.release]
lto = "thin"
`;

const PKG = `${JSON.stringify({ name: "rimsort-desktop", version: "0.1.0", scripts: { build: "vite build" } }, null, 2)}\n`;

test("parseVersion 只接受 X.Y.Z，可带预发布后缀", () => {
  assert.equal(parseVersion(" 0.1.0\n"), "0.1.0");
  assert.equal(parseVersion("1.2.3-rc.1"), "1.2.3-rc.1");
  for (const bad of ["v1.2.3", "1.2", "", "01.2.3", "1.2.3.4"]) {
    assert.throws(() => parseVersion(bad), /版本号不是/);
  }
});

test("readVersion 读取 VERSION 并校验格式", () => {
  const root = fixture({ VERSION: "0.2.0\n" });
  assert.equal(readVersion(root), "0.2.0");
  rmSync(root, { recursive: true, force: true });
});

test("inspect：所有落点一致时没有 problem", () => {
  const root = fixture({
    VERSION: "0.1.0\n",
    "Cargo.toml": CARGO,
    "apps/desktop/package.json": PKG,
    "apps/desktop/src-tauri/tauri.conf.json": `${JSON.stringify({ productName: "RimSort", version: "0.1.0" }, null, 2)}\n`,
  });
  const report = inspect(root);
  assert.equal(report.expected, "0.1.0");
  assert.deepEqual(problemsOf(report.rows), []);
  assert.equal(report.rows.length, 5); // VERSION + 4 个落点
  rmSync(root, { recursive: true, force: true });
});

test("inspect：任一落点漂移即报错，未建立的文件跳过", () => {
  const root = fixture({
    VERSION: "0.1.0\n",
    "Cargo.toml": CARGO.replace('version = "0.1.0"', 'version = "0.0.0"'),
    "apps/desktop/package.json": PKG,
  });
  const report = inspect(root);
  const problems = problemsOf(report.rows);
  assert.equal(problems.length, 1);
  assert.equal(problems[0].path, "Cargo.toml");
  assert.equal(problems[0].actual, "0.0.0");
  assert.equal(report.rows.find((r) => r.path === "apps/desktop/src-tauri/Cargo.toml").state, "absent");
  rmSync(root, { recursive: true, force: true });
});

test("readCargoVersion：version.workspace = true 视为继承，不算漂移", () => {
  const text = `[package]\nname = "rimsort-desktop"\nversion.workspace = true\n`;
  const found = readCargoVersion(text);
  assert.equal(found.inherited, true);

  const root = fixture({
    VERSION: "0.1.0\n",
    "Cargo.toml": CARGO,
    "apps/desktop/src-tauri/Cargo.toml": text,
  });
  assert.deepEqual(problemsOf(inspect(root).rows), []);
  assert.equal(inspect(root).rows.find((r) => r.path === "apps/desktop/src-tauri/Cargo.toml").state, "inherited");
  rmSync(root, { recursive: true, force: true });
});

test("rewriteCargoVersion 只改 version 行，其余原文不动", () => {
  const next = rewriteCargoVersion(CARGO, "0.2.0");
  assert.match(next, /\[workspace\.package\]\nversion = "0\.2\.0"\n/);
  assert.match(next, /lto = "thin"/);
});

test("bump：写入 VERSION 并同步所有已存在落点", () => {
  const root = fixture({
    VERSION: "0.1.0\n",
    "Cargo.toml": CARGO,
    "apps/desktop/package.json": PKG,
    "apps/desktop/src-tauri/tauri.conf.json": `${JSON.stringify({ productName: "RimSort", version: "0.1.0" }, null, 2)}\n`,
  });
  const { version, changed } = bump(root, "0.2.0");
  assert.equal(version, "0.2.0");
  assert.deepEqual(changed.sort(), [
    "VERSION",
    "apps/desktop/package.json",
    "apps/desktop/src-tauri/tauri.conf.json",
    "Cargo.toml",
  ].sort());

  assert.equal(readFileSync(join(root, "VERSION"), "utf8").trim(), "0.2.0");
  assert.equal(JSON.parse(readFileSync(join(root, "apps/desktop/package.json"), "utf8")).version, "0.2.0");
  assert.equal(JSON.parse(readFileSync(join(root, "apps/desktop/package.json"), "utf8")).scripts.build, "vite build");
  assert.match(readFileSync(join(root, "Cargo.toml"), "utf8"), /version = "0\.2\.0"/);
  assert.deepEqual(problemsOf(inspect(root).rows), []);
  rmSync(root, { recursive: true, force: true });
});

test("bump 拒绝非法版本号，且不改动任何文件", () => {
  const root = fixture({ VERSION: "0.1.0\n" });
  assert.throws(() => bump(root, "v0.2"), /版本号不是/);
  assert.equal(readFileSync(join(root, "VERSION"), "utf8").trim(), "0.1.0");
  rmSync(root, { recursive: true, force: true });
});