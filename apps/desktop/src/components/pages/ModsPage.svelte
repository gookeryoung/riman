<script lang="ts">
  import { onMount } from "svelte";

  import CheckDialog from "../CheckDialog.svelte";
  import ConfirmDialog from "../ConfirmDialog.svelte";
  import DetailDrawer from "../DetailDrawer.svelte";
  import FilterCard from "../FilterCard.svelte";
  import ModListIoDialog from "../ModListIoDialog.svelte";
  import RentryDialog from "../RentryDialog.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import ModList from "$lib/list/ModList.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import type { ListId } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  interface Props {
    onsort: () => void;
    onsave: () => void;
    onrun: () => void;
    launching?: boolean;
    onrestore: () => void;
    onfocuslist?: (list: ListId) => void;
  }

  let { onsort, onsave, onrun, launching = false, onrestore, onfocuslist }: Props = $props();

  // 与 Python 版 RimSort 一致：左侧未活动列表，右侧活动列表。
  const LISTS: readonly ListId[] = ["inactive", "active"];

  let filtersList = $state<ListId>("active");
  let filtersExpanded = $state(false);
  let detailOpen = $state(false);
  let confirmClear = $state(false);
  let rentryOpen = $state(false);
  let ioMode = $state<"import" | "export" | null>(null);
  let checkOpen = $state(false);
  let narrowList = $state<ListId>("active");
  let isNarrow = $state(false);

  const busy = $derived(tasks.running.length > 0);
  const counts = $derived(app.bootstrap?.counts ?? null);

  onMount(() => {
    const query = window.matchMedia("(max-width: 820px)");
    const update = () => {
      isNarrow = query.matches;
    };
    update();
    query.addEventListener("change", update);
    return () => query.removeEventListener("change", update);
  });

  $effect(() => {
    if (mods.selectedId && !isNarrow) detailOpen = true;
  });

  $effect(() => {
    if (!mods.selectedId) detailOpen = false;
  });

  function openFilters(list: ListId): void {
    if (filtersExpanded && filtersList === list) {
      filtersExpanded = false;
      return;
    }
    filtersList = list;
    filtersExpanded = true;
  }

  function openDetail(): void {
    if (mods.selectedId) detailOpen = true;
  }

  function closeDetail(): void {
    detailOpen = false;
    void mods.select(null);
  }

  function onWindowKeydown(event: KeyboardEvent): void {
    if (event.defaultPrevented || event.key !== "Escape") return;
    if (confirmClear) confirmClear = false;
    else if (ioMode) ioMode = null;
    else if (rentryOpen) rentryOpen = false;
    else if (checkOpen) checkOpen = false;
    else if (detailOpen) closeDetail();
  }
</script>

<svelte:window onkeydown={onWindowKeydown} />

