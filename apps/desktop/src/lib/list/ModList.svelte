<script lang="ts">
  import { onMount } from "svelte";

  import ConfirmDialog from "../../components/ConfirmDialog.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { activeDisplayRows, type ActiveDisplayRow } from "./dividers";
  import { countSelectedIssues } from "./issues";
  import { computeWindow, DEFAULT_ROW_HEIGHT, maxScrollTop } from "./windowing";
  import ModRow from "./ModRow.svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import { hasActiveFilters, mods } from "$lib/stores/mods.svelte";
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
  }

  let { list, onopenfilters, onrequestdetail, onfocuslist }: Props = $props();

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
  ];

  const listState = $derived(list === "active" ? mods.active : mods.inactive);
  const showKind = $derived(settings.data.mod_type_filter);
  const selectionInList = $derived(selection.list === list && selection.count > 0);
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
    return listState.items.find((item) => item.id === id) ?? null;
  });
  let draggingDividerId = $state<string | null>(null);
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
      ? activeDisplayRows(listState.items, mods.dividers)
      : listState.items.map((mod, index) => ({ kind: "mod", mod, index })),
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
    if (list !== "active" || mods.dividers.length === 0) return dropIndex;
    const at = displayRows.findIndex((row) => row.kind === "mod" && row.index === dropIndex);
    if (at >= 0) return at;
    return dropIndex >= listState.items.length ? displayRows.length : null;
  });
  const filterCount = $derived(countFilters(listState.query));

  function countFilters(query: ModQuery): number {
    let count = 0;
    if (query.sources.length !== ALL_SOURCES.length) count += 1;
    if (query.type !== "all") count += 1;
    count += query.tags.length;
    if (query.include_no_tags) count += 1;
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
    if (selection.list === list) selection.prune(listState.items);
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
    const mod = listState.items[hit.index];
    if (!mod) return;

    const additive = event.shiftKey || event.metaKey || event.ctrlKey;
    onfocuslist?.();
    if (!(selection.list === list && selection.has(mod.id)) || additive) {
      selection.click(list, mod.id, listState.items, {
        shift: event.shiftKey,
        meta: event.metaKey || event.ctrlKey,
      });
    }
    void mods.select(mod.id);

    if (additive) return;
    const ids =
      selection.list === list
        ? listState.items.filter((item) => selection.has(item.id)).map((item) => item.id)
        : [mod.id];
    const indices = ids
      .map((id) => listState.items.findIndex((item) => item.id === id))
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
    const mod = listState.items[hit.index];
    if (!mod) return;
    selection.selectOnly(list, mod.id);
    void mods.select(mod.id);
    onfocuslist?.();
    const width = 196;
    const height = 264;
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

  function handleKeyDown(event: KeyboardEvent): void {
    if (event.target instanceof HTMLInputElement || event.target instanceof HTMLSelectElement) return;
    const items = listState.items;
    if (items.length === 0) return;

    const current =
      selection.list === list && selection.anchor
        ? items.findIndex((item) => item.id === selection.anchor)
        : -1;

    const modifier = event.ctrlKey || event.metaKey;
    if (modifier && event.key.toLowerCase() === "a") {
      event.preventDefault();
      selection.selectAll(list, items);
      return;
    }

    if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
      event.preventDefault();
      if (selection.list !== list || selection.count === 0) return;
      const selected = items.filter((item) => selection.has(item.id));
      const firstId = selected[0]?.id;
      const lastId = selected.at(-1)?.id;
      if (!firstId || !lastId) return;
      const first = items.findIndex((item) => item.id === firstId);
      const last = items.findIndex((item) => item.id === lastId);
      if (first < 0 || last < 0) return;
      if (event.key === "ArrowUp" && first === 0) return;
      if (event.key === "ArrowDown" && last === items.length - 1) return;
      const targetIndex = event.key === "ArrowUp" ? first - 1 : last + 2;
      const ids = selected.map((item) => item.id);
      void mods.move({ ids, source: list, target: { list, index: targetIndex } });
      return;
    }

    if (event.key === " ") {
      event.preventDefault();
      const item = items[current];
      if (item) void mods.toggleActive(item.id);
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      const item = items[current];
      if (item) {
        void mods.select(item.id);
        onrequestdetail?.();
      }
      return;
    }

    let next = current;
    if (event.key === "ArrowDown") next = Math.min(items.length - 1, current + 1);
    else if (event.key === "ArrowUp") next = Math.max(0, current - 1);
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = items.length - 1;
    else return;

    event.preventDefault();
    if (next < 0) next = 0;
    const item = items[next];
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
    data-count={listState.items.length}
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
    {/if}
  </div>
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