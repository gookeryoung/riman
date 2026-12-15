<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { computeWindow, DEFAULT_ROW_HEIGHT, maxScrollTop } from "./windowing";
  import ModRow from "./ModRow.svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { selection } from "$lib/stores/selection.svelte";
  import { drag } from "$lib/stores/drag.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { ALL_SOURCES, type ListId, type ModQuery, type SearchField } from "$lib/types";

  interface Props {
    list: ListId;
    onopenfilters: (list: ListId) => void;
  }

  let { list, onopenfilters }: Props = $props();

  const SEARCH_FIELDS: readonly SearchField[] = [
    "name",
    "notes",
    "tags",
    "package_id",
    "authors",
    "published_file_id",
    "version",
  ];

  const listState = $derived(list === "active" ? mods.active : mods.inactive);
  const showKind = $derived(settings.data.mod_type_filter);

  let viewport = $state<HTMLDivElement | null>(null);
  let viewportHeight = $state(0);
  let scrollTop = $state(0);

  const win = $derived(
    computeWindow({
      scrollTop,
      viewportHeight,
      rowHeight: DEFAULT_ROW_HEIGHT,
      count: listState.items.length,
    }),
  );
  const visible = $derived(listState.items.slice(win.start, win.end));
  const dropIndex = $derived(
    drag.session?.moved && drag.session.target?.list === list ? drag.session.target.index : null,
  );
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
    const max = maxScrollTop(listState.items.length, DEFAULT_ROW_HEIGHT, viewportHeight);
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

  function scrollRowIntoView(index: number): void {
    const element = viewport;
    if (!element) return;
    const top = index * DEFAULT_ROW_HEIGHT;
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

    if (event.key === " ") {
      event.preventDefault();
      const item = items[current];
      if (item) void mods.toggleActive(item.id);
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      const item = items[current];
      if (item) void mods.select(item.id);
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

  function handleScroll(event: Event): void {
    scrollTop = (event.currentTarget as HTMLElement).scrollTop;
  }
</script>

<section class="pane">
  <div class="pane-head">
    <div class="pane-title-row">
      <span class="pane-title">
        {t(list === "active" ? "list.active" : "list.inactive", { count: listState.total })}
      </span>
      {#if selection.list === list && selection.count > 0}
        <span class="pane-selected">{t("list.selected", { count: selection.count })}</span>
      {/if}
    </div>

    <div class="search-row">
      <div class="search-box">
        <Icon name="search" size={14} />
        <input
          class="search-input"
          data-search={list}
          placeholder={t("list.search_placeholder")}
          aria-label={t("list.search_placeholder")}
          value={listState.query.query}
          oninput={(event) => listState.setQuery({ query: event.currentTarget.value })}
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
        class="icon-btn"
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
    onkeydown={handleKeyDown}
  >
    {#if listState.items.length > 0}
      <div class="list-spacer" style:height={`${win.total}px`}>
        <div class="list-rows" style:transform={`translateY(${win.offset}px)`}>
          {#each visible as mod, index (mod.id)}
            <ModRow
              {mod}
              index={win.start + index}
              selected={selection.list === list && selection.has(mod.id)}
              showTags={listState.showTags}
              {showKind}
            />
          {/each}
          {#if dropIndex !== null && dropIndex >= win.start && dropIndex <= win.end}
            <div
              class="drop-line"
              style:top={`${dropIndex * DEFAULT_ROW_HEIGHT - win.offset}px`}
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
      <div class="list-state">{t("list.empty")}</div>
    {/if}
  </div>
</section>