<script lang="ts">
  import ConfirmDialog from "../ConfirmDialog.svelte";
  import DetailPanel from "../DetailPanel.svelte";
  import Sidebar from "../Sidebar.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import ModList from "$lib/list/ModList.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { selection } from "$lib/stores/selection.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import type { ListId } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  interface Props {
    onsort: () => void;
    onsave: () => void;
    onrestore: () => void;
  }

  let { onsort, onsave, onrestore }: Props = $props();

  let sidebarList = $state<ListId>("inactive");
  let sidebarOpen = $state(false);
  let detailOpen = $state(false);
  let confirmClear = $state(false);

  const busy = $derived(tasks.running.length > 0);
  const counts = $derived(app.bootstrap?.counts ?? null);

  $effect(() => {
    if (mods.selectedId) detailOpen = true;
  });

  function openFilters(list: ListId): void {
    sidebarList = list;
    sidebarOpen = true;
  }

  function closeDetail(): void {
    detailOpen = false;
    void mods.select(null);
  }

  function onWindowKeydown(event: KeyboardEvent): void {
    if (event.defaultPrevented || event.key !== "Escape") return;
    if (confirmClear) confirmClear = false;
    else if (detailOpen) closeDetail();
  }
</script>

<svelte:window onkeydown={onWindowKeydown} />

<div class="page page-mods">
  <div class="page-header">
    <div class="page-heading">
      <h1 class="page-title">{t("mods.title")}</h1>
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
    </div>

    <div class="page-actions">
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
        <Icon name="chevron-left" size={15} />
        <span class="label">{t("action.restore")}</span>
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
    </div>
  </div>

  <div class="workspace-card">
    <div class="workspace">
      <div class="lists">
        <ModList list="active" onopenfilters={openFilters} />
        <ModList list="inactive" onopenfilters={openFilters} />
      </div>

      <DetailPanel open={detailOpen} onclose={closeDetail} />

      <Sidebar
        list={sidebarList}
        open={sidebarOpen}
        onlistchange={(list) => (sidebarList = list)}
        onclose={() => (sidebarOpen = false)}
      />
    </div>
  </div>
</div>

{#if confirmClear}
  <ConfirmDialog
    title={t("confirm.clear.title")}
    message={t("confirm.clear.body")}
    confirmLabel={t("confirm.clear.confirm")}
    danger
    onconfirm={() => {
      confirmClear = false;
      void mods.clearActive();
    }}
    oncancel={() => (confirmClear = false)}
  />
{/if}