<div class="page page-mods">
  <div class="page-header">
    <div class="page-heading">
      <h1 class="page-title">{t("mods.title")}</h1>
      <div class="page-sub-row">
        {#if counts}
          <p class="page-sub">
            {t("mods.meta", {
              active: counts.active,
              inactive: counts.inactive,
              warnings: counts.warnings,
              errors: counts.errors,
            })}
          </p>
        {/if}
        {#if mods.dirty}
          <span class="unsaved-badge" title={t("mods.unsaved_hint")}>
            {t("mods.unsaved")}
          </span>
        {/if}
      </div>
    </div>

    <div class="page-actions">
      <button
        class="btn ghost"
        title={t("rentry.action")}
        aria-label={t("rentry.action")}
        onclick={() => (rentryOpen = true)}
      >
        <Icon name="download" size={15} />
        <span class="label">{t("rentry.action")}</span>
      </button>
      <button
        class="btn ghost"
        title={t("modio.menu.import")}
        aria-label={t("modio.menu.import")}
        onclick={() => (ioMode = "import")}
      >
        <Icon name="download" size={15} />
        <span class="label">{t("modio.menu.import")}</span>
      </button>
      <button
        class="btn ghost"
        title={t("modio.menu.export")}
        aria-label={t("modio.menu.export")}
        onclick={() => (ioMode = "export")}
      >
        <Icon name="upload" size={15} />
        <span class="label">{t("modio.menu.export")}</span>
      </button>
      <button
        class="btn ghost danger"
        title={t("action.clear")}
        aria-label={t("action.clear")}
        disabled={settings.readOnly}
        onclick={() => (confirmClear = true)}
      >
        <Icon name="trash" size={15} />
        <span class="label">{t("action.clear")}</span>
      </button>
      <button
        class="btn ghost"
        title={t("action.restore")}
        aria-label={t("action.restore")}
        disabled={settings.readOnly}
        onclick={onrestore}
      >
        <Icon name="undo" size={15} />
        <span class="label">{t("action.restore")}</span>
      </button>
      <button
        class="btn ghost"
        title={t("action.check")}
        aria-label={t("action.check")}
        onclick={() => (checkOpen = true)}
      >
        <Icon name="search" size={15} />
        <span class="label">{t("action.check")}</span>
      </button>
      <button
        class="btn"
        title={t("action.sort")}
        aria-label={t("action.sort")}
        disabled={settings.readOnly || busy}
        onclick={onsort}
      >
        <Icon name="sort" size={15} class={busy ? "spin" : ""} />
        <span class="label">{t("action.sort")}</span>
      </button>
      {#if mods.dirty}
        <button
          class="btn primary dirty"
          title={t("mods.unsaved_hint")}
          aria-label={t("action.save_changes")}
          disabled={settings.readOnly || busy}
          onclick={onsave}
        >
          <Icon name="check" size={15} />
          <span class="label">{t("action.save_changes")}</span>
          <span class="dirty-dot" aria-hidden="true"></span>
        </button>
      {:else}
        <button
          class="btn primary"
          title={`${t("action.save")} · ${t("shortcut.save")}`}
          aria-label={t("action.save")}
          disabled={settings.readOnly || busy}
          onclick={onsave}
        >
          <Icon name="check" size={15} />
          <span class="label">{t("action.save")}</span>
        </button>
      {/if}
      <button
        class="btn primary"
        title={t("action.run")}
        aria-label={t("action.run")}
        disabled={settings.readOnly || busy || launching}
        onclick={onrun}
      >
        <Icon name="external" size={15} />
        <span class="label">{t("action.run")}</span>
      </button>
    </div>
  </div>

  <FilterCard
    list={filtersList}
    expanded={filtersExpanded}
    ontoggle={() => (filtersExpanded = !filtersExpanded)}
    onlistchange={(list) => (filtersList = list)}
  />

  <div class="mods-body">
    <div class="page-card mods-card">
      <div class="mobile-list-switch" role="tablist" aria-label={t("nav.mods")}>
        {#each LISTS as id (id)}
          <button
            class="scope-tab"
            class:active={narrowList === id}
            role="tab"
            aria-selected={narrowList === id}
            onclick={() => (narrowList = id)}
          >
            {t(`list.${id}`, {
              count: id === "active" ? (counts?.active ?? 0) : (counts?.inactive ?? 0),
            })}
          </button>
        {/each}
      </div>
      <div class="lists" data-mobile-list={narrowList}>
        <ModList
          list="inactive"
          onopenfilters={openFilters}
          onrequestdetail={openDetail}
          onfocuslist={() => onfocuslist?.("inactive")}
        />
        <ModList
          list="active"
          onopenfilters={openFilters}
          onrequestdetail={openDetail}
          onfocuslist={() => onfocuslist?.("active")}
        />
      </div>
    </div>

    {#if detailOpen}
      <DetailDrawer onclose={closeDetail} />
    {/if}
  </div>
</div>

{#if rentryOpen}
  <RentryDialog onclose={() => (rentryOpen = false)} />
{/if}

{#if ioMode}
  <ModListIoDialog initialTab={ioMode} onclose={() => (ioMode = null)} />
{/if}

{#if checkOpen}
  <CheckDialog onclose={() => (checkOpen = false)} />
{/if}

{#if confirmClear}
  <ConfirmDialog
    title={t("confirm.clear.title")}
    message={t(
      settings.data.clear_moves_dlc ? "confirm.clear.body_dlc_move" : "confirm.clear.body_dlc_keep",
    )}
    confirmLabel={t("confirm.clear.confirm")}
    danger
    onconfirm={() => {
      confirmClear = false;
      void mods.clearActive(settings.data.clear_moves_dlc);
    }}
    oncancel={() => (confirmClear = false)}
  />
{/if}

<style>
  .page-actions :global(.btn.ghost) {
    border: 1px solid var(--border);
  }

  .page-actions :global(.btn.ghost:hover:not(:disabled)) {
    border-color: var(--accent);
  }

  .page-actions :global(.btn.ghost.danger:hover:not(:disabled)) {
    border-color: var(--danger);
  }
</style>