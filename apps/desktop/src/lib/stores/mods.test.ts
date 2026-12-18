import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ApiClient } from "../api";
import { setApiClient } from "../client";
import type { ModDetail, ModSummary } from "../types";
import { groups } from "./groups.svelte";
import { defaultQuery, expandLinkIds, ModsStore, mods } from "./mods.svelte";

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
    translation_missing: false,
    group_id: null,
    link_id: null,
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

describe("mods.applyFixPlan（ADR 0037）", () => {
  beforeEach(() => {
    mods.active.items = [];
    mods.inactive.items = [];
    mods.details = {};
    mods.active.query = defaultQuery("active");
    mods.inactive.query = defaultQuery("inactive");
    mods.dirty = false;
    mods.undoStack = [];
    mods.redoStack = [];
    groups.items = [];
    groups.links = [];
  });

  afterEach(() => {
    mods.dirty = false;
  });

  function installStub(activeItems: ModSummary[], inactiveItems: ModSummary[] = []) {
    const setCalls: string[][] = [];
    const applySort = vi.fn(async () => ({ task_id: "apply" }));
    let active = [...activeItems];
    let inactive = [...inactiveItems];
    setApiClient({
      listMods: async (query: { list?: string }) => {
        const items = query.list === "active" ? active : inactive;
        return { total: items.length, offset: 0, limit: 10_000, items };
      },
      setActive: async (ids: string[]) => {
        setCalls.push([...ids]);
        inactive = [...inactive, ...active].filter((item) => !ids.includes(item.id));
        active = ids.map((id) => active.find((item) => item.id === id) ?? summary(id));
      },
      listGroups: async () => ({ items: [] }),
      getModLinks: async () => ({ items: [] }),
      getModDividers: async () => ({ items: [] }),
      applySort,
    } as unknown as ApiClient);
    return { setCalls, applySort };
  }

  it("只提交一次 setActive、压入一步撤销、置 dirty 且不自动写盘", async () => {
    const a = summary("a");
    const b = summary("b");
    const stub = installStub([a], [b]);
    mods.active.items = [a];
    mods.inactive.items = [b];

    const result = await mods.applyFixPlan(["b", "a"]);

    expect(result).toEqual({ ok: true, stale: false });
    expect(stub.setCalls).toEqual([["b", "a"]]);
    expect(stub.applySort).not.toHaveBeenCalled();
    expect(mods.dirty).toBe(true);
    expect(mods.undoStack).toEqual([["a"]]);
    expect(mods.canUndo).toBe(true);

    await mods.undo();
    expect(stub.setCalls).toEqual([
      ["b", "a"],
      ["a"],
    ]);
  });

  it("按最新列表过滤未知 id 并报告 stale", async () => {
    const a = summary("a");
    const b = summary("b");
    const stub = installStub([a], [b]);
    mods.active.items = [a];
    mods.inactive.items = [b];

    const result = await mods.applyFixPlan(["a", "b", "ghost"]);

    expect(result).toEqual({ ok: true, stale: true });
    expect(stub.setCalls).toEqual([["a", "b"]]);
    expect(mods.undoStack).toEqual([["a"]]);
  });
});

