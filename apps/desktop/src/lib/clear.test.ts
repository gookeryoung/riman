import { describe, expect, it } from "vitest";

import { clearKeepModIds, clearKeepPackageIds } from "./clear";

const mods = [
  { id: "base", package_id: "Ludeon.RimWorld", source: "expansion", valid: true },
  { id: "royalty", package_id: "Ludeon.RimWorld.Royalty", source: "expansion", valid: true },
  { id: "ideology", package_id: "ludeon.rimworld.ideology", source: "expansion", valid: true },
  { id: "workshop", package_id: "some.mod", source: "workshop", valid: true },
  { id: "broken-dlc", package_id: "ludeon.rimworld.biotech", source: "expansion", valid: false },
] as const;

describe("clearKeepPackageIds", () => {
  it("true 仅保留本体；false 保留本体与全部 DLC", () => {
    expect(clearKeepPackageIds(true)).toEqual(["ludeon.rimworld"]);
    expect(clearKeepPackageIds(false)).toEqual([
      "ludeon.rimworld",
      "ludeon.rimworld.royalty",
      "ludeon.rimworld.ideology",
      "ludeon.rimworld.biotech",
      "ludeon.rimworld.anomaly",
      "ludeon.rimworld.odyssey",
    ]);
  });
});

describe("clearKeepModIds", () => {
  it("按本体 / DLC 规范顺序保留，忽略无效与非官方来源", () => {
    expect(clearKeepModIds([...mods], false)).toEqual(["base", "royalty", "ideology"]);
    expect(clearKeepModIds([...mods], true)).toEqual(["base"]);
  });

  it("缺少本体时保留为空的或不含 DLC 的规范子集", () => {
    const noBase = mods.filter((mod) => mod.id !== "base");
    expect(clearKeepModIds([...noBase], true)).toEqual([]);
    expect(clearKeepModIds([...noBase], false)).toEqual(["royalty", "ideology"]);
  });
});