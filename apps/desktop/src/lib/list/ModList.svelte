<script lang="ts">
  import { onMount } from "svelte";

  import ConfirmDialog from "../../components/ConfirmDialog.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { activeDisplayRows, type ActiveDisplayRow } from "./dividers";
  import { issueKindsOf } from "./diagnostics";
  import { countSelectedIssues } from "./issues";
  import { relationLabelFor, relationRoleFor } from "./relations";
  import {
    groupLinkedItems,
    linkBlockLastIds,
    linkRailMap,
    type LinkRailPosition,
  } from "./linkedView";
  import { computeWindow, DEFAULT_ROW_HEIGHT, maxScrollTop } from "./windowing";
  import ModRow from "./ModRow.svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import { hasActiveFilters, mods } from "$lib/stores/mods.svelte";
  import { groups } from "$lib/stores/groups.svelte";
  import { selection } from "$lib/stores/selection.svelte";
  import { drag } from "$lib/stores/drag.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { steamStatus } from "$lib/stores/steam.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import {
    runSteamSubscription,
    subscriptionConfirmKey,
    subscriptionMessageKey,
    subscriptionTitleKey,
  } from "$lib/steamSubscriptions";
  import {
    ALL_SOURCES,
    type ListId,
    type ModDivider,
    type ModQuery,
    type SearchField,
    type SortKey,
  } from "$lib/types";

  interface Props {
    list: ListId;
    onopenfilters: (list: ListId) => void;
    onrequestdetail?: () => void;
    onfocuslist?: () => void;
    onopengroups?: () => void;
    onopentags?: () => void;
  }

  let { list, onopenfilters, onrequestdetail, onfocuslist, onopengroups, onopentags }: Props =
    $props();

  const SEARCH_FIELDS: readonly SearchField[] = [
    "name",
    "notes",
    "tags",
    "package_id",
    "authors",
    "published_file_id",
    "version",
  ];

  const SORT_KEYS: readonly SortKey[] = [
    "name",
    "author",
    "modified_time",
    "folder_size",
    "version",
    "package_id",
    "color",
    "tags",
    "updated",
    "todds_converted",
    "group",
  ];

  const listState = $derived(list === "active" ? mods.active : mods.inactive);
  const showKind = $derived(settings.data.mod_type_filter);
  const selectionInList = $derived(selection.list === list && selection.count > 0);
  // 未启用列表的折叠分组（仅内存态，ADR 0032 D6）：被折叠分组的成员从展示、命中与键盘导航里剔除。
  const collapsedIds = $derived(list === "inactive" ? listState.collapsedGroups : []);
  const collapsedSet = $derived(new Set(collapsedIds));
  const items = $derived(
    collapsedSet.size === 0
      ? listState.items
      : listState.items.filter(
          (item) => item.group_id === null || !collapsedSet.has(item.group_id),
        ),
  );
  const collapsedGroups = $derived(
    list === "inactive" && collapsedSet.size > 0
      ? groups.items.filter((group) => collapsedSet.has(group.id))
      : [],
  );
  const hiddenByCollapse = $derived(listState.items.length - items.length);
  const viewItems = $derived(mods.linkView ? groupLinkedItems(items) : items);
  const linkRails = $derived(
    mods.linkView ? linkRailMap(viewItems) : new Map<string, LinkRailPosition>(),
  );
  const displayDividers = $derived.by(() => {
    if (!mods.linkView || mods.dividers.length === 0) return mods.dividers;
    const lastByMod = linkBlockLastIds(viewItems);
    return mods.dividers.map((divider) => {
      if (divider.after === null) return divider;
      const last = lastByMod.get(divider.after);
      return last && last !== divider.after ? { ...divider, after: last } : divider;
    });
  });
  const selectedItems = $derived(
    selectionInList ? viewItems.filter((item) => selection.has(item.id)) : [],
  );
  // 拆出文本 / 非文本筛选的布尔值：输入每个字符都会替换 query 对象，但只有布尔值翻转时
  // 才需要重跑 looseLinkIds 这类全量扫描派生。
  const hasTextQuery = $derived(listState.query.query.trim().length > 0);
  const hasNonTextFilters = $derived(
    listState.query.sources.length !== ALL_SOURCES.length ||
      listState.query.type !== "all" ||
      listState.query.tags.length > 0 ||
      listState.query.include_no_tags ||
      listState.query.todds !== "all" ||
      listState.query.group !== null,
  );
  // 联动集在活动列表里的成员不连续（且未开筛选、未开联动视图）时显示为松散联动（ADR 0032 D4）。
  const looseLinkIds = $derived.by<Set<number>>(() => {
    const out = new Set<number>();
    if (list !== "active" || mods.linkView || hasTextQuery || hasNonTextFilters) return out;
    const spans = new Map<number, { count: number; first: number; last: number }>();
    items.forEach((item, index) => {
      if (item.link_id === null) return;
      const span = spans.get(item.link_id);
      if (span) {
        span.count += 1;
        span.last = index;
      } else {
        spans.set(item.link_id, { count: 1, first: index, last: index });
      }
    });
    for (const [linkId, span] of spans) {
      if (span.last - span.first + 1 !== span.count) out.add(linkId);
    }
    return out;
  });
  const selectedIssues = $derived(
    selectionInList
      ? countSelectedIssues(listState.items, selection.ids)
      : { warnings: 0, errors: 0 },
  );

  let viewport = $state<HTMLDivElement | null>(null);
  let viewportHeight = $state(0);
  let scrollTop = $state(0);
  let menuEl = $state<HTMLDivElement | null>(null);
  let menu = $state<{ x: number; y: number; id: string } | null>(null);
  const menuMod = $derived.by(() => {
    if (!menu) return null;
    const id = menu.id;
    return viewItems.find((item) => item.id === id) ?? null;
  });
  let draggingDividerId = $state<string | null>(null);
  let revealingId = $state<string | null>(null);
  let revealTimer: ReturnType<typeof setTimeout> | null = null;
  let handledRevealNonce = 0;
  let editingDividerId = $state<string | null>(null);
  let editingDividerLabel = $state("");
  let confirmSub = $state<{
    action: "unsubscribe" | "resubscribe";
    pfids: string[];
    count: number;
  } | null>(null);
  const menuCanSubscribe = $derived(
    steamStatus.canSubscribe &&
      Boolean(
        menuMod && (menuMod.source === "workshop" || menuMod.source === "steamcmd"),
      ),
  );
  const subscriptionDisabledHint = $derived(
    steamStatus.canSubscribe
      ? t("integrations.steam.subscribe.no_pfid")
      : t(steamStatus.subscriptionHint),
  );

  onMount(() => {
    void steamStatus.load();
  });

  const displayRows: ActiveDisplayRow[] = $derived(
    list === "active"
      ? activeDisplayRows(viewItems, displayDividers)
      : viewItems.map((mod, index) => ({ kind: "mod", mod, index })),
  );
  const win = $derived(
    computeWindow({
      scrollTop,
      viewportHeight,
      rowHeight: DEFAULT_ROW_HEIGHT,
      count: displayRows.length,
    }),
  );
  const visible = $derived(displayRows.slice(win.start, win.end));
  const dropIndex = $derived(
    drag.session?.moved && drag.session.target?.list === list ? drag.session.target.index : null,
  );
  const dropDisplayIndex = $derived.by(() => {
    if (dropIndex === null) return null;
    if (list !== "active" || displayDividers.length === 0) return dropIndex;
    const at = displayRows.findIndex((row) => row.kind === "mod" && row.index === dropIndex);
    if (at >= 0) return at;
    return dropIndex >= viewItems.length ? displayRows.length : null;
  });
  const filterCount = $derived(countFilters(listState.query));

  function countFilters(query: ModQuery): number {
    let count = 0;
    if (query.sources.length !== ALL_SOURCES.length) count += 1;
    if (query.type !== "all") count += 1;
    count += query.tags.length;
    if (query.include_no_tags) count += 1;
    if (query.group !== null) count += 1;
    return count;
  }

  $effect(() => {
    const element = viewport;
    if (!element) return;
    const observer = new ResizeObserver(() => {
      viewportHeight = element.clientHeight;
    });
    observer.observe(element);
    viewportHeight = element.clientHeight;
    return () => observer.disconnect();
  });

  $effect(() => {
    const element = viewport;
    if (!element) return;
    drag.register(list, element);
    return () => drag.unregister(list, element);
  });

  $effect(() => {
    if (selection.list === list) selection.prune(viewItems);
  });

  $effect(() => {
    if (!viewport) return;
    const max = maxScrollTop(displayRows.length, DEFAULT_ROW_HEIGHT, viewportHeight);
    if (viewport.scrollTop > max) {
      viewport.scrollTop = max;
      scrollTop = max;
    }
  });

  function hitFromEvent(event: Event): { id: string; index: number } | null {
    const target = event.target;
    if (!(target instanceof Element)) return null;
    const row = target.closest<HTMLElement>(".mod-row");
    if (!row || !viewport?.contains(row)) return null;
    const id = row.dataset.id ?? "";
    const index = Number(row.dataset.index ?? "-1");
    if (!id || !Number.isInteger(index) || index < 0) return null;
    return { id, index };
  }

  function handlePointerDown(event: PointerEvent): void {
    if (event.button !== 0) return;
    const hit = hitFromEvent(event);
    if (!hit) return;
    const target = event.target;
    if (target instanceof Element && target.closest("button, a, input, select, textarea")) return;
    const mod = viewItems[hit.index];
    if (!mod) return;

    const additive = event.shiftKey || event.metaKey || event.ctrlKey;
    onfocuslist?.();
    if (!(selection.list === list && selection.has(mod.id)) || additive) {
      selection.click(list, mod.id, viewItems, {
        shift: event.shiftKey,
        meta: event.metaKey || event.ctrlKey,
      });
    }
    void mods.select(mod.id);

    if (additive) return;
    const ids =
      selection.list === list
        ? viewItems.filter((item) => selection.has(item.id)).map((item) => item.id)
        : [mod.id];
    const indices = ids
      .map((id) => viewItems.findIndex((item) => item.id === id))
      .filter((index) => index >= 0);
    drag.begin({
      pointerId: event.pointerId,
      list,
      ids,
      indices,
      point: { x: event.clientX, y: event.clientY },
    });
  }

  function handleDoubleClick(event: MouseEvent): void {
    const hit = hitFromEvent(event);
    if (hit) void mods.toggleActive(hit.id);
  }

  function handleContextMenu(event: MouseEvent): void {
    event.preventDefault();
    const hit = hitFromEvent(event);
    if (!hit) return;
    const mod = viewItems[hit.index];
    if (!mod) return;
    selection.selectOnly(list, mod.id);
    void mods.select(mod.id);
    onfocuslist?.();
    const width = 196;
    const height = 336;
    if (mod.source === "workshop" || mod.source === "steamcmd") {
      void steamStatus.refreshIfNeeded();
    }
    menu = {
      x: Math.max(4, Math.min(event.clientX, window.innerWidth - width)),
      y: Math.max(4, Math.min(event.clientY, window.innerHeight - height)),
      id: mod.id,
    };
  }

  function closeMenu(): void {
    menu = null;
  }

  function onWindowPointerDown(event: PointerEvent): void {
    if (!menu) return;
    if (menuEl && event.target instanceof Node && menuEl.contains(event.target)) return;
    menu = null;
  }

  function onWindowKeydown(event: KeyboardEvent): void {
    if (event.key === "Escape" && menu) {
      event.preventDefault();
      menu = null;
    }
  }

  function menuToggleActive(id: string): void {
    menu = null;
    void mods.toggleActive(id);
  }

  function menuMoveTo(id: string, edge: "top" | "bottom"): void {
    const mod = listState.items.find((item) => item.id === id);
    menu = null;
    if (mod) void mods.moveToEdge(id, mod.active, edge);
  }

  function menuOpenDetail(id: string): void {
    menu = null;
    void mods.select(id);
    onrequestdetail?.();
  }

  function menuOpenGroups(): void {
    menu = null;
    onopengroups?.();
  }

  function menuOpenTags(): void {
    menu = null;
    onopentags?.();
  }

  function menuGatherLink(linkId: number): void {
    menu = null;
    void mods.gatherLink(linkId);
  }

  /** 批量设组 / 联动前剔除官方内容（本体与 DLC 不能入组 / 联动，ADR 0031 D2）。 */
  async function batchAssign(value: string): Promise<void> {
    if (settings.readOnly || value === "") return;
    const ids: string[] = [];
    let skipped = 0;
    for (const item of selectedItems) {
      if (item.source === "expansion") skipped += 1;
      else ids.push(item.id);
    }
    if (ids.length === 0) {
      toasts.push(t("batch.only_official"), "info", 2200);
      return;
    }
    if (skipped > 0) toasts.push(t("batch.official_skipped", { count: skipped }), "info", 2200);
    const groupId = value === "none" ? null : Number(value);
    const ok = await groups.assign(ids, Number.isFinite(groupId) ? groupId : null);
    if (!ok) return;
    await mods.refreshAll();
    toasts.push(
      t(groupId === null ? "batch.group_cleared" : "batch.assigned", { count: ids.length }),
      "success",
      1800,
    );
  }

  async function batchLink(): Promise<void> {
    if (settings.readOnly) return;
    const ids = selectedItems.filter((item) => item.source !== "expansion").map((item) => item.id);
    const unique = [...new Set(ids)];
    if (unique.length < 2) {
      toasts.push(t("batch.need_two"), "info", 2200);
      return;
    }
    const ok = await groups.link(unique);
    if (!ok) return;
    await mods.refreshAll();
    toasts.push(t("batch.linked", { count: unique.length }), "success", 1800);
  }

  async function batchUnlink(): Promise<void> {
    if (settings.readOnly) return;
    const ids = [...new Set(selectedItems.map((item) => item.id))];
    if (ids.length === 0) return;
    const ok = await groups.unlink(ids);
    if (!ok) return;
    await mods.refreshAll();
    toasts.push(t("batch.unlinked", { count: ids.length }), "success", 1800);
  }

  async function batchEnable(): Promise<void> {
    if (settings.readOnly) return;
    const ids = selectedItems.map((item) => item.id);
    if (ids.length === 0) return;
    // 启用的所选移到活动列表末尾。
    await mods.move({
      ids,
      source: "inactive",
      target: { list: "active", index: mods.active.total },
    });
  }

  async function batchDisable(): Promise<void> {
    if (settings.readOnly) return;
    const ids = selectedItems.map((item) => item.id);
    if (ids.length === 0) return;
    // 停用的所选移到未启用列表顶部（官方 DLC 同样允许停用，不剔除）。
    await mods.move({ ids, source: "active", target: { list: "inactive", index: 0 } });
  }

  async function menuCopyPackageId(id: string): Promise<void> {
    const mod = listState.items.find((item) => item.id === id);
    menu = null;
    if (!mod) return;
    try {
      await navigator.clipboard.writeText(mod.package_id);
      toasts.push(t("action.copied"), "success", 1600);
    } catch {
      toasts.push(t("status.failed", { message: mod.package_id }), "error");
    }
  }

  async function menuSteamAction(action: "unsubscribe" | "resubscribe"): Promise<void> {
    const mod = menuMod;
    if (!mod) return;
    if (!(await steamStatus.refreshIfNeeded())) {
      menu = null;
      toasts.push(t(steamStatus.subscriptionHint), "error", 2600);
      return;
    }
    menu = null;
    const pfid = await mods.lookupPublishedFileId(mod.id);
    if (!pfid) {
      toasts.push(t("integrations.steam.subscribe.no_pfid"), "error", 2600);
      return;
    }
    confirmSub = { action, pfids: [pfid], count: 1 };
  }

  function confirmSubscription(): void {
    const request = confirmSub;
    confirmSub = null;
    if (request) void runSteamSubscription(request.action, request.pfids);
  }

  function scrollRowIntoView(index: number): void {
    const element = viewport;
    if (!element) return;
    const displayIndex = displayRows.findIndex((row) => row.kind === "mod" && row.index === index);
    const top = (displayIndex >= 0 ? displayIndex : index) * DEFAULT_ROW_HEIGHT;
    if (top < element.scrollTop) element.scrollTop = top;
    else if (top + DEFAULT_ROW_HEIGHT > element.scrollTop + element.clientHeight) {
      element.scrollTop = top + DEFAULT_ROW_HEIGHT - element.clientHeight;
    }
  }

  // 检查弹窗定位行（ADR 0040 D6）：目标列表加载 / 展开完成后找到行，选中、滚动并闪现。
  $effect(() => {
    const request = mods.revealRequest;
    if (!request || request.list !== list) return;
    if (handledRevealNonce === request.nonce) return;
    const index = viewItems.findIndex((item) => item.id === request.id);
    if (index < 0) return;
    handledRevealNonce = request.nonce;
    selection.selectOnly(list, request.id);
    void mods.select(request.id);
    scrollRowIntoView(index);
    revealingId = request.id;
    if (revealTimer) clearTimeout(revealTimer);
    revealTimer = setTimeout(() => {
      revealingId = null;
      revealTimer = null;
    }, 1300);
    mods.consumeReveal(request.nonce);
  });

  $effect(() => () => {
    if (revealTimer) clearTimeout(revealTimer);
  });

  function handleKeyDown(event: KeyboardEvent): void {
    if (event.target instanceof HTMLInputElement || event.target instanceof HTMLSelectElement) return;
    if (viewItems.length === 0) return;

    const current =
      selection.list === list && selection.anchor
        ? viewItems.findIndex((item) => item.id === selection.anchor)
        : -1;

    const modifier = event.ctrlKey || event.metaKey;
    if (modifier && event.key.toLowerCase() === "a") {
      event.preventDefault();
      selection.selectAll(list, viewItems);
      return;
    }

    if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
      event.preventDefault();
      if (selection.list !== list || selection.count === 0) return;
      const selected = viewItems.filter((item) => selection.has(item.id));
      const firstId = selected[0]?.id;
      const lastId = selected.at(-1)?.id;
      if (!firstId || !lastId) return;
      const first = viewItems.findIndex((item) => item.id === firstId);
      const last = viewItems.findIndex((item) => item.id === lastId);
      if (first < 0 || last < 0) return;
      if (event.key === "ArrowUp" && first === 0) return;
      if (event.key === "ArrowDown" && last === viewItems.length - 1) return;
      const targetIndex = event.key === "ArrowUp" ? first - 1 : last + 2;
      const ids = selected.map((item) => item.id);
      void mods.move({ ids, source: list, target: { list, index: targetIndex } });
      return;
    }

    if (event.key === " ") {
      event.preventDefault();
      const item = viewItems[current];
      if (item) void mods.toggleActive(item.id);
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      const item = viewItems[current];
      if (item) {
        void mods.select(item.id);
        onrequestdetail?.();
      }
      return;
    }

    let next = current;
    if (event.key === "ArrowDown") next = Math.min(viewItems.length - 1, current + 1);
    else if (event.key === "ArrowUp") next = Math.max(0, current - 1);
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = viewItems.length - 1;
    else return;

    event.preventDefault();
    if (next < 0) next = 0;
    const item = viewItems[next];
    if (!item) return;
    selection.selectOnly(list, item.id);
    void mods.select(item.id);
    scrollRowIntoView(next);
  }

  function startDividerDrag(event: DragEvent, id: string): void {
    if (settings.readOnly) {
      event.preventDefault();
      return;
    }
    draggingDividerId = id;
    event.dataTransfer?.setData("text/plain", id);
    if (event.dataTransfer) event.dataTransfer.effectAllowed = "move";
  }

  function endDividerDrag(): void {
    draggingDividerId = null;
  }

  function handleDragOver(event: DragEvent): void {
    if (list !== "active" || !draggingDividerId) return;
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
  }

  function handleDrop(event: DragEvent): void {
    if (list !== "active" || !draggingDividerId) return;
    event.preventDefault();
    const id = draggingDividerId;
    draggingDividerId = null;
    const target = event.target instanceof Element ? event.target : null;
    const modRow = target?.closest<HTMLElement>(".mod-row");
    if (modRow && viewport?.contains(modRow)) {
      const after = modRow.dataset.id ?? null;
      void mods.moveDivider(id, after);
      return;
    }
    const dividerRow = target?.closest<HTMLElement>(".divider-row");
    if (dividerRow && viewport?.contains(dividerRow)) {
      const otherId = dividerRow.dataset.dividerId;
      const other = mods.dividers.find((item) => item.id === otherId);
      void mods.moveDivider(id, other?.after ?? null);
      return;
    }
    void mods.moveDivider(id, null);
  }

  function startRenameDivider(divider: ModDivider): void {
    if (settings.readOnly) return;
    editingDividerId = divider.id;
    editingDividerLabel = divider.label;
  }

  function commitDividerRename(): void {
    const id = editingDividerId;
    if (!id) return;
    const label = editingDividerLabel;
    editingDividerId = null;
    void mods.renameDivider(id, label);
  }

  function cancelDividerRename(): void {
    editingDividerId = null;
  }

  function handleScroll(event: Event): void {
    scrollTop = (event.currentTarget as HTMLElement).scrollTop;
    if (menu) menu = null;
  }
