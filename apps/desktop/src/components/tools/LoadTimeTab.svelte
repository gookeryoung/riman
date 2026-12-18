<script lang="ts">
  import { onMount } from "svelte";

  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { formatUnix } from "$lib/format";
  import { i18n, t } from "$lib/i18n/index.svelte";
  import {
    formatDurationMs,
    formatSignedMs,
    LOAD_HISTORY_PAGE_SIZE,
    trendPoints,
  } from "$lib/loadHistory";
  import { settings } from "$lib/stores/settings.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { LoadHistoryEntry, LoadHistoryResponse } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  const TREND_WIDTH = 520;
  const TREND_HEIGHT = 120;

  let history = $state<LoadHistoryResponse | null>(null);
  let loading = $state(true);
  let syncing = $state(false);
  let error = $state<string | null>(null);

  const locale = $derived(i18n.locale === "zh" ? "zh-CN" : "en-US");
  const readonly = $derived(settings.readOnly);
  const rows = $derived.by(() => {
    const entries = history?.entries ?? [];
    return entries
      .map((entry, index) => ({
        entry,
        delta: index > 0 ? entry.duration_ms - entries[index - 1]!.duration_ms : null,
      }))
      .reverse();
  });
  const durations = $derived((history?.entries ?? []).map((entry) => entry.duration_ms));
  const points = $derived(trendPoints(durations, TREND_WIDTH, TREND_HEIGHT, 10));
  const minDuration = $derived(durations.length > 0 ? Math.min(...durations) : 0);
  const maxDuration = $derived(durations.length > 0 ? Math.max(...durations) : 0);
  const latestDuration = $derived(
    durations.length > 0 ? durations[durations.length - 1]! : null,
  );

  async function load(showLoading = true): Promise<void> {
    if (showLoading) loading = true;
    error = null;
    try {
      history = await getApi().getLoadHistory(LOAD_HISTORY_PAGE_SIZE);
    } catch (cause) {
      error = errorMessage(cause);
    } finally {
      if (showLoading) loading = false;
    }
  }

  onMount(() => {
    void load();
  });

  function reasonText(reason: string | undefined): string {
    if (!reason) return t("load_history.sync_skipped");
    const key = `load_history.reason.${reason}`;
    const text = t(key);
    return text === key ? t("load_history.sync_skipped") : text;
  }

  async function sync(): Promise<void> {
    if (syncing || readonly) return;
    syncing = true;
    try {
      const response = await getApi().syncLoadHistory();
      if (response.recorded) {
        const duration = response.entry
          ? formatDurationMs(response.entry.duration_ms)
          : "—";
        toasts.push(t("load_history.synced", { duration }), "success");
        await load(false);
      } else if (response.reason === "duplicate") {
        toasts.push(t("load_history.duplicate"), "info");
      } else {
        toasts.push(reasonText(response.reason), "info");
      }
    } catch (cause) {
      toasts.push(errorMessage(cause), "error");
    } finally {
      syncing = false;
    }
  }

  function entryTitle(entry: LoadHistoryEntry): string {
    return formatUnix(entry.captured_at, locale);
  }

  function namesTitle(entry: LoadHistoryEntry, kind: "added" | "removed"): string {
    const items = kind === "added" ? entry.added : entry.removed;
    return items.map((item) => item.name || item.package_id || item.id).join("、");
  }
</script>

