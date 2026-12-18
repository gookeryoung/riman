<script lang="ts">
  import { onMount } from "svelte";

  import ConfirmDialog from "../ConfirmDialog.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type {
    BisectAnswer,
    BisectModRef,
    BisectResultView,
    BisectSessionView,
    ModSummary,
  } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    onclose: () => void;
    onstate?: (active: boolean) => void;
  }

  let { onclose, onstate }: Props = $props();

  let loading = $state(true);
  let starting = $state(false);
  let answering = $state(false);
  let cancelling = $state(false);
  let loadError = $state<string | null>(null);
  let actionError = $state<string | null>(null);
  let session = $state<BisectSessionView | null>(null);
  let result = $state<BisectResultView | null>(null);
  let pendingCancel = $state(false);

  const readonly = $derived(settings.readOnly);
  const busy = $derived(tasks.running.length > 0);
  const operating = $derived(starting || answering || cancelling);
  const candidateCount = $derived(
    mods.active.items.filter((mod) => isCandidate(mod)).length,
  );

  function isOfficial(mod: ModSummary): boolean {
    return (
      mod.source === "expansion" ||
      mod.package_id.toLowerCase().startsWith("ludeon.rimworld")
    );
  }

  function isCandidate(mod: ModSummary): boolean {
    return mod.valid && !isOfficial(mod);
  }

  function updateActive(active: boolean): void {
    onstate?.(active);
  }

  async function reloadMods(): Promise<void> {
    await mods.refreshAll();
    mods.onChanged?.();
  }

  async function load(): Promise<void> {
    loading = true;
    loadError = null;
    try {
      const response = await getApi().getBisect();
      session = response.session;
      if (response.session) result = null;
      updateActive(response.active);
    } catch (cause) {
      loadError = errorMessage(cause);
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    void load();
  });

  async function start(): Promise<void> {
    if (starting || answering || cancelling) return;
    starting = true;
    actionError = null;
    try {
      const next = await getApi().startBisect();
      if (next.result) {
        session = null;
        result = next.result;
        updateActive(false);
      } else {
        session = next;
        result = null;
        updateActive(true);
      }
      await reloadMods();
    } catch (cause) {
      actionError = errorMessage(cause);
    } finally {
      starting = false;
    }
  }

  async function answer(value: BisectAnswer): Promise<void> {
    if (answering || starting || cancelling) return;
    answering = true;
    actionError = null;
    try {
      const response = await getApi().answerBisect(value);
      if (response.active && response.session) {
        session = response.session;
        result = null;
        updateActive(true);
      } else {
        session = null;
        result = response.result ?? null;
        updateActive(false);
      }
      await reloadMods();
    } catch (cause) {
      actionError = errorMessage(cause);
    } finally {
      answering = false;
    }
  }

  async function confirmCancel(): Promise<void> {
    pendingCancel = false;
    if (cancelling) return;
    cancelling = true;
    actionError = null;
    try {
      const response = await getApi().cancelBisect();
      session = null;
      result = null;
      updateActive(false);
      await reloadMods();
      if (response.restored) toasts.push(t("bisect.cancelled"), "success");
    } catch (cause) {
      actionError = errorMessage(cause);
    } finally {
      cancelling = false;
    }
  }

  function closeResult(): void {
    result = null;
    actionError = null;
  }

  function modName(item: BisectModRef): string {
    return item.name || item.package_id || item.id;
  }

  function resultTitle(kind: BisectResultView["kind"]): string {
    return t(`bisect.result_title_${kind}`);
  }

  function resultBody(kind: BisectResultView["kind"]): string {
    return t(`bisect.result_body_${kind}`);
  }
</script>

