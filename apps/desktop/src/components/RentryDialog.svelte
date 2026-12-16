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
    <section class="rentry-section">
      <h3 class="rentry-heading">{t("rentry.import.title")}</h3>
      <p class="field-hint">{t("rentry.import.hint")}</p>
      <form class="rentry-row" onsubmit={(event) => { event.preventDefault(); void importList(); }}>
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
        <button
          class="btn primary"
          type="submit"
          disabled={importing || settings.readOnly || !link.trim()}
        >
          <Icon name="download" size={15} />
          {importing ? t("rentry.import.importing") : t("rentry.import.action")}
        </button>
      </form>
      {#if settings.readOnly}
        <p class="field-hint">{t("tools.read_only")}</p>
      {/if}
      {#if importError}
        <p class="rentry-error" role="alert">{t("rentry.import.error", { message: importError })}</p>
      {/if}
      {#if importResult}
        <div class="rentry-result" role="status">
          <p class="rentry-result-title">{t("rentry.import.result_title")}</p>
          <p>
            {t("rentry.import.summary", {
              active: importResult.active.length,
              inactive: importResult.inactive.length,
              missing: importResult.missing.length,
              not_installed: importResult.not_installed.length,
              skipped: importResult.skipped_invalid.length,
            })}
          </p>
          {#if importResult.missing.length > 0}
            <p class="rentry-list">
              <span>{t("rentry.import.missing_list")}</span>
              <code>{importResult.missing.join(", ")}</code>
            </p>
          {/if}
          {#if importResult.not_installed.length > 0}
            <p class="rentry-list">
              <span>{t("rentry.import.not_installed_list")}</span>
              <code>{importResult.not_installed.join(", ")}</code>
            </p>
          {/if}
          {#if importResult.skipped_invalid.length > 0}
            <p class="rentry-list">
              <span>{t("rentry.import.skipped_list")}</span>
              <code>{importResult.skipped_invalid.join(", ")}</code>
            </p>
          {/if}
          <p class="field-hint">{t("rentry.import.needs_save")}</p>
        </div>
      {/if}
    </section>

    <section class="rentry-section">
      <h3 class="rentry-heading">{t("rentry.upload.title")}</h3>
      <p class="field-hint">{t("rentry.upload.hint", { count: activeCount })}</p>
      <div class="rentry-row">
        <button
          class="btn primary"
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
        <p class="rentry-error" role="alert">{t("rentry.upload.error", { message: uploadError })}</p>
      {/if}
      {#if uploadResult}
        <div class="rentry-result" role="status">
          <p class="rentry-result-title">{t("rentry.upload.result_title")}</p>
          <p>{t("rentry.upload.summary", { count: uploadResult.mod_count })}</p>
          {#if uploadResult.truncated}
            <p class="rentry-warning-text">{t("rentry.upload.truncated")}</p>
          {/if}
          <p class="rentry-link">
            <a href={uploadResult.url} target="_blank" rel="noreferrer">{uploadResult.url}</a>
            <button class="btn tiny" onclick={() => void copyUrl()}>
              <Icon name="copy" size={13} />
              {t("rentry.upload.copy")}
            </button>
          </p>
        </div>
      {/if}
    </section>
  </div>
</Modal>

<style>
  .rentry {
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .rentry-section {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .rentry-heading {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }

  .rentry-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .rentry-input {
    flex: 1;
    min-width: 0;
  }

  .rentry-error {
    margin: 0;
    color: var(--danger);
    font-size: 12px;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .rentry-result {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--panel-2);
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 12px;
  }

  .rentry-result p {
    margin: 0;
  }

  .rentry-result-title {
    font-weight: 600;
  }

  .rentry-list {
    display: flex;
    flex-direction: column;
    gap: 2px;
    color: var(--muted);
  }

  .rentry-list code {
    color: var(--text);
    font-family: var(--mono);
    font-size: 11px;
    overflow-wrap: anywhere;
  }

  .rentry-warning {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
    padding: 10px 12px;
    border-radius: var(--radius);
    background: var(--warning-soft);
    color: var(--warning);
    font-size: 12px;
  }

  .rentry-warning p {
    margin: 0;
    flex: 1 1 220px;
  }

  .rentry-warning-text {
    color: var(--warning);
  }

  .rentry-link {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .rentry-link a {
    color: var(--accent);
    overflow-wrap: anywhere;
  }
</style>