import { describe, expect, it } from "vitest";

import { groupSaveMods } from "./saveView";
import type { SaveModItem } from "./types";

function mod(packageId: string, group: SaveModItem["group"]): SaveModItem {
  return {
    package_id: packageId,
    name: packageId,
    path_hash: group === "missing" ? null : packageId,
    group,
    invalid: false,
  };
}

describe("groupSaveMods（ADR 0039 D6）", () => {
  it("按 same → disabled → missing → order_changed 分组且组内保持存档顺序", () => {
    const grouped = groupSaveMods([
      mod("a.order", "order_changed"),
      mod("b.disabled", "disabled"),
      mod("c.same", "same"),
      mod("d.missing", "missing"),
      mod("e.order2", "order_changed"),
      mod("f.same2", "same"),
    ]);
    expect(grouped.map((bucket) => bucket.group)).toEqual([
      "same",
      "disabled",
      "missing",
      "order_changed",
    ]);
    expect(grouped.map((bucket) => bucket.items.map((item) => item.package_id))).toEqual([
      ["c.same", "f.same2"],
      ["b.disabled"],
      ["d.missing"],
      ["a.order", "e.order2"],
    ]);
  });

  it("空组省略；无模组返回空数组", () => {
    expect(groupSaveMods([])).toEqual([]);
    expect(groupSaveMods([mod("only.missing", "missing")])).toEqual([
      { group: "missing", items: [mod("only.missing", "missing")] },
    ]);
  });
});