{#snippet footer()}
  {#if session}
    <button
      class="btn danger"
      type="button"
      disabled={readonly || operating}
      title={readonly ? t("bisect.readonly") : undefined}
      onclick={() => (pendingCancel = true)}
    >
      {t("bisect.cancel")}
    </button>
  {/if}
  <button class="btn ghost" type="button" onclick={onclose}>{t("action.close")}</button>
{/snippet}

<Modal
  title={t("bisect.title")}
  description={t("bisect.description")}
  onclose={onclose}
  footer={footer}
>
  <div class="bisect-stack">
    {#if loading}
      <p class="hint">{t("bisect.loading")}</p>
    {:else if loadError}
      <div class="notice error" role="alert">
        <span>{t("bisect.load_failed", { message: loadError })}</span>
        <button class="btn small" type="button" onclick={() => void load()}>
          {t("action.retry")}
        </button>
      </div>
    {:else if result}
      <section class="result-card" aria-live="polite">
        <div class="result-head">
          <span class="result-icon" class:warning={result.kind === "inconclusive"}>
            <Icon name={result.kind === "inconclusive" ? "warning" : "check"} size={16} />
          </span>
          <div>
            <h3>{resultTitle(result.kind)}</h3>
            <p class="hint">{resultBody(result.kind)}</p>
          </div>
        </div>
        <ul class="mod-list">
          {#each result.mods as item (item.id)}
            <li class="mod-row">
              <span class="mod-name">{modName(item)}</span>
              {#if item.package_id}
                <span class="mod-package">{item.package_id}</span>
              {/if}
            </li>
          {/each}
        </ul>
        <p class="disk-note">{t("bisect.disk_note")}</p>
        <div class="actions">
          <button class="btn primary" type="button" onclick={closeResult}>
            {t("action.close")}
          </button>
        </div>
      </section>
    {:else if session}
      <section class="round-card" aria-live="polite">
        <div class="round-meta">
          <span class="badge version">
            {t("bisect.round", {
              round: session.round_number,
              total: session.total_candidates,
            })}
          </span>
          <span class="meta-text">
            {t("bisect.remaining_count", { count: session.remaining_count })}
          </span>
          <span class="meta-text">
            {t("bisect.test_active_count", { count: session.test_active.length })}
          </span>
        </div>

        <details class="disabled-box">
          <summary>{t("bisect.disabled_count", { count: session.disabled.length })}</summary>
          <ul class="mod-list compact">
            {#each session.disabled as item (item.id)}
              <li class="mod-row">
                <span class="mod-name">{modName(item)}</span>
                {#if item.package_id}
                  <span class="mod-package">{item.package_id}</span>
                {/if}
              </li>
            {/each}
          </ul>
        </details>

        <div class="step-hint">
          <Icon name="info" size={15} />
          <p>{t("bisect.step_hint")}</p>
        </div>

        {#if readonly}
          <p class="readonly-note">{t("bisect.readonly")}</p>
        {/if}

        <div class="answer-grid">
          <button
            class="btn primary answer-btn"
            type="button"
            disabled={readonly || operating}
            onclick={() => void answer("gone")}
          >
            <Icon name="check" size={14} />
            {t("bisect.answer_gone")}
          </button>
          <button
            class="btn answer-btn"
            type="button"
            disabled={readonly || operating}
            onclick={() => void answer("persists")}
          >
            <Icon name="warning" size={14} />
            {t("bisect.answer_persists")}
          </button>
        </div>
        {#if answering}
          <p class="hint">{t("bisect.answering")}</p>
        {/if}
        <p class="disk-note">{t("bisect.disk_note")}</p>
      </section>
    {:else}
      <section class="intro-card">
        <h3>{t("bisect.intro_title")}</h3>
        <p class="intro-body">{t("bisect.intro_body", { count: candidateCount })}</p>
        <p class="official-note">
          <Icon name="info" size={14} />
          <span>{t("bisect.official_note")}</span>
        </p>
        {#if candidateCount === 0}
          <p class="hint">{t("bisect.candidate_zero")}</p>
        {/if}
        {#if readonly}
          <p class="readonly-note">{t("bisect.readonly")}</p>
        {/if}
        {#if busy}
          <p class="hint">{t("bisect.tasks_running")}</p>
        {/if}
        <div class="actions">
          <button
            class="btn primary"
            type="button"
            disabled={readonly || busy || operating || candidateCount === 0}
            onclick={() => void start()}
          >
            <Icon name="search" size={14} />
            {starting ? t("bisect.starting") : t("bisect.start")}
          </button>
        </div>
      </section>
    {/if}

    {#if actionError}
      <div class="notice error" role="alert">
        <span>{actionError}</span>
      </div>
    {/if}
  </div>
</Modal>

{#if pendingCancel}
  <ConfirmDialog
    title={t("bisect.cancel_confirm_title")}
    message={t("bisect.cancel_confirm_body")}
    confirmLabel={t("bisect.cancel_confirm_action")}
    danger
    onconfirm={() => void confirmCancel()}
    oncancel={() => (pendingCancel = false)}
  />
{/if}

<style>
  .bisect-stack {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }

  .intro-card,
  .round-card,
  .result-card {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--elevated);
    min-width: 0;
  }

  h3 {
    margin: 0;
    font-size: 13px;
    font-weight: 650;
    color: var(--text);
  }

  .intro-body {
    margin: 0;
    font-size: 12.5px;
    line-height: 1.65;
    color: var(--text);
  }

  .official-note,
  .step-hint {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 9px 10px;
    border-radius: 6px;
    background: var(--panel);
    font-size: 12px;
    line-height: 1.55;
    color: var(--text-muted);
  }

  .official-note :global(.icon),
  .step-hint :global(.icon) {
    flex: 0 0 auto;
    margin-top: 1px;
    color: var(--accent);
  }

  .step-hint p,
  .official-note span {
    margin: 0;
  }

  .round-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .meta-text {
    font-size: 12px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .disabled-box {
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--panel);
    padding: 7px 10px;
  }

  .disabled-box summary {
    cursor: pointer;
    font-size: 12px;
    font-weight: 600;
    color: var(--text);
  }

  .mod-list {
    margin: 8px 0 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 5px;
    max-height: 200px;
    overflow: auto;
  }

  .mod-list.compact {
    max-height: 160px;
  }

  .mod-row {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px;
    padding: 5px 7px;
    border-radius: 5px;
    background: var(--elevated);
    font-size: 12px;
  }

  .mod-name {
    font-weight: 600;
    color: var(--text);
  }

  .mod-package {
    font-size: 11px;
    color: var(--text-muted);
    word-break: break-all;
  }

  .answer-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px;
  }

  .answer-btn {
    justify-content: center;
    height: 34px;
  }

  .readonly-note {
    margin: 0;
    padding: 8px 10px;
    border-radius: 6px;
    background: color-mix(in srgb, var(--warning, #d97706) 12%, transparent);
    color: var(--text);
    font-size: 12px;
    line-height: 1.55;
  }

  .disk-note {
    margin: 0;
    font-size: 11.5px;
    line-height: 1.55;
    color: var(--text-muted);
  }

  .result-head {
    display: flex;
    align-items: flex-start;
    gap: 10px;
  }

  .result-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    border-radius: 50%;
    background: color-mix(in srgb, var(--accent) 16%, transparent);
    color: var(--accent);
    flex: 0 0 auto;
  }

  .result-icon.warning {
    background: color-mix(in srgb, var(--warning, #d97706) 16%, transparent);
    color: var(--warning, #d97706);
  }

  .result-head p {
    margin: 3px 0 0;
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 2px;
  }

  .notice {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 9px 10px;
    border-radius: 6px;
    font-size: 12px;
  }

  .notice.error {
    border: 1px solid color-mix(in srgb, var(--danger) 40%, transparent);
    background: color-mix(in srgb, var(--danger) 10%, transparent);
    color: var(--text);
  }

  .hint {
    margin: 0;
    font-size: 12px;
    line-height: 1.55;
    color: var(--text-muted);
  }
</style>