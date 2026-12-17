import { getApi } from "../client";
import { ApiError } from "../api";
import { clearKeepModIds } from "../clear";
import { errorMessage } from "../errors";
import { t } from "../i18n/index.svelte";
import type { DropPayload } from "../dnd/session";
import { insertAt, moveWithin, removeIds } from "../dnd/session";
import {
  ALL_SOURCES,
  type ListId,
  type ModAuxPatch,
  type ModDeleteAction,
  type ModDeleteResult,
  type ModDetail,
  type ModDivider,
  type ModQuery,
  type ModSummary,
  type SaveComparison,
  type SearchScope,
} from "../types";
import { toasts } from "./toast.svelte";
import { status } from "./status.svelte";
import { settings } from "./settings.svelte";
import { tasks } from "./tasks.svelte";

const PAGE_LIMIT = 10_000;
const SEARCH_DEBOUNCE_MS = 160;

function sameOrder(left: readonly string[], right: readonly string[]): boolean {
  return left.length === right.length && left.every((id, index) => id === right[index]);
}

export function defaultQuery(list: ListId): ModQuery {
  return {
    list,
    query: "",
    field: "name",
    sources: [...ALL_SOURCES],
    type: "all",
    tags: [],
    tag_mode: "any",
    include_no_tags: false,
    todds: "all",
    // 活动列表按服务端激活顺序展示，不发送排序参数；未活动列表默认按修改时间倒序浏览。
    sort: list === "inactive" ? "modified_time" : null,
    desc: list === "inactive",
    offset: 0,
    limit: PAGE_LIMIT,
  };
}

export function hasActiveFilters(query: ModQuery): boolean {
  return (
    query.query.trim().length > 0 ||
    query.sources.length !== ALL_SOURCES.length ||
    query.type !== "all" ||
    query.tags.length > 0 ||
    query.include_no_tags ||
    query.todds !== "all"
  );
}

export class ModListState {
  readonly list: ListId;
  items = $state<ModSummary[]>([]);
  total = $state(0);
  loading = $state(false);
  error = $state<string | null>(null);
  query = $state<ModQuery>(defaultQuery("inactive"));
  /** 列表行尾是否显示用户标签；与设置里的默认值解耦，切换是临时的。 */
  showTags = $state(false);
  /** 活动列表最近一次响应里的只读存档对比（其他列表为 null）。 */
  saveComparison = $state<SaveComparison | null>(null);
  onLoaded: ((items: ModSummary[]) => void) | null = null;

  private controller: AbortController | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;

  constructor(list: ListId) {
    this.list = list;
    this.query = defaultQuery(list);
  }

  setQuery(patch: Partial<ModQuery>): void {
    this.query = { ...this.query, ...patch, offset: 0 };
    this.schedule();
  }

  resetFilters(): void {
    const base = defaultQuery(this.list);
    this.query = {
      ...this.query,
      query: "",
      field: "name",
      sources: [...ALL_SOURCES],
      type: "all",
      tags: [],
      tag_mode: "any",
      include_no_tags: false,
      todds: "all",
      offset: 0,
    };
    this.query.sort = base.sort;
    this.query.desc = base.desc;
    this.schedule();
  }

  schedule(): void {
    if (this.timer) clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      this.timer = null;
      void this.load();
    }, SEARCH_DEBOUNCE_MS);
  }

  async load(quiet = false): Promise<void> {
    this.controller?.abort();
    const controller = new AbortController();
    this.controller = controller;
    if (!quiet) this.loading = true;
    this.error = null;

    try {
      const response = await getApi().listMods($state.snapshot(this.query), controller.signal);
      if (controller.signal.aborted) return;
      this.items = response.items;
      this.total = response.total;
      this.saveComparison = response.save_comparison ?? null;
      this.onLoaded?.(response.items);
    } catch (error) {
      if (controller.signal.aborted) return;
      this.error = errorMessage(error);
    } finally {
      if (this.controller === controller) {
        this.loading = false;
        this.controller = null;
      }
    }
  }
}

export class ModsStore {
  readonly active = new ModListState("active");
  readonly inactive = new ModListState("inactive");
  details = $state<Record<string, ModDetail>>({});
  selectedId = $state<string | null>(null);
  detailLoading = $state(false);
  detailError = $state<string | null>(null);
  knownTags = $state<string[]>([]);
  /** 顶栏全局搜索作用域（只存内存）；默认「全部」：同时过滤活动与未活动列表。 */
  searchScope = $state<SearchScope>("all");
  /** 内存里的活动列表或顺序已偏离磁盘上的 ModsConfig.xml；保存成功后清零（ADR 0010 I3）。 */
  dirty = $state(false);
  /** 活动列表分隔线（settings.json 的 active_mods_dividers，独立于 ModsConfig）。 */
  dividers = $state<ModDivider[]>([]);
  /** 移动后通知外层刷新 bootstrap 计数；由 App 注入，避免 store 之间循环依赖。 */
  onChanged: (() => void) | null = null;

