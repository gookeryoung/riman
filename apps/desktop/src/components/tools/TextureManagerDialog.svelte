<script lang="ts">
  import { onDestroy, onMount } from "svelte";

  import ConfirmDialog from "../ConfirmDialog.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { formatBytes, formatUnix } from "$lib/format";
  import { t } from "$lib/i18n/index.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import { manifestModeKey, manifestStatusKey } from "$lib/textureManifest";
  import type {
    Task,
    TextureEstimateResponse,
    TextureManifestDetail,
    TextureManifestSummary,
    TextureRollbackDetail,
  } from "$lib/types";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  let alive = true;
  let estimate = $state<TextureEstimateResponse | null>(null);
  let estimateLoading = $state(true);
  let estimateError = $state<string | null>(null);
  let manifests = $state<TextureManifestSummary[]>([]);
  let manifestsLoading = $state(true);
  let manifestsError = $state<string | null>(null);
  let expandedId = $state<string | null>(null);
  let details = $state<Record<string, TextureManifestDetail>>({});
  let detailLoadingId = $state<string | null>(null);
  let detailErrors = $state<Record<string, string>>({});
  let pendingRollback = $state<TextureManifestSummary | null>(null);
  let rollingBackId = $state<string | null>(null);

  const readonly = $derived(settings.readOnly);
  const rollingBusy = $derived(rollingBackId !== null);

  function delay(ms: number): Promise<void> {
    return new Promise((resolve) => setTimeout(resolve, ms));
  }

  async function loadEstimate(showLoading = true): Promise<void> {
    if (showLoading) estimateLoading = true;
    estimateError = null;
    try {
      const response = await getApi().getTextureEstimate();
      if (alive) estimate = response;
    } catch (cause) {
      if (!alive) return;
      estimateError = errorMessage(cause);
    } finally {
      if (showLoading && alive) estimateLoading = false;
    }
  }

  async function loadManifests(showLoading = true): Promise<void> {
    if (showLoading) manifestsLoading = true;
    manifestsError = null;
    try {
      const response = await getApi().listTextureManifests();
      if (!alive) return;
      manifests = response.items;
    } catch (cause) {
      if (!alive) return;
      manifestsError = errorMessage(cause);
    } finally {
      if (showLoading && alive) manifestsLoading = false;
    }
  }

  onMount(() => {
    void loadEstimate();
    void loadManifests();
  });

  onDestroy(() => {
    alive = false;
  });

  async function toggleManifest(id: string): Promise<void> {
    if (expandedId === id) {
      expandedId = null;
      return;
    }
    expandedId = id;
    if (details[id] || detailLoadingId === id) return;
    detailLoadingId = id;
    detailErrors = { ...detailErrors, [id]: "" };
    try {
      const detail = await getApi().getTextureManifest(id);
      if (!alive) return;
      details = { ...details, [id]: detail };
    } catch (cause) {
      if (!alive) return;
      detailErrors = { ...detailErrors, [id]: errorMessage(cause) };
    } finally {
      if (alive && detailLoadingId === id) detailLoadingId = null;
    }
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

  async function confirmRollback(): Promise<void> {
    const target = pendingRollback;
    if (!target || rollingBusy) return;
    pendingRollback = null;
    rollingBackId = target.id;
    try {
      const { task_id } = await getApi().rollbackTextureManifest(target.id);
      toasts.push(t("mods.texture_manager.manifests.submitted"), "success");
      const task = await waitForTask(task_id);
      if (!alive) return;
      if (task?.status === "succeeded") {
        const detail = task.detail as TextureRollbackDetail | null | undefined;
        toasts.push(
          t("mods.texture_manager.manifests.done", {
            removed: detail?.removed ?? 0,
            restored: detail?.restored ?? 0,
            skipped: detail?.skipped.length ?? 0,
          }),
          "success",
        );
      } else {
        toasts.push(t("mods.texture_manager.manifests.failed"), "error");
      }
      const nextDetails = { ...details };
      delete nextDetails[target.id];
      details = nextDetails;
      if (expandedId === target.id) expandedId = null;
      await Promise.all([loadEstimate(false), loadManifests(false)]);
    } catch (cause) {
      if (alive) toasts.push(errorMessage(cause), "error");
    } finally {
      if (alive) rollingBackId = null;
    }
  }

  function edgeLabel(edge: number | null): string {
    return edge === null
      ? t("mods.texture_manager.manifests.edge_none")
      : t("mods.texture_convert.max_edge." + String(edge));
  }

  function sourceLabel(source: string): string {
    return source === "texture_convert"
      ? t("mods.texture_manager.manifests.source.texture_convert")
      : source;
  }
</script>

{#snippet footer()}
  <button class="btn ghost" type="button" onclick={onclose}>{t("action.close")}</button>
{/snippet}

<Modal
  title={t("mods.texture_manager.title")}
  description={t("mods.texture_manager.description")}
  onclose={onclose}
  wide
  footer={footer}
>
  <div class="manager-stack">
    <section class="panel" aria-labelledby="texture-estimate-heading">
      <div class="section-head">
        <div class="section-title-wrap">
          <h3 id="texture-estimate-heading">{t("mods.texture_manager.estimate.title")}</h3>
          <span class="badge">{t("mods.texture_manager.estimate.badge")}</span>
        </div>
        <button
          class="btn ghost small"
          type="button"
          disabled={estimateLoading}
          onclick={() => void loadEstimate()}
        >
          {t("action.refresh")}
        </button>
      </div>

      {#if estimateLoading}
        <p class="hint">{t("mods.texture_manager.estimate.loading")}</p>
      {:else if estimateError}
        <div class="notice error" role="alert">
          <span>{estimateError}</span>
          <button class="btn ghost small" type="button" onclick={() => void loadEstimate()}>
            {t("action.retry")}
          </button>
        </div>
      {:else if estimate}
        <div class="total-row">
          <div>
            <div class="total-label">{t("mods.texture_manager.estimate.total")}</div>
            <div class="total-value">{formatBytes(estimate.total_bytes)}</div>
          </div>
          <div class="total-meta">
            {t("mods.texture_manager.estimate.summary", {
              textures: estimate.texture_count,
              skipped: estimate.skipped_count,
            })}
          </div>
        </div>

        <div class="sub-title">{t("mods.texture_manager.estimate.ranking")}</div>
        {#if estimate.items.length === 0}
          <p class="hint">{t("mods.texture_manager.estimate.empty")}</p>
        {:else}
          <ul class="rank-list">
            {#each estimate.items as item (item.id)}
              <li class="rank-item">
                <span class="rank-name" title={item.name}>{item.name}</span>
                <span class="rank-count">
                  {t("mods.texture_manager.estimate.item_textures", {
                    count: item.texture_count,
                  })}
                </span>
                <span class="rank-bytes">{formatBytes(item.bytes)}</span>
              </li>
            {/each}
          </ul>
        {/if}
        <p class="hint">{t("mods.texture_manager.estimate.note")}</p>
      {/if}
    </section>

    <section class="panel" aria-labelledby="texture-manifests-heading">
      <div class="section-head">
        <h3 id="texture-manifests-heading">{t("mods.texture_manager.manifests.title")}</h3>
        <button
          class="btn ghost small"
          type="button"
          disabled={manifestsLoading}
          onclick={() => void loadManifests()}
        >
          {t("action.refresh")}
        </button>
      </div>

      {#if manifestsLoading}
        <p class="hint">{t("mods.texture_manager.manifests.loading")}</p>
      {:else if manifestsError}
        <div class="notice error" role="alert">
          <span>{manifestsError}</span>
          <button class="btn ghost small" type="button" onclick={() => void loadManifests()}>
            {t("action.retry")}
          </button>
        </div>
      {:else if manifests.length === 0}
        <p class="hint">{t("mods.texture_manager.manifests.empty")}</p>
      {:else}
        <ul class="manifest-list">
          {#each manifests as manifest (manifest.id)}
            {@const rolledBack = manifest.rolled_back_at !== null}
            <li class="manifest-item">
              <div class="manifest-row">
                <div class="manifest-main">
                  <div class="manifest-title">
                    <span class="manifest-id">{manifest.id}</span>
                    <span class="badge" class:rolled={rolledBack}>
                      {t(manifestStatusKey(manifest))}
                    </span>
                  </div>
                  <div class="manifest-meta">
                    {t("mods.texture_manager.manifests.meta", {
                      source: sourceLabel(manifest.source),
                      backend: manifest.backend,
                      format: manifest.format,
                      edge: edgeLabel(manifest.max_edge),
                    })}
                  </div>
                  <div class="manifest-meta">
                    {t("mods.texture_manager.manifests.created")}：{formatUnix(manifest.created_at)}
                    · {t("mods.texture_manager.manifests.files", { count: manifest.file_count })}
                    · {formatBytes(manifest.total_bytes)}
                  </div>
                </div>
                <div class="manifest-actions">
                  <button
                    class="btn ghost small"
                    type="button"
                    aria-expanded={expandedId === manifest.id}
                    onclick={() => void toggleManifest(manifest.id)}
                  >
                    {expandedId === manifest.id
                      ? t("mods.texture_manager.manifests.collapse")
                      : t("mods.texture_manager.manifests.expand")}
                  </button>
                  <button
                    class="btn danger small"
                    type="button"
                    title={readonly ? t("mods.texture_manager.manifests.readonly") : undefined}
                    disabled={rolledBack || readonly || rollingBusy}
                    onclick={() => (pendingRollback = manifest)}
                  >
                    {rollingBackId === manifest.id
                      ? t("mods.texture_manager.manifests.rolling_back")
                      : t("mods.texture_manager.manifests.rollback")}
                  </button>
                </div>
              </div>

              {#if expandedId === manifest.id}
                {@const detail = details[manifest.id]}
                <div class="detail-box">
                  {#if detailLoadingId === manifest.id}
                    <p class="hint">{t("mods.texture_manager.manifests.entries_loading")}</p>
                  {:else if detailErrors[manifest.id]}
                    <p class="notice error" role="alert">{detailErrors[manifest.id]}</p>
                  {:else if detail}
                    {#if detail.entries.length === 0}
                      <p class="hint">{t("mods.texture_manager.manifests.entries_empty")}</p>
                    {:else}
                      <ul class="entry-list">
                        {#each detail.entries as entry, index (`${entry.target_file}-${index}`)}
                          <li class="entry-item">
                            <div class="entry-paths">
                              <span class="entry-path">{entry.source_file}</span>
                              <span class="entry-arrow">→</span>
                              <span class="entry-path">{entry.target_file}</span>
                            </div>
                            <div class="entry-meta">
                              <span class="entry-mode">{t(manifestModeKey(entry.mode))}</span>
                              <span>{entry.width}×{entry.height}</span>
                              <span>{formatBytes(entry.size)}</span>
                            </div>
                          </li>
                        {/each}
                      </ul>
                    {/if}
                  {/if}
                </div>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    </section>
  </div>
</Modal>

{#if pendingRollback}
  <ConfirmDialog
    title={t("mods.texture_manager.manifests.confirm_title")}
    message={t("mods.texture_manager.manifests.confirm_body", {
      count: pendingRollback.file_count,
    })}
    confirmLabel={t("mods.texture_manager.manifests.confirm_action")}
    danger
    onconfirm={() => void confirmRollback()}
    oncancel={() => (pendingRollback = null)}
  />
{/if}

<style>
  .manager-stack {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-width: 0;
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: 9px;
    background: var(--surface);
  }

  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .section-title-wrap {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  h3 {
    margin: 0;
    font-size: 13px;
    font-weight: 650;
    color: var(--text);
  }

  .badge {
    flex: 0 0 auto;
    padding: 1px 7px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--accent) 14%, transparent);
    color: var(--accent);
    font-size: 10.5px;
    font-weight: 600;
  }

  .badge.rolled {
    background: color-mix(in srgb, var(--text-muted) 14%, transparent);
    color: var(--text-muted);
  }

  .total-row {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: 8px 16px;
  }

  .total-label,
  .total-meta,
  .manifest-meta,
  .rank-count,
  .entry-meta {
    font-size: 11.5px;
    color: var(--text-muted);
  }

  .total-value {
    margin-top: 2px;
    font-size: 22px;
    font-weight: 700;
    line-height: 1.2;
    color: var(--text);
  }

  .total-meta {
    text-align: right;
  }

  .sub-title {
    font-size: 12px;
    font-weight: 600;
    color: var(--text);
  }

  .rank-list,
  .manifest-list,
  .entry-list {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }

  .rank-item {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    align-items: center;
    gap: 10px;
    padding: 6px 8px;
    border-radius: 6px;
    background: var(--elevated);
    font-size: 12px;
  }

  .rank-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text);
  }

  .rank-bytes {
    font-variant-numeric: tabular-nums;
    font-weight: 600;
    color: var(--text);
  }

  .manifest-item {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 9px 10px;
    border: 1px solid var(--border);
    border-radius: 7px;
    background: var(--elevated);
    min-width: 0;
  }

  .manifest-row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }

  .manifest-main {
    flex: 1 1 260px;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .manifest-title {
    display: flex;
    align-items: center;
    gap: 7px;
    flex-wrap: wrap;
    min-width: 0;
  }

  .manifest-id {
    font-size: 12px;
    font-weight: 600;
    color: var(--text);
    overflow-wrap: anywhere;
  }

  .manifest-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .detail-box {
    padding-top: 8px;
    border-top: 1px dashed var(--border);
    min-width: 0;
  }

  .entry-item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px 12px;
    flex-wrap: wrap;
    padding: 5px 7px;
    border-radius: 5px;
    background: var(--surface);
    min-width: 0;
  }

  .entry-paths {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    min-width: 0;
    font-size: 11.5px;
    color: var(--text);
  }

  .entry-path {
    overflow-wrap: anywhere;
  }

  .entry-arrow {
    color: var(--text-muted);
  }

  .entry-meta {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .entry-mode {
    font-weight: 600;
    color: var(--text);
  }

  .hint {
    margin: 0;
    font-size: 11.5px;
    line-height: 1.55;
    color: var(--text-muted);
  }

  .notice {
    margin: 0;
    padding: 8px 10px;
    border-radius: 7px;
    font-size: 12px;
    line-height: 1.5;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }

  .notice.error {
    border: 1px solid color-mix(in srgb, var(--danger) 40%, transparent);
    background: color-mix(in srgb, var(--danger) 12%, transparent);
    color: var(--danger);
  }

  .btn.small {
    padding: 4px 9px;
    font-size: 11.5px;
  }

  @media (max-width: 760px) {
    .rank-item {
      grid-template-columns: minmax(0, 1fr) auto;
    }

    .rank-count {
      display: none;
    }
  }
</style>