describe("mods.applySaveOrder（ADR 0039 D7）", () => {
  function installSaveStub(activeItems: ModSummary[], inactiveItems: ModSummary[] = []) {
    const setCalls: string[][] = [];
    const applySort = vi.fn(async () => ({ task_id: "apply" }));
    let active = [...activeItems];
    let inactive = [...inactiveItems];
    setApiClient({
      listMods: async (query: { list?: string }) => {
        const items = query.list === "active" ? active : inactive;
        return { total: items.length, offset: 0, limit: 10_000, items };
      },
      setActive: async (ids: string[]) => {
        setCalls.push([...ids]);
        inactive = [...inactive, ...active].filter((item) => !ids.includes(item.id));
        active = ids.map((id) => active.find((item) => item.id === id) ?? summary(id));
      },
      listGroups: async () => ({ items: [] }),
      getModLinks: async () => ({ items: [] }),
      getModDividers: async () => ({ items: [] }),
      applySort,
    } as unknown as ApiClient);
    return { setCalls, applySort };
  }

  beforeEach(() => {
    mods.active.items = [];
    mods.inactive.items = [];
    mods.details = {};
    mods.dirty = false;
    mods.undoStack = [];
    mods.redoStack = [];
  });

  it("单次 setActive、压入一步撤销、置 dirty、清详情缓存并通知保存，不调用自动整理", async () => {
    const a = summary("a");
    const b = summary("b");
    const stub = installSaveStub([a], [b]);
    mods.active.items = [a];
    mods.inactive.items = [b];
    mods.details = { a: { id: "a" } as never };
    const onChanged = vi.fn();
    mods.onChanged = onChanged;

    const result = await mods.applySaveOrder(["b", "a"]);

    expect(result).toEqual({ ok: true, stale: false, changed: true });
    expect(stub.setCalls).toEqual([["b", "a"]]);
    expect(stub.applySort).not.toHaveBeenCalled();
    expect(mods.dirty).toBe(true);
    expect(mods.details).toEqual({});
    expect(mods.undoStack).toEqual([["a"]]);
    expect(onChanged).toHaveBeenCalledTimes(1);

    await mods.undo();
    expect(stub.setCalls).toEqual([
      ["b", "a"],
      ["a"],
    ]);
    mods.onChanged = null;
  });

  it("过滤已删除 / 未知 id 并报告 stale；顺序一致时不写列表", async () => {
    const a = summary("a");
    const b = summary("b");
    const stub = installSaveStub([a], [b]);
    mods.active.items = [a];
    mods.inactive.items = [b];

    const filtered = await mods.applySaveOrder(["a", "b", "ghost"]);
    expect(filtered).toEqual({ ok: true, stale: true, changed: true });
    expect(stub.setCalls).toEqual([["a", "b"]]);
    expect(mods.undoStack).toEqual([["a"]]);

    const same = await mods.applySaveOrder(["a", "b"]);
    expect(same).toEqual({ ok: true, stale: false, changed: false });
    expect(stub.setCalls).toEqual([["a", "b"]]);
    expect(mods.undoStack).toEqual([["a"]]);
  });

  it("过滤未知项后与当前顺序相同：stale 且 changed=false，不压撤销栈", async () => {
    const a = summary("a");
    const stub = installSaveStub([a]);
    mods.active.items = [a];

    const result = await mods.applySaveOrder(["a", "ghost"]);

    expect(result).toEqual({ ok: true, stale: true, changed: false });
    expect(stub.setCalls).toEqual([]);
    expect(mods.undoStack).toEqual([]);
    expect(mods.dirty).toBe(false);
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

describe("expandLinkIds（ADR 0032 D4）", () => {
  const linkById: Record<string, number> = { a: 1, b: 1, c: 2 };
  const members: Record<number, string[]> = { 1: ["a", "b", "hidden"], 2: ["c", "d"] };
  const linkIdOf = (id: string) => linkById[id] ?? null;
  const memberIds = (linkId: number) => members[linkId] ?? [];

  it("把联动成员扩展为整集（含隐藏成员），保序去重", () => {
    expect(expandLinkIds(["a"], linkIdOf, memberIds)).toEqual(["a", "b", "hidden"]);
    expect(expandLinkIds(["b", "a"], linkIdOf, memberIds)).toEqual(["b", "a", "hidden"]);
  });

  it("无联动成员原样返回；多选分属不同联动集时各自展开", () => {
    expect(expandLinkIds(["x"], linkIdOf, memberIds)).toEqual(["x"]);
    expect(expandLinkIds(["a", "c"], linkIdOf, memberIds)).toEqual(["a", "c", "b", "hidden", "d"]);
  });
});

describe("mods.move 联动块移动（ADR 0032 D4）", () => {
  beforeEach(() => {
    mods.active.items = [];
    mods.inactive.items = [];
    mods.details = {};
    mods.active.query = defaultQuery("active");
    mods.inactive.query = defaultQuery("inactive");
    mods.dirty = false;
    mods.undoStack = [];
    mods.redoStack = [];
    groups.items = [];
    groups.links = [];
    mods.linkView = false;
  });

  function installStub(activeItems: ModSummary[], inactiveItems: ModSummary[] = []) {
    const setCalls: string[][] = [];
    let active = [...activeItems];
    let inactive = [...inactiveItems];
    setApiClient({
      listMods: async (query: { list?: string }) => {
        const items = query.list === "active" ? active : inactive;
        return { total: items.length, offset: 0, limit: 10_000, items };
      },
      setActive: async (ids: string[]) => {
        setCalls.push([...ids]);
        inactive = active.filter((item) => !ids.includes(item.id));
        active = ids.map((id) => active.find((item) => item.id === id) ?? summary(id));
        return { ok: true };
      },
      listGroups: async () => ({ items: [] }),
      getModLinks: async () => ({ items: [] }),
      getModDividers: async () => ({ items: [] }),
    } as unknown as ApiClient);
    return { setCalls, active: () => active };
  }

  it("活动列表内拖动联动成员时整集一起移动", async () => {
    const a = { ...summary("a"), link_id: 1 };
    const b = { ...summary("b"), link_id: 1 };
    const x = summary("x");
    const y = summary("y");
    const stub = installStub([x, a, b, y]);
    mods.active.items = [x, a, b, y];
    groups.links = [{ link_id: 1, ids: ["a", "b"] }];

    await mods.move({ ids: ["a"], source: "active", target: { list: "active", index: 0 } });

    expect(stub.setCalls).toEqual([["a", "b", "x", "y"]]);
    expect(mods.dirty).toBe(true);
  });

  it("拖到未活动列表时联动成员一起停用", async () => {
    const a = { ...summary("a"), link_id: 1 };
    const b = { ...summary("b"), link_id: 1 };
    const x = summary("x");
    const y = summary("y");
    const stub = installStub([x, a, b, y]);
    mods.active.items = [x, a, b, y];
    mods.inactive.items = [];
    groups.links = [{ link_id: 1, ids: ["a", "b"] }];

    await mods.move({ ids: ["a"], source: "active", target: { list: "inactive", index: 0 } });

    expect(stub.setCalls).toEqual([["x", "y"]]);
    expect(mods.active.items.map((item) => item.id)).toEqual(["x", "y"]);
  });

  it("从未活动拖到活动列表时联动成员一起启用并落在同一位置", async () => {
    const a = { ...summary("a"), link_id: 1, active: true };
    const b = { ...summary("b"), link_id: 1, active: true };
    const x = summary("x");
    const y = summary("y");
    const stub = installStub([x, y], [a, b]);
    mods.active.items = [x, y];
    mods.inactive.items = [a, b];
    groups.links = [{ link_id: 1, ids: ["a", "b"] }];

    await mods.move({ ids: ["a"], source: "inactive", target: { list: "active", index: 1 } });

    expect(stub.setCalls).toEqual([["x", "a", "b", "y"]]);
    expect(mods.active.items.map((item) => item.id)).toEqual(["x", "a", "b", "y"]);
  });

  it("联动集跨列表时把另一端成员一起带走（活动 → 未活动）", async () => {
    const a = { ...summary("a"), link_id: 1, active: true };
    const b = { ...summary("b"), link_id: 1, active: true };
    const x = summary("x");
    const stub = installStub([x, a], [b, summary("c")]);
    mods.active.items = [x, a];
    mods.inactive.items = [b, summary("c")];
    groups.links = [{ link_id: 1, ids: ["a", "b"] }];

    await mods.move({ ids: ["a"], source: "active", target: { list: "inactive", index: 1 } });

    expect(stub.setCalls).toEqual([["x"]]);
  });

  it("联动集跨列表时把另一端活动成员并入目标块（未活动 → 活动）", async () => {
    const a = { ...summary("a"), link_id: 1, active: true };
    const b = { ...summary("b"), link_id: 1, active: true };
    const x = summary("x");
    const y = summary("y");
    const stub = installStub([x, a, y], [b]);
    mods.active.items = [x, a, y];
    mods.inactive.items = [b];
    groups.links = [{ link_id: 1, ids: ["a", "b"] }];

    await mods.move({ ids: ["b"], source: "inactive", target: { list: "active", index: 2 } });

    expect(stub.setCalls).toEqual([["x", "b", "a", "y"]]);
    expect(mods.active.items.map((item) => item.id)).toEqual(["x", "b", "a", "y"]);
  });

  it("gatherLink 把联动集聚拢到首位成员的位置；已连续时 no-op", async () => {
    const a = { ...summary("a"), link_id: 1 };
    const b = { ...summary("b"), link_id: 1 };
    const x = summary("x");
    const c = summary("c");
    const stub = installStub([a, x, b, c]);
    mods.active.items = [a, x, b, c];
    groups.links = [{ link_id: 1, ids: ["a", "b"] }];

    await mods.gatherLink(1);
    expect(stub.setCalls).toEqual([["a", "b", "x", "c"]]);

    // 刷新型 stub 的 getModLinks 返回空，这里手动恢复联动缓存以验证「已连续 no-op」分支。
    groups.links = [{ link_id: 1, ids: ["a", "b"] }];
    await mods.gatherLink(1);
    expect(stub.setCalls).toHaveLength(1);
  });

  it("undo / redo 还原活动列表顺序并维护栈", async () => {
    const a = summary("a");
    const b = summary("b");
    const c = summary("c");
    const stub = installStub([a, b, c]);
    mods.active.items = [a, b, c];

    expect(mods.canUndo).toBe(false);
    await mods.move({ ids: ["c"], source: "active", target: { list: "active", index: 0 } });
    expect(stub.setCalls).toEqual([["c", "a", "b"]]);
    expect(mods.canUndo).toBe(true);
    expect(mods.canRedo).toBe(false);

    await mods.undo();
    expect(stub.setCalls).toEqual([
      ["c", "a", "b"],
      ["a", "b", "c"],
    ]);
    expect(mods.canUndo).toBe(false);
    expect(mods.canRedo).toBe(true);

    await mods.redo();
    expect(stub.setCalls).toEqual([
      ["c", "a", "b"],
      ["a", "b", "c"],
      ["c", "a", "b"],
    ]);
    expect(mods.canUndo).toBe(true);
    expect(mods.canRedo).toBe(false);
  });
});

describe("mods.move 联动视图（ADR 0035）", () => {
  beforeEach(() => {
    mods.active.items = [];
    mods.inactive.items = [];
    mods.details = {};
    mods.active.query = defaultQuery("active");
    mods.inactive.query = defaultQuery("inactive");
    mods.dirty = false;
    mods.undoStack = [];
    mods.redoStack = [];
    mods.linkView = false;
    groups.items = [];
    groups.links = [];
  });

  afterEach(() => {
    mods.linkView = false;
  });

  function installStub(activeItems: ModSummary[], inactiveItems: ModSummary[] = []) {
    const setCalls: string[][] = [];
    let active = [...activeItems];
    let inactive = [...inactiveItems];
    setApiClient({
      listMods: async (query: { list?: string }) => {
        const items = query.list === "active" ? active : inactive;
        return { total: items.length, offset: 0, limit: 10_000, items };
      },
      setActive: async (ids: string[]) => {
        setCalls.push([...ids]);
        inactive = active.filter((item) => !ids.includes(item.id));
        active = ids.map((id) => active.find((item) => item.id === id) ?? summary(id));
        return { ok: true };
      },
      listGroups: async () => ({ items: [] }),
      getModLinks: async () => ({ items: [] }),
      getModDividers: async () => ({ items: [] }),
    } as unknown as ApiClient);
    return { setCalls };
  }

  it("按展示顺序拖动联动块到末尾，提交真实顺序并保持块内顺序", async () => {
    const a = { ...summary("a"), link_id: 1 };
    const b = { ...summary("b"), link_id: 1 };
    const x = summary("x");
    const y = summary("y");
    const stub = installStub([a, x, b, y]);
    mods.active.items = [a, x, b, y];
    groups.links = [{ link_id: 1, ids: ["a", "b"] }];
    mods.linkView = true;

    await mods.move({ ids: ["a"], source: "active", target: { list: "active", index: 3 } });

    expect(stub.setCalls).toEqual([["x", "y", "a", "b"]]);
    expect(mods.active.items.map((item) => item.id)).toEqual(["x", "y", "a", "b"]);
  });

  it("把分散的联动块拖到未联动项之前会吸附到锚点并聚合成连续块", async () => {
    const a = { ...summary("a"), link_id: 1 };
    const b = { ...summary("b"), link_id: 1 };
    const x = summary("x");
    const y = summary("y");
    const stub = installStub([a, x, b, y]);
    mods.active.items = [a, x, b, y];
    groups.links = [{ link_id: 1, ids: ["a", "b"] }];
    mods.linkView = true;

    await mods.move({ ids: ["a"], source: "active", target: { list: "active", index: 1 } });

    expect(stub.setCalls).toEqual([["a", "b", "x", "y"]]);
  });

  it("联动视图下拖动未联动项按展示位置落点", async () => {
    const a = { ...summary("a"), link_id: 1 };
    const b = { ...summary("b"), link_id: 1 };
    const x = summary("x");
    const y = summary("y");
    const stub = installStub([a, x, b, y]);
    mods.active.items = [a, x, b, y];
    groups.links = [{ link_id: 1, ids: ["a", "b"] }];
    mods.linkView = true;

    await mods.move({ ids: ["x"], source: "active", target: { list: "active", index: 0 } });

    expect(stub.setCalls).toEqual([["x", "a", "b", "y"]]);
  });

  it("从未活动拖入活动列表时按联动视图的展示块锚点插入", async () => {
    const a = { ...summary("a"), link_id: 1, active: true };
    const b = { ...summary("b"), link_id: 1, active: true };
    const x = summary("x");
    const y = summary("y");
    const stub = installStub([x, a, y], [b, summary("z")]);
    mods.active.items = [x, a, y];
    mods.inactive.items = [b, summary("z")];
    groups.links = [{ link_id: 1, ids: ["a", "b"] }];
    mods.linkView = true;

    await mods.move({ ids: ["b"], source: "inactive", target: { list: "active", index: 2 } });

    expect(stub.setCalls).toEqual([["x", "b", "a", "y"]]);
    expect(mods.active.items.map((item) => item.id)).toEqual(["x", "b", "a", "y"]);
  });
});

describe("mods 行内诊断、关系竞态与定位行（ADR 0040）", () => {
  beforeEach(() => {
    mods.active.items = [];
    mods.inactive.items = [];
    mods.active.query = defaultQuery("active");
    mods.inactive.query = defaultQuery("inactive");
    mods.active.collapsedGroups = [];
    mods.inactive.collapsedGroups = [];
    mods.diagnostics = {};
    mods.diagnosticsLoaded = false;
    mods.selectedId = null;
    mods.relations = null;
    mods.details = {};
    mods.revealRequest = null;
  });

  it("诊断读取失败静默保留旧值并清除已加载标记，成功后覆盖为合并后的标记", async () => {
    const store = new ModsStore();
    store.diagnostics = { old: { missing_dependency: true } } as never;
    store.diagnosticsLoaded = true;
    const getModDiagnostics = vi
      .fn()
      .mockRejectedValueOnce(new Error("boom"))
      .mockResolvedValueOnce({
        items: [{ id: "a", kinds: ["version_mismatch"] }],
      });
    setApiClient({ getModDiagnostics } as unknown as ApiClient);

    await store.loadDiagnostics();
    expect(store.diagnosticsLoaded).toBe(false);
    expect((store.diagnostics as Record<string, unknown>).old).toBeTruthy();

    await store.loadDiagnostics();
    expect(store.diagnosticsLoaded).toBe(true);
    expect(store.diagnostics.a).toEqual({
      missing_dependency: false,
      load_order: false,
      duplicate: false,
      version_mismatch: true,
    });
    expect((store.diagnostics as Record<string, unknown>).old).toBeUndefined();
  });

  it("切换选中会丢弃过期的关系响应，清空选择时关系也清空", async () => {
    const store = new ModsStore();
    const pending: Record<string, (value: unknown) => void> = {};
    const getModRelations = vi.fn(
      (id: string) => new Promise((resolve) => (pending[id] = resolve)),
    );
    setApiClient({
      getMod: vi.fn(async (id: string) => detail(id, null)),
      getModRelations,
    } as unknown as ApiClient);

    const first = store.select("a");
    await Promise.resolve();
    const second = store.select("b");
    expect(store.relations).toBeNull();
    pending.b!({
      id: "b",
      dependencies: [],
      dependents: [],
      linked: [],
      translations: [],
    });
    await second;
    expect(store.relations?.id).toBe("b");

    pending.a!({
      id: "a",
      dependencies: ["x"],
      dependents: [],
      linked: [],
      translations: [],
    });
    await first;
    expect(store.relations?.id).toBe("b");

    await store.select(null);
    expect(store.selectedId).toBeNull();
    expect(store.relations).toBeNull();
    expect(store.detailError).toBeNull();
  });

  it("revealMod 在列表中直接命中时只记录一次请求，折叠分组被展开", async () => {
    const store = new ModsStore();
    const target = { ...summary("target"), group_id: 7 };
    store.inactive.items = [target];
    store.inactive.collapsedGroups = [7];
    const listMods = vi.fn(async () => ({ total: 1, offset: 0, limit: 10_000, items: [target] }));
    setApiClient({ listMods } as unknown as ApiClient);

    await expect(store.revealMod("target")).resolves.toBe(true);
    expect(store.inactive.collapsedGroups).toEqual([]);
    expect(store.revealRequest).toEqual({ id: "target", list: "inactive", nonce: 1 });
    expect(listMods).not.toHaveBeenCalled();

    store.consumeReveal(1);
    expect(store.revealRequest).toBeNull();
    store.consumeReveal(1);
    expect(store.revealRequest).toBeNull();
  });

  it("revealMod 命中被当前筛选隐藏的项会重置该列表并重载后定位", async () => {
    const store = new ModsStore();
    const target = summary("hidden");
    store.active.query = { ...defaultQuery("active"), query: "filtered", group: 3 };
    const listMods = vi.fn(async (query: { list?: string; query?: string }) => {
      const all = query.list === "active" ? [target] : [];
      const items = query.query ? all.filter((item) => item.name.includes(query.query!)) : all;
      return { total: items.length, offset: 0, limit: 10_000, items };
    });
    setApiClient({ listMods } as unknown as ApiClient);

    await expect(store.revealMod("hidden")).resolves.toBe(true);
    expect(store.active.query.query).toBe("");
    expect(store.active.query.group).toBeNull();
    expect(store.active.items.map((item) => item.id)).toEqual(["hidden"]);
    expect(store.revealRequest).toEqual({ id: "hidden", list: "active", nonce: 1 });
  });

  it("revealMod 找不到模组时返回 false、不产生定位请求", async () => {
    const store = new ModsStore();
    const listMods = vi.fn(async () => ({ total: 0, offset: 0, limit: 10_000, items: [] }));
    setApiClient({ listMods } as unknown as ApiClient);

    await expect(store.revealMod("ghost")).resolves.toBe(false);
    expect(store.revealRequest).toBeNull();
    expect(listMods).toHaveBeenCalled();
  });
});