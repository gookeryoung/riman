import { describe, expect, it } from "vitest";

import type { WorkshopUpdateItem } from "./types";
import {
  groupWorkshopUpdates,
  pfidsForSource,
  pruneSelection,
  workshopSourceLabelKey,
  workshopStateLabelKey,
} from "./workshopUpdates";

function item(patch: Partial<WorkshopUpdateItem>): WorkshopUpdateItem {
  return {
    id: "a",
    published_file_id: "111",
    name: "Mod",
    package_id: "author.mod",
    source: "workshop",
    internal_time: 100,
    external_time: 200,
    state: "update_available",
    ...patch,
  };
}

describe("workshopUpdates helpers", () => {
  it("按固定状态顺序分组并丢弃空组", () => {
    const groups = groupWorkshopUpdates([
      item({ id: "c", state: "needs_check", external_time: 0 }),
      item({ id: "a", state: "update_available" }),
      item({ id: "b", state: "needs_download", internal_time: 0 }),
    ]);
    expect(groups.map((group) => group.state)).toEqual([
      "update_available",
      "needs_download",
      "needs_check",
    ]);
    expect(groups[0]?.items.map((entry) => entry.id)).toEqual(["a"]);
    expect(groupWorkshopUpdates([item({ state: "update_available" })])).toHaveLength(1);
  });

  it("按来源提取所选 pfid 并去重保序", () => {
    const items = [
      item({ id: "a", published_file_id: "111", source: "workshop" }),
      item({ id: "b", published_file_id: "222", source: "steamcmd" }),
      item({ id: "c", published_file_id: "222", source: "steamcmd" }),
      item({ id: "d", published_file_id: "333", source: "steamcmd" }),
    ];
    expect(pfidsForSource(items, ["d", "b", "c", "a"], "steamcmd")).toEqual(["222", "333"]);
    expect(pfidsForSource(items, ["a", "b"], "workshop")).toEqual(["111"]);
    expect(pfidsForSource(items, [], "workshop")).toEqual([]);
  });

  it("刷新后移除失效选择并映射 i18n key", () => {
    const items = [item({ id: "a" }), item({ id: "b" })];
    expect(pruneSelection(items, ["b", "gone", "a"])).toEqual(["b", "a"]);
    expect(workshopStateLabelKey("needs_download")).toBe("workshop.updates.state.needs_download");
    expect(workshopSourceLabelKey("steamcmd")).toBe("workshop.updates.source.steamcmd");
  });
});