  constructor() {
    this.active.onLoaded = (items) => this.rememberTags(items);
    this.inactive.onLoaded = (items) => this.rememberTags(items);
  }

  get selectedDetail(): ModDetail | null {
    return this.selectedId ? (this.details[this.selectedId] ?? null) : null;
  }

  rememberTags(items: readonly ModSummary[]): void {
    const merged = new Set(this.knownTags);
    for (const item of items) for (const tag of item.tags) merged.add(tag);
    const next = [...merged].sort((a, b) => a.localeCompare(b, "zh-Hans-CN"));
    if (next.length !== this.knownTags.length) this.knownTags = next;
  }

  /** 顶栏全局搜索：作用域为「全部」时同时写入两栏，否则只写对应列表。 */
  setSearchQuery(query: string): void {
    if (this.searchScope === "all") {
      this.syncSearchQuery(query);
      return;
    }
    this.listState(this.searchScope).setQuery({ query });
  }

  /** 切换顶栏搜索作用域；切到「全部」时以当前作用域列表的搜索词统一两栏。 */
  setSearchScope(scope: SearchScope): void {
    const previous = this.searchScope;
    if (scope === previous) return;
    if (scope === "all" && previous !== "all") {
      this.syncSearchQuery(this.listState(previous).query.query);
    }
    this.searchScope = scope;
  }

  /** 列内搜索：作用域为「全部」时两栏共用同一搜索词，否则只改该列表。 */
  setListQuery(list: ListId, query: string): void {
    if (this.searchScope === "all") {
      this.syncSearchQuery(query);
      return;
    }
    this.listState(list).setQuery({ query });
  }

  /** 清空某列表的筛选条件；作用域为「全部」时两栏共用的搜索词一并清空。 */
  resetListFilters(list: ListId): void {
    this.listState(list).resetFilters();
    if (this.searchScope === "all") {
      const other = list === "active" ? this.inactive : this.active;
      if (other.query.query !== "") other.setQuery({ query: "" });
    }
  }

  private syncSearchQuery(query: string): void {
    if (this.active.query.query !== query) this.active.setQuery({ query });
    if (this.inactive.query.query !== query) this.inactive.setQuery({ query });
  }

  private listState(list: ListId): ModListState {
    return list === "active" ? this.active : this.inactive;
  }

  async loadAll(): Promise<void> {
    await Promise.all([this.active.load(), this.inactive.load(), this.loadDividers()]);
    this.maybeCheckWorkshopUpdates();
  }

  async refreshAll(): Promise<void> {
    await Promise.all([
      this.active.load(true),
      this.inactive.load(true),
      this.loadDividers(),
    ]);
    this.maybeCheckWorkshopUpdates();
  }

  async loadDividers(): Promise<void> {
    try {
      const response = await getApi().getModDividers();
      this.dividers = response.items;
    } catch {
      // 分隔线读取失败不阻塞模组列表；下次刷新或修改会再试。
    }
  }

  private async putDividers(next: ModDivider[]): Promise<boolean> {
    try {
      const saved = await getApi().putModDividers({ items: next });
      this.dividers = saved.items;
      return true;
    } catch (error) {
      toasts.push(errorMessage(error), "error");
      return false;
    }
  }

