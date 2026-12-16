<script lang="ts">
  /** 首次启动迁移向导（ADR 0014）：全屏阻断常规界面，只允许迁移或全新开始。 */
  import { formatBytes } from "$lib/format";
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import type { MigrationMode } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  let mode = $state<MigrationMode>("full");
  let confirmFresh = $state(false);

  const health = $derived(app.migrationHealth);
  const legacyRoot = $derived(
    health?.pending_legacy ?? health?.legacy_roots[0] ?? "",
  );
  const otherLegacy = $derived(
    (health?.legacy_roots ?? []).filter((root) => root !== legacyRoot),
  );
  const stats = $derived(health?.legacy_stats ?? null);
  const busy = $derived(app.migrationRunning);
  const progress = $derived(app.migrationProgress);

  const percent = $derived.by(() => {
    if (!progress) return 0;
    if (progress.phase === "done") return 100;
    if (progress.total_bytes > 0) {
      return Math.min(
        100,
        Math.round((progress.copied_bytes / progress.total_bytes) * 100),
      );
    }
    if (
      progress.phase === "rewriting" ||
      progress.phase === "verifying" ||
      progress.phase === "committing"
    ) {
      return 100;
    }
    return 0;
  });

  const phaseLabel = $derived(
    progress ? t(`migration.phase.${progress.phase}`) : "",
  );

  function startMigration(): void {
    if (busy) return;
    confirmFresh = false;
    void app.migrateData(mode);
  }

  function startFresh(): void {
    if (busy) return;
    void app.initializeData();
  }
</script>

<div
  class="migration-screen"
  role="dialog"
  aria-modal="true"
  aria-labelledby="migration-title"
>
  <div class="migration-card">
    <div class="migration-head">
      <span class="migration-glyph"><Icon name="archive" size={22} /></span>
      <div>
        <h1 id="migration-title">{t("migration.title")}</h1>
        <p class="migration-lead">{t("migration.description")}</p>
      </div>
    </div>

    <div class="migration-info">
      <div class="migration-row">
        <span class="migration-label">{t("migration.legacy_root")}</span>
        <code class="migration-path">{legacyRoot || "—"}</code>
      </div>
      <div class="migration-row">
        <span class="migration-label">{t("migration.target_root")}</span>
        <code class="migration-path">{health?.data_root ?? "—"}</code>
      </div>
      <div class="migration-row">
        <span class="migration-label">{t("migration.legacy_size")}</span>
        <span class="migration-value">
          {stats
            ? t("migration.legacy_size_value", {
                files: stats.files,
                size: formatBytes(stats.bytes),
              })
            : t("migration.unknown")}
        </span>
      </div>
      {#if otherLegacy.length > 0}
        <div class="migration-row">
          <span class="migration-label">{t("migration.other_legacy")}</span>
          <div class="migration-other">
            {#each otherLegacy as root (root)}
              <code class="migration-path">{root}</code>
            {/each}
          </div>
        </div>
      {/if}
    </div>

    <fieldset class="migration-modes" disabled={busy}>
      <legend>{t("migration.mode_title")}</legend>
      <label class="migration-mode" class:active={mode === "full"}>
        <input
          type="radio"
          name="migration-mode"
          value="full"
          bind:group={mode}
        />
        <span class="migration-mode-copy">
          <strong>{t("migration.mode.full.title")}</strong>
          <span>{t("migration.mode.full.desc")}</span>
        </span>
      </label>
      <label class="migration-mode" class:active={mode === "config"}>
        <input
          type="radio"
          name="migration-mode"
          value="config"
          bind:group={mode}
        />
        <span class="migration-mode-copy">
          <strong>{t("migration.mode.config.title")}</strong>
          <span>{t("migration.mode.config.desc")}</span>
        </span>
      </label>
    </fieldset>

    {#if busy || progress}
      <div class="migration-progress" aria-live="polite">
        <div class="migration-progress-head">
          <span>{phaseLabel}</span>
          {#if progress}
            <span class="migration-progress-num">
              {percent}% · {formatBytes(progress.copied_bytes)} / {formatBytes(
                progress.total_bytes,
              )}
            </span>
          {/if}
        </div>
        <div
          class="migration-bar"
          role="progressbar"
          aria-valuemin="0"
          aria-valuemax="100"
          aria-valuenow={percent}
        >
          <div class="migration-bar-fill" style={`width: ${percent}%`}></div>
        </div>
        {#if progress && progress.files_total > 0}
          <div class="migration-progress-sub">
            {t("migration.files_progress", {
              done: progress.files_done,
              total: progress.files_total,
            })}
          </div>
        {/if}
      </div>
    {/if}

    {#if app.migrationError}
      <div class="migration-error" role="alert">
        <Icon name="error" size={16} />
        <div>
          <strong>{t("migration.failed")}</strong>
          <p>{app.migrationError}</p>
          <p class="migration-hint">{t("migration.failed_hint")}</p>
        </div>
      </div>
    {/if}

    {#if confirmFresh}
      <div
        class="migration-confirm"
        role="alertdialog"
        aria-label={t("migration.fresh_confirm_title")}
      >
        <strong>{t("migration.fresh_confirm_title")}</strong>
        <p>{t("migration.fresh_confirm_desc")}</p>
        <div class="migration-actions">
          <button class="btn primary" onclick={startFresh} disabled={busy}>
            {t("migration.fresh_confirm_action")}
          </button>
          <button
            class="btn ghost"
            onclick={() => (confirmFresh = false)}
            disabled={busy}
          >
            {t("action.cancel")}
          </button>
        </div>
      </div>
    {:else}
      <div class="migration-actions">
        <button class="btn primary" onclick={startMigration} disabled={busy}>
          <Icon name="archive" size={15} />
          {busy ? t("migration.running") : t("migration.start")}
        </button>
        <button
          class="btn"
          onclick={() => (confirmFresh = true)}
          disabled={busy}
        >
          {t("migration.fresh")}
        </button>
      </div>
    {/if}

    <div class="migration-foot">
      <p>{t("migration.keep_old")}</p>
      <p>
        {t("migration.use_legacy_prefix")}
        <code>RIMSORT_HOME={legacyRoot || "<旧目录>"}</code>
      </p>
    </div>
  </div>
</div>