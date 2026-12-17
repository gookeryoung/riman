<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { safeCssColor } from "$lib/format";
  import { app } from "$lib/stores/app.svelte";
  import { groups } from "$lib/stores/groups.svelte";
  import { hasActiveFilters, mods } from "$lib/stores/mods.svelte";
  import {
    ALL_SOURCES,
    type ListId,
    type ModSource,
    type ModTypeFilter,
    type TagMatchMode,
    type ToddsFilter,
  } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  interface Props {
    list: ListId;
    expanded: boolean;
    ontoggle: () => void;
    onlistchange: (list: ListId) => void;
    onopengroups?: () => void;
    onopentags?: () => void;
  }

  let { list, expanded, ontoggle, onlistchange, onopengroups, onopentags }: Props = $props();

  const LISTS: readonly ListId[] = ["inactive", "active"];
  const TYPES: readonly ModTypeFilter[] = ["all", "csharp", "xml"];
  const TAG_MODES: readonly TagMatchMode[] = ["any", "all"];
  const TODDS_FILTERS: readonly ToddsFilter[] = ["all", "converted", "unconverted"];

  const listState = $derived(list === "active" ? mods.active : mods.inactive);
  const counts = $derived(app.bootstrap?.counts ?? null);

  const availableTags = $derived(
    [...new Set([...mods.knownTags, ...listState.query.tags])].sort((a, b) =>
      a.localeCompare(b, "zh-Hans-CN"),
    ),
  );

  interface FilterChip {
    key: string;
    label: string;
    remove: () => void;
  }

  const chips = $derived.by<FilterChip[]>(() => {
    const query = listState.query;
    const out: FilterChip[] = [];

    if (query.sources.length !== ALL_SOURCES.length) {
      const names = query.sources.map((source) => t(`list.source.${source}`));
      const value =
        names.length === 0
          ? t("filter.select_none")
          : names.length <= 2
            ? names.join(" / ")
            : `${names.slice(0, 2).join(" / ")} +${names.length - 2}`;
      out.push({
        key: "sources",
        label: `${t("filter.source")}: ${value}`,
        remove: () => listState.setQuery({ sources: [...ALL_SOURCES] }),
      });
    }
    if (query.type !== "all") {
      out.push({
        key: "type",
        label: `${t("filter.type")}: ${t(`filter.type.${query.type}`)}`,
        remove: () => listState.setQuery({ type: "all" }),
      });
    }
    if (query.todds !== "all") {
      out.push({
        key: "todds",
        label: `${t("filter.todds")}: ${t(`filter.todds.${query.todds}`)}`,
        remove: () => listState.setQuery({ todds: "all" }),
      });
    }
    if (query.group !== null) {
      const value =
        query.group === "ungrouped"
          ? t("filter.ungrouped")
          : (groups.groupById(query.group)?.name ?? `#${query.group}`);
      out.push({
        key: "group",
        label: `${t("filter.group")}: ${value}`,
        remove: () => listState.setQuery({ group: null }),
      });
    }
    if (query.include_no_tags) {
      out.push({
        key: "no-tags",
        label: t("filter.no_tags"),
        remove: () => listState.setQuery({ include_no_tags: false }),
      });
    }
    for (const tag of query.tags) {
      out.push({
        key: `tag:${tag}`,
        label: `${t("filter.tags")}: ${tag}`,
        remove: () => listState.setQuery({ tags: query.tags.filter((item) => item !== tag) }),
      });
    }
    return out;
  });

  const filteredOut = $derived.by(() => {
    if (!counts) return 0;
    const total = list === "active" ? counts.active : counts.inactive;
    return Math.max(0, total - listState.total);
  });

  function toggleSource(source: ModSource): void {
    const selected = new Set(listState.query.sources);
    if (selected.has(source)) selected.delete(source);
    else selected.add(source);
    listState.setQuery({ sources: ALL_SOURCES.filter((item) => selected.has(item)) });
  }

  function toggleTag(tag: string): void {
    const selected = new Set(listState.query.tags);
    if (selected.has(tag)) selected.delete(tag);
    else selected.add(tag);
    listState.setQuery({ tags: [...selected] });
  }

  function setGroupFilter(group: number | "ungrouped" | null): void {
    listState.setQuery({ group });
  }