  async addDivider(): Promise<void> {
    const id = `divider-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
    const after = this.active.items.at(-1)?.id ?? null;
    await this.putDividers([
      ...this.dividers.map((item) => ({ ...item })),
      { id, label: t("dividers.default_label"), after },
    ]);
  }

  async renameDivider(id: string, rawLabel: string): Promise<void> {
    const label = rawLabel.trim();
    if (!label || label.length > 80) {
      toasts.push(t("dividers.error.label"), "error");
      return;
    }
    const next = this.dividers.map((item) => (item.id === id ? { ...item, label } : { ...item }));
    await this.putDividers(next);
  }

  async removeDivider(id: string): Promise<void> {
    await this.putDividers(
      this.dividers.filter((item) => item.id !== id).map((item) => ({ ...item })),
    );
  }

  async moveDivider(id: string, after: string | null): Promise<void> {
    const current = this.dividers.find((item) => item.id === id);
    if (!current || current.after === after) return;
    const next = this.dividers.map((item) =>
      item.id === id ? { ...item, after } : { ...item },
    );
    await this.putDividers(next);
  }

  private workshopCheckInFlight = false;
  private workshopCheckStartedAt = 0;

  /**
   * P3（ADR 0018 D7）：列表刷新成功后按 `steam_mods_update_check` 自动检查 Workshop 更新。
   * 失败只弹 toast、不阻塞列表；409（已有未终态检查任务）静默忽略；30 秒冷却避免刷新回环。
   */
  maybeCheckWorkshopUpdates(): void {
    if (!settings.data.steam_mods_update_check) return;
    if (this.workshopCheckInFlight) return;
    if (this.active.error || this.inactive.error) return;
    if (Date.now() - this.workshopCheckStartedAt < 30_000) return;
    if (
      tasks.items.some(
        (item) =>
          item.kind === "workshop_update" &&
          (item.status === "queued" || item.status === "running"),
      )
    ) {
      return;
    }
    this.workshopCheckStartedAt = Date.now();
    this.workshopCheckInFlight = true;
    void getApi()
      .checkWorkshopUpdates()
      .catch((error: unknown) => {
        if (error instanceof ApiError && error.status === 409) return;
        toasts.push(errorMessage(error), "error");
      })
      .finally(() => {
        this.workshopCheckInFlight = false;
      });
  }

  /** 取模组的 Workshop 编号：优先详情缓存，没有则请求详情并写入缓存。 */
  async lookupPublishedFileId(id: string): Promise<string | null> {
    const cached = this.details[id]?.published_file_id;
    if (cached) return cached;
    try {
      const detail = await getApi().getMod(id);
      this.details = { ...this.details, [id]: detail };
      return detail.published_file_id;
    } catch {
      return null;
    }
  }

  async select(id: string | null): Promise<void> {
    if (!id) {
      this.selectedId = null;
      this.detailError = null;
      return;
    }
    this.selectedId = id;
    this.detailError = null;
    if (this.details[id]) {
      this.detailLoading = false;
      return;
    }
    this.detailLoading = true;
    try {
      const detail = await getApi().getMod(id);
      this.details = { ...this.details, [id]: detail };
    } catch (error) {
      if (this.selectedId === id) this.detailError = errorMessage(error);
    } finally {
      if (this.selectedId === id) this.detailLoading = false;
    }
  }

  /** 批量保存同一组元数据（多选改颜色等）；逐项调用既有接口并回写缓存。 */
  async patchAuxMany(ids: readonly string[], patch: ModAuxPatch): Promise<void> {
    const unique = [...new Set(ids)];
    if (unique.length === 0) return;
    const updated: ModDetail[] = [];
    let failure: unknown = null;
    for (const id of unique) {
      try {
        updated.push(await getApi().patchModAux(id, patch));
      } catch (error) {
        failure = error;
        break;
      }
    }
    if (updated.length > 0) {
      const byId = new Map(updated.map((item) => [item.id, item]));
      this.details = {
        ...this.details,
        ...Object.fromEntries(updated.map((item) => [item.id, item])),
      };
      const apply = (items: ModSummary[]): ModSummary[] =>
        items.map((item) => {
          const next = byId.get(item.id);
          return next ? { ...item, color: next.color, tags: next.tags } : item;
        });
      this.active.items = apply(this.active.items);
      this.inactive.items = apply(this.inactive.items);
      this.rememberTags(updated);
    }
    if (failure) throw failure;
  }

  /** 保存颜色 / 标签 / 备注 / 忽略警告；同步详情缓存与两个列表里的摘要字段。 */
  async patchAux(id: string, patch: ModAuxPatch): Promise<void> {
    await this.patchAuxMany([id], patch);
  }

  /** 批量删除模组（ADR 0020）；成功后剔除详情缓存、重载列表并通知外层刷新计数。 */
  async deleteMods(action: ModDeleteAction, ids: readonly string[]): Promise<ModDeleteResult> {
    const unique = [...new Set(ids)];
    const result = await getApi().deleteMods(action, unique);
    if (result.deleted.length > 0) {
      const removed = new Set(result.deleted);
      const nextDetails = { ...this.details };
      for (const id of removed) delete nextDetails[id];
      this.details = nextDetails;
      if (this.selectedId && removed.has(this.selectedId)) {
        this.selectedId = null;
        this.detailError = null;
        this.detailLoading = false;
      }
      await this.refreshAll();
      this.onChanged?.();
    }
    if (result.subscription_task_id) await tasks.load();
    return result;
  }

  async toggleActive(id: string): Promise<void> {
    const source: ListId = this.active.items.some((item) => item.id === id) ? "active" : "inactive";
    const target: ListId = source === "active" ? "inactive" : "active";
    const targetLength = target === "active" ? this.active.items.length : this.inactive.items.length;
    await this.move({ ids: [id], source, target: { list: target, index: targetLength } });
  }

  /** 启用 / 禁用 / 置顶 / 置底等操作入口（右键菜单与详情抽屉共用）。 */
  async moveToEdge(id: string, active: boolean, edge: "top" | "bottom"): Promise<void> {
    const source: ListId = active ? "active" : "inactive";
    const index = edge === "top" ? 0 : this.active.items.length;
    await this.move({ ids: [id], source, target: { list: "active", index } });
  }

  async clearActive(clearMovesDlc = false): Promise<void> {
    try {
      status.set(t("status.loading"), "info", 0);
      // 取全量列表（含筛选隐藏项）再按本体 / DLC 规则决定保留项。
      const [activePage, inactivePage] = await Promise.all([
        getApi().listMods(defaultQuery("active")),
        getApi().listMods(defaultQuery("inactive")),
      ]);
      const activeAll = await this.collectAll("active", activePage);
      const inactiveAll = await this.collectAll("inactive", inactivePage);
      const keep = clearKeepModIds([...activeAll, ...inactiveAll], clearMovesDlc);
      const changed = !sameOrder(activeAll.map((item) => item.id), keep);
      if (changed) {
        await getApi().setActive(keep);
        this.dirty = true;
      }
      await this.refreshAll();
      this.onChanged?.();
      status.set(t("status.cleared"), "success");
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
    }
  }

  private async collectAll(
    list: ListId,
    first: { total: number; items: ModSummary[] },
  ): Promise<ModSummary[]> {
    const items = [...first.items];
    while (items.length < first.total) {
      const page = await getApi().listMods({
        ...defaultQuery(list),
        offset: items.length,
        limit: PAGE_LIMIT,
      });
      if (page.items.length === 0) break;
      items.push(...page.items);
    }
    return items;
  }

  /**
   * 应用一次拖拽结果：
   * 1. 乐观更新两个列表，界面立即响应；
   * 2. 活动列表顺序变化时提交完整顺序（筛选生效时先取全量 id，避免把隐藏项丢掉）；
   * 3. 后台重载，以 server 为准。
   */
  async move(payload: DropPayload): Promise<void> {
    if (payload.ids.length === 0) return;
    const sourceState = payload.source === "active" ? this.active : this.inactive;
    const targetState = payload.target.list === "active" ? this.active : this.inactive;
    const moving = sourceState.items.filter((item) => payload.ids.includes(item.id));
    if (moving.length === 0) return;

    const flagged = moving.map((item) => ({ ...item, active: payload.target.list === "active" }));

    const touchesActive = payload.source === "active" || payload.target.list === "active";
    // 先取锚点与全量顺序，再做乐观更新：锚点必须来自更新前的列表。
    const anchorId =
      payload.target.list === "active"
        ? (this.active.items[payload.target.index]?.id ?? null)
        : null;
    const orderPromise = touchesActive ? this.computeActiveOrder(payload, anchorId) : null;

    if (sourceState === targetState) {
      sourceState.items = moveWithin(sourceState.items, payload.ids, payload.target.index);
    } else {
      sourceState.items = removeIds(sourceState.items, payload.ids);
      targetState.items = insertAt(targetState.items, payload.target.index, flagged);
    }
    for (const id of payload.ids) delete this.details[id];

    if (!orderPromise) {
      status.set(t("status.moved", { count: payload.ids.length }), "success");
      return;
    }

    try {
      const next = await orderPromise;
      if (!next.changed) {
        await this.refreshAll();
        return;
      }
      await getApi().setActive(next.order);
      this.dirty = true;
      await this.refreshAll();
      this.onChanged?.();
      status.set(t("status.moved", { count: payload.ids.length }), "success");
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
      await this.refreshAll();
    }
  }

  private async computeActiveOrder(
    payload: DropPayload,
    anchorId: string | null,
  ): Promise<{ order: string[]; changed: boolean }> {
    const all = await getApi().listMods({
      ...defaultQuery("active"),
      limit: PAGE_LIMIT,
    });
    const previous = all.items.map((item) => item.id);
    const base = previous.filter((id) => !payload.ids.includes(id));
    if (payload.target.list !== "active") {
      return { order: base, changed: !sameOrder(previous, base) };
    }

    let index = payload.target.index;
    if (hasActiveFilters(this.active.query)) {
      let anchor = anchorId;
      if (anchor && payload.ids.includes(anchor)) {
        const visible = this.active.items.filter((item) => !payload.ids.includes(item.id));
        anchor = visible[payload.target.index]?.id ?? null;
      }
      if (anchor) {
        const position = base.indexOf(anchor);
        index = position >= 0 ? position : base.length;
      } else {
        index = base.length;
      }
    }
    const order = insertAt(base, index, payload.ids);
    return { order, changed: !sameOrder(previous, order) };
  }
}

export const mods = new ModsStore();