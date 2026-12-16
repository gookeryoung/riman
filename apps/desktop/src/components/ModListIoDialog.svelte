<script lang="ts">
  import { onMount } from "svelte";

  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { status } from "$lib/stores/status.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type {
    ModListExportResult,
    ModListFormat,
    ModListImportResult,
    SteamCollectionImportResult,
    SteamStatus,
  } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  let importFormat = $state<ModListFormat>("modsconfig");
  let importContent = $state("");
  let importing = $state(false);
  let importError = $state<string | null>(null);
  let importResult = $state<ModListImportResult | null>(null);

  let exporting = $state(false);
  let exportError = $state<string | null>(null);
  let exportResult = $state<ModListExportResult | null>(null);
  let exportArea = $state<HTMLTextAreaElement | undefined>(undefined);

  let steam = $state<SteamStatus | null>(null);
  let steamLoading = $state(true);
  let steamInput = $state("");
  let steamBusy = $state(false);
  let steamError = $state<string | null>(null);
  let steamResult = $state<SteamCollectionImportResult | null>(null);

  const canImportCollection = $derived(Boolean(steam?.metadata));

  onMount(() => {
    void loadSteamStatus();
  });

  async function loadSteamStatus(): Promise<void> {
    steamLoading = true;
    try {
      steam = await getApi().getSteamStatus();
    } catch (error) {
      steamError = errorMessage(error);
    } finally {
      steamLoading = false;
    }
  }

  async function onFileSelected(event: Event): Promise<void> {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    importError = null;
    if (file.name.toLowerCase().endsWith(".rws")) importFormat = "save";
    else if (file.name.toLowerCase().endsWith(".xml")) importFormat = "modsconfig";
    try {
      importContent = await file.text();
    } catch (error) {
      importError = t("modio.import.file_failed", { message: errorMessage(error) });
    } finally {
      input.value = "";
    }
  }

  async function importList(): Promise<void> {
    const content = importContent.trim();
    if (!content) {
      importError = t("modio.import.empty");
      return;
    }
    importing = true;
    importError = null;
    try {
      const result = await getApi().importModList(importFormat, content);
      importResult = result;
      mods.dirty = true;
      await Promise.all([mods.refreshAll(), app.refreshBootstrap()]);
      const message = t("modio.import.done", { active: result.active.length });
      status.set(message, "info", 4000);
      toasts.push(message, "success");
    } catch (error) {
      importError = errorMessage(error);
      toasts.push(importError, "error");
    } finally {
      importing = false;
    }
  }

  async function generateExport(): Promise<void> {
    exporting = true;
    exportError = null;
    try {
      exportResult = await getApi().exportModList();
    } catch (error) {
      exportError = errorMessage(error);
      toasts.push(exportError, "error");
    } finally {
      exporting = false;
    }
  }

  async function copyExport(): Promise<void> {
    if (!exportResult) return;
    try {
      await navigator.clipboard.writeText(exportResult.content);
      toasts.push(t("action.copied"), "success", 1600);
    } catch {
      // 某些 WebView 环境没有异步剪贴板，降级为选中文本区再复制。
      const area = exportArea;
      if (!area) {
        toasts.push(t("modio.export.copy_failed"), "error");
        return;
      }
      area.focus();
      area.select();
      try {
        if (document.execCommand("copy")) {
          toasts.push(t("action.copied"), "success", 1600);
        } else {
          toasts.push(t("modio.export.copy_failed"), "error");
        }
      } catch {
        toasts.push(t("modio.export.copy_failed"), "error");
      }
    }
  }

  function downloadExport(): void {
    if (!exportResult) return;
    try {
      const blob = new Blob([exportResult.content], { type: "application/xml" });
      const url = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = url;
      link.download = "ModsConfig.xml";
      link.click();
      URL.revokeObjectURL(url);
      toasts.push(t("modio.export.downloaded"), "success", 1600);
    } catch (error) {
      toasts.push(t("modio.export.error", { message: errorMessage(error) }), "error");
    }
  }

  async function importCollection(): Promise<void> {
    steamError = null;
    const value = steamInput.trim();
    if (!value) {
      steamError = t("integrations.steam.collection.empty");
      return;
    }
    steamBusy = true;
    try {
      const result = await getApi().importSteamCollection(value);
      steamResult = result;
      if (result.appended.length > 0) mods.dirty = true;
      await Promise.all([mods.refreshAll(), app.refreshBootstrap()]);
      const message = t("integrations.steam.collection.done", { count: result.appended.length });
      toasts.push(message, "success");
      status.set(message, "info", 4000);
    } catch (error) {
      steamError = errorMessage(error);
      toasts.push(steamError, "error");
    } finally {
      steamBusy = false;
    }
  }
</script>

