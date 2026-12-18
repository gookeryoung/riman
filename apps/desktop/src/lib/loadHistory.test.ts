import { describe, expect, it } from "vitest";

import {
  formatDurationMs,
  formatSignedMs,
  hasLoadCompleteMarker,
  trendPoints,
} from "./loadHistory";

describe("loadHistory helpers (ADR 0042 F9)", () => {
  it("识别三种大小写不敏感的完成界标", () => {
    expect(hasLoadCompleteMarker([{ text: "[12:00:00] Main Menu Loaded" }])).toBe(true);
    expect(hasLoadCompleteMarker([{ text: "loading finished" }])).toBe(true);
    expect(hasLoadCompleteMarker([{ text: "Startup Complete." }])).toBe(true);
    expect(hasLoadCompleteMarker([{ text: "Initialize engine version: 2022" }])).toBe(false);
  });

  it("按毫秒 / 秒格式化耗时与带符号差值", () => {
    expect(formatDurationMs(850)).toBe("850 ms");
    expect(formatDurationMs(12_340)).toBe("12.3 s");
    expect(formatDurationMs(Number.NaN)).toBe("—");
    expect(formatSignedMs(0)).toBe("0 ms");
    expect(formatSignedMs(1500)).toBe("+1.5 s");
    expect(formatSignedMs(-250)).toBe("-250 ms");
  });

  it("趋势点数量与输入一致，单点居中且空序列返回空串", () => {
    expect(trendPoints([])).toBe("");
    expect(trendPoints([1000])).toBe("260.0,60.0");
    const points = trendPoints([10, 20, 30], 100, 50, 0).split(" ");
    expect(points).toHaveLength(3);
    expect(points[0]).toBe("0.0,50.0");
    expect(points[1]).toBe("50.0,25.0");
    expect(points[2]).toBe("100.0,0.0");
  });
});