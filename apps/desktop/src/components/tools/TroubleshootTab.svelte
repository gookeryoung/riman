<script lang="ts">
  import { onMount } from "svelte";

  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type {
    TroubleshootAction,
    TroubleshootApplyResult,
    TroubleshootReport,
  } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  const actions: TroubleshootAction[] = [
    "clear_depotcache",
    "cleanup_orphans",
    "reset_mods_config",
    "verify_game_files",
    "clear_mods",
  ];

  let report = $state<TroubleshootReport | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let pendingAction = $state<TroubleshootAction | null>(null);
  let running = $state<TroubleshootAction | null>(null);
  let lastResult = $state<TroubleshootApplyResult | null>(null);

  async function load(): Promise<void> {
    loading = true;
    error = null;
    try {
      report = await getApi().getTroubleshootAudit();
    } catch (cause) {
      error = errorMessage(cause);
      report = null;
    } finally {
      loading = false;
    }
  }

  async function execute(action: TroubleshootAction): Promise<void> {
    running = action;
    try {
      const result = await getApi().applyTroubleshoot(action, true);
      lastResult = result;
      pendingAction = null;
      toasts.push(result.message, "success");
      await load();
    } catch (cause) {
      error = errorMessage(cause);
      toasts.push(error, "error");
    } finally {
      running = null;
    }
  }

  onMount(() => {
    void load();
  });
</script>

<div class="tool-panel troubleshoot-panel">
  <div class="tool-head">
    <div class="tool-title-group">
      <span class="tool-title">{t("troubleshoot.audit")}</span>
    </div>
    <div class="tool-actions">
      <button type="button" class="btn" disabled={loading} onclick={() => void load()}>
        <Icon name="refresh" size={13} class={loading ? "spin" : ""} />
        {t("troubleshoot.refresh")}
      </button>
    </div>
  </div>

  {#if error}
    <div class="rule-banner error">{error}</div>
  {/if}

  {#if lastResult}
    <div class="rule-banner ts-result" role="status">
      <strong>{t("troubleshoot.result")}:</strong>
      {lastResult.message}
      {#if lastResult.detail}
        <span class="meta-sep">·</span>
        {lastResult.detail}
      {/if}
    </div>
  {/if}

  {#if loading && !report}
    <div class="tool-empty">
      <Icon name="refresh" size={16} class="spin" />
      <span>{t("troubleshoot.loading")}</span>
    </div>
  {:else if report}
    <div class="ts-checks">
      {#each report.checks as check (check.key)}
        <article class="ts-check {check.status}">
          <div class="ts-check-head">
            <span class="ts-check-title">{t(`troubleshoot.check.${check.key}`)}</span>
            <span class="ts-status {check.status}">
              {t(`troubleshoot.status.${check.status}`)}
              {#if check.count !== undefined}
                · {check.count}
              {/if}
            </span>
          </div>
          {#if check.detail}
            <p class="ts-check-detail">{check.detail}</p>
          {/if}
        </article>
      {/each}
    </div>
  {/if}

  <section class="ts-actions-section">
    <div class="ts-section-head">
      <span class="tool-title">{t("troubleshoot.actions")}</span>
      <span class="ts-hint">{t("troubleshoot.actions_hint")}</span>
    </div>
    <div class="ts-actions">
      {#each actions as action (action)}
        <article class="ts-action" class:confirming={pendingAction === action}>
          <div class="ts-action-main">
            <div class="ts-action-text">
              <div class="ts-action-title">{t(`troubleshoot.action.${action}`)}</div>
              <p class="ts-action-desc">{t(`troubleshoot.action.${action}.desc`)}</p>
              <p class="ts-action-impact">
                <span class="ts-impact-label">{t("troubleshoot.impact")}</span>
                {t(`troubleshoot.action.${action}.impact`)}
              </p>
            </div>
            <button
              type="button"
              class="btn"
              class:danger={action === "clear_mods"}
              disabled={running !== null || pendingAction !== null}
              onclick={() => (pendingAction = action)}
            >
              {t("troubleshoot.execute")}
            </button>
          </div>
          {#if pendingAction === action}
            <div
              class="ts-confirm"
              role="alertdialog"
              aria-label={t("troubleshoot.confirm_title", {
                action: t(`troubleshoot.action.${action}`),
              })}
            >
              <div class="ts-confirm-title">
                {t("troubleshoot.confirm_title", { action: t(`troubleshoot.action.${action}`) })}
              </div>
              <p class="ts-confirm-hint">{t("troubleshoot.confirm_hint")}</p>
              <p class="ts-confirm-impact">{t(`troubleshoot.action.${action}.impact`)}</p>
              <div class="ts-confirm-actions">
                <button
                  type="button"
                  class="btn"
                  disabled={running !== null}
                  onclick={() => (pendingAction = null)}
                >
                  {t("troubleshoot.cancel")}
                </button>
                <button
                  type="button"
                  class="btn primary"
                  class:danger={action === "clear_mods"}
                  disabled={running !== null}
                  onclick={() => void execute(action)}
                >
                  {running === action
                    ? t("troubleshoot.loading")
                    : t("troubleshoot.confirm_execute")}
                </button>
              </div>
            </div>
          {/if}
        </article>
      {/each}
    </div>
  </section>
</div>