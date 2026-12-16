<script lang="ts">
  import { onDestroy } from "svelte";

  import ConfirmDialog from "../ConfirmDialog.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type {
    DbCompareResponse,
    DbFileRef,
    DbMergeResponse,
    Task,
  } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  let alive = true;
  onDestroy(() => {
    alive = false;
  });

  function delay(ms: number): Promise<void> {
    return new Promise((resolve) => setTimeout(resolve, ms));
  }

  const readOnly = $derived(settings.readOnly);
  const dbs = $derived(app.bootstrap?.dbs ?? []);
  const steam = $derived(dbs.find((db) => db.key === "steam"));
  const backups = $derived(steam?.backups ?? []);

  // Build -------------------------------------------------------------------
  let includeDlc = $state(true);
  let updateExisting = $state(false);
  let buildTask = $state<Task | null>(null);
  let startingBuild = $state(false);
  let buildError = $state<string | null>(null);
  const buildActive = $derived(
    startingBuild || buildTask?.status === "queued" || buildTask?.status === "running",
  );
  const buildProgress = $derived(
    Math.min(100, Math.max(0, Math.round(buildTask?.progress ?? 0))),
  );

  async function pollTask(id: string): Promise<void> {
    while (alive) {
      const { items } = await getApi().listTasks();
      const found = items.find((item) => item.id === id);
      if (found) buildTask = found;
      if (!found || (found.status !== "queued" && found.status !== "running")) break;
      await delay(400);
    }
    if (!alive) return;
    const final = buildTask;
    if (final?.status === "succeeded") {
      toasts.push(final.message, "success");
      await app.refreshBootstrap();
    } else if (final?.status === "failed") {
      buildError = t("db.builder.error", { message: final.message });
      toasts.push(buildError, "error");
    } else if (final?.status === "cancelled") {
      toasts.push(t("db.builder.build.cancelled"), "info");
    }
  }

  async function startBuild(): Promise<void> {
    if (readOnly || buildActive) return;
    buildError = null;
    startingBuild = true;
    try {
      const ref = await getApi().buildDb({
        include_dlc_deps: includeDlc,
        update_existing: updateExisting,
      });
      buildTask = {
        id: ref.task_id,
        kind: "db",
        status: "queued",
        progress: 0,
        message: t("db.builder.build.queued"),
        started_at: Math.floor(Date.now() / 1000),
        finished_at: null,
      };
      toasts.push(t("db.builder.build.queued"), "info");
      await pollTask(ref.task_id);
    } catch (error) {
      buildError = t("db.builder.error", { message: errorMessage(error) });
      toasts.push(buildError, "error");
    } finally {
      startingBuild = false;
    }
  }

  async function cancelBuild(): Promise<void> {
    const current = buildTask;
    if (!current || !buildActive) return;
    try {
      await getApi().cancelTask(current.id);
    } catch (error) {
      buildError = t("db.builder.error", { message: errorMessage(error) });
      toasts.push(buildError, "error");
    }
  }

  // Compare / Merge shared ref selection -------------------------------------
  let compareA = $state("current");
  let compareB = $state("current");
  let mergeBase = $state("current");
  let mergeSource = $state("current");

  $effect(() => {
    const available = ["current", ...backups];
    if (!available.includes(compareA)) compareA = "current";
    if (!available.includes(compareB)) compareB = backups[0] ?? "current";
    if (!available.includes(mergeBase)) mergeBase = "current";
    if (!available.includes(mergeSource)) mergeSource = backups[0] ?? "current";
  });

  function refFor(key: string): DbFileRef {
    return key === "current" ? { kind: "current" } : { kind: "backup", name: key };
  }

  // Compare -----------------------------------------------------------------
  let compareBusy = $state(false);
  let compareError = $state<string | null>(null);
  let compareReport = $state<DbCompareResponse | null>(null);

  async function runCompare(): Promise<void> {
    if (compareBusy) return;
    compareError = null;
    compareBusy = true;
    try {
      compareReport = await getApi().compareDb(refFor(compareA), refFor(compareB));
    } catch (error) {
      compareError = t("db.builder.error", { message: errorMessage(error) });
      toasts.push(compareError, "error");
    } finally {
      compareBusy = false;
    }
  }

  // Merge -------------------------------------------------------------------
  let mergeBusy = $state(false);
  let mergeError = $state<string | null>(null);
  let mergeResult = $state<DbMergeResponse | null>(null);
  let confirmMergeOpen = $state(false);
  const canMerge = $derived(
    !readOnly && !mergeBusy && backups.length > 0 && !(mergeBase === "current" && mergeSource === "current"),
  );

  function requestMerge(): void {
    if (!canMerge) return;
    mergeError = null;
    confirmMergeOpen = true;
  }

  async function confirmMerge(): Promise<void> {
    confirmMergeOpen = false;
    if (readOnly || mergeBusy) return;
    mergeBusy = true;
    mergeError = null;
    try {
      mergeResult = await getApi().mergeDb(refFor(mergeBase), refFor(mergeSource));
      toasts.push(mergeResult.message, "success");
      await app.refreshBootstrap();
    } catch (error) {
      mergeError = t("db.builder.error", { message: errorMessage(error) });
      toasts.push(mergeError, "error");
    } finally {
      mergeBusy = false;
    }
  }
