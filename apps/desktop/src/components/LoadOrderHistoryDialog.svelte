<script lang="ts">
  import { onDestroy, onMount } from "svelte";

  import ConfirmDialog from "./ConfirmDialog.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { formatUnix } from "$lib/format";
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { status } from "$lib/stores/status.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { ConfigBackup, Task } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  let items = $state<ConfigBackup[]>([]);
  let loading = $state(true);
  let loadError = $state<string | null>(null);
  let restoringId = $state<string | null>(null);
  let restoreError = $state<string | null>(null);
  let confirming = $state<ConfigBackup | null>(null);
  let alive = true;
  onDestroy(() => {
    alive = false;
  });

  function delay(ms: number): Promise<void> {
    return new Promise((resolve) => setTimeout(resolve, ms));
  }

  async function load(): Promise<void> {
    loading = true;
    loadError = null;
    try {
      const result = await getApi().listConfigBackups();
      if (!alive) return;
      items = result.items;
    } catch (error) {
      if (!alive) return;
      loadError = errorMessage(error);
    } finally {
      if (alive) loading = false;
    }
  }

  onMount(() => {
    void load();
  });

  async function waitForTask(id: string): Promise<Task | null> {
    while (alive) {
      try {
        const { items: taskItems } = await getApi().listTasks();
        const found = taskItems.find((item) => item.id === id);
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

  async function restore(item: ConfigBackup): Promise<void> {
    confirming = null;
    restoringId = item.id;
    restoreError = null;
    try {
      const ref = await getApi().restoreConfigBackup(item.id);
      const finished = await waitForTask(ref.task_id);
      if (!alive) return;
      if (finished?.status === "succeeded") {
        status.set(t("history.restore_done"), "success", 4000);
        toasts.push(t("history.restore_done"), "success");
        await Promise.all([mods.refreshAll(), app.refreshBootstrap(), load()]);
      } else {
        restoreError = finished?.message ?? t("history.restore_error_generic");
        toasts.push(t("history.restore_error", { message: restoreError }), "error");
      }
    } catch (error) {
      if (!alive) return;
      restoreError = errorMessage(error);
      toasts.push(t("history.restore_error", { message: restoreError }), "error");
    } finally {
      if (alive) restoringId = null;
    }
  }
</script>

{#snippet footer()}
  <button
    class="btn ghost"
    type="button"
    onclick={() => void load()}
    disabled={loading || restoringId !== null}
  >
    <Icon name="refresh" size={14} />
    {t("history.refresh")}
  </button>
  <button class="btn ghost" type="button" onclick={onclose}>{t("action.close")}</button>
{/snippet}

<Modal
  title={t("history.title")}
  description={t("history.subtitle")}
  width="620px"
  onclose={onclose}
  footer={footer}
>
  {#if settings.readOnly}
    <p class="dlg-notice warning">
      <Icon name="info" size={14} />
      <span>{t("history.read_only")}</span>
    </p>
  {/if}

  {#if restoreError}
    <p class="dlg-error" role="alert">
      <Icon name="error" size={14} />
      <span>{t("history.restore_error", { message: restoreError })}</span>
    </p>
  {/if}

  {#if loading}
    <p class="dlg-hint">{t("history.loading")}</p>
  {:else if loadError}
    <p class="dlg-error" role="alert">
      <Icon name="error" size={14} />
      <span>{t("history.load_error", { message: loadError })}</span>
    </p>
  {:else if items.length === 0}
    <div class="history-empty">
      <span class="history-empty-icon"><Icon name="history" size={18} /></span>
      <p class="history-empty-title">{t("history.empty_title")}</p>
      <p class="dlg-hint">{t("history.empty_body")}</p>
    </div>
  {:else}
    <ul class="history-list">
      {#each items as item (item.id)}
        <li class="history-row">
          <div class="history-meta">
            <span class="history-time">{formatUnix(item.created_at)}</span>
            <span class="history-count">{t("history.mod_count", { count: item.mod_count })}</span>
          </div>
          <button
            class="btn sm"
            type="button"
            disabled={restoringId !== null || settings.readOnly}
            onclick={() => (confirming = item)}
          >
            <Icon name="undo" size={13} />
            {restoringId === item.id ? t("history.restoring") : t("history.restore")}
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</Modal>

{#if confirming}
  <ConfirmDialog
    title={t("history.restore_confirm_title")}
    message={t("history.restore_confirm_body", {
      time: formatUnix(confirming.created_at),
      count: confirming.mod_count,
    })}
    confirmLabel={t("history.restore_confirm_action")}
    onconfirm={() => {
      const target = confirming;
      if (target) void restore(target);
    }}
    oncancel={() => (confirming = null)}
  />
{/if}

<style>
  .history-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-height: 340px;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }

  .history-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: 9px;
    background: var(--panel);
  }

  .history-meta {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }

  .history-time {
    color: var(--text);
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
  }

  .history-count {
    color: var(--muted);
    font-size: 11.5px;
  }

  .history-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 26px 16px;
    text-align: center;
  }

  .history-empty-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 38px;
    height: 38px;
    border-radius: 10px;
    background: var(--accent-soft);
    color: var(--accent);
  }

  .history-empty-title {
    margin: 0;
    color: var(--text);
    font-size: 13px;
    font-weight: 600;
  }

  .history-empty .dlg-hint {
    max-width: 360px;
    margin: 0;
  }
</style>