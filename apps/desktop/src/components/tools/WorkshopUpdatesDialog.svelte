<script lang="ts">
  import { onDestroy, onMount } from "svelte";

  import ConfirmDialog from "../ConfirmDialog.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { formatUnix } from "$lib/format";
  import { t } from "$lib/i18n/index.svelte";
  import {
    deleteConfirmKey,
    deleteMessageKey,
    deleteTitleKey,
    runModDelete,
  } from "$lib/modDelete";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { steamStatus } from "$lib/stores/steam.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { Task, WorkshopUpdateItem } from "$lib/types";
  import Modal from "$lib/ui/Modal.svelte";
  import {
    groupWorkshopUpdates,
    pfidsForSource,
    pruneSelection,
    workshopSourceLabelKey,
    workshopStateLabelKey,
  } from "$lib/workshopUpdates";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  type PendingAction = {
    action: "download" | "resubscribe" | "delete";
    ids: string[];
    pfids: string[];
    count: number;
    titleKey: string;
    bodyKey: string;
    confirmKey: string;
    danger: boolean;
  };

  let alive = true;
  let items = $state<WorkshopUpdateItem[]>([]);
  let selectedIds = $state<string[]>([]);
  let loading = $state(false);
  let loaded = $state(false);
  let error = $state<string | null>(null);
  let action = $state<"check" | "download" | "resubscribe" | "delete" | null>(null);
  let pending = $state<PendingAction | null>(null);

  const readonly = $derived(settings.readOnly);
  const busy = $derived(action !== null);
  const groups = $derived(groupWorkshopUpdates(items));
  const selectedCount = $derived(selectedIds.length);
  const allSelected = $derived(
    items.length > 0 && items.every((item) => selectedIds.includes(item.id)),
  );
  const canCheck = $derived(Boolean(steamStatus.data?.metadata));
  const canDownload = $derived(Boolean(steamStatus.data?.download));
  const canSubscribe = $derived(steamStatus.canSubscribe);
  const steamcmdPfids = $derived(pfidsForSource(items, selectedIds, "steamcmd"));
  const workshopPfids = $derived(pfidsForSource(items, selectedIds, "workshop"));

  const checkDisabled = $derived(loading || busy || !canCheck);
  const downloadDisabled = $derived(
    busy || readonly || !canDownload || steamcmdPfids.length === 0,
  );
  const resubscribeDisabled = $derived(
    busy || readonly || !canSubscribe || workshopPfids.length === 0,
  );
  const deleteDisabled = $derived(busy || readonly || selectedIds.length === 0);

  const downloadTitle = $derived(
    readonly
      ? t("workshop.updates.readonly")
      : !canDownload
        ? t("workshop.updates.download.unavailable")
        : steamcmdPfids.length === 0
          ? t("workshop.updates.download.no_selection")
          : t("workshop.updates.download.action"),
  );
  const resubscribeTitle = $derived(
    readonly
      ? t("workshop.updates.readonly")
      : !canSubscribe
        ? t("workshop.updates.resubscribe.unavailable")
        : workshopPfids.length === 0
          ? t("workshop.updates.resubscribe.no_selection")
          : t("workshop.updates.resubscribe.action"),
  );
  const deleteTitle = $derived(
    readonly
      ? t("workshop.updates.readonly")
      : selectedIds.length === 0
        ? t("workshop.updates.delete.no_selection")
        : t("mods.delete.action"),
  );

  function delay(ms: number): Promise<void> {
    return new Promise((resolve) => setTimeout(resolve, ms));
  }

  async function load(showLoading = true): Promise<void> {
    if (showLoading) loading = true;
    error = null;
    try {
      const response = await getApi().getWorkshopUpdates();
      if (!alive) return;
      items = response.items;
      selectedIds = pruneSelection(response.items, selectedIds);
    } catch (cause) {
      if (!alive) return;
      error = errorMessage(cause);
      items = [];
      selectedIds = [];
    } finally {
      if (showLoading && alive) loading = false;
      if (alive) loaded = true;
    }
  }

  async function waitForTask(id: string): Promise<Task | null> {
    while (alive) {
      try {
        const { items: list } = await getApi().listTasks();
        const found = list.find((item) => item.id === id);
        if (found) {
          tasks.upsert(found);
          if (found.status !== "queued" && found.status !== "running") return found;
        } else {
          return null;
        }
      } catch {
        return null;
      }
      await delay(400);
    }
    return null;
  }

  async function refreshAfterChange(): Promise<void> {
    await Promise.all([mods.refreshAll(), load(false)]);
    await app.refreshBootstrap();
  }

  function toggleItem(id: string, checked: boolean): void {
    if (checked) {
      if (!selectedIds.includes(id)) selectedIds = [...selectedIds, id];
    } else {
      selectedIds = selectedIds.filter((value) => value !== id);
    }
  }

  function toggleAll(): void {
    selectedIds = allSelected ? [] : items.map((item) => item.id);
  }

  function requestDownload(): void {
    if (downloadDisabled || steamcmdPfids.length === 0) return;
    pending = {
      action: "download",
      ids: [],
      pfids: steamcmdPfids,
      count: steamcmdPfids.length,
      titleKey: "workshop.updates.download.confirm_title",
      bodyKey: "workshop.updates.download.confirm_body",
      confirmKey: "workshop.updates.download.confirm",
      danger: false,
    };
  }

  function requestResubscribe(): void {
    if (resubscribeDisabled || workshopPfids.length === 0) return;
    pending = {
      action: "resubscribe",
      ids: [],
      pfids: workshopPfids,
      count: workshopPfids.length,
      titleKey: "workshop.updates.resubscribe.confirm_title",
      bodyKey: "workshop.updates.resubscribe.confirm_body",
      confirmKey: "workshop.updates.resubscribe.confirm",
      danger: false,
    };
  }

  function requestDelete(): void {
    if (deleteDisabled || selectedIds.length === 0) return;
    pending = {
      action: "delete",
      ids: [...selectedIds],
      pfids: [],
      count: selectedIds.length,
      titleKey: deleteTitleKey("delete"),
      bodyKey: deleteMessageKey("delete"),
      confirmKey: deleteConfirmKey("delete"),
      danger: true,
    };
  }

  async function runCheck(): Promise<void> {
    if (checkDisabled) return;
    error = null;
    action = "check";
    try {
      const ref = await getApi().checkWorkshopUpdates();
      await tasks.load();
      toasts.push(t("integrations.steam.update_check.queued"), "info");
      const task = await waitForTask(ref.task_id);
      if (!alive) return;
      if (task?.status === "failed") {
        const message = t("workshop.updates.action_failed", { message: task.message });
        error = message;
        toasts.push(message, "error");
      } else if (task?.status === "cancelled") {
        toasts.push(task.message || t("workshop.updates.processing"), "info");
      }
      await Promise.all([mods.refreshAll(), load(false)]);
    } catch (cause) {
      const message = errorMessage(cause);
      error = message;
      toasts.push(message, "error");
    } finally {
      if (alive) action = null;
    }
  }

  async function runAction(request: PendingAction): Promise<void> {
    error = null;
    action = request.action;
    try {
      if (request.action === "delete") {
        const ok = await runModDelete("delete", request.ids);
        if (ok) await load(false);
        return;
      }
      if (request.action === "download") {
        const ref = await getApi().downloadSteam(request.pfids);
        await tasks.load();
        const task = await waitForTask(ref.task_id);
        if (!alive) return;
        if (task?.status === "failed") {
          const message = t("workshop.updates.action_failed", { message: task.message });
          error = message;
          toasts.push(message, "error");
        } else if (task?.status === "cancelled") {
          toasts.push(task.message || t("workshop.updates.processing"), "info");
        } else {
          toasts.push(t("workshop.updates.download.done", { count: request.count }), "success");
        }
        await refreshAfterChange();
        return;
      }
      const ref = await getApi().steamSubscription("resubscribe", request.pfids);
      await tasks.load();
      const task = await waitForTask(ref.task_id);
      if (!alive) return;
      if (task?.status === "failed") {
        const message = t("workshop.updates.action_failed", { message: task.message });
        error = message;
        toasts.push(message, "error");
      } else if (task?.status === "cancelled") {
        toasts.push(task.message || t("workshop.updates.processing"), "info");
      }
      await refreshAfterChange();
    } catch (cause) {
      const message = errorMessage(cause);
      error = message;
      toasts.push(message, "error");
    } finally {
      if (alive) action = null;
    }
  }

  async function confirmPending(): Promise<void> {
    const request = pending;
    pending = null;
    if (!request) return;
    await runAction(request);
  }

  onMount(() => {
    void steamStatus.load();
    void load();
  });

  onDestroy(() => {
    alive = false;
  });
