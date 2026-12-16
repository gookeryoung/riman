// 交付矩阵与体积预算的单元测试（ADR 0009 P0）。
//
// 这三条断言对应三件会真实出事的事：
//   1. 产物名变了，下载页与升级脚本一起失效；
//   2. 某平台漏了 bundler，发版当天才发现少一个包；
//   3. 体积超 H1 却没人拦，用户装完发现安装包又回到 Python 版的量级。
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { ROOT } from "../version.mjs";
import { BUDGET_MB, budgetVerdict, buildCommand, currentTarget, desktopBinNames, formatMb, megabytes, padDisplay, planFor, portablePlan } from "../package.mjs";

test("Windows：NSIS 安装包 + 便携 zip，安装包受 25 MB 预算约束", () => {
  const plan = planFor({ os: "windows", arch: "x64", version: "0.1.0" });
  assert.deepEqual(plan.bundles, ["nsis"]);
  assert.deepEqual(plan.artifacts.map((a) => a.name), [
    "RimSort-0.1.0-windows-x64-setup.exe",
    "RimSort-0.1.0-windows-x64-portable.zip",
  ]);
  assert.equal(plan.artifacts[0].budgetMb, BUDGET_MB.nsis);
  assert.equal(plan.artifacts[1].budgetMb, null, "便携 zip 不设预算，只记录体积");
});

test("Linux：AppImage + deb，AppImage 受 35 MB 预算约束", () => {
  const plan = planFor({ os: "linux", arch: "x64", version: "0.1.0" });
  assert.deepEqual(plan.bundles, ["appimage", "deb"]);
  assert.deepEqual(plan.artifacts.map((a) => a.name), [
    "RimSort-0.1.0-linux-x64.AppImage",
    "RimSort-0.1.0-linux-x64.deb",
  ]);
  assert.equal(plan.artifacts[0].budgetMb, BUDGET_MB.appimage);
});

test("macOS：dmg 按架构区分", () => {
  const arm = planFor({ os: "macos", arch: "arm64", version: "0.1.0" });
  assert.deepEqual(arm.bundles, ["dmg"]);
  assert.equal(arm.artifacts[0].name, "RimSort-0.1.0-macos-arm64.dmg");
  const x64 = planFor({ os: "macos", arch: "x64", version: "0.1.0" });
  assert.equal(x64.artifacts[0].name, "RimSort-0.1.0-macos-x64.dmg");
});

test("planFor 拒绝矩阵外的平台与架构", () => {
  assert.throws(() => planFor({ os: "freebsd", arch: "x64", version: "0.1.0" }), /不支持的平台/);
  assert.throws(() => planFor({ os: "linux", arch: "riscv64", version: "0.1.0" }), /不支持的架构/);
});

test("currentTarget 把 Node 平台名翻译成交付矩阵名", () => {
  assert.deepEqual(currentTarget("win32", "x64"), { os: "windows", arch: "x64" });
  assert.deepEqual(currentTarget("darwin", "arm64"), { os: "macos", arch: "arm64" });
  assert.throws(() => currentTarget("aix", "x64"), /不在交付矩阵内/);
});

test("体积判定：等于预算不算超，超过即超，没预算不判", () => {
  const exactly = 25 * 1024 * 1024;
  assert.equal(budgetVerdict(exactly, 25).over, false);
  assert.equal(budgetVerdict(exactly + 1, 25).over, true);
  assert.equal(budgetVerdict(999 * 1024 * 1024, null).over, false);
  assert.equal(megabytes(1024 * 1024), 1);
  assert.equal(formatMb(1.25), "1.3 MB");
});

test("padDisplay 按显示宽度补齐：中文占两列", () => {
  assert.equal(padDisplay("abc", 6), "abc   ");
  assert.equal(padDisplay("中文", 6), "中文  ");
  assert.equal(padDisplay("超过宽度", 4), "超过宽度");
});

test("portablePlan：便携包带使用说明与许可证，且源文件真实存在", () => {
  const plan = portablePlan();
  assert.deepEqual(plan.map((p) => p.to), ["README.txt", "LICENSE.txt"]);
  for (const item of plan) {
    assert.ok(existsSync(join(ROOT, item.from)), `随包文件不存在：${item.from}`);
  }
});

test("便携包按 cargo metadata 的 bin 名定位桌面壳，不按 productName 猜", () => {
  // Windows 大小写不敏感：productName 是 RimSort，同一 target 目录里 CLI 的 rimsort.exe 会被
  // existsSync("RimSort.exe") 命中，便携 zip 就打成命令行程序了。bin 名只认 cargo metadata。
  const meta = {
    packages: [
      { name: "rimsort-desktop", targets: [{ name: "rimsort-desktop", kind: ["bin"] }] },
    ],
  };
  assert.deepEqual(desktopBinNames(meta), ["rimsort-desktop"]);
  assert.deepEqual(
    desktopBinNames({ packages: [{ name: "x", targets: [{ name: "libx", kind: ["lib"] }] }] }),
    [],
  );
  assert.deepEqual(desktopBinNames(null), []);
});

test("打包命令：优先 package.json 脚本，其次本地 CLI，都没有则返回 null", () => {
  assert.deepEqual(buildCommand({ scripts: { tauri: "tauri" } }), { cmd: "npm", args: ["run", "tauri", "build", "--"] });
  assert.deepEqual(buildCommand({ devDependencies: { "@tauri-apps/cli": "^2.0.0" } }), {
    cmd: "npx",
    args: ["--no-install", "tauri", "build"],
  });
  assert.equal(buildCommand({ scripts: { build: "vite build" }, devDependencies: {} }), null);
});