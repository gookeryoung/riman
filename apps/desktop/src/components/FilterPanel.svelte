<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import {
    ALL_SOURCES,
    type ListId,
    type ModSource,
    type ModTypeFilter,
    type SortKey,
    type TagMatchMode,
  } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  interface Props {
    list: ListId;
  }

  let { list }: Props = $props();

  const state = $derived(list === "active" ? mods.active : mods.inactive);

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
  ];
  const TYPES: readonly ModTypeFilter[] = ["all", "csharp", "xml"];
  const TAG_MODES: readonly TagMatchMode[] = ["any", "all"];

  const availableTags = $derived(
    [...new Set([...mods.knownTags, ...state.query.tags])].sort((a, b) =>
      a.localeCompare(b, "zh-Hans-CN"),
    ),
  );

  function toggleSource(source: ModSource, checked: boolean): void {
    const selected = new Set(state.query.sources);
    if (checked) selected.add(source);
    else selected.delete(source);
    state.setQuery({ sources: ALL_SOURCES.filter((item) => selected.has(item)) });
  }

  function toggleTag(tag: string): void {
    const selected = new Set(state.query.tags);
    if (selected.has(tag)) selected.delete(tag);
    else selected.add(tag);
    state.setQuery({ tags: [...selected] });
  }
</script>

<div class="filter-group">
  <div class="filter-head">{t("filter.source")}</div>
  {#each ALL_SOURCES as source (source)}
    <label class="check-row">
      <input
        type="checkbox"
        checked={state.query.sources.includes(source)}
        onchange={(event) => toggleSource(source, event.currentTarget.checked)}
      />
      <span>{t(`list.source.${source}`)}</span>
    </label>
  {/each}
</div>

<div class="filter-group">
  <div class="filter-head">{t("filter.type")}</div>
  {#each TYPES as type (type)}
    <label class="check-row">
      <input
        type="radio"
        name={`type-${list}`}
        checked={state.query.type === type}
        onchange={() => state.setQuery({ type })}
      />
      <span>{t(`filter.type.${type}`)}</span>
    </label>
  {/each}
</div>

<div class="sep"></div>

<div class="filter-group">
  <div class="filter-head">
    {t("filter.tags")}
    <span class="spacer"></span>
    {#each TAG_MODES as mode (mode)}
      <label class="check-row" title={mode === "any" ? t("filter.any") : t("filter.all")}>
        <input
          type="radio"
          name={`tag-mode-${list}`}
          checked={state.query.tag_mode === mode}
          onchange={() => state.setQuery({ tag_mode: mode })}
        />
        <span>{t(mode === "any" ? "filter.any" : "filter.all")}</span>
      </label>
    {/each}
  </div>

  <div class="chip-list">
    <button
      class="chip italic"
      class:active={state.query.include_no_tags}
      onclick={() => state.setQuery({ include_no_tags: !state.query.include_no_tags })}
    >
      {t("filter.no_tags")}
    </button>
    {#each availableTags as tag (tag)}
      <button
        class="chip"
        class:active={state.query.tags.includes(tag)}
        title={tag}
        onclick={() => toggleTag(tag)}
      >
        {tag}
      </button>
    {/each}
  </div>

  <div class="filter-head">
    <button class="link-btn" onclick={() => state.setQuery({ tags: [...availableTags] })}>
      {t("filter.select_all")}
    </button>
    <button class="link-btn" onclick={() => state.setQuery({ tags: [] })}>
      {t("filter.select_none")}
    </button>
  </div>
</div>

<div class="sep"></div>

{#if list === "inactive"}
  <div class="filter-group">
    <div class="filter-head">{t("filter.sort")}</div>
    <div class="search-row">
      <select
        class="search-field"
        style:max-width="none"
        style:flex="1 1 auto"
        aria-label={t("filter.sort")}
        value={state.query.sort}
        onchange={(event) => state.setQuery({ sort: event.currentTarget.value as SortKey })}
      >
        {#each SORT_KEYS as key (key)}
          <option value={key}>{t(`filter.sort.${key}`)}</option>
        {/each}
      </select>
      <button
        class="icon-btn"
        title={state.query.desc ? t("filter.desc") : t("filter.asc")}
        aria-label={state.query.desc ? t("filter.desc") : t("filter.asc")}
        onclick={() => state.setQuery({ desc: !state.query.desc })}
      >
        <Icon name={state.query.desc ? "chevron-down" : "chevron-up"} size={15} />
      </button>
    </div>
  </div>
{:else}
  <p class="db-meta">{t("list.drag_hint")}</p>
{/if}

<label class="check-row">
  <input
    type="checkbox"
    checked={state.showTags}
    onchange={(event) => (state.showTags = event.currentTarget.checked)}
  />
  <span>{t("filter.show_tags")}</span>
</label>

<div class="sep"></div>

<button class="btn ghost" onclick={() => state.resetFilters()}>
  <Icon name="close" size={14} />
  {t("filter.clear_all")}
</button>