</script>

{#snippet footer()}
  <span class="foot-selected">{t("workshop.updates.selected", { count: selectedCount })}</span>
  <button class="btn ghost" type="button" onclick={onclose}>{t("action.close")}</button>
{/snippet}

<Modal
  title={t("workshop.updates.title")}
  description={t("workshop.updates.description")}
  onclose={onclose}
  width="760px"
  footer={footer}
>
  <div class="workshop-toolbar">
    <button
      class="btn ghost"
      type="button"
      disabled={loading || busy}
      onclick={() => void load()}
    >
      {t("workshop.updates.refresh")}
    </button>
    <button
      class="btn"
      type="button"
      title={canCheck ? t("workshop.updates.check.action") : t("integrations.steam.update_check.no_key")}
      disabled={checkDisabled}
      onclick={() => void runCheck()}
    >
      {t("workshop.updates.check.action")}
    </button>
    <span class="toolbar-spacer"></span>
    {#if items.length > 0}
      <button class="btn ghost" type="button" disabled={busy} onclick={toggleAll}>
        {allSelected ? t("workshop.updates.clear_selection") : t("workshop.updates.select_all")}
      </button>
    {/if}
  </div>

  {#if readonly || !canCheck || !canDownload || !canSubscribe}
    <div class="hints">
      {#if readonly}
        <p class="field-hint">{t("workshop.updates.readonly")}</p>
      {/if}
      {#if !canCheck}
        <p class="field-hint">{t("integrations.steam.update_check.no_key")}</p>
      {/if}
      {#if !canDownload}
        <p class="field-hint">{t("workshop.updates.download.unavailable")}</p>
      {/if}
      {#if !canSubscribe}
        <p class="field-hint">{t("workshop.updates.resubscribe.unavailable")}</p>
      {/if}
    </div>
  {/if}

  {#if error}
    <p class="error-banner" role="alert">{error}</p>
  {/if}

  <div class="update-list">
    {#if loading && !loaded}
      <p class="state-text">{t("workshop.updates.loading")}</p>
    {:else if items.length === 0}
      <p class="state-text">{t("workshop.updates.empty")}</p>
    {:else}
      {#each groups as group (group.state)}
        <section class="update-group">
          <h3 class="group-title">
            <span class={`state-pill ${group.state}`}>
              {t(workshopStateLabelKey(group.state))}
            </span>
            <span class="group-count">{group.items.length}</span>
          </h3>
          {#each group.items as item (item.id)}
            <label class="update-row">
              <input
                type="checkbox"
                checked={selectedIds.includes(item.id)}
                disabled={busy}
                onchange={(event) =>
                  toggleItem(item.id, (event.currentTarget as HTMLInputElement).checked)}
              />
              <span class="row-main">
                <span class="row-name">{item.name}</span>
                <span class="row-meta">
                  {t("workshop.updates.item_meta", {
                    pfid: item.published_file_id,
                    source: t(workshopSourceLabelKey(item.source)),
                    internal: formatUnix(item.internal_time),
                    external: formatUnix(item.external_time),
                  })}
                </span>
              </span>
            </label>
          {/each}
        </section>
      {/each}
    {/if}
  </div>

  <div class="action-bar">
    <button
      class="btn ghost"
      type="button"
      title={downloadTitle}
      disabled={downloadDisabled}
      onclick={requestDownload}
    >
      {t("workshop.updates.download.action")}
    </button>
    <button
      class="btn ghost"
      type="button"
      title={resubscribeTitle}
      disabled={resubscribeDisabled}
      onclick={requestResubscribe}
    >
      {t("workshop.updates.resubscribe.action")}
    </button>
    <button
      class="btn ghost danger"
      type="button"
      title={deleteTitle}
      disabled={deleteDisabled}
      onclick={requestDelete}
    >
      {t("workshop.updates.delete.action")}
    </button>
    {#if busy}
      <span class="processing">{t("workshop.updates.processing")}</span>
    {/if}
  </div>
</Modal>

{#if pending}
  <ConfirmDialog
    title={t(pending.titleKey)}
    message={t(pending.bodyKey, { count: pending.count, steamCount: 0 })}
    confirmLabel={t(pending.confirmKey)}
    danger={pending.danger}
    onconfirm={() => void confirmPending()}
    oncancel={() => (pending = null)}
  />
{/if}

<style>
  .workshop-toolbar,
  .action-bar {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .workshop-toolbar {
    margin-bottom: 10px;
  }

  .toolbar-spacer {
    flex: 1;
  }

  .hints {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin-bottom: 8px;
  }

  .hints .field-hint {
    margin: 0;
  }

  .error-banner {
    margin: 0 0 8px;
    padding: 8px 10px;
    border: 1px solid var(--danger);
    border-radius: 6px;
    color: var(--danger);
    font-size: 12px;
    line-height: 1.5;
  }

  .update-list {
    min-height: 120px;
    max-height: 46vh;
    overflow-y: auto;
    padding: 4px 2px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--bg);
  }

  .state-text {
    margin: 0;
    padding: 28px 12px;
    text-align: center;
    color: var(--muted);
    font-size: 12.5px;
  }

  .update-group + .update-group {
    margin-top: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--border);
  }

  .group-title {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 4px 8px 6px;
    font-size: 11.5px;
    font-weight: 600;
    color: var(--muted);
  }

  .group-count {
    font-weight: 500;
  }

  .state-pill {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 7px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    background: var(--accent-soft);
    color: var(--accent);
  }

  .state-pill.needs_download {
    background: color-mix(in srgb, var(--warning, #d97706) 14%, transparent);
    color: var(--warning, #d97706);
  }

  .state-pill.needs_check {
    background: var(--hover);
    color: var(--muted);
  }

  .update-row {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 8px 8px;
    border-radius: 6px;
    cursor: pointer;
  }

  .update-row:hover {
    background: var(--hover);
  }

  .update-row input[type="checkbox"] {
    margin-top: 2px;
    accent-color: var(--accent);
  }

  .row-main {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }

  .row-name {
    color: var(--text);
    font-size: 12.5px;
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .row-meta {
    color: var(--muted);
    font-size: 11px;
    line-height: 1.45;
    overflow-wrap: anywhere;
  }

  .action-bar {
    margin-top: 12px;
    padding-top: 10px;
    border-top: 1px solid var(--border);
  }

  .action-bar .btn.ghost {
    border: 1px solid var(--border);
  }

  .action-bar .btn.ghost:hover:not(:disabled) {
    border-color: var(--accent);
  }

  .action-bar .btn.ghost.danger:hover:not(:disabled) {
    border-color: var(--danger);
  }

  .processing {
    margin-left: auto;
    color: var(--muted);
    font-size: 11.5px;
  }

  .foot-selected {
    margin-right: auto;
    color: var(--muted);
    font-size: 11.5px;
  }
</style>