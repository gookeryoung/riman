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
  import type { ConfigBackup, ConfigBackupDiff, Task } from "$lib/types";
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
  let expandedId = $state<string | null>(null);
  let diffs = $state<Record<string, ConfigBackupDiff>>({});
  let diffErrors = $state<Record<string, string>>({});
  let diffLoadingId = $state<string | null>(null);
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
    expandedId = null;
    diffs = {};
    diffErrors = {};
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

  async function toggleDiff(item: ConfigBackup): Promise<void> {
    if (expandedId === item.id) {
      expandedId = null;
      return;
    }
    expandedId = item.id;
    if (diffs[item.id] || diffLoadingId === item.id) return;
    const nextErrors = { ...diffErrors };
    delete nextErrors[item.id];
    diffErrors = nextErrors;
    diffLoadingId = item.id;
    try {
      const diff = await getApi().getConfigBackupDiff(item.id);
      if (!alive) return;
      diffs = { ...diffs, [item.id]: diff };
    } catch (error) {
      if (!alive) return;
      diffErrors = { ...diffErrors, [item.id]: errorMessage(error) };
    } finally {
      if (alive && diffLoadingId === item.id) diffLoadingId = null;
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
          <div class="history-row-main">
            <div class="history-meta">
              <span class="history-time">{formatUnix(item.created_at)}</span>
              <span class="history-count">{t("history.mod_count", { count: item.mod_count })}</span>
            </div>
            <div class="history-actions">
              <button
                class="btn sm ghost"
                type="button"
                aria-expanded={expandedId === item.id}
                onclick={() => void toggleDiff(item)}
              >
                <Icon name={expandedId === item.id ? "chevron-up" : "chevron-down"} size={13} />
                {expandedId === item.id ? t("history.diff_hide") : t("history.diff")}
              </button>
              <button
                class="btn sm"
                type="button"
                disabled={restoringId !== null || settings.readOnly}
                onclick={() => (confirming = item)}
              >
                <Icon name="undo" size={13} />
                {restoringId === item.id ? t("history.restoring") : t("history.restore")}
              </button>
            </div>
          </div>
          {#if expandedId === item.id}
            <div class="history-diff">
              {#if diffLoadingId === item.id && !diffs[item.id]}
                <p class="dlg-hint">{t("history.diff_loading")}</p>
              {:else if diffErrors[item.id]}
                <p class="dlg-error" role="alert">
                  <Icon name="error" size={14} />
                  <span>{t("history.diff_error", { message: diffErrors[item.id] ?? "" })}</span>
                </p>
              {:else if diffs[item.id]}
                {@const diff = diffs[item.id]!}
                {#if diff.added_count === 0 && diff.removed_count === 0 && diff.moved_count === 0}
                  <p class="dlg-hint history-diff-same">{t("history.diff_same")}</p>
                {:else}
                  <p class="history-diff-summary">
                    {t("history.diff_summary", {
                      added: diff.added_count,
                      removed: diff.removed_count,
                      moved: diff.moved_count,
                    })}
                  </p>
                  {#if diff.added.length > 0}
                    <div class="history-diff-group">
                      <span class="history-diff-label">{t("history.diff_added")}</span>
                      <ul class="history-diff-names">
                        {#each diff.added as entry (`added-${entry.package_id}`)}
                          <li title={entry.package_id}>
                            {entry.name}
                            {#if !entry.installed}
                              <span class="history-diff-tag">{t("history.diff_not_installed")}</span>
                            {/if}
                          </li>
                        {/each}
                      </ul>
                      {#if diff.added_count > diff.added.length}
                        <p class="dlg-hint">
                          {t("history.diff_more", {
                            count: diff.added_count,
                            shown: diff.added.length,
                          })}
                        </p>
                      {/if}
                    </div>
                  {/if}
                  {#if diff.removed.length > 0}
                    <div class="history-diff-group">
                      <span class="history-diff-label">{t("history.diff_removed")}</span>
                      <ul class="history-diff-names">
                        {#each diff.removed as entry (`removed-${entry.package_id}`)}
                          <li title={entry.package_id}>{entry.name}</li>
                        {/each}
                      </ul>
                      {#if diff.removed_count > diff.removed.length}
                        <p class="dlg-hint">
                          {t("history.diff_more", {
                            count: diff.removed_count,
                            shown: diff.removed.length,
                          })}
                        </p>
                      {/if}
                    </div>
                  {/if}
                  {#if diff.moved.length > 0}
                    <div class="history-diff-group">
                      <span class="history-diff-label">{t("history.diff_moved")}</span>
                      <ul class="history-diff-names">
                        {#each diff.moved as entry (`moved-${entry.package_id}`)}
                          <li title={entry.package_id}>{entry.name}</li>
                        {/each}
                      </ul>
                      {#if diff.moved_count > diff.moved.length}
                        <p class="dlg-hint">
                          {t("history.diff_more", {
                            count: diff.moved_count,
                            shown: diff.moved.length,
                          })}
                        </p>
                      {/if}
                    </div>
                  {/if}
                {/if}
              {/if}
            </div>
          {/if}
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
    flex-direction: column;
    gap: 10px;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: 9px;
    background: var(--panel);
  }

  .history-row-main {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .history-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .history-diff {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 9px;
    border-top: 1px dashed var(--border);
  }

  .history-diff-summary {
    margin: 0;
    color: var(--text);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }

  .history-diff-same {
    margin: 0;
  }

  .history-diff-group {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .history-diff-label {
    color: var(--muted);
    font-size: 11px;
  }

  .history-diff-names {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .history-diff-names li {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    max-width: 100%;
    padding: 2px 7px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    color: var(--text);
    font-size: 11.5px;
    overflow-wrap: anywhere;
  }

  .history-diff-tag {
    color: var(--warning);
    font-size: 10.5px;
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