</script>

<div class="db-builder">
  {#if readOnly}
    <div class="read-only-banner">{t("db.builder.read_only")}</div>
  {/if}

  <div class="db-builder-grid">
    <section class="settings-card db-builder-card">
      <h3 class="settings-card-title">{t("db.builder.build.title")}</h3>
      <p class="db-builder-desc">{t("db.builder.build.desc")}</p>
      <label class="check-row db-builder-check">
        <input type="checkbox" bind:checked={includeDlc} disabled={readOnly || buildActive} />
        <span>{t("db.builder.build.include_dlc")}</span>
      </label>
      <label class="check-row db-builder-check">
        <input type="checkbox" bind:checked={updateExisting} disabled={readOnly || buildActive} />
        <span>{t("db.builder.build.update_existing")}</span>
      </label>
      <div class="db-builder-actions">
        <button
          class="btn primary"
          type="button"
          disabled={readOnly || buildActive}
          onclick={() => void startBuild()}
        >
          <Icon name="database" size={13} />
          {buildActive ? t("db.builder.build.running") : t("db.builder.build.start")}
        </button>
        {#if buildActive}
          <button class="btn" type="button" onclick={() => void cancelBuild()}>
            {t("db.builder.build.cancel")}
          </button>
        {/if}
      </div>
      {#if buildActive || buildTask}
        <div class="db-progress-block" aria-live="polite">
          <div
            class="db-progress"
            role="progressbar"
            aria-valuemin="0"
            aria-valuemax="100"
            aria-valuenow={buildProgress}
          >
            <span style:width={`${buildProgress}%`}></span>
          </div>
          <div class="db-progress-text">
            {t("db.builder.build.progress", {
              percent: buildProgress,
              message: buildTask?.message ?? "",
            })}
          </div>
        </div>
      {/if}
      {#if buildError}
        <div class="db-builder-error">{buildError}</div>
      {/if}
    </section>

    <section class="settings-card db-builder-card">
      <h3 class="settings-card-title">{t("db.builder.compare.title")}</h3>
      <p class="db-builder-desc">{t("db.builder.compare.desc")}</p>
      <div class="db-ref-row">
        <label class="db-ref-field">
          <span class="settings-label">{t("db.builder.compare.a")}</span>
          <select class="settings-input" bind:value={compareA} disabled={compareBusy}>
            <option value="current">{t("db.builder.current")}</option>
            {#each backups as name (name)}
              <option value={name}>{name}</option>
            {/each}
          </select>
        </label>
        <label class="db-ref-field">
          <span class="settings-label">{t("db.builder.compare.b")}</span>
          <select class="settings-input" bind:value={compareB} disabled={compareBusy}>
            <option value="current">{t("db.builder.current")}</option>
            {#each backups as name (name)}
              <option value={name}>{name}</option>
            {/each}
          </select>
        </label>
      </div>
      {#if backups.length === 0}
        <p class="db-builder-hint">{t("db.builder.no_backups")}</p>
      {/if}
      <div class="db-builder-actions">
        <button
          class="btn"
          type="button"
          disabled={compareBusy}
          onclick={() => void runCompare()}
        >
          <Icon name="search" size={13} />
          {compareBusy ? t("db.builder.compare.running") : t("db.builder.compare.run")}
        </button>
      </div>
      {#if compareError}
        <div class="db-builder-error">{compareError}</div>
      {/if}
      {#if compareReport}
        <div class="db-builder-result">
          <div class="db-summary">
            {t("db.builder.compare.total", {
              a: compareReport.total_a,
              b: compareReport.total_b,
            })}
          </div>
          {#if compareReport.discrepancies.length === 0}
            <p class="db-builder-hint">{t("db.builder.compare.none")}</p>
          {:else}
            <div class="db-diff-wrap">
              <table class="db-diff-table">
                <thead>
                  <tr>
                    <th>{t("db.builder.compare.mod_id")}</th>
                    <th>{t("db.builder.compare.name")}</th>
                    <th>{t("db.builder.compare.deps_a")}</th>
                    <th>{t("db.builder.compare.deps_b")}</th>
                    <th>{t("db.builder.compare.workshop")}</th>
                  </tr>
                </thead>
                <tbody>
                  {#each compareReport.discrepancies as row (row.mod_id)}
                    <tr>
                      <td class="mono">{row.mod_id}</td>
                      <td>{row.name}</td>
                      <td class="mono">{row.deps_a.join(", ") || "—"}</td>
                      <td class="mono">{row.deps_b.join(", ") || "—"}</td>
                      <td>
                        <a
                          class="link"
                          href={`https://steamcommunity.com/sharedfiles/filedetails/?id=${row.mod_id}`}
                          target="_blank"
                          rel="noopener noreferrer"
                        >
                          <Icon name="external" size={12} />
                        </a>
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          {/if}
        </div>
      {/if}
    </section>

    <section class="settings-card db-builder-card">
      <h3 class="settings-card-title">{t("db.builder.merge.title")}</h3>
      <p class="db-builder-desc">{t("db.builder.merge.desc")}</p>
      <div class="db-ref-row">
        <label class="db-ref-field">
          <span class="settings-label">{t("db.builder.merge.base")}</span>
          <select class="settings-input" bind:value={mergeBase} disabled={mergeBusy}>
            <option value="current">{t("db.builder.current")}</option>
            {#each backups as name (name)}
              <option value={name}>{name}</option>
            {/each}
          </select>
        </label>
        <label class="db-ref-field">
          <span class="settings-label">{t("db.builder.merge.source")}</span>
          <select class="settings-input" bind:value={mergeSource} disabled={mergeBusy}>
            <option value="current">{t("db.builder.current")}</option>
            {#each backups as name (name)}
              <option value={name}>{name}</option>
            {/each}
          </select>
        </label>
      </div>
      {#if backups.length === 0}
        <p class="db-builder-hint">{t("db.builder.no_backups")}</p>
      {/if}
      <div class="db-builder-actions">
        <button
          class="btn"
          type="button"
          disabled={!canMerge}
          onclick={requestMerge}
        >
          <Icon name="refresh" size={13} />
          {mergeBusy ? t("db.builder.merge.running") : t("db.builder.merge.run")}
        </button>
      </div>
      {#if mergeError}
        <div class="db-builder-error">{mergeError}</div>
      {/if}
      {#if mergeResult}
        <div class="db-builder-result">
          <div class="db-summary">{t("db.builder.merge.done")}</div>
          <div class="db-builder-hint">{mergeResult.message}</div>
        </div>
      {/if}
    </section>
  </div>

  {#if confirmMergeOpen}
    <ConfirmDialog
      title={t("db.builder.merge.confirm_title")}
      message={t("db.builder.merge.confirm_message")}
      confirmLabel={t("db.builder.merge.confirm_action")}
      danger
      onconfirm={() => void confirmMerge()}
      oncancel={() => (confirmMergeOpen = false)}
    />
  {/if}
</div>

<style>
  .db-builder {
    height: 100%;
    padding: 16px;
    overflow-y: auto;
    min-width: 0;
  }

  .db-builder-grid {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 12px;
    min-width: 0;
  }

  @media (min-width: 1024px) {
    .db-builder-grid {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      align-items: start;
    }

    .db-builder-card:first-child {
      grid-column: 1 / -1;
    }
  }

  .db-builder-card {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 13px 15px 12px;
    min-width: 0;
  }

  .db-builder-desc,
  .db-builder-hint {
    margin: 0;
    color: var(--muted);
    font-size: 11.5px;
    line-height: 1.55;
  }

  .db-builder-check {
    font-size: 12px;
  }

  .db-builder-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 2px;
  }

  .db-progress-block {
    display: flex;
    flex-direction: column;
    gap: 5px;
    min-width: 0;
  }

  .db-progress {
    height: 7px;
    border-radius: 999px;
    background: var(--panel-2);
    border: 1px solid var(--border-soft);
    overflow: hidden;
  }

  .db-progress > span {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width 0.2s ease;
  }

  .db-progress-text {
    color: var(--muted);
    font-size: 11px;
    overflow-wrap: anywhere;
  }

  .db-builder-error {
    color: var(--danger);
    font-size: 11.5px;
    overflow-wrap: anywhere;
  }

  .db-ref-row {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px;
    min-width: 0;
  }

  @media (max-width: 640px) {
    .db-ref-row {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .db-ref-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .db-ref-field select {
    width: 100%;
    min-width: 0;
  }

  .db-builder-result {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
    padding-top: 8px;
    border-top: 1px solid var(--border-soft);
  }

  .db-summary {
    font-size: 12px;
    font-weight: 600;
  }

  .db-diff-wrap {
    max-width: 100%;
    overflow-x: auto;
    border: 1px solid var(--border-soft);
    border-radius: var(--radius);
  }

  .db-diff-table {
    width: 100%;
    border-collapse: collapse;
    font-size: 11px;
  }

  .db-diff-table th,
  .db-diff-table td {
    padding: 5px 7px;
    text-align: left;
    border-bottom: 1px solid var(--border-soft);
    vertical-align: top;
  }

  .db-diff-table th {
    color: var(--muted);
    font-weight: 600;
    white-space: nowrap;
  }

  .db-diff-table tr:last-child td {
    border-bottom: 0;
  }

  .db-diff-table td.mono {
    font-family: var(--mono);
    overflow-wrap: anywhere;
  }
</style>