<div class="load-history">
  <div class="load-head">
    <div>
      <h2>{t("load_history.title")}</h2>
      <p class="hint">{t("load_history.note")}</p>
    </div>
    <div class="load-actions">
      <button class="btn" type="button" disabled={loading || syncing} onclick={() => void load()}>
        <Icon name="refresh" size={13} class={loading ? "spin" : ""} />
        {t("load_history.refresh")}
      </button>
      <button
        class="btn primary"
        type="button"
        disabled={syncing || readonly}
        title={readonly ? t("load_history.readonly") : undefined}
        onclick={() => void sync()}
      >
        <Icon name="download" size={13} />
        {syncing ? t("load_history.syncing") : t("load_history.sync")}
      </button>
    </div>
  </div>

  {#if readonly}
    <p class="readonly-note">{t("load_history.readonly")}</p>
  {/if}

  {#if loading && !history}
    <p class="hint state-note">{t("load_history.loading")}</p>
  {:else if error}
    <div class="notice error" role="alert">
      <span>{t("load_history.load_error", { message: error })}</span>
      <button class="btn small" type="button" onclick={() => void load()}>
        {t("action.retry")}
      </button>
    </div>
  {:else if !history?.available}
    <div class="empty-card">
      <h3>{t("load_history.unavailable_title")}</h3>
      <p class="hint">{t("load_history.unavailable_body")}</p>
      <button class="btn" type="button" disabled={syncing || readonly} onclick={() => void sync()}>
        {t("load_history.sync")}
      </button>
    </div>
  {:else if history.entries.length === 0}
    <div class="empty-card">
      <h3>{t("load_history.empty_title")}</h3>
      <p class="hint">{t("load_history.empty_body")}</p>
      <button class="btn" type="button" disabled={syncing || readonly} onclick={() => void sync()}>
        {t("load_history.sync")}
      </button>
    </div>
  {:else}
    <div class="load-grid">
      <section class="panel trend-panel" aria-labelledby="load-trend-title">
        <div class="panel-head">
          <h3 id="load-trend-title">{t("load_history.trend_title")}</h3>
          <span class="badge">{t("load_history.record_count", { count: history.total })}</span>
        </div>
        <svg
          class="trend-svg"
          viewBox={`0 0 ${TREND_WIDTH} ${TREND_HEIGHT}`}
          preserveAspectRatio="none"
          role="img"
          aria-label={t("load_history.trend_aria")}
        >
          <line x1="0" y1={TREND_HEIGHT - 10} x2={TREND_WIDTH} y2={TREND_HEIGHT - 10} class="axis" />
          <polyline points={points} fill="none" class="trend-line" />
          {#each points.split(" ") as point, index (index)}
            {@const [x, y] = point.split(",")}
            <circle {x} {y} r="2.5" class="trend-dot" />
          {/each}
        </svg>
        <div class="trend-meta">
          <span>{t("load_history.trend_latest")}: {formatDurationMs(latestDuration ?? 0)}</span>
          <span>{t("load_history.trend_min")}: {formatDurationMs(minDuration)}</span>
          <span>{t("load_history.trend_max")}: {formatDurationMs(maxDuration)}</span>
        </div>
      </section>

      <section class="panel estimates-panel" aria-labelledby="load-estimates-title">
        <div class="panel-head">
          <h3 id="load-estimates-title">{t("load_history.estimates_title")}</h3>
          <span class="badge">{t("load_history.estimates_badge")}</span>
        </div>
        {#if history.mod_estimates.length === 0}
          <p class="hint">{t("load_history.estimates_empty")}</p>
        {:else}
          <ul class="estimate-list">
            {#each history.mod_estimates as estimate (estimate.package_id)}
              <li class="estimate-row">
                <div class="estimate-main">
                  <span class="estimate-name">{estimate.name}</span>
                  <span class="estimate-package">{estimate.package_id}</span>
                </div>
                <div class="estimate-side">
                  <span class="estimate-delta">{formatSignedMs(estimate.median_delta_ms)}</span>
                  <span class="estimate-samples">
                    {t("load_history.sample_count", { count: estimate.sample_count })}
                  </span>
                  {#if !estimate.installed}
                    <span class="badge">{t("load_history.estimates_not_installed")}</span>
                  {/if}
                </div>
              </li>
            {/each}
          </ul>
        {/if}
        <p class="hint">{t("load_history.estimate_note")}</p>
      </section>
    </div>

    <section class="panel records-panel" aria-labelledby="load-records-title">
      <div class="panel-head">
        <h3 id="load-records-title">{t("load_history.records_title")}</h3>
      </div>
      <div class="record-table" role="table" aria-label={t("load_history.records_title")}>
        <div class="record-row record-header" role="row">
          <span role="columnheader">{t("load_history.col.time")}</span>
          <span role="columnheader">{t("load_history.col.duration")}</span>
          <span role="columnheader">{t("load_history.col.mods")}</span>
          <span role="columnheader">{t("load_history.col.delta")}</span>
          <span role="columnheader">{t("load_history.col.changes")}</span>
        </div>
        {#each rows as { entry, delta } (entry.id)}
          <div class="record-row" role="row">
            <span class="record-time" role="cell">{entryTitle(entry)}</span>
            <span class="record-duration" role="cell">{formatDurationMs(entry.duration_ms)}</span>
            <span class="record-count" role="cell">{entry.mod_count}</span>
            <span
              class="record-delta"
              class:positive={delta !== null && delta > 0}
              class:negative={delta !== null && delta < 0}
              role="cell"
            >
              {delta === null ? t("load_history.no_delta") : formatSignedMs(delta)}
            </span>
            <span class="record-changes" role="cell">
              {#if entry.added_count === 0 && entry.removed_count === 0}
                <span class="change-none">—</span>
              {:else}
                {#if entry.added_count > 0}
                  <span class="change-badge added" title={namesTitle(entry, "added")}>
                    +{entry.added_count}
                  </span>
                {/if}
                {#if entry.removed_count > 0}
                  <span class="change-badge removed" title={namesTitle(entry, "removed")}>
                    -{entry.removed_count}
                  </span>
                {/if}
              {/if}
            </span>
          </div>
        {/each}
      </div>
    </section>
  {/if}
</div>

<style>
  .load-history {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 12px;
    height: 100%;
    min-height: 0;
    overflow: auto;
  }

  .load-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .load-head h2 {
    margin: 0 0 3px;
    font-size: 15px;
    font-weight: 650;
    color: var(--text);
  }

  .load-actions {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }

  .load-grid {
    display: grid;
    grid-template-columns: minmax(0, 1.1fr) minmax(0, 1fr);
    gap: 12px;
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 9px;
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--elevated);
    min-width: 0;
  }

  .panel-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .panel-head h3 {
    margin: 0;
    font-size: 13px;
    font-weight: 650;
    color: var(--text);
  }

  .trend-svg {
    width: 100%;
    height: 120px;
    border-radius: 6px;
    background: var(--panel);
  }

  .axis {
    stroke: var(--border);
    stroke-width: 1;
  }

  .trend-line {
    stroke: var(--accent);
    stroke-width: 2;
    stroke-linejoin: round;
    stroke-linecap: round;
    vector-effect: non-scaling-stroke;
  }

  .trend-dot {
    fill: var(--accent);
  }

  .trend-meta {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    font-size: 11.5px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .estimate-list {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .estimate-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 8px;
    border-radius: 6px;
    background: var(--panel);
  }

  .estimate-main {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .estimate-name {
    font-size: 12px;
    font-weight: 600;
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .estimate-package {
    font-size: 10.5px;
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .estimate-side {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 2px;
    flex: 0 0 auto;
  }

  .estimate-delta {
    font-size: 12px;
    font-weight: 700;
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }

  .estimate-samples {
    font-size: 10.5px;
    color: var(--text-muted);
  }

  .record-table {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .record-row {
    display: grid;
    grid-template-columns: minmax(130px, 1.4fr) repeat(3, minmax(70px, 0.8fr)) minmax(80px, 0.8fr);
    align-items: center;
    gap: 8px;
    padding: 6px 8px;
    border-radius: 5px;
    background: var(--panel);
    font-size: 12px;
    color: var(--text);
  }

  .record-header {
    background: transparent;
    color: var(--text-muted);
    font-size: 11px;
    font-weight: 600;
    padding-bottom: 2px;
  }

  .record-duration,
  .record-count,
  .record-delta {
    font-variant-numeric: tabular-nums;
  }

  .record-delta.positive {
    color: var(--danger);
  }

  .record-delta.negative {
    color: var(--accent);
  }

  .record-changes {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
  }

  .change-badge {
    display: inline-flex;
    align-items: center;
    height: 18px;
    padding: 0 6px;
    border-radius: 999px;
    font-size: 10.5px;
    font-weight: 650;
  }

  .change-badge.added {
    background: color-mix(in srgb, var(--accent) 18%, transparent);
    color: var(--accent);
  }

  .change-badge.removed {
    background: color-mix(in srgb, var(--danger) 16%, transparent);
    color: var(--danger);
  }

  .change-none {
    color: var(--text-muted);
  }

  .empty-card {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 24px 16px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--elevated);
    text-align: center;
  }

  .empty-card h3 {
    margin: 0;
    font-size: 13px;
    color: var(--text);
  }

  .state-note {
    padding: 16px 0;
  }

  .hint {
    margin: 0;
    font-size: 12px;
    line-height: 1.55;
    color: var(--text-muted);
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

  @media (max-width: 820px) {
    .load-grid {
      grid-template-columns: minmax(0, 1fr);
    }

    .record-row {
      grid-template-columns: minmax(110px, 1.3fr) repeat(2, minmax(60px, 0.8fr)) minmax(70px, 0.9fr);
    }

    .record-header span:last-child,
    .record-row span:last-child {
      display: none;
    }
  }
</style>