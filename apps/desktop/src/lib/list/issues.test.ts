import { describe, expect, it } from "vitest";

import type { ModSummary } from "../types";
import { countSelectedIssues, hasVersionMismatch } from "./issues";

function mod(id: string, warnings: number, errors: number): ModSummary {
  return {
    id,
    name: id,
    package_id: `demo.${id}`,
    authors: [],
    version: "",
    supported_versions: [],
    source: "local",
    kind: "xml",
    valid: errors === 0,
    active: false,
    color: null,
    tags: [],
    warnings: Array.from({ length: warnings }, (_, index) => `w${index}`),
    errors: Array.from({ length: errors }, (_, index) => `e${index}`),
    updated_at: null,
    todds_converted: false,
    todds_converted_at: null,
    todds_converted_source: null,
    translation_missing: false,
    group_id: null,
    link_id: null,
  };
}

describe("countSelectedIssues", () => {
  const items = [mod("a", 2, 1), mod("b", 0, 0), mod("c", 1, 0)];

  it("只汇总所选模组的警告 / 错误条数", () => {
    expect(countSelectedIssues(items, ["a"])).toEqual({ warnings: 2, errors: 1 });
    expect(countSelectedIssues(items, ["a", "c"])).toEqual({ warnings: 3, errors: 1 });
  });

  it("无警告 / 错误的所选模组不计入", () => {
    expect(countSelectedIssues(items, ["b"])).toEqual({ warnings: 0, errors: 0 });
  });

  it("空选择与未知 id 返回零", () => {
    expect(countSelectedIssues(items, [])).toEqual({ warnings: 0, errors: 0 });
    expect(countSelectedIssues(items, ["missing"])).toEqual({ warnings: 0, errors: 0 });
  });

  it("重复 id 只计一次", () => {
    expect(countSelectedIssues(items, ["a", "a"])).toEqual({ warnings: 2, errors: 1 });
  });

  it("索引按数组身份缓存，数组替换后重新汇总", () => {
    expect(countSelectedIssues(items, ["a"])).toEqual({ warnings: 2, errors: 1 });
    const next = [...items, mod("d", 3, 2)];
    expect(next).not.toBe(items);
    expect(countSelectedIssues(next, ["d"])).toEqual({ warnings: 3, errors: 2 });
  });
});

describe("hasVersionMismatch", () => {
  it("含 version_mismatch 时为 true（含与其它警告并存）", () => {
    expect(hasVersionMismatch(["version_mismatch"])).toBe(true);
    expect(hasVersionMismatch(["use_this_instead", "version_mismatch"])).toBe(true);
  });

  it("无警告或只有其它警告时为 false", () => {
    expect(hasVersionMismatch([])).toBe(false);
    expect(hasVersionMismatch(["use_this_instead"])).toBe(false);
  });
});