<Modal title={t("modio.title")} wide onclose={onclose}>
  <div class="modio">
    <section class="modio-section">
      <h3 class="modio-heading">{t("modio.import.title")}</h3>
      <p class="field-hint">{t("modio.import.hint")}</p>
      <div class="modio-row">
        <div class="modio-formats" role="group" aria-label={t("modio.import.format_label")}>
          <label class="modio-radio">
            <input type="radio" value="modsconfig" bind:group={importFormat} />
            <span>{t("modio.import.format.modsconfig")}</span>
          </label>
          <label class="modio-radio">
            <input type="radio" value="save" bind:group={importFormat} />
            <span>{t("modio.import.format.save")}</span>
          </label>
        </div>
        <label class="btn tiny modio-file">
          <Icon name="folder" size={13} />
          {t("modio.import.file")}
          <input
            type="file"
            accept=".xml,.rws,text/xml,application/xml"
            onchange={(event) => void onFileSelected(event)}
            disabled={importing || settings.readOnly}
          />
        </label>
      </div>
      <textarea
        class="modio-textarea"
        rows="6"
        spellcheck="false"
        aria-label={t("modio.import.placeholder")}
        placeholder={t("modio.import.placeholder")}
        bind:value={importContent}
        disabled={importing || settings.readOnly}
      ></textarea>
      <div class="modio-row">
        <button
          class="btn primary"
          onclick={() => void importList()}
          disabled={importing || settings.readOnly || !importContent.trim()}
        >
          <Icon name="download" size={15} />
          {importing ? t("modio.import.importing") : t("modio.import.action")}
        </button>
        {#if settings.readOnly}
          <span class="field-hint">{t("tools.read_only")}</span>
        {/if}
      </div>
      {#if importError}
        <p class="modio-error" role="alert">{t("modio.import.error", { message: importError })}</p>
      {/if}
      {#if importResult}
        <div class="modio-result" role="status">
          <p class="modio-result-title">{t("modio.import.result_title")}</p>
          <p>
            {t("modio.import.summary", {
              active: importResult.active.length,
              inactive: importResult.inactive.length,
              missing: importResult.missing.length,
              skipped: importResult.skipped.length,
            })}
          </p>
          {#if importResult.missing.length > 0}
            <p class="modio-list">
              <span>{t("modio.import.missing_list")}</span>
              <code>{importResult.missing.join(", ")}</code>
            </p>
          {/if}
          {#if importResult.skipped.length > 0}
            <p class="modio-list">
              <span>{t("modio.import.skipped_list")}</span>
              <code>{importResult.skipped.join(", ")}</code>
            </p>
          {/if}
          <p class="field-hint">{t("modio.import.needs_save")}</p>
        </div>
      {/if}
    </section>

    <section class="modio-section">
      <h3 class="modio-heading">{t("modio.export.title")}</h3>
      <p class="field-hint">{t("modio.export.hint")}</p>
      <div class="modio-row">
        <button
          class="btn"
          onclick={() => void generateExport()}
          disabled={exporting}
        >
          <Icon name="upload" size={15} />
          {exporting ? t("modio.export.generating") : t("modio.export.action")}
        </button>
      </div>
      {#if exportError}
        <p class="modio-error" role="alert">{t("modio.export.error", { message: exportError })}</p>
      {/if}
      {#if exportResult}
        <textarea
          class="modio-textarea mono"
          rows="6"
          readonly
          spellcheck="false"
          aria-label={t("modio.export.output_label")}
          bind:this={exportArea}
          value={exportResult.content}
        ></textarea>
        <div class="modio-row">
          <button class="btn" onclick={() => void copyExport()}>
            <Icon name="copy" size={15} />
            {t("modio.export.copy")}
          </button>
          <button class="btn primary" onclick={downloadExport}>
            <Icon name="download" size={15} />
            {t("modio.export.download")}
          </button>
        </div>
      {/if}
    </section>

    <section class="modio-section">
      <h3 class="modio-heading">{t("modio.steam.title")}</h3>
      <p class="field-hint">{t("modio.steam.hint")}</p>
      {#if steamLoading}
        <p class="field-hint">{t("integrations.loading")}</p>
      {:else}
        <div class="modio-row">
          <input
            class="modio-input"
            type="text"
            spellcheck="false"
            autocomplete="off"
            aria-label={t("integrations.steam.collection.placeholder")}
            placeholder={t("integrations.steam.collection.placeholder")}
            bind:value={steamInput}
            disabled={steamBusy || settings.readOnly || !canImportCollection}
          />
          <button
            class="btn"
            onclick={() => void importCollection()}
            disabled={steamBusy || settings.readOnly || !canImportCollection}
          >
            {t("integrations.steam.collection.action")}
          </button>
        </div>
        {#if steam && !steam.metadata}
          <p class="field-hint">{t("integrations.steam.collection.unavailable")}</p>
        {/if}
      {/if}
      {#if steamResult}
        <div class="modio-result" role="status">
          <p class="modio-result-title">{t("integrations.steam.collection.result_title")}</p>
          <p>
            {t("integrations.steam.collection.summary", {
              collections: steamResult.collections.length,
              members: steamResult.members.length,
              appended: steamResult.appended.length,
              already_active: steamResult.already_active.length,
              not_installed: steamResult.not_installed.length,
              skipped_invalid: steamResult.skipped_invalid.length,
            })}
          </p>
        </div>
      {/if}
      {#if steamError}
        <p class="modio-error" role="alert">{steamError}</p>
      {/if}
    </section>
  </div>
</Modal>

<style>
  .modio {
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .modio-section {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .modio-heading {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }

  .modio-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .modio-formats {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 12px;
    flex: 1;
    min-width: 0;
  }

  .modio-radio {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12.5px;
    cursor: pointer;
  }

  .modio-file {
    position: relative;
    overflow: hidden;
  }

  .modio-file input {
    position: absolute;
    inset: 0;
    opacity: 0;
    cursor: pointer;
  }

  .modio-input {
    flex: 1;
    min-width: 0;
  }

  .modio-textarea {
    width: 100%;
    box-sizing: border-box;
    resize: vertical;
    min-height: 96px;
  }

  .modio-textarea.mono {
    font-family: var(--mono);
    font-size: 11.5px;
  }

  .modio-error {
    margin: 0;
    color: var(--danger);
    font-size: 12px;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .modio-result {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--panel-2);
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 12px;
  }

  .modio-result p {
    margin: 0;
  }

  .modio-result-title {
    font-weight: 600;
  }

  .modio-list {
    display: flex;
    flex-direction: column;
    gap: 2px;
    color: var(--muted);
  }

  .modio-list code {
    color: var(--text);
    font-family: var(--mono);
    font-size: 11px;
    overflow-wrap: anywhere;
  }
</style>