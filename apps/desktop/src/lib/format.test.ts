import { describe, expect, it } from "vitest";

import {
  formatBytes,
  formatUnix,
  formatUnixSeconds,
  formatVersionTag,
  normalizeProgress,
  safeCssColor,
  truncate,
} from "./format";

describe("formatBytes", () => {
  it("按 1024 进制换算，0 不带小数", () => {
    expect(formatBytes(0, "en-US")).toBe("0 B");
    expect(formatBytes(999, "en-US")).toBe("999 B");
    expect(formatBytes(1024, "en-US")).toBe("1.0 KB");
    expect(formatBytes(1536, "en-US")).toBe("1.5 KB");
    expect(formatBytes(10 * 1024 * 1024, "en-US")).toBe("10.0 MB");
  });

  it("未知与负数显示 —", () => {
    expect(formatBytes(null)).toBe("—");
    expect(formatBytes(-1)).toBe("—");
    expect(formatBytes(Number.NaN)).toBe("—");
  });
});

describe("formatUnix", () => {
  it("按本地时区格式化；0 与 null 显示 —", () => {
    expect(formatUnix(null)).toBe("—");
    expect(formatUnix(0)).toBe("—");
    expect(formatUnix(1_700_000_000, "en-US")).toMatch(/2023/);
  });
});

describe("formatUnixSeconds", () => {
  it("精确到秒；0 与 null 显示 —", () => {
    expect(formatUnixSeconds(null)).toBe("—");
    expect(formatUnixSeconds(0)).toBe("—");
    expect(formatUnixSeconds(-1)).toBe("—");
    expect(formatUnixSeconds(1_700_000_000, "en-US")).toMatch(/2023/);
    expect(formatUnixSeconds(1_700_000_000, "en-US")).toMatch(/\d{2}:\d{2}:\d{2}/);
  });
});

describe("safeCssColor", () => {
  it("只放行十六进制颜色", () => {
    expect(safeCssColor("#fff")).toBe("#fff");
    expect(safeCssColor("#a1b2c3")).toBe("#a1b2c3");
    expect(safeCssColor("#a1b2c3ff")).toBe("#a1b2c3ff");
    expect(safeCssColor("red")).toBeNull();
    expect(safeCssColor("url(x)")).toBeNull();
    expect(safeCssColor(null)).toBeNull();
  });
});

describe("truncate", () => {
  it("按字符截断并加省略号", () => {
    expect(truncate("abcdef", 4)).toBe("abc…");
    expect(truncate("abc", 4)).toBe("abc");
    expect(truncate("abc", 0)).toBe("");
  });
});

describe("formatVersionTag", () => {
  it("空版本返回 null，缺 v 前缀时补 v", () => {
    expect(formatVersionTag("1.2.3")).toBe("v1.2.3");
    expect(formatVersionTag("v2.0")).toBe("v2.0");
    expect(formatVersionTag(" V1.0 ")).toBe("V1.0");
    expect(formatVersionTag("")).toBeNull();
    expect(formatVersionTag("   ")).toBeNull();
    expect(formatVersionTag(null)).toBeNull();
  });
});

describe("normalizeProgress", () => {
  it("取整并夹在 0–100", () => {
    expect(normalizeProgress(12.4)).toBe(12);
    expect(normalizeProgress(-3)).toBe(0);
    expect(normalizeProgress(120)).toBe(100);
    expect(normalizeProgress(null)).toBeNull();
  });
});