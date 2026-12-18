import { getApi } from "../client";
import { ApiError } from "../api";
import { clearKeepModIds } from "../clear";
import { errorMessage } from "../errors";
import { t } from "../i18n/index.svelte";
import type { DropPayload } from "../dnd/session";
import { insertAt, moveWithin, removeIds } from "../dnd/session";
import { groupLinkedItems, resolveDisplayAnchor } from "../list/linkedView";
import { issueFlagsFromItems } from "../list/diagnostics";
import {
  ALL_SOURCES,
  type ListId,
  type ModAuxPatch,
  type ModDeleteAction,
  type ModDeleteResult,
  type ModDetail,
  type ModDivider,
  type ModIssueFlags,
  type ModQuery,
  type ModRelations,
  type ModSummary,
  type SaveComparison,
  type SearchScope,
} from "../types";
import { toasts } from "./toast.svelte";
import { status } from "./status.svelte";
import { settings } from "./settings.svelte";
import { tasks } from "./tasks.svelte";
import { groups } from "./groups.svelte";

const PAGE_LIMIT = 10_000;
const SEARCH_DEBOUNCE_MS = 160;
/** 撤销 / 重做栈的深度上限（ADR 0032 D7）。 */
const MAX_HISTORY = 50;

function sameOrder(left: readonly string[], right: readonly string[]): boolean {
  return left.length === right.length && left.every((id, index) => id === right[index]);
}

/**
 * 活动列表内拖动联动成员时，把 ids 扩展为所在联动集的全部成员（ADR 0032 D4）。
 * `linkIdOf` 给出某 id 所属联动集（无则 null），`memberIds` 给出某联动集的成员；
 * 结果保序去重：原有 ids 在前，新扩进来的成员按 `memberIds` 顺序追加。
 */