</script>

<section class="filter-card" class:expanded aria-label={t("filter.title")}>
  <div class="filter-card-head">
    <button
      class="filter-toggle"
      aria-expanded={expanded}
      aria-label={expanded ? t("filter.collapse") : t("filter.expand")}
      title={expanded ? t("filter.collapse") : t("filter.expand")}
      onclick={ontoggle}
    >
      <Icon name="filter" size={14} />
      <span class="filter-card-title">{t("filter.title")}</span>
      <Icon name={expanded ? "chevron-up" : "chevron-down"} size={13} />
    </button>

    <div class="filter-scope" role="tablist" aria-label={t("filter.scope")}>
      {#each LISTS as id (id)}
        <button
          class="scope-tab"
          class:active={list === id}
          role="tab"
          aria-selected={list === id}
          onclick={() => onlistchange(id)}
        >
          {t(`list.${id}`, {
            count: id === "active" ? (counts?.active ?? 0) : (counts?.inactive ?? 0),
          })}
        </button>
      {/each}
    </div>

    <div class="filter-summary">
      {#each chips as chip (chip.key)}
        <span class="filter-chip">
          <span class="filter-chip-label">{chip.label}</span>
          <button
            class="filter-chip-remove"
            title={t("action.close")}
            aria-label={`${chip.label} · ${t("action.close")}`}
            onclick={chip.remove}
          >
            <Icon name="close" size={10} />
          </button>
        </span>
      {/each}
      {#if filteredOut > 0}
        <span class="filtered-out">{t("list.filtered_out", { count: filteredOut })}</span>
      {/if}
      {#if chips.length === 0 && listState.query.query.trim().length === 0}
        <span class="filter-summary-empty">{t("filter.none")}</span>
      {/if}
    </div>

    {#if hasActiveFilters(listState.query)}
      <button class="link-btn filter-clear" onclick={() => mods.resetListFilters(list)}>
        {t("filter.clear_all")}
      </button>
    {/if}
  </div>

  {#if expanded}
    <div class="filter-card-body">
      <div class="filter-row">
        <span class="filter-label">{t("filter.source")}</span>
        <div class="chip-list">
          {#each ALL_SOURCES as source (source)}
            <button
              class="chip"
              class:active={listState.query.sources.includes(source)}
              aria-pressed={listState.query.sources.includes(source)}
              onclick={() => toggleSource(source)}
            >
              {t(`list.source.${source}`)}
            </button>
          {/each}
          {#if listState.query.sources.length !== ALL_SOURCES.length}
            <button
              class="link-btn"
              onclick={() => listState.setQuery({ sources: [...ALL_SOURCES] })}
            >
              {t("filter.select_all")}
            </button>
          {/if}
        </div>
      </div>

      <div class="filter-row">
        <span class="filter-label">{t("filter.type")}</span>
        <div class="segmented" role="radiogroup" aria-label={t("filter.type")}>
          {#each TYPES as type (type)}
            <button
              class="segmented-item"
              class:active={listState.query.type === type}
              role="radio"
              aria-checked={listState.query.type === type}
              onclick={() => listState.setQuery({ type })}
            >
              {t(`filter.type.${type}`)}
            </button>
          {/each}
        </div>
      </div>

      <div class="filter-row">
        <span class="filter-label">{t("filter.todds")}</span>
        <div class="segmented" role="radiogroup" aria-label={t("filter.todds")}>
          {#each TODDS_FILTERS as todds (todds)}
            <button
              class="segmented-item"
              class:active={listState.query.todds === todds}
              role="radio"
              aria-checked={listState.query.todds === todds}
              onclick={() => listState.setQuery({ todds })}
            >
              {t(`filter.todds.${todds}`)}
            </button>
          {/each}
        </div>
      </div>

      <div class="filter-row">
        <span class="filter-label">{t("filter.group")}</span>
        <div class="filter-tags-main">
          <div class="chip-list">
            <button
              class="chip"
              class:active={listState.query.group === null}
              aria-pressed={listState.query.group === null}
              onclick={() => setGroupFilter(null)}
            >
              {t("filter.all")}
            </button>
            <button
              class="chip italic"
              class:active={listState.query.group === "ungrouped"}
              aria-pressed={listState.query.group === "ungrouped"}
              onclick={() => setGroupFilter("ungrouped")}
            >
              {t("filter.ungrouped")}
            </button>
            {#each groups.items as group (group.id)}
              {@const dot = safeCssColor(group.color)}
              <button
                class="chip group-chip"
                class:active={listState.query.group === group.id}
                aria-pressed={listState.query.group === group.id}
                title={group.name}
                onclick={() => setGroupFilter(group.id)}
              >
                {#if dot}
                  <span class="group-dot" style:background={dot}></span>
                {/if}
                <span class="group-chip-name">{group.name}</span>
                <span class="group-chip-count">{group.count}</span>
              </button>
            {/each}
          </div>
          <div class="filter-tag-links">
            <button class="link-btn" onclick={() => onopengroups?.()}>
              {t("groups.dialog.title")}
            </button>
          </div>
        </div>
      </div>

      {#if list === "inactive" && groups.items.length > 0}
        <div class="filter-row">
          <span class="filter-label">{t("filter.collapse_groups")}</span>
          <div class="chip-list">
            {#each groups.items as group (group.id)}
              {@const collapsed = listState.collapsedGroups.includes(group.id)}
              <button
                class="chip"
                class:active={collapsed}
                aria-pressed={collapsed}
                title={t("filter.collapse_groups")}
                onclick={() => listState.toggleGroupCollapsed(group.id)}
              >
                <Icon name={collapsed ? "chevron-right" : "chevron-down"} size={11} />
                {group.name}
              </button>
            {/each}
          </div>
        </div>
      {/if}

      <div class="filter-row">
        <span class="filter-label">{t("filter.tags")}</span>
        <div class="filter-tags-main">
          <div class="segmented small" role="radiogroup" aria-label={t("filter.tags")}>
            {#each TAG_MODES as mode (mode)}
              <button
                class="segmented-item"
                class:active={listState.query.tag_mode === mode}
                role="radio"
                aria-checked={listState.query.tag_mode === mode}
                onclick={() => listState.setQuery({ tag_mode: mode })}
              >
                {t(mode === "any" ? "filter.any" : "filter.all")}
              </button>
            {/each}
          </div>
          <div class="chip-list tag-chips">
            <button
              class="chip italic"
              class:active={listState.query.include_no_tags}
              aria-pressed={listState.query.include_no_tags}
              onclick={() => listState.setQuery({ include_no_tags: !listState.query.include_no_tags })}
            >
              {t("filter.no_tags")}
            </button>
            {#each availableTags as tag (tag)}
              <button
                class="chip"
                class:active={listState.query.tags.includes(tag)}
                aria-pressed={listState.query.tags.includes(tag)}
                title={tag}
                onclick={() => toggleTag(tag)}
              >
                {tag}
              </button>
            {/each}
          </div>
          <div class="filter-tag-links">
            <button class="link-btn" onclick={() => listState.setQuery({ tags: [...availableTags] })}>
              {t("filter.select_all")}
            </button>
            <button class="link-btn" onclick={() => listState.setQuery({ tags: [] })}>
              {t("filter.select_none")}
            </button>
            <button class="link-btn" onclick={() => onopentags?.()}>
              {t("tags.dialog.title")}
            </button>
          </div>
        </div>
      </div>

      <div class="filter-row filter-row-foot">
        <label class="check-row">
          <input
            type="checkbox"
            checked={listState.showTags}
            onchange={(event) => (listState.showTags = event.currentTarget.checked)}
          />
          <span>{t("filter.show_tags")}</span>
        </label>
        {#if list === "active"}
          <span class="field-hint">{t("list.drag_hint")}</span>
        {/if}
      </div>
    </div>
  {/if}
</section>