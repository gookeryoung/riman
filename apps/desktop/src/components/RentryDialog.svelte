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

  let tab = $state<"import" | "upload">("import");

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
      if (result.changed) mods.dirty = true;
      await Promise.all([mods.refreshAll(), app.refreshBootstrap()]);
      status.set(t("rentry.import.done", { active: result.active.length }), "success", 4000);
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
      status.set(t("rentry.upload.done", { count: result.mod_count }), "success", 4000);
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

{#snippet footer()}
  <button class="btn ghost" type="button" onclick={onclose}>
    {t("action.close")}
  </button>
  {#if tab === "import"}
    <button
      class="btn primary"
      type="button"
      onclick={() => void importList()}
      disabled={importing || settings.readOnly || !link.trim()}
    >
      <Icon name="download" size={14} />
      {importing ? t("rentry.import.importing") : t("rentry.import.action")}
    </button>
  {:else}
    <button
      class="btn primary"
      type="button"
      onclick={() => void uploadList(false)}
      disabled={uploading}
    >
      <Icon name="upload" size={14} />
      {uploading ? t("rentry.upload.uploading") : t("rentry.upload.action")}
    </button>
  {/if}
{/snippet}

<Modal title={t("rentry.title")} width="600px" onclose={onclose} footer={footer}>
  <div class="dlg-tabs" role="tablist" aria-label={t("rentry.title")}>
    <button
      type="button"
      role="tab"
      class="dlg-tab"
      class:active={tab === "import"}
      aria-selected={tab === "import"}
      onclick={() => (tab = "import")}
    >
      <Icon name="download" size={14} />
      {t("rentry.import.title")}
    </button>
    <button
      type="button"
      role="tab"
      class="dlg-tab"
      class:active={tab === "upload"}
      aria-selected={tab === "upload"}
      onclick={() => (tab = "upload")}
    >
      <Icon name="upload" size={14} />
      {t("rentry.upload.title")}
    </button>
  </div>

  {#if tab === "import"}
    <p class="dlg-hint">{t("rentry.import.hint")}</p>
    <form
      class="rentry-form"
      onsubmit={(event) => {
        event.preventDefault();
        void importList();
      }}
    >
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
    </form>

    {#if settings.readOnly}
      <p class="dlg-notice warning">
        <Icon name="info" size={14} />
        <span>{t("tools.read_only")}</span>
      </p>
    {/if}

    {#if importError}
      <p class="dlg-error" role="alert">
        <Icon name="error" size={14} />
        <span>{t("rentry.import.error", { message: importError })}</span>
      </p>
    {/if}

    {#if importResult}
      <div class="dlg-panel" role="status">
        <div class="dlg-result-head">
          <span class="dlg-result-mark"><Icon name="check" size={12} /></span>
          <span class="dlg-result-title">{t("rentry.import.result_title")}</span>
        </div>
        <p class="dlg-summary">
          {t("rentry.import.summary", {
            active: importResult.active.length,
            inactive: importResult.inactive.length,
            missing: importResult.missing.length,
            not_installed: importResult.not_installed.length,
            skipped: importResult.skipped_invalid.length,
          })}
        </p>
        {#if importResult.missing.length > 0}
          <div class="dlg-list">
            <span class="dlg-list-label">{t("rentry.import.missing_list")}</span>
            <code class="dlg-code">{importResult.missing.join(", ")}</code>
          </div>
        {/if}
        {#if importResult.not_installed.length > 0}
          <div class="dlg-list">
            <span class="dlg-list-label">{t("rentry.import.not_installed_list")}</span>
            <code class="dlg-code">{importResult.not_installed.join(", ")}</code>
          </div>
        {/if}
        {#if importResult.skipped_invalid.length > 0}
          <div class="dlg-list">
            <span class="dlg-list-label">{t("rentry.import.skipped_list")}</span>
            <code class="dlg-code">{importResult.skipped_invalid.join(", ")}</code>
          </div>
        {/if}
        <p class="dlg-note">
          <Icon name="info" size={13} />
          <span>{t("rentry.import.needs_save")}</span>
        </p>
      </div>
    {/if}
  {:else}
    <div class="dlg-panel">
      <div class="rentry-upload-row">
        <span class="rentry-upload-icon"><Icon name="layers" size={17} /></span>
        <div class="rentry-upload-copy">
          <span class="rentry-pill">{t("list.active", { count: activeCount })}</span>
          <p class="dlg-hint">{t("rentry.upload.hint", { count: activeCount })}</p>
        </div>
      </div>
    </div>

    {#if uploadOversize}
      <div class="dlg-notice warning" role="alert">
        <Icon name="warning" size={14} />
        <div class="rentry-oversize-copy">
          <p>{t("rentry.upload.oversize")}</p>
          <button
            class="btn sm"
            type="button"
            onclick={() => void uploadList(true)}
            disabled={uploading}
          >
            {t("rentry.upload.truncate")}
          </button>
        </div>
      </div>
    {:else if uploadError}
      <p class="dlg-error" role="alert">
        <Icon name="error" size={14} />
        <span>{t("rentry.upload.error", { message: uploadError })}</span>
      </p>
    {/if}

    {#if uploadResult}
      <div class="dlg-panel" role="status">
        <div class="dlg-result-head">
          <span class="dlg-result-mark"><Icon name="check" size={12} /></span>
          <span class="dlg-result-title">{t("rentry.upload.result_title")}</span>
        </div>
        <p class="dlg-summary">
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
          <button class="btn sm" type="button" onclick={() => void copyUrl()}>
            <Icon name="copy" size={13} />
            {t("rentry.upload.copy")}
          </button>
        </div>
      </div>
    {/if}
  {/if}
</Modal>

<style>
  .rentry-form {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .rentry-input-wrap {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 34px;
    padding: 0 10px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--bg);
    color: var(--faint);
    transition:
      border-color 120ms ease,
      box-shadow 120ms ease;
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

  .rentry-input:disabled {
    opacity: 0.55;
    cursor: not-allowed;
  }

  .rentry-upload-row {
    display: flex;
    align-items: flex-start;
    gap: 10px;
  }

  .rentry-upload-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: 0 0 auto;
    width: 34px;
    height: 34px;
    border-radius: 9px;
    background: var(--accent-soft);
    color: var(--accent);
  }

  .rentry-upload-copy {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 7px;
    min-width: 0;
  }

  .rentry-pill {
    display: inline-flex;
    align-items: center;
    height: 24px;
    padding: 0 9px;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--panel);
    color: var(--text);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .rentry-oversize-copy {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    min-width: 0;
  }

  .rentry-oversize-copy p {
    margin: 0;
  }

  .rentry-truncated {
    display: flex;
    align-items: flex-start;
    gap: 5px;
    margin: 0;
    color: var(--warning);
    font-size: 11.5px;
    line-height: 1.45;
  }

  .rentry-link {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .rentry-link a {
    flex: 1 1 180px;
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

  .rentry-truncated :global(.icon) {
    flex: 0 0 auto;
    margin-top: 1px;
  }
</style>