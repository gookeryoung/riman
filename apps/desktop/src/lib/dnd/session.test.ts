import { describe, expect, it } from "vitest";

import {
  adjustIndexForRemoval,
  beginDrag,
  dropPayload,
  insertAt,
  moveDrag,
  moveWithin,
  removeIds,
} from "./session";

const origin = { x: 100, y: 100 };

describe("beginDrag / moveDrag", () => {
  it("未越过阈值时不算拖拽", () => {
    let session = beginDrag({
      pointer_id: 1,
      ids: ["a"],
      indices: [0],
      source: "inactive",
      point: origin,
    });
    session = moveDrag(session, { x: 102, y: 102 }, { list: "active", index: 2 });
    expect(session.moved).toBe(false);
    expect(dropPayload(session)).toBeNull();
  });

  it("越过阈值后保留落点，并可结束", () => {
    let session = beginDrag({
      pointer_id: 1,
      ids: ["a", "b"],
      indices: [1, 2],
      source: "inactive",
      point: origin,
    });
    session = moveDrag(session, { x: 130, y: 140 }, { list: "active", index: 4 });
    expect(session.moved).toBe(true);
    expect(dropPayload(session)).toEqual({
      ids: ["a", "b"],
      source: "inactive",
      target: { list: "active", index: 4 },
    });
  });

  it("没有落点时不能结束", () => {
    let session = beginDrag({
      pointer_id: 1,
      ids: ["a"],
      indices: [0],
      source: "inactive",
      point: origin,
    });
    session = moveDrag(session, { x: 200, y: 200 }, null);
    expect(dropPayload(session)).toBeNull();
  });
});

describe("adjustIndexForRemoval", () => {
  it("跨列表不调整", () => {
    expect(adjustIndexForRemoval([1, 3], 5, false)).toBe(5);
  });

  it("同一列表向下移动，扣掉落点之前的被拖项", () => {
    expect(adjustIndexForRemoval([2], 5, true)).toBe(4);
    expect(adjustIndexForRemoval([1, 3], 5, true)).toBe(3);
  });

  it("向上移动不扣减", () => {
    expect(adjustIndexForRemoval([4], 1, true)).toBe(1);
  });

  it("落在自身位置附近不会把索引扣成负数", () => {
    expect(adjustIndexForRemoval([0], 0, true)).toBe(0);
    expect(adjustIndexForRemoval([0, 1], 1, true)).toBe(0);
  });
});

describe("数组操作", () => {
  const items = [{ id: "a" }, { id: "b" }, { id: "c" }, { id: "d" }];

  it("removeIds 保持其余顺序", () => {
    expect(removeIds(items, ["b", "d"]).map((i) => i.id)).toEqual(["a", "c"]);
  });

  it("insertAt 超界时追加", () => {
    expect(insertAt(items, 99, [{ id: "e" }]).map((i) => i.id)).toEqual(["a", "b", "c", "d", "e"]);
    expect(insertAt(items, -3, [{ id: "e" }]).map((i) => i.id)).toEqual(["e", "a", "b", "c", "d"]);
  });

  it("moveWithin 把 c 拖到最前", () => {
    expect(moveWithin(items, ["c"], 0).map((i) => i.id)).toEqual(["c", "a", "b", "d"]);
  });

  it("moveWithin 把 a 拖到最后", () => {
    expect(moveWithin(items, ["a"], 4).map((i) => i.id)).toEqual(["b", "c", "d", "a"]);
  });

  it("moveWithin 多选保持相对顺序", () => {
    expect(moveWithin(items, ["b", "d"], 4).map((i) => i.id)).toEqual(["a", "c", "b", "d"]);
    expect(moveWithin(items, ["b", "d"], 0).map((i) => i.id)).toEqual(["b", "d", "a", "c"]);
  });
});