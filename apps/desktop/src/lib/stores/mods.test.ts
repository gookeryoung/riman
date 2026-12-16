import { beforeEach, describe, expect, it } from "vitest";

import type { ApiClient } from "../api";
import { setApiClient } from "../client";
import type { ModDetail, ModSummary } from "../types";
import { defaultQuery, mods } from "./mods.svelte";

function summary(id: string): ModSummary {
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
    active: false,
    color: null,
    tags: [],
    warnings: [],
    errors: [],
    updated_at: null,
  };
}

function detail(id: string, color: string | null): ModDetail {
  return { ...summary(id), color, tags: [], ignore_warnings: false } as unknown as ModDetail;
}

describe("defaultQuery", () => {
  it("活动列表不请求排序（保持激活顺序），未活动列表按修改时间倒序", () => {
    expect(defaultQuery("active").sort).toBeNull();
    expect(defaultQuery("active").desc).toBe(false);
    expect(defaultQuery("inactive").sort).toBe("modified_time");
    expect(defaultQuery("inactive").desc).toBe(true);
  });
});

describe("mods.patchAuxMany", () => {
  beforeEach(() => {
    mods.active.items = [];
    mods.inactive.items = [];
    mods.details = {};
    mods.knownTags = [];
  });

  it("把同一份 patch 依次应用到所有选中模组并回写列表缓存", async () => {
    const calls: Array<{ id: string; patch: unknown }> = [];
    setApiClient({
      patchModAux: async (id: string, patch: { color?: string | null }) => {
        calls.push({ id, patch });
        return detail(id, patch.color ?? null);
      },
    } as unknown as ApiClient);
    mods.inactive.items = [summary("a"), summary("b"), summary("c")];

    await mods.patchAuxMany(["a", "c"], { color: "#ff0000" });

    expect(calls).toEqual([
      { id: "a", patch: { color: "#ff0000" } },
      { id: "c", patch: { color: "#ff0000" } },
    ]);
    expect(mods.inactive.items.map((item) => item.color)).toEqual([
      "#ff0000",
      null,
      "#ff0000",
    ]);
    expect(mods.details.a?.color).toBe("#ff0000");
    expect(mods.details.c?.color).toBe("#ff0000");
  });
});