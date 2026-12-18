import { describe, expect, it } from "vitest";

import type { ModSummary } from "../types";
import {
  groupLinkedItems,
  linkBlockLastIds,
  linkRailMap,
  resolveDisplayAnchor,
} from "./linkedView";

function summary(id: string, linkId: number | null = null): ModSummary {
  return {
    id,
    name: id,
    package_id: `demo.${id}`,
    authors: [],
    version: "",
    supported_versions: [],
    source: "local",
    kind: "xml",
    valid: true,
    active: true,
    color: null,
    tags: [],
    warnings: [],
    errors: [],
    updated_at: null,
    todds_converted: false,
    todds_converted_at: null,
    todds_converted_source: null,
    translation_missing: false,
    group_id: null,
    link_id: linkId,
  };
}

describe("groupLinkedItems（联动视图展示顺序）", () => {
  it("把联动成员聚拢到首个成员的位置并保持相对顺序，未联动项相对顺序不变", () => {
    const items = [
      summary("a", 1),
      summary("x"),
      summary("b", 1),
      summary("y"),
      summary("c", 1),
      summary("z", 2),
      summary("d", 2),
    ];
    expect(groupLinkedItems(items).map((item) => item.id)).toEqual([
      "a",
      "b",
      "c",
      "x",
      "y",
      "z",
      "d",
    ]);
  });

  it("已连续时顺序不变，单个可见成员也保持原位", () => {
    const items = [summary("x"), summary("a", 1), summary("b", 1), summary("s", 2), summary("y")];
    expect(groupLinkedItems(items).map((item) => item.id)).toEqual(["x", "a", "b", "s", "y"]);
  });
});

describe("linkRailMap（联动连线位置）", () => {
  it("给连续且至少 2 行的联动块标注首/中/尾，单个可见成员不画线", () => {
    const items = [
      summary("a", 1),
      summary("b", 1),
      summary("c", 1),
      summary("x"),
      summary("d", 2),
      summary("e", 2),
      summary("s", 3),
    ];
    const rails = linkRailMap(items);
    expect(rails.get("a")).toBe("first");
    expect(rails.get("b")).toBe("middle");
    expect(rails.get("c")).toBe("last");
    expect(rails.has("x")).toBe(false);
    expect(rails.get("d")).toBe("first");
    expect(rails.get("e")).toBe("last");
    expect(rails.has("s")).toBe(false);
  });
});

describe("linkBlockLastIds（分隔线锚点吸附块尾）", () => {
  it("块内成员都指向最后一个可见成员，非联动与单成员不映射", () => {
    const items = [
      summary("a", 1),
      summary("b", 1),
      summary("c", 1),
      summary("x"),
      summary("s", 2),
      summary("d", 3),
      summary("e", 3),
    ];
    const last = linkBlockLastIds(items);
    expect(last.get("a")).toBe("c");
    expect(last.get("b")).toBe("c");
    expect(last.get("c")).toBe("c");
    expect(last.has("x")).toBe(false);
    expect(last.has("s")).toBe(false);
    expect(last.get("d")).toBe("e");
    expect(last.get("e")).toBe("e");
  });
});

describe("联动派生缓存", () => {
  it("同一数组身份复用排序与布局结果", () => {
    const items = [summary("a", 1), summary("b", 1), summary("c", 1), summary("x")];
    const grouped = groupLinkedItems(items);
    expect(groupLinkedItems(items)).toBe(grouped);
    const rails = linkRailMap(items);
    const last = linkBlockLastIds(items);
    expect(linkRailMap(items)).toBe(rails);
    expect(linkBlockLastIds(items)).toBe(last);
    expect(rails.get("a")).toBe("first");
    expect(last.get("c")).toBe("c");
  });
});

describe("resolveDisplayAnchor（联动视图拖拽落点换算）", () => {
  const display = [
    summary("a", 1),
    summary("b", 1),
    summary("x"),
    summary("d", 2),
    summary("e", 2),
    summary("y"),
  ];

  it("指向联动块内部时吸附到块首，未联动项直接作为锚点，越界追加", () => {
    expect(resolveDisplayAnchor(display, 0, new Set())).toBe("a");
    expect(resolveDisplayAnchor(display, 1, new Set())).toBe("a");
    expect(resolveDisplayAnchor(display, 2, new Set())).toBe("x");
    expect(resolveDisplayAnchor(display, 4, new Set())).toBe("d");
    expect(resolveDisplayAnchor(display, 5, new Set())).toBe("y");
    expect(resolveDisplayAnchor(display, 6, new Set())).toBeNull();
  });

  it("跳过本次一起移动的联动成员，并按已移除的拖拽行换算", () => {
    const items = [summary("a", 1), summary("b", 1), summary("x"), summary("y")];
    const skip = new Set(["a", "b"]);
    expect(resolveDisplayAnchor(items, 0, skip, new Set(["a"]))).toBe("x");
    expect(resolveDisplayAnchor(items, 1, skip, new Set(["a"]))).toBe("x");
    expect(resolveDisplayAnchor(items, 2, skip, new Set(["a"]))).toBe("y");
    expect(resolveDisplayAnchor(items, 3, skip, new Set(["a"]))).toBeNull();
  });
});