<script lang="ts">
  import { onDestroy, onMount } from "svelte";

  import ConfirmDialog from "../ConfirmDialog.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import {
    gitCheckStatusLabelKey,
    gitUpdateOutcomeLabelKey,
    gitUpdateOutcomeTone,
    sortGitCheckItems,
    summarizeGitUpdate,
    updatableIds,
  } from "$lib/gitUpdate";
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type {
    GitCheckDetail,
    GitCheckItem,
    GitUpdateDetail,
    GitUpdateItem,
    ListId,
    ModQuery,
    ModSummary,
    Task,
  } from "$lib/types";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  let alive = true;
  let gitMods = $state<ModSummary[]>([]);
  let checks = $state<GitCheckItem[]>([]);
  let selectedIds = $state<string[]>([]);
  let results = $state<GitUpdateItem[]>([]);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let action = $state<"check" | "update" | null>(null);
  let pending = $state<{ ids: string[] } | null>(null);

  const readonly = $derived(settings.readOnly);
  const busy = $derived(action !== null);
  const sortedChecks = $derived(sortGitCheckItems(checks));
  const selectableIds = $derived(updatableIds(checks));
  const resultSummary = $derived(summarizeGitUpdate(results));
  const selectedCount = $derived(selectedIds.length);
  const checked = $derived(checks.length > 0);

  const checkDisabled = $derived(loading || busy || readonly || gitMods.length === 0);
  const updateDisabled = $derived(busy || readonly || selectedIds.length === 0);

  const checkTitle = $derived(
    readonly
      ? t("git.update.readonly")
      : gitMods.length === 0
        ? t("git.update.no_mods")
        : t("git.update.check.action"),
  );
  const updateTitle = $derived(
    readonly
      ? t("git.update.readonly")
      : selectedIds.length === 0
        ? t("git.update.update.no_selection")
        : t("git.update.update.action"),
  );

  function gitQuery(list: ListId): ModQuery {
    return {
      list,
      query: "",
      field: "name",
      sources: ["git"],
      type: "all",
      tags: [],
      tag_mode: "any",
      include_no_tags: false,
      todds: "all",
      group: null,
      sort: null,
      desc: false,
      offset: 0,
      limit: 5000,
    };
  }

  async function loadGitMods(showLoading = true): Promise<void> {
    if (showLoading) loading = true;
    try {
      const [active, inactive] = await Promise.all([
        getApi().listMods(gitQuery("active")),
        getApi().listMods(gitQuery("inactive")),
      ]);
      if (!alive) return;
      const seen = new Set<string>();
      const combined: ModSummary[] = [];
      for (const item of [...active.items, ...inactive.items]) {
        if (item.source !== "git" || seen.has(item.id)) continue;
        seen.add(item.id);
        combined.push(item);
      }
      combined.sort((a, b) => a.name.localeCompare(b.name));
      gitMods = combined;
    } catch (cause) {
      if (!alive) return;
      error = errorMessage(cause);
    } finally {
      if (showLoading && alive) loading = false;
    }
  }

  function delay(ms: number): Promise<void> {
    return new Promise((resolve) => setTimeout(resolve, ms));
  }

  async function waitForTask(id: string): Promise<Task | null> {
    while (alive) {
      try {
        const { items } = await getApi().listTasks();
        const found = items.find((item) => item.id === id);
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

  function toggle(id: string): void {
    if (busy) return;
    selectedIds = selectedIds.includes(id)
      ? selectedIds.filter((value) => value !== id)
      : [...selectedIds, id];
  }

  function selectAllUpdatable(): void {
    if (busy) return;
    selectedIds = [...selectableIds];
  }

  async function runCheck(): Promise<void> {
    if (checkDisabled) return;
    action = "check";
    error = null;
    results = [];
    try {
      const ref = await getApi().checkGitMods();
      await tasks.load();
      const task = await waitForTask(ref.task_id);
      if (!alive) return;
      if (!task) {
        error = t("git.update.task_missing");
        return;
      }
      if (task.status === "cancelled") {
        toasts.push(task.message || t("git.update.cancelled"), "info");
        return;
      }
      if (task.status === "failed") {
        error = task.message || t("git.update.check.failed");
        return;
      }
      const detail = (task.detail ?? null) as GitCheckDetail | null;
      if (detail && Array.isArray(detail.items)) {
        checks = detail.items;
        selectedIds = updatableIds(detail.items);
      } else {
        checks = [];
        selectedIds = [];
      }
    } catch (cause) {
      if (!alive) return;
      error = errorMessage(cause);
    } finally {
      if (alive) action = null;
    }
  }

  function requestUpdate(): void {
    if (updateDisabled) return;
    pending = { ids: [...selectedIds] };
  }

  async function confirmUpdate(): Promise<void> {
    const request = pending;
    pending = null;
    if (!request) return;
    await runUpdate(request.ids);
  }

  async function runUpdate(ids: string[]): Promise<void> {
    if (ids.length === 0) return;
    action = "update";
    error = null;
    results = [];
    try {
      const ref = await getApi().updateGitMods(ids);
      await tasks.load();
      const task = await waitForTask(ref.task_id);
      if (!alive) return;
      if (!task) {
        error = t("git.update.task_missing");
        return;
      }
      if (task.status === "cancelled") {
        toasts.push(task.message || t("git.update.cancelled"), "info");
        return;
      }
      const detail = (task.detail ?? null) as GitUpdateDetail | null;
      if (detail && Array.isArray(detail.items)) {
        results = detail.items;
      }
      if (task.status === "failed") {
        error = task.message || t("git.update.failed");
        toasts.push(error, "error");
      } else {
        const summary = detail ? summarizeGitUpdate(detail.items) : null;
        if (summary && summary.updated > 0) {
          toasts.push(t("git.update.done", { count: summary.updated }), "success");
        } else {
          toasts.push(t("git.update.nothing"), "info");
        }
      }
      checks = [];
      selectedIds = [];
      await Promise.all([mods.refreshAll(), app.refreshBootstrap()]);
      await loadGitMods(false);
    } catch (cause) {
      if (!alive) return;
      error = errorMessage(cause);
      toasts.push(error, "error");
    } finally {
      if (alive) action = null;
    }
  }

  onMount(() => {
    void loadGitMods();
  });

  onDestroy(() => {
    alive = false;
  });
</script>

{#snippet footer()}
  <span class="foot-count">
    {t("git.update.selected_count", { count: selectedCount })}
  </span>
  <button class="btn ghost" type="button" onclick={onclose}>{t("action.close")}</button>
{/snippet}

<Modal
  title={t("git.update.title")}
  description={t("git.update.description")}
  onclose={onclose}
  width="760px"
  footer={footer}
>
  <div class="toolbar">
    <button
      class="btn ghost"
      type="button"
      title={checkTitle}
      disabled={checkDisabled}
      onclick={() => void runCheck()}
    >
      {t("git.update.check.action")}
    </button>
    {#if selectableIds.length > 0}
      <button
        class="btn ghost small"
        type="button"
        disabled={busy}
        onclick={selectAllUpdatable}
      >
        {t("git.update.select_all", { count: selectableIds.length })}
      </button>
    {/if}
    <button
      class="btn"
      type="button"
      title={updateTitle}
      disabled={updateDisabled}
      onclick={requestUpdate}
    >
      {t("git.update.update.action")}
    </button>
    {#if busy}
      <span class="processing">{t("git.update.processing")}</span>
    {/if}
  </div>

  {#if readonly || gitMods.length === 0}
    <div class="hints">
      {#if readonly}
        <p class="field-hint">{t("git.update.readonly")}</p>
      {/if}
      {#if !loading && gitMods.length === 0}
        <p class="field-hint">{t("git.update.no_mods")}</p>
      {/if}
    </div>
  {/if}

  {#if error}
    <p class="error-banner" role="alert">{error}</p>
  {/if}

  {#if loading}
    <p class="field-hint loading">{t("git.update.loading")}</p>
  {:else if checked}
    <ul class="check-list">
      {#each sortedChecks as item (item.id)}
        {@const state = item.status}
        <li class="check-row" class:selected={selectedIds.includes(item.id)}>
          <label class="row-main">
            <input
              type="checkbox"
              checked={selectedIds.includes(item.id)}
              disabled={busy || state !== "update_available"}
              onchange={() => toggle(item.id)}
            />
            <span class="mod-name">{item.name}</span>
          </label>
          <span class="tone {state === "update_available" ? "warning" : state === "error" ? "danger" : "muted"}">
            {t(gitCheckStatusLabelKey(state))}
            {#if state === "update_available" && item.behind}
              · {t("git.update.behind", { count: item.behind })}
            {/if}
          </span>
          {#if item.message}
            <span class="row-message">{item.message}</span>
          {/if}
        </li>
      {/each}
    </ul>
  {:else if gitMods.length > 0}
    <ul class="check-list">
      {#each gitMods as mod (mod.id)}
        <li class="check-row">
          <label class="row-main">
            <input type="checkbox" disabled checked={false} />
            <span class="mod-name">{mod.name}</span>
          </label>
          <span class="tone muted">{t("git.update.status.unchecked")}</span>
        </li>
      {/each}
    </ul>
  {/if}

  {#if results.length > 0}
    <section class="results">
      <div class="results-head">
        <h3>{t("git.update.results.title")}</h3>
        <span class="result-count">
          {t("git.update.results.summary", {
            updated: resultSummary.updated,
            failed: resultSummary.dirty + resultSummary.diverged + resultSummary.error,
          })}
        </span>
      </div>
      <ul class="check-list">
        {#each results as item (item.id)}
          <li class="check-row result-row">
            <span class="mod-name">{item.name}</span>
            <span class="tone {gitUpdateOutcomeTone(item.outcome)}">
              {t(gitUpdateOutcomeLabelKey(item.outcome))}
            </span>
            {#if item.from && item.to}
              <span class="hash">{item.from} → {item.to}</span>
            {/if}
            {#if item.message}
              <span class="row-message">{item.message}</span>
            {/if}
          </li>
        {/each}
      </ul>
    </section>
  {/if}
</Modal>

{#if pending}
  <ConfirmDialog
    title={t("git.update.confirm_title")}
    message={t("git.update.confirm_body", { count: pending.ids.length })}
    confirmLabel={t("git.update.confirm_action")}
    onconfirm={() => void confirmUpdate()}
    oncancel={() => (pending = null)}
  />
{/if}

<style>
  .toolbar {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .btn.ghost {
    border: 1px solid var(--border);
  }

  .btn.ghost:hover:not(:disabled) {
    border-color: var(--accent);
  }

  .btn.small {
    height: 24px;
    padding: 0 8px;
    font-size: 11px;
  }

  .processing {
    color: var(--muted);
    font-size: 11.5px;
  }

  .hints {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin-top: 8px;
  }

  .hints .field-hint {
    margin: 0;
  }

  .loading {
    margin-top: 12px;
  }

  .error-banner {
    margin: 8px 0 0;
    padding: 8px 10px;
    border: 1px solid var(--danger);
    border-radius: 6px;
    color: var(--danger);
    font-size: 12px;
    line-height: 1.5;
  }

  .check-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 12px 0 0;
    padding: 0;
    list-style: none;
  }

  .check-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    padding: 7px 9px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    font-size: 12px;
  }

  .check-row.selected {
    border-color: var(--accent);
  }

  .row-main {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    color: var(--text);
    cursor: pointer;
  }

  .mod-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .tone {
    padding: 1px 7px;
    border-radius: 999px;
    font-size: 10.5px;
    line-height: 1.6;
  }

  .tone.success {
    background: var(--ok-soft);
    color: var(--ok);
  }

  .tone.warning {
    background: var(--warning-soft);
    color: var(--warning);
  }

  .tone.danger {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .tone.muted {
    background: var(--bg);
    color: var(--muted);
  }

  .row-message,
  .hash {
    color: var(--muted);
    font-size: 11px;
  }

  .hash {
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  }

  .results {
    margin-top: 14px;
    padding-top: 12px;
    border-top: 1px solid var(--border);
  }

  .results-head {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .results-head h3 {
    margin: 0;
    color: var(--text);
    font-size: 12.5px;
    font-weight: 600;
  }

  .result-count {
    color: var(--muted);
    font-size: 11px;
  }

  .foot-count {
    margin-right: auto;
    color: var(--muted);
    font-size: 11.5px;
  }
</style>