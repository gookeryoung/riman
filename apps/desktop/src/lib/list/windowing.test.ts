import { describe, expect, it } from "vitest";

import {
  clampScrollTop,
  computeWindow,
  insertionIndexAt,
  maxScrollTop,
  rowIndexAt,
} from "./windowing";

const ROW = 34;

describe("maxScrollTop / clampScrollTop", () => {
  it("内容不足一屏时不可滚动", () => {
    expect(maxScrollTop(5, ROW, 340)).toBe(0);
    expect(clampScrollTop(120, 5, ROW, 340)).toBe(0);
  });

  it("内容超出一屏时收敛到 [0, 总高-视口]", () => {
    expect(maxScrollTop(100, ROW, 340)).toBe(100 * 34 - 340);
    expect(clampScrollTop(-10, 100, ROW, 340)).toBe(0);
    expect(clampScrollTop(999999, 100, ROW, 340)).toBe(3060);
  });

  it("NaN 归零，不让布局因子算出 NaN 高度", () => {
    expect(clampScrollTop(Number.NaN, 10, ROW, 100)).toBe(0);
  });
});

describe("computeWindow", () => {
  it("2000 行 × 10 行视口：首屏渲染 0–20，符合 overscan 10", () => {
    const w = computeWindow({ scrollTop: 0, viewportHeight: 340, rowHeight: ROW, count: 2000 });
    expect(w.start).toBe(0);
    expect(w.end).toBe(20);
    expect(w.offset).toBe(0);
    expect(w.total).toBe(68000);
  });

  it("滚到第 100 行时窗口为 90–120", () => {
    const w = computeWindow({
      scrollTop: 100 * ROW,
      viewportHeight: 340,
      rowHeight: ROW,
      count: 2000,
    });
    expect(w.start).toBe(90);
    expect(w.end).toBe(120);
    expect(w.offset).toBe(90 * ROW);
  });

  it("接近底部时不越界，且至少渲染当前行", () => {
    const w = computeWindow({ scrollTop: 8000, viewportHeight: 340, rowHeight: ROW, count: 100 });
    expect(w.end).toBe(100);
    expect(w.start).toBe(80);
  });

  it("空列表返回零窗口", () => {
    expect(computeWindow({ scrollTop: 0, viewportHeight: 300, rowHeight: ROW, count: 0 })).toEqual({
      start: 0,
      end: 0,
      offset: 0,
      total: 0,
    });
  });

  it("视口为 0 时仍渲染当前行，避免闪空", () => {
    const w = computeWindow({ scrollTop: 0, viewportHeight: 0, rowHeight: ROW, count: 10 });
    expect(w.end).toBeGreaterThan(0);
  });

  it("浮点 scrollTop 不会丢行", () => {
    const w = computeWindow({
      scrollTop: 33.9,
      viewportHeight: 340,
      rowHeight: ROW,
      count: 100,
    });
    expect(w.start).toBe(0);
    expect(w.end).toBe(21);
  });
});

describe("rowIndexAt", () => {
  it("按行高定位并在两端收敛", () => {
    expect(rowIndexAt(0, 0, ROW, 10)).toBe(0);
    expect(rowIndexAt(35, 0, ROW, 10)).toBe(1);
    expect(rowIndexAt(-50, 0, ROW, 10)).toBe(0);
    expect(rowIndexAt(99999, 0, ROW, 10)).toBe(9);
    expect(rowIndexAt(10, 0, ROW, 0)).toBe(-1);
  });
});

describe("insertionIndexAt", () => {
  it("取最近边界，允许 0 与 count", () => {
    expect(insertionIndexAt(0, 0, ROW, 10)).toBe(0);
    expect(insertionIndexAt(16, 0, ROW, 10)).toBe(0);
    expect(insertionIndexAt(18, 0, ROW, 10)).toBe(1);
    expect(insertionIndexAt(9999, 0, ROW, 10)).toBe(10);
    expect(insertionIndexAt(10, 0, ROW, 0)).toBe(0);
  });
});