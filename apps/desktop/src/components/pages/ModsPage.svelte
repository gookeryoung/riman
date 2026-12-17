<script lang="ts">
  import { onMount } from "svelte";

  import CheckDialog from "../CheckDialog.svelte";
  import ConfirmDialog from "../ConfirmDialog.svelte";
  import DetailDrawer from "../DetailDrawer.svelte";
  import FilterCard from "../FilterCard.svelte";
  import ModListIoDialog from "../ModListIoDialog.svelte";
  import RentryDialog from "../RentryDialog.svelte";
  import GitUpdateDialog from "../tools/GitUpdateDialog.svelte";
  import SteamBrowserDialog from "../tools/SteamBrowserDialog.svelte";
  import TextureConvertDialog from "../tools/TextureConvertDialog.svelte";
  import WorkshopUpdatesDialog from "../tools/WorkshopUpdatesDialog.svelte";
  import ZipInstallDialog from "../tools/ZipInstallDialog.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import ModList from "$lib/list/ModList.svelte";
  import {
    countSteamMods,
    DELETE_ACTIONS,
    deleteActionLabelKey,
    deleteConfirmKey,
    deleteMessageKey,
    deleteTitleKey,
    isSteamDeleteAction,
    runModDelete,
  } from "$lib/modDelete";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { selection } from "$lib/stores/selection.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { steamStatus } from "$lib/stores/steam.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { ListId, ModDeleteAction } from "$lib/types";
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
  let workshopUpdatesOpen = $state(false);
  let steamBrowserOpen = $state(false);
  let textureConvertIds = $state<string[] | null>(null);
  let gitUpdateOpen = $state(false);
  let zipInstallOpen = $state(false);
  let ioMode = $state<"import" | "export" | null>(null);
  let checkOpen = $state(false);
  let narrowList = $state<ListId>("active");
  let isNarrow = $state(false);
  let deleteMenuOpen = $state(false);
  let deleteMenuWrap = $state<HTMLDivElement | null>(null);
  let pendingDelete = $state<{ action: ModDeleteAction; ids: string[]; steamCount: number } | null>(
    null,
  );
  let deleting = $state(false);

  const busy = $derived(tasks.running.length > 0);
  const counts = $derived(app.bootstrap?.counts ?? null);
  const deleteDisabled = $derived(selection.count === 0 || settings.readOnly || busy || deleting);
  const deleteHint = $derived(
    settings.readOnly
      ? t("mods.delete.readonly")
      : selection.count === 0
        ? t("mods.delete.no_selection")
        : undefined,
  );
  const textureConvertDisabled = $derived(
    selection.count === 0 || settings.readOnly || busy,
  );
  const textureConvertHint = $derived(
    settings.readOnly
      ? t("mods.texture_convert.readonly")
      : selection.count === 0
        ? t("mods.texture_convert.no_selection")
        : t("mods.texture_convert.action"),
  );

  onMount(() => {
    void steamStatus.load();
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

  function toggleDeleteMenu(): void {
    if (deleteDisabled) return;
    deleteMenuOpen = !deleteMenuOpen;
  }

  function openTextureConvert(): void {
    if (textureConvertDisabled) return;
    const ids = [...selection.ids];
    if (ids.length === 0) {
      toasts.push(t("mods.texture_convert.no_selection"), "info", 2000);
      return;
    }
    textureConvertIds = ids;
  }

  function chooseDeleteAction(action: ModDeleteAction): void {
    deleteMenuOpen = false;
    const ids = [...selection.ids];
    if (ids.length === 0) {
      toasts.push(t("mods.delete.no_selection"), "info", 2000);
      return;
    }
    const steamCount = countSteamMods(ids);
    if (isSteamDeleteAction(action)) {
      if (!steamStatus.canSubscribe) {
        toasts.push(t("integrations.steam.subscribe.unavailable"), "error", 2600);
        return;
      }
      if (steamCount === 0) {
        toasts.push(t("integrations.steam.subscribe.no_pfid"), "error", 2600);
        return;
      }
    }
    pendingDelete = { action, ids, steamCount };
  }

  async function confirmDelete(): Promise<void> {
    const request = pendingDelete;
    pendingDelete = null;
    if (!request) return;
    deleting = true;
    try {
      await runModDelete(request.action, request.ids);
    } finally {
      deleting = false;
    }
  }

  function onWindowPointerDown(event: PointerEvent): void {
    if (!deleteMenuOpen) return;
    if (deleteMenuWrap && event.target instanceof Node && deleteMenuWrap.contains(event.target)) {
      return;
    }
    deleteMenuOpen = false;
  }

  function onWindowKeydown(event: KeyboardEvent): void {
    if (event.defaultPrevented || event.key !== "Escape") return;
    if (deleteMenuOpen) deleteMenuOpen = false;
    else if (pendingDelete) pendingDelete = null;
    else if (confirmClear) confirmClear = false;
    else if (ioMode) ioMode = null;
    else if (rentryOpen) rentryOpen = false;
    else if (workshopUpdatesOpen) workshopUpdatesOpen = false;
    else if (steamBrowserOpen) steamBrowserOpen = false;
    else if (textureConvertIds) textureConvertIds = null;
    else if (gitUpdateOpen) gitUpdateOpen = false;
    else if (zipInstallOpen) zipInstallOpen = false;
    else if (checkOpen) checkOpen = false;
    else if (detailOpen) closeDetail();
  }
</script>

<svelte:window onkeydown={onWindowKeydown} onpointerdown={onWindowPointerDown} />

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
        title={t("mods.workshop_updates.action")}
        aria-label={t("mods.workshop_updates.action")}
        onclick={() => (workshopUpdatesOpen = true)}
      >
        <Icon name="refresh" size={15} />
        <span class="label">{t("mods.workshop_updates.action")}</span>
      </button>
      <button
        class="btn ghost"
        title={t("mods.steam_browser.action")}
        aria-label={t("mods.steam_browser.action")}
        onclick={() => (steamBrowserOpen = true)}
      >
        <Icon name="search" size={15} />
        <span class="label">{t("mods.steam_browser.action")}</span>
      </button>
      <button
        class="btn ghost"
        title={t("mods.git_update.action")}
        aria-label={t("mods.git_update.action")}
        onclick={() => (gitUpdateOpen = true)}
      >
        <Icon name="layers" size={15} />
        <span class="label">{t("mods.git_update.action")}</span>
      </button>
      <button
        class="btn ghost"
        title={t("mods.zip_install.action")}
        aria-label={t("mods.zip_install.action")}
        onclick={() => (zipInstallOpen = true)}
      >
        <Icon name="upload" size={15} />
        <span class="label">{t("mods.zip_install.action")}</span>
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
        class="btn ghost"
        title={textureConvertHint}
        aria-label={t("mods.texture_convert.action")}
        disabled={textureConvertDisabled}
        onclick={openTextureConvert}
      >
        <Icon name="archive" size={15} />
        <span class="label">{t("mods.texture_convert.action")}</span>
      </button>
      <div class="delete-menu-wrap" bind:this={deleteMenuWrap}>
        <button
          class="btn ghost danger"
          title={deleteHint}
          aria-label={t("mods.delete.action")}
          aria-haspopup="menu"
          aria-expanded={deleteMenuOpen}
          disabled={deleteDisabled}
          onclick={toggleDeleteMenu}
        >
          <Icon name="trash" size={15} />
          <span class="label">{t("mods.delete.action")}</span>
          <Icon name="chevron-down" size={12} />
        </button>
        {#if deleteMenuOpen}
          <div class="delete-menu" role="menu" aria-label={t("mods.delete.menu_aria")}>
            {#each DELETE_ACTIONS as action (action)}
              {#if action === "delete_unsubscribe"}
                <div class="delete-menu-sep" role="separator"></div>
              {/if}
              <button
                class="delete-menu-item"
                role="menuitem"
                onclick={() => chooseDeleteAction(action)}
              >
                {t(deleteActionLabelKey(action))}
              </button>
            {/each}
          </div>
        {/if}
      </div>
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

{#if workshopUpdatesOpen}
  <WorkshopUpdatesDialog onclose={() => (workshopUpdatesOpen = false)} />
{/if}

{#if steamBrowserOpen}
  <SteamBrowserDialog onclose={() => (steamBrowserOpen = false)} />
{/if}

{#if textureConvertIds}
  <TextureConvertDialog ids={textureConvertIds} onclose={() => (textureConvertIds = null)} />
{/if}

{#if gitUpdateOpen}
  <GitUpdateDialog onclose={() => (gitUpdateOpen = false)} />
{/if}

{#if zipInstallOpen}
  <ZipInstallDialog onclose={() => (zipInstallOpen = false)} />
{/if}

{#if pendingDelete}
  <ConfirmDialog
    title={t(deleteTitleKey(pendingDelete.action))}
    message={t(deleteMessageKey(pendingDelete.action), {
      count: pendingDelete.ids.length,
      steamCount: pendingDelete.steamCount,
    })}
    confirmLabel={t(deleteConfirmKey(pendingDelete.action))}
    danger
    onconfirm={() => void confirmDelete()}
    oncancel={() => (pendingDelete = null)}
  />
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

  .delete-menu-wrap {
    position: relative;
  }

  .delete-menu {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    z-index: 50;
    min-width: 230px;
    padding: 4px;
    display: flex;
    flex-direction: column;
    background: var(--elevated);
    border: 1px solid var(--border);
    border-radius: 8px;
    box-shadow: var(--shadow);
  }

  .delete-menu-item {
    display: flex;
    align-items: center;
    height: 30px;
    padding: 0 10px;
    border: 0;
    background: transparent;
    color: var(--text);
    font-size: 12px;
    text-align: left;
    cursor: pointer;
    white-space: nowrap;
  }

  .delete-menu-item:hover,
  .delete-menu-item:focus-visible {
    background: var(--accent-soft);
    color: var(--accent);
    outline: none;
  }

  .delete-menu-sep {
    height: 1px;
    margin: 4px 2px;
    background: var(--border);
  }
</style>