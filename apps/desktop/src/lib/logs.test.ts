import { describe, expect, it } from "vitest";

import {
  buildLogModCandidates,
  classifyLine,
  computeLogStats,
  emptyLogStats,
  filterLog,
  filterLogByMod,
  highlightParts,
  logSignature,
  logToText,
  parseBookmarks,
  scrubPaths,
  serializeBookmarks,
} from "./logs";
import type { LogLine } from "./types";

const lines: LogLine[] = [
  { number: 1, text: "Initialized engine", level: "info" },
  { number: 2, text: "Warning: deprecated API", level: "warning" },
  { number: 3, text: "Error: failed to load [A.Mod]", level: "error" },
  { number: 4, text: "at Verse.Root.Update()", level: "exception" },
  { number: 5, text: "Key binding conflict for Mod X", level: "keybind" },
  { number: 6, text: "Something odd", level: "other" },
];

describe("classifyLine", () => {
  it("异常优先于普通错误", () => {
    expect(classifyLine("Exception: boom")).toBe("exception");
    expect(classifyLine("  at Verse.Root.Update()")).toBe("exception");
  });

  it("识别 error / warning / keybind / info", () => {
    expect(classifyLine("Error: failed to load")).toBe("error");
    expect(classifyLine("[E] something broke")).toBe("error");
    expect(classifyLine("Warning: deprecated API")).toBe("warning");
    expect(classifyLine("Key binding conflict for Mod X")).toBe("keybind");
    expect(classifyLine("[A.Mod] config issue: duplicate packageId")).toBe("mod_issue");
    expect(classifyLine("Initialized engine")).toBe("info");
    expect(classifyLine("plain text")).toBe("other");
  });
});

describe("log stats and filter", () => {
  it("统计包含 total 与所有级别", () => {
    expect(computeLogStats(lines)).toEqual({
      ...emptyLogStats(),
      total: 6,
      info: 1,
      warning: 1,
      error: 1,
      exception: 1,
      keybind: 1,
      other: 1,
    });
  });

  it("按级别与关键词同时过滤", () => {
    expect(filterLog(lines, "error", "").map((line) => line.number)).toEqual([3]);
    expect(filterLog(lines, "all", "mod").map((line) => line.number)).toEqual([3, 5]);
    expect(filterLog(lines, "warning", "mod")).toEqual([]);
  });
});

describe("path scrubbing and highlight", () => {
  it("去掉 Windows 与常见 Unix 绝对路径", () => {
    expect(scrubPaths("Loaded C:\\Users\\zhou\\Mods\\A\\About.xml ok")).toBe("Loaded <path> ok");
    expect(scrubPaths("open /home/user/.config/RimWorld/Player.log")).toBe("open <path>");
    expect(scrubPaths("https://example.com/a/b")).toBe("https://example.com/a/b");
  });

  it("高亮切片保留原文与大小写", () => {
    expect(highlightParts("Error: Mod A failed", "mod")).toEqual([
      { text: "Error: ", match: false },
      { text: "Mod", match: true },
      { text: " A failed", match: false },
    ]);
    expect(highlightParts("abc", "")).toEqual([{ text: "abc", match: false }]);
  });

  it("导出文本时也脱敏", () => {
    expect(logToText([{ number: 7, text: "at C:\\tmp\\x.log", level: "info" }])).toBe(
      "7\tat <path>",
    );
  });
});

describe("bookmarks and mod filter (ADR 0019 D6)", () => {
  it("文件大小或修改时间变化时书签失效", () => {
    const signature = logSignature({ size: 120, modified_at: 1700 });
    const raw = serializeBookmarks(signature, [5, 2, 2, 0, 3]);
    expect(parseBookmarks(raw, signature)).toEqual([2, 3, 5]);
    expect(parseBookmarks(raw, logSignature({ size: 121, modified_at: 1700 }))).toEqual([]);
    expect(parseBookmarks(raw, logSignature({ size: 120, modified_at: 1701 }))).toEqual([]);
    expect(parseBookmarks("not json", signature)).toEqual([]);
  });

  it("从模组名称与 packageId 生成候选并按日志文本过滤", () => {
    const candidates = buildLogModCandidates([
      { name: "Alpha Tools", package_id: "Bob.Tools" },
      { name: "Alpha Tools", package_id: "Bob.Tools" },
      { name: " Bad XML ", package_id: "" },
    ]);
    expect(candidates).toHaveLength(2);
    const alpha = candidates.find((item) => item.key === "bob.tools");
    expect(alpha?.label).toBe("Alpha Tools · Bob.Tools");
    expect(alpha?.needles).toEqual(["Alpha Tools", "Bob.Tools"]);
    const lines: LogLine[] = [
      { number: 1, text: "Loaded Alpha Tools v1", level: "info" },
      { number: 2, text: "Error in bob.tools", level: "error" },
      { number: 3, text: "Unrelated line", level: "other" },
    ];
    expect(filterLogByMod(lines, alpha ?? null).map((line) => line.number)).toEqual([1, 2]);
    expect(filterLogByMod(lines, null).map((line) => line.number)).toEqual([1, 2, 3]);
  });
});