import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ApiClient } from "../api";
import { setApiClient } from "../client";
import type { ModDetail, ModSummary } from "../types";
import { defaultQuery, ModsStore, mods } from "./mods.svelte";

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
    todds_converted: false,
    todds_converted_at: null,
    todds_converted_source: null,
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
    expect(defaultQuery("active").todds).toBe("all");
  });
});

describe("mods 全局搜索作用域", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    mods.searchScope = "all";
    mods.active.query = defaultQuery("active");
    mods.inactive.query = defaultQuery("inactive");
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("默认作用域为全部", () => {
    expect(new ModsStore().searchScope).toBe("all");
  });

  it("全部作用域下搜索词同时写入活动与未活动列表", () => {
    mods.setSearchQuery("foo");
    expect(mods.active.query.query).toBe("foo");
    expect(mods.inactive.query.query).toBe("foo");
  });

  it("单栏作用域只写入对应列表", () => {
    mods.setSearchScope("active");
    mods.setSearchQuery("foo");
    mods.setListQuery("inactive", "left");
    expect(mods.active.query.query).toBe("foo");
    expect(mods.inactive.query.query).toBe("left");
  });

  it("切换到全部时用当前作用域列表的搜索词统一两栏", () => {
    mods.setSearchScope("inactive");
    mods.setListQuery("inactive", "bar");
    mods.setSearchScope("all");
    expect(mods.active.query.query).toBe("bar");
    expect(mods.inactive.query.query).toBe("bar");
  });

  it("全部作用域下列内搜索与清除筛选都会同步两栏", () => {
    mods.setListQuery("inactive", "baz");
    expect(mods.active.query.query).toBe("baz");
    expect(mods.inactive.query.query).toBe("baz");

    mods.active.query = { ...mods.active.query, tags: ["qol"] };
    mods.resetListFilters("active");
    expect(mods.active.query.tags).toEqual([]);
    expect(mods.active.query.query).toBe("");
    expect(mods.inactive.query.query).toBe("");
  });
});

describe("mods.dirty 只在活动列表实际变化时置位", () => {
  beforeEach(() => {
    mods.active.items = [];
    mods.inactive.items = [];
    mods.details = {};
    mods.active.query = defaultQuery("active");
    mods.inactive.query = defaultQuery("inactive");
    mods.dirty = false;
  });

  afterEach(() => {
    mods.dirty = false;
  });

  function installStub(activeItems: ModSummary[], inactiveItems: ModSummary[] = []) {
    const setCalls: string[][] = [];
    let active = [...activeItems];
    setApiClient({
      listMods: async (query: { list?: string }) => {
        const items = query.list === "active" ? active : inactiveItems;
        return { total: items.length, offset: 0, limit: 10_000, items };
      },
      setActive: async (ids: string[]) => {
        setCalls.push([...ids]);
        active = ids.map((id) => activeItems.find((item) => item.id === id) ?? summary(id));
      },
    } as unknown as ApiClient);
    return { setCalls };
  }

  function expansion(id: string, packageId: string): ModSummary {
    return { ...summary(id), package_id: packageId, source: "expansion" };
  }

  it("拖到同位置不调用 setActive，不标未保存", async () => {
    const first = summary("a");
    const second = summary("b");
    const stub = installStub([first, second]);
    mods.active.items = [first, second];

    await mods.move({ ids: ["b"], source: "active", target: { list: "active", index: 1 } });

    expect(stub.setCalls).toEqual([]);
    expect(mods.dirty).toBe(false);
  });

  it("活动列表实际重排时调用 setActive 并标未保存", async () => {
    const first = summary("a");
    const second = summary("b");
    const stub = installStub([first, second]);
    mods.active.items = [first, second];

    await mods.move({ ids: ["b"], source: "active", target: { list: "active", index: 0 } });

    expect(stub.setCalls).toEqual([["b", "a"]]);
    expect(mods.dirty).toBe(true);
  });

  it("清除时只剩保留项不标未保存", async () => {
    const base = expansion("base", "ludeon.rimworld");
    const stub = installStub([base]);
    mods.active.items = [base];

    await mods.clearActive(false);

    expect(stub.setCalls).toEqual([]);
    expect(mods.dirty).toBe(false);
  });

  it("清除移除活动模组时标未保存", async () => {
    const base = expansion("base", "ludeon.rimworld");
    const extra = summary("extra");
    const stub = installStub([base, extra]);
    mods.active.items = [base, extra];

    await mods.clearActive(false);

    expect(stub.setCalls).toEqual([["base"]]);
    expect(mods.dirty).toBe(true);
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