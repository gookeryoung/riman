import { describe, expect, it } from "vitest";
import type { ModDivider, ModSummary } from "../types";
import { activeDisplayRows } from "./dividers";

function mod(id: string): ModSummary {
  return { id } as ModSummary;
}

describe("activeDisplayRows", () => {
  it("按 after 把分隔线插入模组之后，null 放在最前", () => {
    const items = [mod("a"), mod("b"), mod("c")];
    const dividers: ModDivider[] = [
      { id: "top", label: "开始", after: null },
      { id: "after-a", label: "A 后", after: "a" },
      { id: "after-b-1", label: "B 后 1", after: "b" },
      { id: "after-b-2", label: "B 后 2", after: "b" },
    ];
    expect(activeDisplayRows(items, dividers)).toEqual([
      { kind: "divider", divider: dividers[0] },
      { kind: "mod", mod: items[0], index: 0 },
      { kind: "divider", divider: dividers[1] },
      { kind: "mod", mod: items[1], index: 1 },
      { kind: "divider", divider: dividers[2] },
      { kind: "divider", divider: dividers[3] },
      { kind: "mod", mod: items[2], index: 2 },
    ]);
  });

  it("指向已不在当前列表的分隔线仍显示在最前，不丢失", () => {
    const divider: ModDivider = { id: "orphan", label: "孤立", after: "missing" };
    expect(activeDisplayRows([mod("a")], [divider])).toEqual([
      { kind: "divider", divider },
      { kind: "mod", mod: mod("a"), index: 0 },
    ]);
  });
});