export function expandLinkIds(
  ids: readonly string[],
  linkIdOf: (id: string) => number | null,
  memberIds: (linkId: number) => readonly string[],
): string[] {
  const out = [...ids];
  const seen = new Set(out);
  const linkIds = new Set<number>();
  for (const id of ids) {
    const linkId = linkIdOf(id);
    if (linkId !== null) linkIds.add(linkId);
  }
  for (const linkId of linkIds) {
    for (const member of memberIds(linkId)) {
      if (!seen.has(member)) {
        seen.add(member);
        out.push(member);
      }
    }
  }
  return out;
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
    group: null,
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
    query.todds !== "all" ||
    query.group !== null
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
  /** 未启用列表里被折叠的分组 id（仅未启用列表、仅内存态，ADR 0032 D6）。 */
  collapsedGroups = $state<number[]>([]);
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
      group: null,
      offset: 0,
    };
    this.query.sort = base.sort;
    this.query.desc = base.desc;
    this.collapsedGroups = [];
    this.schedule();
  }

  toggleGroupCollapsed(groupId: number): void {
    this.collapsedGroups = this.collapsedGroups.includes(groupId)
      ? this.collapsedGroups.filter((id) => id !== groupId)
      : [...this.collapsedGroups, groupId];
  }

  expandAllGroups(): void {
    this.collapsedGroups = [];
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

  /** 立即清空筛选与折叠状态并重载（定位行用，取消待触发的防抖加载）。 */
  async resetFiltersAndLoad(): Promise<void> {
    if (this.timer) {
      clearTimeout(this.timer);
      this.timer = null;
    }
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
      group: null,
      offset: 0,
      sort: base.sort,
      desc: base.desc,
    };
    this.collapsedGroups = [];
    await this.load(true);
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
  /** 可切换的联动视图（仅内存态，ADR 0035）：列表按联动集聚拢展示并画连线，不改实际加载顺序。 */
  linkView = $state(false);
  /** 内存里的活动列表或顺序已偏离磁盘上的 ModsConfig.xml；保存成功后清零（ADR 0010 I3）。 */
  dirty = $state(false);
  /** 活动列表分隔线（settings.json 的 active_mods_dividers，独立于 ModsConfig）。 */
  dividers = $state<ModDivider[]>([]);
  /** 移动后通知外层刷新 bootstrap 计数；由 App 注入，避免 store 之间循环依赖。 */
  onChanged: (() => void) | null = null;
  /** 活动列表整表顺序快照（撤销 / 重做，ADR 0032 D7）；只记录会改变活动列表的操作。 */
  undoStack = $state<string[][]>([]);
  redoStack = $state<string[][]>([]);
  /** 列表行内诊断标记：id → 四类问题码（ADR 0040 D2 / D3）。 */
  diagnostics = $state<Record<string, ModIssueFlags>>({});
  diagnosticsLoaded = $state(false);
  /** 当前选中行的关系集合；仅当 id 与 selectedId 一致时用于高亮（ADR 0040 D5）。 */
  relations = $state<ModRelations | null>(null);
  /** 检查弹窗定位行的请求；由目标 ModList 消费后清除（ADR 0040 D6）。 */
  revealRequest = $state<{ id: string; list: ListId; nonce: number } | null>(null);
  private diagnosticsSeq = 0;
  private relationsSeq = 0;
  private revealNonce = 0;

  constructor() {
    this.active.onLoaded = (items) => this.rememberTags(items);
    this.inactive.onLoaded = (items) => this.rememberTags(items);
  }

  get selectedDetail(): ModDetail | null {
    return this.selectedId ? (this.details[this.selectedId] ?? null) : null;
  }

  get canUndo(): boolean {
    return this.undoStack.length > 0;
  }

  get canRedo(): boolean {
    return this.redoStack.length > 0;
  }

  toggleLinkView(): void {
    this.linkView = !this.linkView;
  }

  private pushUndo(previous: readonly string[]): void {
    const next = [...this.undoStack, [...previous]];
    this.undoStack = next.length > MAX_HISTORY ? next.slice(next.length - MAX_HISTORY) : next;
    this.redoStack = [];
  }

  rememberTags(items: readonly ModSummary[]): void {
    const merged = new Set(this.knownTags);
    for (const item of items) for (const tag of item.tags) merged.add(tag);
    const next = [...merged].sort((a, b) => a.localeCompare(b, "zh-Hans-CN"));
    if (next.length !== this.knownTags.length) this.knownTags = next;
  }

  /** 重算已知标签（标签重命名 / 删除后旧名要从候选里消失，ADR 0032 D5）。 */
  async reloadKnownTags(): Promise<void> {
    try {
      const [activePage, inactivePage] = await Promise.all([
        getApi().listMods(defaultQuery("active")),
        getApi().listMods(defaultQuery("inactive")),
      ]);
      const activeAll = await this.collectAll("active", activePage);
      const inactiveAll = await this.collectAll("inactive", inactivePage);
      const merged = new Set<string>();
      for (const item of [...activeAll, ...inactiveAll]) for (const tag of item.tags) merged.add(tag);
      this.knownTags = [...merged].sort((a, b) => a.localeCompare(b, "zh-Hans-CN"));
    } catch {
      // 标签候选刷新失败不阻塞列表；下次刷新会再试。
    }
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
    await Promise.all([
      this.active.load(),
      this.inactive.load(),
      this.loadDividers(),
      groups.load(),
      this.loadDiagnostics(),
    ]);
    this.undoStack = [];
    this.redoStack = [];
    this.maybeCheckWorkshopUpdates();
  }

  async refreshAll(): Promise<void> {
    await Promise.all([
      this.active.load(true),
      this.inactive.load(true),
      this.loadDividers(),
      groups.load(),
      this.loadDiagnostics(),
    ]);
    this.maybeCheckWorkshopUpdates();
  }

  /** 静默读取行内诊断标记；失败保留旧值或空对象，不打断列表（ADR 0040 D3）。 */
  async loadDiagnostics(): Promise<void> {
    const seq = ++this.diagnosticsSeq;
    try {
      const response = await getApi().getModDiagnostics();
      if (seq !== this.diagnosticsSeq) return;
      this.diagnostics = issueFlagsFromItems(response.items);
      this.diagnosticsLoaded = true;
    } catch {
      if (seq === this.diagnosticsSeq) this.diagnosticsLoaded = false;
    }
  }

  /** 读取选中模组的关系集合；与当前 selectedId 不一致的过期响应直接丢弃。 */
  async loadRelations(id: string): Promise<void> {
    const seq = ++this.relationsSeq;
    if (this.selectedId !== id) return;
    try {
      const next = await getApi().getModRelations(id);
      if (seq === this.relationsSeq && this.selectedId === id) this.relations = next;
    } catch {
      if (seq === this.relationsSeq && this.selectedId === id) this.relations = null;
    }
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
      this.relationsSeq += 1;
      this.relations = null;
      return;
    }
    this.selectedId = id;
    this.detailError = null;
    this.relations = null;
    void this.loadRelations(id);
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

  /**
   * 检查弹窗定位行（ADR 0040 D6）：找到所在列表，按需重置该列表筛选 / 展开折叠分组，
   * 记录一次性 revealRequest 供 ModList 选中、滚动并闪现目标行。只改界面，不写盘。
   */
  async revealMod(id: string): Promise<boolean> {
    if (!id) return false;
    let target: ListId | null = null;
    let item: ModSummary | undefined;
    item = this.active.items.find((entry) => entry.id === id);
    if (item) target = "active";
    if (!target) {
      item = this.inactive.items.find((entry) => entry.id === id);
      if (item) target = "inactive";
    }
    if (!target) {
      try {
        const [activePage, inactivePage] = await Promise.all([
          getApi().listMods(defaultQuery("active")),
          getApi().listMods(defaultQuery("inactive")),
        ]);
        const activeAll = await this.collectAll("active", activePage);
        const inactiveAll = await this.collectAll("inactive", inactivePage);
        item = activeAll.find((entry) => entry.id === id);
        if (item) target = "active";
        if (!target) {
          item = inactiveAll.find((entry) => entry.id === id);
          if (item) target = "inactive";
        }
      } catch {
        target = null;
      }
    }
    if (!target || !item) {
      toasts.push(t("toast.mod_not_found"), "error", 2600);
      return false;
    }
    const state = target === "active" ? this.active : this.inactive;
    let visible = state.items.some((entry) => entry.id === id);
    if (!visible) {
      await state.resetFiltersAndLoad();
      visible = state.items.some((entry) => entry.id === id);
    } else if (
      target === "inactive" &&
      item.group_id !== null &&
      state.collapsedGroups.includes(item.group_id)
    ) {
      state.collapsedGroups = state.collapsedGroups.filter((groupId) => groupId !== item.group_id);
    }
    if (!visible) {
      toasts.push(t("toast.mod_not_found"), "error", 2600);
      return false;
    }
    this.revealRequest = { id, list: target, nonce: ++this.revealNonce };
    return true;
  }

  consumeReveal(nonce: number): void {
    if (this.revealRequest?.nonce === nonce) this.revealRequest = null;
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
        this.relationsSeq += 1;
        this.relations = null;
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
        this.pushUndo(activeAll.map((item) => item.id));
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

    const sameList = payload.source === payload.target.list;
    const touchesActive = payload.source === "active" || payload.target.list === "active";
    // 锚点必须来自更新前的列表。
    const anchorId =
      payload.target.list === "active"
        ? (this.active.items[payload.target.index]?.id ?? null)
        : null;

    const linkIds = new Set<number>();
    for (const item of moving) {
      if (item.link_id !== null) linkIds.add(item.link_id);
    }

    // 拖起联动成员时整集一起移动（ADR 0032 D4）：
    // - 活动列表内：仅移动当前仍在活动列表里的成员（含被筛选隐藏的成员）；
    // - 跨列表：联动集全部成员一起进入目标列表（停用全部活动成员 / 启用全部成员）。
    let ids = [...payload.ids];
    let previous: string[] | null = null;
    let activeAll: ModSummary[] | null = null;
    let crossListById: Map<string, ModSummary> | null = null;
    if (touchesActive) {
      try {
        const all = await getApi().listMods({ ...defaultQuery("active"), limit: PAGE_LIMIT });
        previous = all.items.map((item) => item.id);
        activeAll = all.items;
        if (linkIds.size > 0 && !sameList) {
          const inactivePage = await getApi().listMods({
            ...defaultQuery("inactive"),
            limit: PAGE_LIMIT,
          });
          const inactiveAll = await this.collectAll("inactive", inactivePage);
          const byId = new Map<string, ModSummary>();
          for (const item of all.items) byId.set(item.id, item);
          for (const item of inactiveAll) byId.set(item.id, item);
          crossListById = byId;
          const linkIdByMod = new Map<string, number>();
          for (const item of [...all.items, ...inactiveAll]) {
            if (item.link_id !== null && linkIds.has(item.link_id)) {
              linkIdByMod.set(item.id, item.link_id);
            }
          }
          const activeOrder = all.items.map((item) => item.id);
          const inactiveOrder = inactiveAll.map((item) => item.id);
          ids = expandLinkIds(
            payload.ids,
            (id) => linkIdByMod.get(id) ?? null,
            (linkId) => [
              ...activeOrder.filter((id) => linkIdByMod.get(id) === linkId),
              ...inactiveOrder.filter((id) => linkIdByMod.get(id) === linkId),
            ],
          );
        } else if (
          linkIds.size > 0 &&
          payload.source === "active" &&
          payload.target.list === "active"
        ) {
          const linkIdByMod = new Map<string, number>();
          for (const item of all.items) {
            if (item.link_id !== null && linkIds.has(item.link_id)) {
              linkIdByMod.set(item.id, item.link_id);
            }
          }
          ids = expandLinkIds(
            payload.ids,
            (id) => linkIdByMod.get(id) ?? null,
            (linkId) => all.items.filter((item) => item.link_id === linkId).map((item) => item.id),
          );
        }
      } catch (error) {
        const message = errorMessage(error);
        status.set(t("status.failed", { message }), "error");
        toasts.push(message, "error");
        await this.refreshAll();
        return;
      }
    }

    // 联动视图下展示顺序按联动块聚合；拖动 / 跨列表插入时按展示顺序保持块内成员的相对顺序。
    if (this.linkView && ids.length > 1) {
      const rank = new Map<string, number>();
      let order = 0;
      if (sameList && payload.source === "active" && activeAll) {
        for (const item of groupLinkedItems(activeAll)) rank.set(item.id, order++);
      } else if (!sameList && payload.target.list === "active") {
        for (const item of groupLinkedItems(sourceState.items)) rank.set(item.id, order++);
        for (const item of groupLinkedItems(this.active.items)) {
          if (!rank.has(item.id)) rank.set(item.id, order++);
        }
      }
      if (rank.size > 0) {
        const fallback = new Map(ids.map((id, index) => [id, index]));
        ids = [...ids].sort((a, b) => {
          const ra = rank.get(a) ?? Number.MAX_SAFE_INTEGER;
          const rb = rank.get(b) ?? Number.MAX_SAFE_INTEGER;
          return ra !== rb ? ra - rb : (fallback.get(a) ?? 0) - (fallback.get(b) ?? 0);
        });
      }
    }

    const activeSet = new Set(previous ?? []);
    const summaryById = new Map<string, ModSummary>();
    for (const item of targetState.items) summaryById.set(item.id, item);
    for (const item of sourceState.items) summaryById.set(item.id, item);
    for (const item of activeAll ?? []) summaryById.set(item.id, item);
    if (crossListById) {
      for (const [id, item] of crossListById) summaryById.set(id, item);
    }

    const linked = this.linkView;
    const expandedSet = new Set(ids);
    let displayAnchorId: string | null = null;
    let displayRestIndex: number | null = null;
    let activeAnchorId: string | null = null;
    let activeInsertIndex = payload.target.index;

    if (sameList && linked) {
      displayAnchorId = resolveDisplayAnchor(
        groupLinkedItems(sourceState.items),
        payload.target.index,
        expandedSet,
        new Set(payload.ids),
      );
      const rest = removeIds(sourceState.items, ids);
      const at = displayAnchorId ? rest.findIndex((item) => item.id === displayAnchorId) : -1;
      displayRestIndex = at >= 0 ? at : rest.length;
      if (payload.target.list === "active") activeAnchorId = displayAnchorId;
    } else if (!sameList && payload.target.list === "active") {
      if (linked) {
        activeAnchorId = resolveDisplayAnchor(
          groupLinkedItems(this.active.items),
          payload.target.index,
          expandedSet,
        );
      } else {
        // 跨列表拖入活动列表：跳过已被并入联动块、原本就在活动列表里的成员，找到真正的插入锚点。
        let scan = payload.target.index;
        while (scan < targetState.items.length) {
          const candidate = targetState.items[scan];
          if (!candidate) break;
          if (!ids.includes(candidate.id)) {
            activeAnchorId = candidate.id;
            break;
          }
          scan += 1;
        }
      }
      const rest = removeIds(targetState.items, ids);
      const at = activeAnchorId ? rest.findIndex((item) => item.id === activeAnchorId) : -1;
      activeInsertIndex = at >= 0 ? at : rest.length;
    }

    if (sameList) {
      if (linked) {
        const current = sourceState.items;
        const presentIds = new Set(current.map((item) => item.id));
        const base = removeIds(current, ids);
        const moved = ids
          .filter((id) => presentIds.has(id))
          .map((id) => summaryById.get(id))
          .filter((item): item is ModSummary => item !== undefined);
        sourceState.items = insertAt(base, displayRestIndex ?? base.length, moved);
      } else {
        sourceState.items = moveWithin(sourceState.items, ids, payload.target.index);
      }
    } else if (payload.target.list === "active") {
      const restVisible = removeIds(targetState.items, ids);
      const insertItems = ids
        .map((id) => summaryById.get(id))
        .filter((item): item is ModSummary => item !== undefined)
        .map((item) => ({ ...item, active: true }));
      sourceState.items = removeIds(sourceState.items, ids);
      targetState.items = insertAt(restVisible, activeInsertIndex, insertItems);
    } else {
      const insertItems = ids
        .filter((id) => activeSet.has(id))
        .map((id) => summaryById.get(id))
        .filter((item): item is ModSummary => item !== undefined)
        .map((item) => ({ ...item, active: false }));
      sourceState.items = removeIds(sourceState.items, ids);
      targetState.items = insertAt(targetState.items, payload.target.index, insertItems);
    }
    for (const id of ids) delete this.details[id];

    if (!touchesActive || previous === null) {
      status.set(t("status.moved", { count: payload.ids.length }), "success");
      return;
    }

    try {
      const orderAnchorId =
        payload.target.list === "active"
          ? sameList && !linked
            ? anchorId
            : activeAnchorId
          : null;
      const next = this.computeActiveOrder(
        payload,
        previous,
        ids,
        orderAnchorId,
        sameList,
      );
      if (!next.changed) {
        await this.refreshAll();
        return;
      }
      this.pushUndo(previous);
      await getApi().setActive(next.order);
      this.dirty = true;
      await this.refreshAll();
      this.onChanged?.();
      status.set(t("status.moved", { count: ids.length }), "success");
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
      await this.refreshAll();
    }
  }

  /** 由更新前的全量活动顺序算出新顺序；筛选生效时按锚点在完整顺序里的位置落点。 */
  private computeActiveOrder(
    payload: DropPayload,
    previous: readonly string[],
    ids: readonly string[],
    anchorId: string | null,
    sameList: boolean,
  ): { order: string[]; changed: boolean } {
    const base = previous.filter((id) => !ids.includes(id));
    if (payload.target.list !== "active") {
      return { order: base, changed: !sameOrder(previous, base) };
    }
    if (!sameList || this.linkView) {
      // 跨列表拖入活动列表，或联动视图下按展示块锚点插入整块。
      let index = base.length;
      if (anchorId) {
        const position = base.indexOf(anchorId);
        index = position >= 0 ? position : base.length;
      }
      const order = insertAt(base, index, ids);
      return { order, changed: !sameOrder(previous, order) };
    }
    let index = payload.target.index;
    if (hasActiveFilters(this.active.query)) {
      let anchor = anchorId;
      if (anchor && ids.includes(anchor)) {
        const visible = this.active.items.filter((item) => !ids.includes(item.id));
        anchor = visible[payload.target.index]?.id ?? null;
      }
      if (anchor) {
        const position = base.indexOf(anchor);
        index = position >= 0 ? position : base.length;
      } else {
        index = base.length;
      }
    }
    const order = insertAt(base, index, ids);
    return { order, changed: !sameOrder(previous, order) };
  }

  /** 全量活动顺序 + 当前仍存在的模组 id（撤销 / 重做过滤已删除项用）。 */
  private async fetchSnapshot(): Promise<{ active: string[]; known: Set<string> }> {
    const [activePage, inactivePage] = await Promise.all([
      getApi().listMods(defaultQuery("active")),
      getApi().listMods(defaultQuery("inactive")),
    ]);
    const activeAll = await this.collectAll("active", activePage);
    const inactiveAll = await this.collectAll("inactive", inactivePage);
    return {
      active: activeAll.map((item) => item.id),
      known: new Set([...activeAll, ...inactiveAll].map((item) => item.id)),
    };
  }

  /** 应用一份检查修复计划（ADR 0037 D6）：过滤未知 id、单步撤销、置 dirty、不自动写盘。 */
  async applyFixPlan(next: readonly string[]): Promise<{ ok: boolean; stale: boolean }> {
    try {
      const current = await this.fetchSnapshot();
      const filtered = next.filter((id) => current.known.has(id));
      const stale = filtered.length !== next.length;
      if (sameOrder(current.active, filtered)) return { ok: true, stale };
      this.pushUndo(current.active);
      await getApi().setActive(filtered);
      this.dirty = true;
      this.details = {};
      await this.refreshAll();
      this.onChanged?.();
      return { ok: true, stale };
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
      await this.refreshAll();
      return { ok: false, stale: false };
    }
  }

  /** 按存档启用（ADR 0039 D7）：过滤已删除 / 未知 id、单步撤销、置 dirty、不写 .rws 或 ModsConfig.xml。 */
  async applySaveOrder(
    next: readonly string[],
  ): Promise<{ ok: boolean; stale: boolean; changed: boolean }> {
    try {
      const current = await this.fetchSnapshot();
      const filtered = next.filter((id) => current.known.has(id));
      const stale = filtered.length !== next.length;
      if (sameOrder(current.active, filtered)) return { ok: true, stale, changed: false };
      this.pushUndo(current.active);
      await getApi().setActive(filtered);
      this.dirty = true;
      this.details = {};
      await this.refreshAll();
      this.onChanged?.();
      status.set(t("saves.applied_hint"), "success", 4000);
      return { ok: true, stale, changed: true };
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
      await this.refreshAll();
      return { ok: false, stale: false, changed: false };
    }
  }

  async undo(): Promise<void> {
    await this.replayHistory(true);
  }

  async redo(): Promise<void> {
    await this.replayHistory(false);
  }

  private async replayHistory(undo: boolean): Promise<void> {
    const stack = undo ? this.undoStack : this.redoStack;
    const snapshot = stack.at(-1);
    if (!snapshot) return;
    try {
      const current = await this.fetchSnapshot();
      // 快照里已被删除的模组不再提交，避免 setActive 因未知 path_hash 整体失败。
      const target = snapshot.filter((id) => current.known.has(id));
      const trimmed = stack.slice(0, -1);
      if (undo) this.undoStack = trimmed;
      else this.redoStack = trimmed;
      if (sameOrder(current.active, target)) return;

      const opposite = [...(undo ? this.redoStack : this.undoStack), current.active];
      const bounded =
        opposite.length > MAX_HISTORY ? opposite.slice(opposite.length - MAX_HISTORY) : opposite;
      if (undo) this.redoStack = bounded;
      else this.undoStack = bounded;

      await getApi().setActive(target);
      this.dirty = true;
      this.details = {};
      await this.refreshAll();
      this.onChanged?.();
      status.set(t(undo ? "status.undone" : "status.redone"), "success");
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
      await this.refreshAll();
    }
  }

  /** 把某个联动集在活动列表里聚拢成连续的一块（放到该集首位成员原来的位置，ADR 0032 D4）。 */
  async gatherLink(linkId: number): Promise<void> {
    const members = new Set(groups.linkMemberIds(linkId));
    if (members.size < 2) return;
    try {
      const all = await getApi().listMods({ ...defaultQuery("active"), limit: PAGE_LIMIT });
      const previous = all.items.map((item) => item.id);
      const firstIndex = previous.findIndex((id) => members.has(id));
      if (firstIndex < 0) {
        toasts.push(t("status.gather_noop"), "info", 1800);
        return;
      }
      const present = previous.filter((id) => members.has(id));
      if (present.length < 2) {
        toasts.push(t("status.gather_noop"), "info", 1800);
        return;
      }
      const contiguous =
        firstIndex + present.length <= previous.length &&
        previous
          .slice(firstIndex, firstIndex + present.length)
          .every((id) => members.has(id));
      if (contiguous) {
        toasts.push(t("status.gather_noop"), "info", 1800);
        return;
      }

      const base = previous.filter((id) => !members.has(id));
      const before = previous.slice(0, firstIndex).filter((id) => !members.has(id)).length;
      const order = insertAt(base, before, present);
      this.pushUndo(previous);
      await getApi().setActive(order);
      this.dirty = true;
      await this.refreshAll();
      this.onChanged?.();
      status.set(t("status.gathered", { count: present.length }), "success");
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
      await this.refreshAll();
    }
  }
}

export const mods = new ModsStore();