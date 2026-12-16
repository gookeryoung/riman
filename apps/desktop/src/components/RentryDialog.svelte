<script lang="ts">
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { status } from "$lib/stores/status.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { RentryImportResult, RentryUploadResult } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  let link = $state("");
  let importing = $state(false);
  let importError = $state<string | null>(null);
  let importResult = $state<RentryImportResult | null>(null);

  let uploading = $state(false);
  let uploadError = $state<string | null>(null);
  let uploadOversize = $state(false);
  let uploadResult = $state<RentryUploadResult | null>(null);

  const activeCount = $derived(app.bootstrap?.counts.active ?? 0);

  async function importList(): Promise<void> {
    const value = link.trim();
    if (!value) {
      importError = t("rentry.import.empty");
      return;
    }
    importing = true;
    importError = null;
    try {
      const result = await getApi().importRentry(value);
      importResult = result;
      mods.dirty = true;
      await Promise.all([mods.refreshAll(), app.refreshBootstrap()]);
      status.set(t("rentry.import.done", { active: result.active.length }), "info", 4000);
      toasts.push(t("rentry.import.done", { active: result.active.length }), "success");
    } catch (error) {
      importError = errorMessage(error);
      toasts.push(importError, "error");
    } finally {
      importing = false;
    }
  }

  async function uploadList(truncate: boolean): Promise<void> {
    uploading = true;
    uploadError = null;
    uploadOversize = false;
    try {
      const result = await getApi().uploadRentry({ truncate });
      uploadResult = result;
      status.set(t("rentry.upload.done", { count: result.mod_count }), "info", 4000);
      toasts.push(t("rentry.upload.done", { count: result.mod_count }), "success");
    } catch (error) {
      const message = errorMessage(error);
      uploadError = message;
      uploadOversize = message.includes("truncate: true");
      if (!uploadOversize) toasts.push(message, "error");
    } finally {
      uploading = false;
    }
  }

  async function copyUrl(): Promise<void> {
    if (!uploadResult) return;
    try {
      await navigator.clipboard.writeText(uploadResult.url);
      toasts.push(t("action.copied"), "success", 1600);
    } catch {
      toasts.push(t("status.failed", { message: uploadResult.url }), "error");
    }
  }
</script>