</script>

<svelte:window onkeydown={onWindowKeydown} onpointerdown={onWindowPointerDown} />

<section class="pane" data-list={list}>
  <div class="pane-head">
    <div class="pane-title-row">
      <span class="pane-title">
        {t(list === "active" ? "list.active" : "list.inactive", { count: listState.total })}
      </span>
      {#if selectionInList}
        <span class="pane-selected">{t("list.selected", { count: selection.count })}</span>
        {#if selectedIssues.warnings > 0}
          <span
            class="badge warn pane-issue"
            title={t("list.badge.warning", { count: selectedIssues.warnings })}
          >
            <Icon name="warning" size={11} />
            {selectedIssues.warnings}
          </span>
        {/if}
        {#if selectedIssues.errors > 0}
          <span
            class="badge error pane-issue"
            title={t("list.badge.error", { count: selectedIssues.errors })}
          >
            <Icon name="error" size={11} />
            {selectedIssues.errors}
          </span>
        {/if}
        <div class="batch-tools" role="toolbar" aria-label={t("batch.aria")}>
          <select
            class="batch-group"
            aria-label={t("batch.set_group")}
            title={t("batch.set_group")}
            disabled={settings.readOnly}
            value=""
            onchange={(event) => {
              const value = event.currentTarget.value;
              event.currentTarget.value = "";
              void batchAssign(value);
            }}
          >
            <option value="">{t("batch.set_group")}</option>
            <option value="none">{t("batch.group_none")}</option>
            {#each groups.items as group (group.id)}
              <option value={group.id}>{group.name}</option>
            {/each}
          </select>
          <button
            class="btn sm ghost"
            type="button"
            disabled={settings.readOnly}
            onclick={() => void batchLink()}
          >
            {t("batch.link")}
          </button>
          <button
            class="btn sm ghost"
            type="button"
            disabled={settings.readOnly}
            onclick={() => void batchUnlink()}
          >
            {t("batch.unlink")}
          </button>
          {#if list === "inactive"}
            <button
              class="btn sm ghost"
              type="button"
              disabled={settings.readOnly}
              onclick={() => void batchEnable()}
            >
              {t("batch.enable")}
            </button>
          {:else}
            <button
              class="btn sm ghost"
              type="button"
              disabled={settings.readOnly}
              onclick={() => void batchDisable()}
            >
              {t("batch.disable")}
            </button>
          {/if}
        </div>
      {/if}
    </div>

    <div class="pane-tools">
      {#if list === "inactive"}
        <select
          class="pane-sort"
          aria-label={t("filter.sort")}
          value={listState.query.sort ?? "modified_time"}
          onchange={(event) => listState.setQuery({ sort: event.currentTarget.value as SortKey })}
        >
          {#each SORT_KEYS as key (key)}
            <option value={key}>{t(`filter.sort.${key}`)}</option>
          {/each}
        </select>
        <button
          class="icon-btn tiny"
          title={listState.query.desc ? t("filter.desc") : t("filter.asc")}
          aria-label={listState.query.desc ? t("filter.desc") : t("filter.asc")}
          onclick={() => listState.setQuery({ desc: !listState.query.desc })}
        >
          <Icon name={listState.query.desc ? "chevron-down" : "chevron-up"} size={14} />
        </button>
      {/if}
      {#if selectionInList}
        <button
          class="icon-btn tiny pane-detail-btn"
          title={t("action.toggle_detail")}
          aria-label={t("action.toggle_detail")}
          onclick={() => onrequestdetail?.()}
        >
          <Icon name="eye" size={15} />
        </button>
      {/if}
      {#if list === "active"}
        <button
          class="icon-btn tiny"
          title={t("dividers.add")}
          aria-label={t("dividers.add")}
          disabled={settings.readOnly}
          onclick={() => void mods.addDivider()}
        >
          <Icon name="plus" size={14} />
        </button>
      {/if}
      <div class="search-box">
        <Icon name="search" size={13} />
        <input
          class="search-input"
          data-search={list}
          placeholder={t("list.search_placeholder")}
          aria-label={t("list.search_placeholder")}
          value={listState.query.query}
          oninput={(event) => mods.setListQuery(list, event.currentTarget.value)}
          onkeydown={(event) => {
            if (event.key === "Escape" && listState.query.query) {
              event.preventDefault();
              event.stopPropagation();
              mods.setListQuery(list, "");
            }
          }}
        />
      </div>
      <select
        class="search-field"
        aria-label={t("filter.sort")}
        value={listState.query.field}
        onchange={(event) => listState.setQuery({ field: event.currentTarget.value as SearchField })}
      >
        {#each SEARCH_FIELDS as field (field)}
          <option value={field}>{t(`list.search_field.${field}`)}</option>
        {/each}
      </select>
      <button
        class="icon-btn tiny"
        class:active={filterCount > 0}
        title={t("filter.title")}
        aria-label={t("filter.title")}
        onclick={() => onopenfilters(list)}
      >
        <Icon name="filter" size={15} />
        {#if filterCount > 0}
          <span class="badge">{filterCount}</span>
        {/if}
      </button>
    </div>
  </div>

  {#if list === "active" && listState.saveComparison?.has_save && listState.saveComparison.differs}
    {@const compare = listState.saveComparison}
    <div class="save-compare-bar" role="status" title={t("save_compare.hint")}>
      <Icon name="info" size={13} />
      <span class="save-compare-title">{t("save_compare.title")}</span>
      {#if compare.missing_in_active > 0}
        <span class="save-compare-chip warn">
          {t("save_compare.missing", { count: compare.missing_in_active })}
        </span>
      {/if}
      {#if compare.extra_in_active > 0}
        <span class="save-compare-chip">
          {t("save_compare.extra", { count: compare.extra_in_active })}
        </span>
      {/if}
      {#if compare.order_changed}
        <span class="save-compare-chip">{t("save_compare.order")}</span>
      {/if}
    </div>
  {/if}

  <div
    class="list-viewport"
    class:drop-target={drag.session?.moved && drag.session.target?.list === list}
    bind:this={viewport}
    data-list-viewport
    data-list={list}
    data-count={viewItems.length}
    class:link-view={mods.linkView}
    role="listbox"
    aria-multiselectable="true"
    aria-label={t(list === "active" ? "list.active" : "list.inactive", { count: listState.total })}
    tabindex="0"
    onscroll={handleScroll}
    onpointerdown={handlePointerDown}
    ondblclick={handleDoubleClick}
    oncontextmenu={handleContextMenu}
    onkeydown={handleKeyDown}
    ondragover={handleDragOver}
    ondrop={handleDrop}
  >
    {#if displayRows.length > 0}
      <div class="list-spacer" style:height={`${win.total}px`}>
        <div class="list-rows" style:transform={`translateY(${win.offset}px)`}>
          {#each visible as row (row.kind === "mod" ? `mod:${row.mod.id}` : `divider:${row.divider.id}`)}
            {#if row.kind === "mod"}
              <ModRow
                mod={row.mod}
                index={row.index}
                selected={selection.list === list && selection.has(row.mod.id)}
                showTags={listState.showTags}
                {showKind}
                colorBackground={settings.data.color_background_instead_of_text_toggle}
                loose={!mods.linkView && row.mod.link_id !== null && looseLinkIds.has(row.mod.link_id)}
                rail={linkRails.get(row.mod.id) ?? null}
                linkedView={mods.linkView}
                issueKinds={issueKindsOf(mods.diagnostics[row.mod.id])}
                relation={relationRoleFor(row.mod.id, mods.selectedId, mods.relations)}
                relationLabel={relationLabelFor(
                  row.mod.id,
                  mods.selectedId,
                  mods.relations,
                  (key) => t(key),
                )}
                revealing={revealingId === row.mod.id}
              />
            {:else}
              <div
                class="divider-row"
                class:dragging={draggingDividerId === row.divider.id}
                data-divider-id={row.divider.id}
                draggable={!settings.readOnly}
                role="separator"
                title={t("dividers.row_hint")}
                ondragstart={(event) => startDividerDrag(event, row.divider.id)}
                ondragend={endDividerDrag}
                ondblclick={(event) => {
                  event.stopPropagation();
                  startRenameDivider(row.divider);
                }}
              >
                <span class="divider-grip"><Icon name="drag" size={13} /></span>
                {#if editingDividerId === row.divider.id}
                  <input
                    class="divider-input"
                    maxlength="80"
                    bind:value={editingDividerLabel}
                    onkeydown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        commitDividerRename();
                      } else if (event.key === "Escape") {
                        event.preventDefault();
                        cancelDividerRename();
                      }
                    }}
                  />
                  <span class="divider-actions">
                    <button
                      class="icon-btn tiny"
                      title={t("dividers.save")}
                      aria-label={t("dividers.save")}
                      onclick={commitDividerRename}
                    >
                      <Icon name="check" size={13} />
                    </button>
                    <button
                      class="icon-btn tiny"
                      title={t("dividers.cancel")}
                      aria-label={t("dividers.cancel")}
                      onclick={cancelDividerRename}
                    >
                      <Icon name="close" size={13} />
                    </button>
                  </span>
                {:else}
                  <span class="divider-label">{row.divider.label}</span>
                  <span class="divider-actions">
                    <button
                      class="icon-btn tiny"
                      title={t("dividers.rename")}
                      aria-label={t("dividers.rename")}
                      disabled={settings.readOnly}
                      onclick={(event) => {
                        event.stopPropagation();
                        startRenameDivider(row.divider);
                      }}
                    >
                      ✎
                    </button>
                    <button
                      class="icon-btn tiny"
                      title={t("dividers.remove")}
                      aria-label={t("dividers.remove")}
                      disabled={settings.readOnly}
                      onclick={(event) => {
                        event.stopPropagation();
                        void mods.removeDivider(row.divider.id);
                      }}
                    >
                      <Icon name="trash" size={12} />
                    </button>
                  </span>
                {/if}
              </div>
            {/if}
          {/each}
          {#if dropDisplayIndex !== null && dropDisplayIndex >= win.start && dropDisplayIndex <= win.end}
            <div
              class="drop-line"
              style:top={`${dropDisplayIndex * DEFAULT_ROW_HEIGHT - win.offset}px`}
            ></div>
          {/if}
        </div>
      </div>
    {/if}

    {#if listState.loading && listState.items.length === 0}
      <div class="list-state">{t("list.loading")}</div>
    {:else if listState.error}
      <div class="list-state error">{t("list.error", { message: listState.error })}</div>
    {:else if listState.items.length === 0}
      <div class="list-state">
        {hasActiveFilters(listState.query) ? t("list.empty") : t("list.empty_plain")}
      </div>
    {:else if viewItems.length === 0 && hiddenByCollapse > 0}
      <div class="list-state">{t("list.collapsed_all")}</div>
    {/if}
  </div>

  {#if list === "inactive" && collapsedGroups.length > 0}
    <div class="collapse-bar" role="status">
      <span class="collapse-hint">
        {t("list.collapsed_hint", { groups: collapsedGroups.length, count: hiddenByCollapse })}
      </span>
      <button class="link-btn" type="button" onclick={() => listState.expandAllGroups()}>
        {t("list.expand_all_groups")}
      </button>
    </div>
  {/if}
</section>

{#if menu && menuMod}
  <div
    class="context-menu"
    bind:this={menuEl}
    style:left={`${menu.x}px`}
    style:top={`${menu.y}px`}
    role="menu"
    aria-label={t("detail.actions")}
  >
    <button class="context-item" role="menuitem" onclick={() => menuToggleActive(menuMod.id)}>
      <Icon name={menuMod.active ? "close" : "check"} size={13} />
      {t(menuMod.active ? "detail.disable" : "detail.enable")}
    </button>
    <button class="context-item" role="menuitem" onclick={() => menuMoveTo(menuMod.id, "top")}>
      <Icon name="chevron-up" size={13} />
      {t("detail.move_top")}
    </button>
    <button class="context-item" role="menuitem" onclick={() => menuMoveTo(menuMod.id, "bottom")}>
      <Icon name="chevron-down" size={13} />
      {t("detail.move_bottom")}
    </button>
    {#if list === "active" && menuMod.link_id !== null}
      <button
        class="context-item"
        role="menuitem"
        onclick={() => menuGatherLink(menuMod.link_id!)}
      >
        <Icon name="layers" size={13} />
        {t("context.gather_link")}
      </button>
    {/if}
    <div class="context-sep"></div>
    <button class="context-item" role="menuitem" onclick={() => menuOpenDetail(menuMod.id)}>
      <Icon name="eye" size={13} />
      {t("action.toggle_detail")}
    </button>
    <button class="context-item" role="menuitem" onclick={() => void menuCopyPackageId(menuMod.id)}>
      <Icon name="copy" size={13} />
      {t("context.copy_package_id")}
    </button>
    <div class="context-sep"></div>
    <button class="context-item" role="menuitem" onclick={menuOpenGroups}>
      <Icon name="layers" size={13} />
      {t("groups.dialog.title")}
    </button>
    <button class="context-item" role="menuitem" onclick={menuOpenTags}>
      <Icon name="tag" size={13} />
      {t("tags.dialog.title")}
    </button>
    <div class="context-sep"></div>
    <button
      class="context-item"
      role="menuitem"
      disabled={!menuCanSubscribe}
      title={menuCanSubscribe ? undefined : subscriptionDisabledHint}
      onclick={() => void menuSteamAction("unsubscribe")}
    >
      {t("integrations.steam.unsubscribe")}
    </button>
    <button
      class="context-item"
      role="menuitem"
      disabled={!menuCanSubscribe}
      title={menuCanSubscribe ? undefined : subscriptionDisabledHint}
      onclick={() => void menuSteamAction("resubscribe")}
    >
      {t("integrations.steam.resubscribe")}
    </button>
  </div>
{/if}

{#if confirmSub}
  <ConfirmDialog
    title={t(subscriptionTitleKey(confirmSub.action))}
    message={t(subscriptionMessageKey(confirmSub.action), { count: confirmSub.count })}
    confirmLabel={t(subscriptionConfirmKey(confirmSub.action))}
    onconfirm={confirmSubscription}
    oncancel={() => (confirmSub = null)}
  />
{/if}