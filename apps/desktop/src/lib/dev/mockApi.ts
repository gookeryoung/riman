import { ApiError, type ApiClient } from "../api";
import type {
  Bootstrap,
  DbKey,
  DetectedPaths,
  InstancePaths,
  ModDetail,
  ModSummary,
  PlayerLogReport,
  RulesDocument,
  RulesSource,
  SettingsSummary,
  Task,
} from "../types";
import { createFixture, createPlayerLog, createRulesDocuments, filterAndSort } from "./fixtures";
import { computeLogStats } from "../logs";

const DELAY_MS = 60;

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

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
    theme: "light",
    locale: "zh",
    mod_type_filter: true,
    show_tags: false,
    show_startup_impact: false,
    sorting_algorithm: "Topological",
  };
  const tasks: Task[] = [];
  const dbs = fixture.dbs.map((db) => ({ ...db }));
  const rules: Record<RulesSource, RulesDocument> = createRulesDocuments(mods);
  const playerLog = createPlayerLog();
  const instanceNames = ["Demo", "Alt"];
  let currentInstance = "Demo";
  let instancePaths: InstancePaths = {
    name: currentInstance,
    game_folder: "/demo/RimWorld",
    config_folder: "/demo/RimWorld/Config",
    local_folder: "/demo/RimWorld/Mods",
    workshop_folder: "/demo/workshop/content/294100",
  };
  const detectedPaths: DetectedPaths = {
    game_folder: instancePaths.game_folder,
    config_folder: instancePaths.config_folder,
    local_folder: instancePaths.local_folder,
    workshop_folder: instancePaths.workshop_folder,
  };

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
      instance: {
        name: currentInstance,
        path_hash: `demo-instance-${currentInstance.toLowerCase()}`,
      },
      counts: {
        active: active.length,
        inactive: mods.length - active.length,
        total: mods.length,
        warnings: mods.filter((mod) => mod.warnings.length > 0).length,
        errors: mods.filter((mod) => mod.errors.length > 0).length,
      },
      dbs,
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

    async getInstance() {
      await wait(DELAY_MS / 3);
      return { ...instancePaths, name: currentInstance };
    },

    async listInstances() {
      await wait(DELAY_MS / 4);
      return {
        current: currentInstance,
        items: instanceNames.map((name) => ({ name, current: name === currentInstance })),
      };
    },

    async switchInstance(name) {
      await wait(DELAY_MS / 2);
      if (!instanceNames.includes(name)) {
        throw new ApiError("not_found", `没有名为 ${name} 的实例`, 404);
      }
      currentInstance = name;
      instancePaths = { ...instancePaths, name };
      return {
        current: currentInstance,
        items: instanceNames.map((item) => ({ name: item, current: item === currentInstance })),
      };
    },

    async patchInstancePaths(patch) {
      await wait(DELAY_MS / 3);
      instancePaths = { ...instancePaths, ...patch };
      return { ...instancePaths };
    },

    async detectInstancePaths() {
      await wait(DELAY_MS / 3);
      return { ...detectedPaths };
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

    async getRules(source) {
      await wait(DELAY_MS);
      return clone(rules[source]);
    },

    async putRules(source, document) {
      await wait(DELAY_MS * 2);
      const next = clone(document);
      next.timestamp = Math.floor(Date.now() / 1000);
      rules[source] = next;
      return clone(next);
    },

    async updateDb(key: DbKey) {
      await wait(DELAY_MS * 8);
      const db = dbs.find((item) => item.key === key);
      if (!db) throw new Error(`unknown db ${key}`);
      db.version += 1;
      db.entries += 17;
      db.updated_at = Math.floor(Date.now() / 1000);
      const task: Task = {
        id: `demo-db-${key}`,
        kind: "db",
        status: "succeeded",
        progress: 100,
        message: `Demo ${key} rebuild finished`,
        started_at: Math.floor(Date.now() / 1000),
        finished_at: Math.floor(Date.now() / 1000),
      };
      tasks.unshift(task);
      return { task_id: task.id };
    },

    async getPlayerLog(tail = 5000) {
      await wait(DELAY_MS);
      const keep = Math.min(Math.max(tail, 100), playerLog.lines.length);
      const lines = playerLog.lines.slice(-keep);
      return { ...playerLog, lines, stats: computeLogStats(lines) };
    },

    async importRentry(link) {
      await wait(DELAY_MS * 2);
      if (!/^https:\/\/rentry\.co\/[A-Za-z0-9._-]+(?:\/(?:raw|edit))?\/?$/.test(link.trim())) {
        throw new ApiError("invalid_request", "请输入合法的 https://rentry.co/... 链接", 400);
      }
      const active = activeMods();
      return {
        package_ids: active.map((mod) => mod.package_id),
        published_file_ids: [],
        active: active.map((mod) => mod.id),
        inactive: inactiveMods().map((mod) => mod.id),
        missing: [],
        not_installed: [],
        skipped_invalid: [],
      };
    },

    async uploadRentry(options = {}) {
      await wait(DELAY_MS * 2);
      if (activeOrder.length === 0) {
        throw new ApiError("invalid_request", "活动列表为空，无法上传", 400);
      }
      return {
        url: "https://rentry.co/rimsort-demo",
        mod_count: activeOrder.length,
        truncated: options.truncate ?? false,
      };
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