<Modal title={t("rentry.title")} wide onclose={onclose}>
  <div class="rentry">
    <section class="rentry-card">
      <header class="rentry-card-head">
        <span class="rentry-card-icon"><Icon name="download" size={17} /></span>
        <div class="rentry-card-copy">
          <h3 class="rentry-heading">{t("rentry.import.title")}</h3>
          <p class="rentry-hint">{t("rentry.import.hint")}</p>
        </div>
      </header>

      <form class="rentry-form" onsubmit={(event) => { event.preventDefault(); void importList(); }}>
        <div class="rentry-input-wrap">
          <Icon name="file-text" size={14} />
          <input
            class="rentry-input"
            type="url"
            inputmode="url"
            spellcheck="false"
            autocomplete="off"
            aria-label={t("rentry.import.placeholder")}
            placeholder={t("rentry.import.placeholder")}
            bind:value={link}
            disabled={importing || settings.readOnly}
          />
        </div>
        <button
          class="btn primary rentry-submit"
          type="submit"
          disabled={importing || settings.readOnly || !link.trim()}
        >
          <Icon name="download" size={15} />
          {importing ? t("rentry.import.importing") : t("rentry.import.action")}
        </button>
      </form>

      {#if settings.readOnly}
        <p class="rentry-note">
          <Icon name="info" size={13} />
          <span>{t("tools.read_only")}</span>
        </p>
      {/if}

      {#if importError}
        <p class="rentry-error" role="alert">
          <Icon name="error" size={14} />
          <span>{t("rentry.import.error", { message: importError })}</span>
        </p>
      {/if}

      {#if importResult}
        <div class="rentry-result" role="status">
          <div class="rentry-result-head">
            <span class="rentry-result-mark"><Icon name="check" size={12} /></span>
            <span class="rentry-result-title">{t("rentry.import.result_title")}</span>
          </div>
          <p class="rentry-summary">
            {t("rentry.import.summary", {
              active: importResult.active.length,
              inactive: importResult.inactive.length,
              missing: importResult.missing.length,
              not_installed: importResult.not_installed.length,
              skipped: importResult.skipped_invalid.length,
            })}
          </p>
          {#if importResult.missing.length > 0}
            <div class="rentry-list">
              <span class="rentry-list-label">{t("rentry.import.missing_list")}</span>
              <code>{importResult.missing.join(", ")}</code>
            </div>
          {/if}
          {#if importResult.not_installed.length > 0}
            <div class="rentry-list">
              <span class="rentry-list-label">{t("rentry.import.not_installed_list")}</span>
              <code>{importResult.not_installed.join(", ")}</code>
            </div>
          {/if}
          {#if importResult.skipped_invalid.length > 0}
            <div class="rentry-list">
              <span class="rentry-list-label">{t("rentry.import.skipped_list")}</span>
              <code>{importResult.skipped_invalid.join(", ")}</code>
            </div>
          {/if}
          <p class="rentry-note">
            <Icon name="info" size={13} />
            <span>{t("rentry.import.needs_save")}</span>
          </p>
        </div>
      {/if}
    </section>

    <section class="rentry-card">
      <header class="rentry-card-head">
        <span class="rentry-card-icon"><Icon name="upload" size={17} /></span>
        <div class="rentry-card-copy">
          <h3 class="rentry-heading">{t("rentry.upload.title")}</h3>
          <p class="rentry-hint">{t("rentry.upload.hint", { count: activeCount })}</p>
        </div>
      </header>

      <div class="rentry-upload-row">
        <span class="rentry-pill">
          <Icon name="layers" size={13} />
          {t("list.active", { count: activeCount })}
        </span>
        <button
          class="btn primary rentry-submit"
          onclick={() => void uploadList(false)}
          disabled={uploading}
        >
          <Icon name="upload" size={15} />
          {uploading ? t("rentry.upload.uploading") : t("rentry.upload.action")}
        </button>
      </div>

      {#if uploadOversize}
        <div class="rentry-warning" role="alert">
          <p>{t("rentry.upload.oversize")}</p>
          <button
            class="btn"
            onclick={() => void uploadList(true)}
            disabled={uploading}
          >
            {t("rentry.upload.truncate")}
          </button>
        </div>
      {:else if uploadError}
        <p class="rentry-error" role="alert">
          <Icon name="error" size={14} />
          <span>{t("rentry.upload.error", { message: uploadError })}</span>
        </p>
      {/if}

      {#if uploadResult}
        <div class="rentry-result" role="status">
          <div class="rentry-result-head">
            <span class="rentry-result-mark"><Icon name="check" size={12} /></span>
            <span class="rentry-result-title">{t("rentry.upload.result_title")}</span>
          </div>
          <p class="rentry-summary">
            {t("rentry.upload.summary", { count: uploadResult.mod_count })}
          </p>
          {#if uploadResult.truncated}
            <p class="rentry-truncated">
              <Icon name="warning" size={12} />
              <span>{t("rentry.upload.truncated")}</span>
            </p>
          {/if}
          <div class="rentry-link">
            <a href={uploadResult.url} target="_blank" rel="noreferrer">{uploadResult.url}</a>
            <button class="btn sm" onclick={() => void copyUrl()}>
              <Icon name="copy" size={13} />
              {t("rentry.upload.copy")}
            </button>
          </div>
        </div>
      {/if}
    </section>
  </div>
</Modal>

<style>
  .rentry {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(290px, 1fr));
    gap: 12px;
    align-items: stretch;
  }

  .rentry-card {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
    padding: 14px;
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    background: var(--panel-2);
  }

  .rentry-card-head {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    min-width: 0;
  }

  .rentry-card-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: 0 0 auto;
    width: 32px;
    height: 32px;
    border-radius: 8px;
    background: var(--accent-soft);
    color: var(--accent);
  }

  .rentry-card-copy {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .rentry-heading {
    margin: 0;
    font-size: 13.5px;
    font-weight: 650;
    line-height: 1.3;
  }

  .rentry-hint {
    margin: 0;
    color: var(--muted);
    font-size: 11.5px;
    line-height: 1.55;
  }

  .rentry-form {
    display: flex;
    align-items: stretch;
    gap: 8px;
  }

  .rentry-input-wrap {
    display: flex;
    align-items: center;
    gap: 7px;
    flex: 1 1 0;
    min-width: 0;
    height: 32px;
    padding: 0 9px;
    border: 1px solid var(--border);
    border-radius: 7px;
    background: var(--panel);
    color: var(--faint);
    transition: border-color 0.15s ease, box-shadow 0.15s ease;
  }

  .rentry-input-wrap:focus-within {
    border-color: var(--accent);
    box-shadow: 0 0 0 2px var(--accent-soft);
  }

  .rentry-input {
    flex: 1 1 auto;
    min-width: 0;
    height: 100%;
    padding: 0;
    border: 0;
    outline: none;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 12.5px;
  }

  .rentry-input::placeholder {
    color: var(--faint);
  }

  .rentry-submit {
    height: 32px;
    flex: 0 0 auto;
  }

  .rentry-upload-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .rentry-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 9px;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--panel);
    color: var(--muted);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .rentry-note {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    margin: 0;
    color: var(--muted);
    font-size: 11.5px;
    line-height: 1.5;
  }

  .rentry-note :global(.icon),
  .rentry-error :global(.icon),
  .rentry-truncated :global(.icon) {
    flex: 0 0 auto;
    margin-top: 1px;
  }

  .rentry-error {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    margin: 0;
    padding: 8px 10px;
    border-radius: 7px;
    background: var(--danger-soft);
    color: var(--danger);
    font-size: 12px;
    line-height: 1.45;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .rentry-result {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--panel);
    font-size: 12px;
  }

  .rentry-result p {
    margin: 0;
  }

  .rentry-result-head {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .rentry-result-mark {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: var(--ok-soft);
    color: var(--ok);
    flex: 0 0 auto;
  }

  .rentry-result-title {
    font-weight: 650;
  }

  .rentry-summary {
    color: var(--text);
    line-height: 1.5;
    font-variant-numeric: tabular-nums;
  }

  .rentry-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .rentry-list-label {
    color: var(--muted);
    font-size: 11px;
  }

  .rentry-list code {
    display: block;
    max-height: 96px;
    overflow-y: auto;
    padding: 6px 8px;
    border-radius: 5px;
    background: var(--bg);
    color: var(--text);
    font-family: var(--mono);
    font-size: 11px;
    line-height: 1.45;
    overflow-wrap: anywhere;
  }

  .rentry-warning {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    padding: 10px 12px;
    border-radius: var(--radius);
    background: var(--warning-soft);
    color: var(--warning);
    font-size: 12px;
    line-height: 1.5;
  }

  .rentry-warning p {
    margin: 0;
  }

  .rentry-truncated {
    display: flex;
    align-items: flex-start;
    gap: 5px;
    color: var(--warning);
    font-size: 11.5px;
    line-height: 1.45;
  }

  .rentry-link {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    padding-top: 2px;
  }

  .rentry-link a {
    flex: 1 1 140px;
    min-width: 0;
    color: var(--accent);
    font-family: var(--mono);
    font-size: 11.5px;
    overflow-wrap: anywhere;
    text-decoration: none;
  }

  .rentry-link a:hover {
    text-decoration: underline;
  }
</style>