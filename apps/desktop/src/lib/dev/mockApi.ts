import type { ApiClient } from "../api";
import type { Bootstrap, ModDetail, ModSummary, SettingsSummary, Task } from "../types";
import { createFixture, filterAndSort } from "./fixtures";

const DELAY_MS = 60;

function wait(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(new DOMException("Aborted", "AbortError"));
      return;
    }
    const timer = setTimeout(resolve, ms);
    signal?.addEventListener(
      "abort",
      () => {
        clearTimeout(timer);
        reject(new DOMException("Aborted", "AbortError"));
      },
      { once: true },
    );
  });
}

/**
 * 只在 `import.meta.env.DEV && ?mock=1` 时加载的假实现。
 * 生产构建里 `runtime.ts` 的死分支会把整个模块摇掉，不进包体。
 */
export function createMockApi(): ApiClient {
  const fixture = createFixture();
  const mods: ModSummary[] = fixture.mods;
  const byId = new Map(mods.map((mod) => [mod.id, mod]));
  let activeOrder = mods.filter((mod) => mod.active).map((mod) => mod.id);
  let settings: SettingsSummary = {
    theme: "dark",
    locale: "zh",
    mod_type_filter: true,
    show_tags: false,
    show_startup_impact: false,
    sorting_algorithm: "Topological",
  };
  const tasks: Task[] = [];

  function activeMods(): ModSummary[] {
    return activeOrder.map((id) => byId.get(id)).filter((mod): mod is ModSummary => Boolean(mod));
  }

  function inactiveMods(): ModSummary[] {
    return mods.filter((mod) => !activeOrder.includes(mod.id));
  }

  function bootstrap(): Bootstrap {
    const active = activeMods();
    return {
      version: "0.1.0-demo",
      instance: { name: "Demo", path_hash: "demo-instance" },
      counts: {
        active: active.length,
        inactive: mods.length - active.length,
        total: mods.length,
        warnings: mods.filter((mod) => mod.warnings.length > 0).length,
        errors: mods.filter((mod) => mod.errors.length > 0).length,
      },
      dbs: fixture.dbs,
      read_only: false,
      read_only_reason: null,
      settings: { ...settings },
    };
  }

  return {
    async health() {
      await wait(DELAY_MS / 3);
      return { status: "ok", version: "0.1.0-demo" };
    },

    async bootstrap() {
      await wait(DELAY_MS);
      return bootstrap();
    },

    async listMods(query, signal) {
      await wait(DELAY_MS, signal);
      const base = query.list === "active" ? activeMods() : inactiveMods();
      const ordered = filterAndSort(base, query, query.list === "active" ? activeOrder : undefined);
      return {
        total: ordered.length,
        offset: query.offset,
        limit: query.limit,
        items: ordered.slice(query.offset, query.offset + query.limit),
      };
    },

    async getMod(id) {
      await wait(DELAY_MS / 2);
      const detail: ModDetail | null = fixture.detail(id);
      if (!detail) throw new Error(`unknown mod ${id}`);
      return { ...detail, active: activeOrder.includes(id) };
    },

    async setActive(active) {
      await wait(DELAY_MS);
      const known = active.filter((id) => byId.has(id));
      activeOrder = [...new Set(known)];
    },

    async startSort() {
      await wait(DELAY_MS * 2);
      activeOrder = [...activeOrder].sort((a, b) =>
        (byId.get(a)?.name ?? "").localeCompare(byId.get(b)?.name ?? ""),
      );
      const task: Task = {
        id: "demo-sort",
        kind: "sort",
        status: "succeeded",
        progress: 100,
        message: "Demo sort finished",
        started_at: Math.floor(Date.now() / 1000),
        finished_at: Math.floor(Date.now() / 1000),
      };
      tasks.unshift(task);
      return { task_id: task.id };
    },

    async applySort() {
      await wait(DELAY_MS * 2);
      const task: Task = {
        id: "demo-save",
        kind: "apply",
        status: "succeeded",
        progress: 100,
        message: "Demo write-back finished",
        started_at: Math.floor(Date.now() / 1000),
        finished_at: Math.floor(Date.now() / 1000),
      };
      tasks.unshift(task);
      return { task_id: task.id };
    },

    async getSettings() {
      await wait(DELAY_MS / 3);
      return { ...settings };
    },

    async patchSettings(patch) {
      await wait(DELAY_MS / 3);
      settings = { ...settings, ...patch };
      return { ...settings };
    },

    async listTasks() {
      await wait(DELAY_MS / 3);
      return { items: [...tasks] };
    },

    async cancelTask(id) {
      await wait(DELAY_MS / 3);
      const task = tasks.find((item) => item.id === id);
      if (task) task.status = "cancelled";
    },

    subscribeEvents(_onEvent, signal) {
      return new Promise<void>((resolve) => {
        if (signal?.aborted) {
          resolve();
          return;
        }
        signal?.addEventListener("abort", () => resolve(), { once: true });
      });
    },
  };
}