<script lang="ts">
  import { onMount } from "svelte";

  import CheckDialog from "../CheckDialog.svelte";
  import ConfirmDialog from "../ConfirmDialog.svelte";
  import DetailDrawer from "../DetailDrawer.svelte";
  import FilterCard from "../FilterCard.svelte";
  import GroupsDialog from "../GroupsDialog.svelte";
  import LoadOrderHistoryDialog from "../LoadOrderHistoryDialog.svelte";
  import ModListIoDialog from "../ModListIoDialog.svelte";
  import RentryDialog from "../RentryDialog.svelte";
  import SavesDialog from "../SavesDialog.svelte";
  import TagsDialog from "../TagsDialog.svelte";
  import BisectDialog from "../tools/BisectDialog.svelte";
  import GitHubModsDialog from "../tools/GitHubModsDialog.svelte";
  import GitUpdateDialog from "../tools/GitUpdateDialog.svelte";
  import SteamBrowserDialog from "../tools/SteamBrowserDialog.svelte";
  import TextureConvertDialog from "../tools/TextureConvertDialog.svelte";
  import TextureManagerDialog from "../tools/TextureManagerDialog.svelte";
  import WorkshopUpdatesDialog from "../tools/WorkshopUpdatesDialog.svelte";
  import ZipInstallDialog from "../tools/ZipInstallDialog.svelte";
  import { getApi } from "$lib/client";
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
  import { navigation } from "$lib/stores/navigation.svelte";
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

  // 与 Python 版 riman 一致：左侧未活动列表，右侧活动列表。
  const LISTS: readonly ListId[] = ["inactive", "active"];

  let filtersList = $state<ListId>("active");
  let filtersExpanded = $state(false);
  let detailOpen = $state(false);
  let confirmClear = $state(false);
  let rentryOpen = $state(false);
  let workshopUpdatesOpen = $state(false);
  let steamBrowserOpen = $state(false);
  let textureConvertIds = $state<string[] | null>(null);
  let textureManagerOpen = $state(false);
  let bisectOpen = $state(false);
  let bisectActive = $state(false);
  let gitUpdateOpen = $state(false);
  let githubModsOpen = $state(false);
  let zipInstallOpen = $state(false);
  let ioMode = $state<"import" | "export" | null>(null);
  let checkOpen = $state(false);
  let historyOpen = $state(false);
  let savesOpen = $state(false);
  let groupsOpen = $state(false);
  let tagsOpen = $state(false);
  let narrowList = $state<ListId>("active");
  let isNarrow = $state(false);
  let deleteMenuOpen = $state(false);
  let deleteMenuWrap = $state<HTMLDivElement | null>(null);
  let toolsMenuOpen = $state(false);
  let toolsMenuWrap = $state<HTMLDivElement | null>(null);
  let organizeMenuOpen = $state(false);
  let organizeMenuWrap = $state<HTMLDivElement | null>(null);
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
    void mods.loadDiagnostics();
    if (typeof getApi().getBisect === "function") {
      void getApi()
        .getBisect()
        .then((response) => {
          bisectActive = response.active;
        })
        .catch(() => {});
    }
    const pending = navigation.takePendingMod();
    if (pending) void mods.select(pending);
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

  // 窄屏下检查弹窗定位行时切到目标模组所在列表。
  $effect(() => {
    const request = mods.revealRequest;
    if (request && isNarrow) narrowList = request.list;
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
    toolsMenuOpen = false;
    organizeMenuOpen = false;
    deleteMenuOpen = !deleteMenuOpen;
  }

  function toggleToolsMenu(): void {
    deleteMenuOpen = false;
    organizeMenuOpen = false;
    toolsMenuOpen = !toolsMenuOpen;
  }

  function toggleOrganizeMenu(): void {
    deleteMenuOpen = false;
    toolsMenuOpen = false;
    organizeMenuOpen = !organizeMenuOpen;
  }

  function closeActionMenus(): void {
    deleteMenuOpen = false;
    toolsMenuOpen = false;
    organizeMenuOpen = false;
  }

  function runToolAction(action: () => void): void {
    toolsMenuOpen = false;
    action();
  }

  function runOrganizeAction(action: () => void): void {
    organizeMenuOpen = false;
    action();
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

  async function chooseDeleteAction(action: ModDeleteAction): Promise<void> {
    deleteMenuOpen = false;
    const ids = [...selection.ids];
    if (ids.length === 0) {
      toasts.push(t("mods.delete.no_selection"), "info", 2000);
      return;
    }
    const steamCount = countSteamMods(ids);
    if (isSteamDeleteAction(action)) {
      // Steam 客户端已启动但状态缓存尚未就绪时，先兜底刷新一次（server 会自动探测 Steamworks）。
      if (!(await steamStatus.refreshIfNeeded())) {
        toasts.push(t(steamStatus.subscriptionHint), "error", 2600);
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
    if (!deleteMenuOpen && !toolsMenuOpen && !organizeMenuOpen) return;
    if (!(event.target instanceof Node)) return;
    if (
      deleteMenuWrap?.contains(event.target) ||
      toolsMenuWrap?.contains(event.target) ||
      organizeMenuWrap?.contains(event.target)
    ) {
      return;
    }
    closeActionMenus();
  }

  function isEditingTarget(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    return (
      target instanceof HTMLInputElement ||
      target instanceof HTMLTextAreaElement ||
      target instanceof HTMLSelectElement ||
      target.isContentEditable
    );
  }

  function onWindowKeydown(event: KeyboardEvent): void {
    if (event.defaultPrevented) return;
    // 撤销 / 重做：Ctrl/Cmd+Z、Ctrl/Cmd+Shift+Z、Ctrl+Y；焦点在输入控件里时不拦截（ADR 0032 D6）。
    const modifier = event.ctrlKey || event.metaKey;
    if (modifier && !isEditingTarget(event.target) && !settings.readOnly && !busy) {
      const key = event.key.toLowerCase();
      if (key === "z" && !event.shiftKey) {
        event.preventDefault();
        void mods.undo();
        return;
      }
      if ((key === "z" && event.shiftKey) || (key === "y" && !event.shiftKey)) {
        event.preventDefault();
        void mods.redo();
        return;
      }
    }
    if (event.key !== "Escape") return;
    if (deleteMenuOpen || toolsMenuOpen || organizeMenuOpen) closeActionMenus();
    else if (pendingDelete) pendingDelete = null;
    else if (confirmClear) confirmClear = false;
    else if (ioMode) ioMode = null;
    else if (rentryOpen) rentryOpen = false;
    else if (workshopUpdatesOpen) workshopUpdatesOpen = false;
    else if (steamBrowserOpen) steamBrowserOpen = false;
    else if (textureConvertIds) textureConvertIds = null;
    else if (gitUpdateOpen) gitUpdateOpen = false;
    else if (githubModsOpen) githubModsOpen = false;
    else if (zipInstallOpen) zipInstallOpen = false;
    else if (bisectOpen) bisectOpen = false;
    else if (checkOpen) checkOpen = false;
    else if (historyOpen) historyOpen = false;
    else if (savesOpen) savesOpen = false;
    else if (groupsOpen) groupsOpen = false;
    else if (tagsOpen) tagsOpen = false;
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
        title={t("action.undo")}
        aria-label={t("action.undo")}
        disabled={!mods.canUndo || settings.readOnly || busy}
        onclick={() => void mods.undo()}
      >
        <Icon name="undo" size={15} />
      </button>
      <button
        class="btn ghost"
        title={t("action.redo")}
        aria-label={t("action.redo")}
        disabled={!mods.canRedo || settings.readOnly || busy}
        onclick={() => void mods.redo()}
      >
        <Icon name="redo" size={15} />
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
        class="btn ghost"
        title={t("history.action")}
        aria-label={t("history.action")}
        onclick={() => (historyOpen = true)}
      >
        <Icon name="history" size={15} />
        <span class="label">{t("history.action")}</span>
      </button>
      <button
        class="btn ghost"
        title={t("saves.action")}
        aria-label={t("saves.action")}
        onclick={() => (savesOpen = true)}
      >
        <Icon name="bookmark" size={15} />
        <span class="label">{t("saves.action")}</span>
      </button>
      <div class="menu-wrap" bind:this={deleteMenuWrap}>
        <button
          class="btn ghost danger"
          title={deleteHint ?? t("mods.delete.action")}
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
          <div class="action-menu delete-menu" role="menu" aria-label={t("mods.delete.menu_aria")}>
            {#each DELETE_ACTIONS as action (action)}
              {#if action === "delete_unsubscribe"}
                <div class="action-menu-sep" role="separator"></div>
              {/if}
              <button
                class="action-menu-item"
                role="menuitem"
                onclick={() => void chooseDeleteAction(action)}
              >
                {t(deleteActionLabelKey(action))}
              </button>
            {/each}
          </div>
        {/if}
      </div>
      <div class="menu-wrap" bind:this={toolsMenuWrap}>
        <button
          class="btn ghost"
          title={t("mods.tools.action")}
          aria-label={t("mods.tools.action")}
          aria-haspopup="menu"
          aria-expanded={toolsMenuOpen}
          onclick={toggleToolsMenu}
        >
          <Icon name="wrench" size={15} />
          <span class="label">{t("mods.tools.action")}</span>
          <Icon name="chevron-down" size={12} />
        </button>
        {#if toolsMenuOpen}
          <div class="action-menu tools-menu" role="menu" aria-label={t("mods.tools.menu_aria")}>
            <div class="action-menu-heading">{t("mods.tools.section.list")}</div>
            <button
              class="action-menu-item"
              role="menuitem"
              onclick={() => runToolAction(() => (ioMode = "import"))}
            >
              <Icon name="download" size={14} />
              <span>{t("modio.menu.import")}</span>
            </button>
            <button
              class="action-menu-item"
              role="menuitem"
              onclick={() => runToolAction(() => (ioMode = "export"))}
            >
              <Icon name="upload" size={14} />
              <span>{t("modio.menu.export")}</span>
            </button>
            <button
              class="action-menu-item"
              role="menuitem"
              onclick={() => runToolAction(() => (rentryOpen = true))}
            >
              <Icon name="download" size={14} />
              <span>{t("rentry.action")}</span>
            </button>
            <div class="action-menu-sep" role="separator"></div>
            <div class="action-menu-heading">{t("mods.tools.section.organize")}</div>
            <button
              class="action-menu-item"
              role="menuitem"
              onclick={() => runToolAction(() => (groupsOpen = true))}
            >
              <Icon name="layers" size={14} />
              <span>{t("groups.dialog.title")}</span>
            </button>
            <button
              class="action-menu-item"
              role="menuitem"
              onclick={() => runToolAction(() => (tagsOpen = true))}
            >
              <Icon name="tag" size={14} />
              <span>{t("tags.dialog.title")}</span>
            </button>
            <div class="action-menu-sep" role="separator"></div>
            <div class="action-menu-heading">{t("mods.tools.section.tools")}</div>
            <button
              class="action-menu-item"
              role="menuitem"
              aria-label={t("mods.bisect.action")}
              onclick={() => runToolAction(() => (bisectOpen = true))}
            >
              <Icon name="search" size={14} />
              <span>{t("mods.bisect.action")}</span>
            </button>
            <button
              class="action-menu-item"
              role="menuitem"
              aria-label={t("mods.texture_convert.action")}
              title={textureConvertDisabled ? textureConvertHint : undefined}
              disabled={textureConvertDisabled}
              onclick={() => runToolAction(openTextureConvert)}
            >
              <Icon name="archive" size={14} />
              <span>{t("mods.texture_convert.action")}</span>
            </button>
            <button
              class="action-menu-item"
              role="menuitem"
              aria-label={t("mods.texture_manager.action")}
              onclick={() => runToolAction(() => (textureManagerOpen = true))}
            >
              <Icon name="layers" size={14} />
              <span>{t("mods.texture_manager.action")}</span>
            </button>
            <button
              class="action-menu-item"
              role="menuitem"
              onclick={() => runToolAction(() => (zipInstallOpen = true))}
            >
              <Icon name="upload" size={14} />
              <span>{t("mods.zip_install.action")}</span>
            </button>
            <button
              class="action-menu-item"
              role="menuitem"
              onclick={() => runToolAction(() => (gitUpdateOpen = true))}
            >
              <Icon name="layers" size={14} />
              <span>{t("mods.git_update.action")}</span>
            </button>
            <button
              class="action-menu-item"
              role="menuitem"
              onclick={() => runToolAction(() => (githubModsOpen = true))}
            >
              <Icon name="download" size={14} />
              <span>{t("mods.github_mods.action")}</span>
            </button>
            <button
              class="action-menu-item"
              role="menuitem"
              onclick={() => runToolAction(() => (workshopUpdatesOpen = true))}
            >
              <Icon name="refresh" size={14} />
              <span>{t("mods.workshop_updates.action")}</span>
            </button>
            <button
              class="action-menu-item"
              role="menuitem"
              onclick={() => runToolAction(() => (steamBrowserOpen = true))}
            >
              <Icon name="search" size={14} />
              <span>{t("mods.steam_browser.action")}</span>
            </button>
            <div class="action-menu-sep" role="separator"></div>
            <div class="action-menu-heading">{t("mods.tools.section.danger")}</div>
            <button
              class="action-menu-item danger"
              role="menuitem"
              disabled={settings.readOnly}
              onclick={() => runToolAction(() => (confirmClear = true))}
            >
              <Icon name="trash" size={14} />
              <span>{t("confirm.clear.confirm")}</span>
            </button>
          </div>
        {/if}
      </div>
      <div class="menu-wrap" bind:this={organizeMenuWrap}>
        <button
          class="btn ghost"
          title={t("mods.tools.section.organize")}
          aria-label={t("mods.tools.section.organize")}
          aria-haspopup="menu"
          aria-expanded={organizeMenuOpen}
          onclick={toggleOrganizeMenu}
        >
          <Icon name="layers" size={15} />
          <span class="label">{t("mods.tools.section.organize")}</span>
          <Icon name="chevron-down" size={12} />
        </button>
        {#if organizeMenuOpen}
          <div
            class="action-menu organize-menu"
            role="menu"
            aria-label={t("mods.tools.section.organize")}
          >
            <button
              class="action-menu-item"
              role="menuitem"
              onclick={() => runOrganizeAction(() => (groupsOpen = true))}
            >
              <Icon name="layers" size={14} />
              <span>{t("groups.dialog.title")}</span>
            </button>
            <button
              class="action-menu-item"
              role="menuitem"
              onclick={() => runOrganizeAction(() => (tagsOpen = true))}
            >
              <Icon name="tag" size={14} />
              <span>{t("tags.dialog.title")}</span>
            </button>
          </div>
        {/if}
      </div>
      <button
        class="btn ghost"
        class:active={mods.linkView}
        title={t("mods.link_view.hint")}
        aria-label={t("mods.link_view.action")}
        aria-pressed={mods.linkView}
        onclick={() => mods.toggleLinkView()}
      >
        <Icon name="link" size={15} />
        <span class="label">{t("mods.link_view.action")}</span>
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
          disabled={settings.readOnly || busy || !mods.dirty}
          onclick={onsave}
        >
          <Icon name="check" size={15} />
          <span class="label">{t("action.save_changes")}</span>
          <span class="dirty-dot" aria-hidden="true"></span>
        </button>
      {:else}
        <button
          class="btn primary"
          title={t("mods.save_disabled_hint")}
          aria-label={t("action.save")}
          disabled={settings.readOnly || busy || !mods.dirty}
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

  {#if bisectActive}
    <div class="bisect-banner" role="status">
      <Icon name="search" size={14} />
      <span>{t("bisect.banner")}</span>
      <button class="btn small" type="button" onclick={() => (bisectOpen = true)}>
        {t("bisect.reopen")}
      </button>
    </div>
  {/if}

  <FilterCard
    list={filtersList}
    expanded={filtersExpanded}
    ontoggle={() => (filtersExpanded = !filtersExpanded)}
    onlistchange={(list) => (filtersList = list)}
    onopengroups={() => (groupsOpen = true)}
    onopentags={() => (tagsOpen = true)}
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
          onopengroups={() => (groupsOpen = true)}
          onopentags={() => (tagsOpen = true)}
        />
        <ModList
          list="active"
          onopenfilters={openFilters}
          onrequestdetail={openDetail}
          onfocuslist={() => onfocuslist?.("active")}
          onopengroups={() => (groupsOpen = true)}
          onopentags={() => (tagsOpen = true)}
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

{#if historyOpen}
  <LoadOrderHistoryDialog onclose={() => (historyOpen = false)} />
{/if}

{#if savesOpen}
  <SavesDialog onclose={() => (savesOpen = false)} />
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

{#if textureManagerOpen}
  <TextureManagerDialog onclose={() => (textureManagerOpen = false)} />
{/if}

{#if bisectOpen}
  <BisectDialog
    onclose={() => (bisectOpen = false)}
    onstate={(active) => (bisectActive = active)}
  />
{/if}

{#if gitUpdateOpen}
  <GitUpdateDialog onclose={() => (gitUpdateOpen = false)} />
{/if}

{#if githubModsOpen}
  <GitHubModsDialog onclose={() => (githubModsOpen = false)} />
{/if}

{#if zipInstallOpen}
  <ZipInstallDialog onclose={() => (zipInstallOpen = false)} />
{/if}

{#if groupsOpen}
  <GroupsDialog onclose={() => (groupsOpen = false)} />
{/if}

{#if tagsOpen}
  <TagsDialog onclose={() => (tagsOpen = false)} />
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

  .bisect-banner {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
    border: 1px solid color-mix(in srgb, var(--accent) 40%, var(--border));
    border-radius: 8px;
    background: color-mix(in srgb, var(--accent) 10%, var(--elevated));
    color: var(--text);
    font-size: 12px;
    line-height: 1.5;
  }

  .bisect-banner :global(.icon) {
    flex: 0 0 auto;
    color: var(--accent);
  }

  .bisect-banner span {
    flex: 1 1 auto;
    min-width: 0;
  }

  .menu-wrap {
    position: relative;
  }

  .action-menu {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    z-index: 50;
    min-width: 200px;
    padding: 4px;
    display: flex;
    flex-direction: column;
    background: var(--elevated);
    border: 1px solid var(--border);
    border-radius: 8px;
    box-shadow: var(--shadow);
  }

  .delete-menu {
    min-width: 230px;
  }

  .action-menu-heading {
    padding: 4px 10px 2px;
    color: var(--faint);
    font-size: 10.5px;
    font-weight: 600;
  }

  .action-menu-item {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 30px;
    padding: 0 10px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--text);
    font-size: 12px;
    text-align: left;
    cursor: pointer;
    white-space: nowrap;
  }

  .action-menu-item :global(.icon) {
    flex: 0 0 auto;
    color: var(--muted);
  }

  .action-menu-item:hover:not(:disabled),
  .action-menu-item:focus-visible:not(:disabled) {
    background: var(--accent-soft);
    color: var(--accent);
    outline: none;
  }

  .action-menu-item:hover:not(:disabled) :global(.icon),
  .action-menu-item:focus-visible:not(:disabled) :global(.icon) {
    color: var(--accent);
  }

  .action-menu-item:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .action-menu-item.danger {
    color: var(--danger);
  }

  .action-menu-item.danger :global(.icon) {
    color: var(--danger);
  }

  .action-menu-item.danger:hover:not(:disabled),
  .action-menu-item.danger:focus-visible:not(:disabled) {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .action-menu-item.danger:hover:not(:disabled) :global(.icon),
  .action-menu-item.danger:focus-visible:not(:disabled) :global(.icon) {
    color: var(--danger);
  }

  .action-menu-sep {
    height: 1px;
    margin: 4px 2px;
    background: var(--border);
  }
</style>