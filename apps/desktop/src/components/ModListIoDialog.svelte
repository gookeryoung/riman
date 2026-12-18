<script lang="ts">
  import { onMount } from "svelte";

  import ConfirmDialog from "./ConfirmDialog.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { formatBytes } from "$lib/format";
  import { i18n, t } from "$lib/i18n/index.svelte";
  import { nativeSaveModlistExport } from "$lib/runtime";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { steamStatus } from "$lib/stores/steam.svelte";
  import { status } from "$lib/stores/status.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import {
    runSteamSubscription,
    subscriptionConfirmKey,
    subscriptionMessageKey,
    subscriptionTitleKey,
  } from "$lib/steamSubscriptions";
  import type {
    ModListExportFormat,
    ModListExportResult,
    ModListFormat,
    ModListImportMode,
    ModListImportResult,
    SteamCollectionImportResult,
    SteamStatus,
    SteamSubscriptionAction,
  } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";
  import { untrack } from "svelte";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    onclose: () => void;
    initialTab?: "import" | "export" | "steam";
  }

  let { onclose, initialTab = "import" }: Props = $props();

  let tab = $state<"import" | "export" | "steam">(untrack(() => initialTab));

  let importFormat = $state<ModListFormat>("modsconfig");
  let importMode = $state<ModListImportMode>("replace");
  let importContent = $state("");
  let importFile = $state<File | null>(null);
  let importing = $state(false);
  let importError = $state<string | null>(null);
  let importResult = $state<ModListImportResult | null>(null);

  let exportFormat = $state<ModListExportFormat>("modsconfig");
  let exporting = $state(false);
  let savingExport = $state(false);
  let exportError = $state<string | null>(null);
  let exportResult = $state<ModListExportResult | null>(null);
  let exportArea = $state<HTMLTextAreaElement | undefined>(undefined);
  const saveNativeExport = nativeSaveModlistExport();

  let steam = $state<SteamStatus | null>(null);
  let steamLoading = $state(true);
  let steamInput = $state("");
  let steamBusy = $state(false);
  let steamError = $state<string | null>(null);
  let steamResult = $state<SteamCollectionImportResult | null>(null);
  let confirmSub = $state<{
    action: SteamSubscriptionAction;
    pfids: string[];
  } | null>(null);

  const canImportCollection = $derived(Boolean(steam?.metadata));
  const locale = $derived(i18n.locale === "zh" ? "zh-CN" : "en-US");
  const canImport = $derived(
    (importFormat === "save" && importFile !== null) || importContent.trim().length > 0,
  );
  const missingPfids = $derived([
    ...new Set(
      (importResult?.missing_items ?? [])
        .map((item) => item.published_file_id)
        .filter((pfid): pfid is string => Boolean(pfid)),
    ),
  ]);

  onMount(() => {
    void loadSteamStatus();
    void steamStatus.load();
  });

  async function requestSubscribe(pfids: string[]): Promise<void> {
    if (!(await steamStatus.refreshIfNeeded())) {
      toasts.push(t(steamStatus.subscriptionHint), "error", 2600);
      return;
    }
    if (pfids.length === 0) return;
    confirmSub = { action: "subscribe", pfids };
  }

  function confirmSubscription(): void {
    const request = confirmSub;
    confirmSub = null;
    if (request) void runSteamSubscription(request.action, request.pfids);
  }

  async function requestDownload(pfids: string[]): Promise<void> {
    const ids = [...new Set(pfids.map((value) => value.trim()).filter((id) => /^\d+$/.test(id)))];
    if (ids.length === 0) return;
    if (!steam?.download) {
      const message = t("integrations.steam.download.unavailable");
      toasts.push(message, "error", 3000);
      status.set(t("status.failed", { message }), "error");
      return;
    }
    try {
      await getApi().downloadSteam(ids);
      const message = t("integrations.steam.download.queued", { count: ids.length });
      status.set(message, "success", 4000);
      toasts.push(message, "success");
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
    }
  }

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

  function resetImportFeedback(): void {
    importError = null;
    importResult = null;
  }

  function onFormatChanged(): void {
    importFile = null;
    resetImportFeedback();
  }

  function clearSelectedFile(): void {
    importFile = null;
    resetImportFeedback();
  }

  async function onFileSelected(event: Event): Promise<void> {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    resetImportFeedback();
    const name = file.name.toLowerCase();
    try {
      if (name.endsWith(".rws")) {
        // 存档可能数百 MB：不读进页面 / textarea，导入时直接上传字节交给服务端流式解析。
        importFormat = "save";
        importFile = file;
        importContent = "";
      } else {
        if (name.endsWith(".xml")) importFormat = "modsconfig";
        else if (name.endsWith(".txt")) importFormat = "share";
        importFile = null;
        importContent = await file.text();
      }
    } catch (error) {
      importError = t("modio.import.file_failed", { message: errorMessage(error) });
    } finally {
      input.value = "";
    }
  }

  async function importList(): Promise<void> {
    const saveFile = importFormat === "save" ? importFile : null;
    if (!saveFile && !importContent.trim()) {
      importError = t("modio.import.empty");
      return;
    }
    importing = true;
    importError = null;
    try {
      const result = saveFile
        ? await getApi().importModListUpload("save", saveFile, importMode)
        : await getApi().importModList(importFormat, importContent.trim(), importMode);
      importResult = result;
      if (result.changed) mods.dirty = true;
      await Promise.all([mods.refreshAll(), app.refreshBootstrap()]);
      const message =
        result.mode === "append"
          ? t("modio.import.done_append", { count: result.appended.length })
          : t("modio.import.done", { active: result.active.length });
      status.set(message, "success", 4000);
      toasts.push(message, "success");
    } catch (error) {
      importError = errorMessage(error);
      toasts.push(importError, "error");
    } finally {
      importing = false;
    }
  }

  function onExportFormatChanged(): void {
    exportError = null;
    exportResult = null;
  }

  async function generateExport(): Promise<void> {
    exporting = true;
    exportError = null;
    try {
      exportResult = await getApi().exportModList(exportFormat);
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

  async function saveExport(): Promise<void> {
    if (!exportResult || !saveNativeExport) return;
    savingExport = true;
    exportError = null;
    try {
      const savedPath = await saveNativeExport(exportResult.content);
      if (savedPath) {
        toasts.push(t("modio.export.saved", { path: savedPath }), "success", 2400);
      }
    } catch (error) {
      exportError = errorMessage(error);
      toasts.push(t("modio.export.error", { message: exportError }), "error");
    } finally {
      savingExport = false;
    }
  }

  function downloadExport(): void {
    if (!exportResult) return;
    const isShare = exportFormat === "share";
    const fileName = isShare ? "riman-share-list.txt" : "ModsConfig.xml";
    try {
      const blob = new Blob([exportResult.content], {
        type: isShare ? "text/plain;charset=utf-8" : "application/xml",
      });
      const url = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = url;
      link.download = fileName;
      link.click();
      URL.revokeObjectURL(url);
      toasts.push(t("modio.export.downloaded_file", { name: fileName }), "success", 1600);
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
      status.set(message, "success", 4000);
    } catch (error) {
      steamError = errorMessage(error);
      toasts.push(steamError, "error");
    } finally {
      steamBusy = false;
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
      disabled={importing || settings.readOnly || !canImport}
    >
      <Icon name="download" size={14} />
      {importing ? t("modio.import.importing") : t("modio.import.action")}
    </button>
  {:else if tab === "export"}
    {#if exportResult}
      <button class="btn ghost" type="button" onclick={() => void copyExport()}>
        <Icon name="copy" size={14} />
        {t("modio.export.copy")}
      </button>
      {#if saveNativeExport && exportFormat === "modsconfig"}
        <button
          class="btn primary"
          type="button"
          onclick={() => void saveExport()}
          disabled={savingExport}
        >
          <Icon name="download" size={14} />
          {savingExport ? t("modio.export.saving") : t("modio.export.save_file")}
        </button>
      {:else}
        <button class="btn primary" type="button" onclick={downloadExport}>
          <Icon name="download" size={14} />
          {exportFormat === "share" ? t("modio.export.download_txt") : t("modio.export.download")}
        </button>
      {/if}
    {:else}
      <button
        class="btn primary"
        type="button"
        onclick={() => void generateExport()}
        disabled={exporting}
      >
        <Icon name="upload" size={14} />
        {exporting
          ? t("modio.export.generating")
          : exportFormat === "share"
            ? t("modio.export.action_share")
            : t("modio.export.action")}
      </button>
    {/if}
  {:else}
    <button
      class="btn primary"
      type="button"
      onclick={() => void importCollection()}
      disabled={steamBusy || settings.readOnly || !canImportCollection}
    >
      <Icon name="layers" size={14} />
      {t("integrations.steam.collection.action")}
    </button>
  {/if}
{/snippet}

<Modal title={t("modio.title")} wide onclose={onclose} footer={footer}>
  <div class="dlg-tabs" role="tablist" aria-label={t("modio.title")}>
    <button
      type="button"
      role="tab"
      class="dlg-tab"
      class:active={tab === "import"}
      aria-selected={tab === "import"}
      onclick={() => (tab = "import")}
    >
      <Icon name="download" size={14} />
      {t("modio.import.title")}
    </button>
    <button
      type="button"
      role="tab"
      class="dlg-tab"
      class:active={tab === "export"}
      aria-selected={tab === "export"}
      onclick={() => (tab = "export")}
    >
      <Icon name="upload" size={14} />
      {t("modio.export.title")}
    </button>
    <button
      type="button"
      role="tab"
      class="dlg-tab"
      class:active={tab === "steam"}
      aria-selected={tab === "steam"}
      onclick={() => (tab = "steam")}
    >
      <Icon name="layers" size={14} />
      {t("modio.steam.title")}
    </button>
  </div>

  {#if tab === "import"}
    <p class="dlg-hint">{t("modio.import.hint")}</p>
    <div class="dlg-panel">
      <div class="modio-toolbar">
        <div class="dlg-field modio-format-field">
          <span>{t("modio.import.format_label")}</span>
          <div class="modio-formats" role="group" aria-label={t("modio.import.format_label")}>
            <label class="modio-radio">
              <input type="radio" value="modsconfig" bind:group={importFormat} onchange={onFormatChanged} />
              <span>{t("modio.import.format.modsconfig")}</span>
            </label>
            <label class="modio-radio">
              <input type="radio" value="save" bind:group={importFormat} onchange={onFormatChanged} />
              <span>{t("modio.import.format.save")}</span>
            </label>
            <label class="modio-radio">
              <input type="radio" value="share" bind:group={importFormat} onchange={onFormatChanged} />
              <span>{t("modio.import.format.share")}</span>
            </label>
          </div>
        </div>
        <div class="dlg-field modio-mode-field">
          <span>{t("modio.import.mode_label")}</span>
          <div class="modio-formats" role="group" aria-label={t("modio.import.mode_label")}>
            <label class="modio-radio">
              <input
                type="radio"
                value="replace"
                bind:group={importMode}
                disabled={importing}
              />
              <span>{t("modio.import.mode.replace")}</span>
            </label>
            <label class="modio-radio">
              <input
                type="radio"
                value="append"
                bind:group={importMode}
                disabled={importing}
              />
              <span>{t("modio.import.mode.append")}</span>
            </label>
          </div>
        </div>
        <label class="btn sm modio-file" class:disabled={importing || settings.readOnly}>
          <Icon name="folder" size={13} />
          {t("modio.import.file")}
          <input
            type="file"
            accept=".xml,.rws,.txt,text/xml,application/xml,text/plain"
            onchange={(event) => void onFileSelected(event)}
            disabled={importing || settings.readOnly}
          />
        </label>
      </div>
      {#if importFormat === "save" && importFile}
        <div class="modio-save-file" role="status">
          <div class="modio-placeholder">
            <span class="modio-placeholder-icon"><Icon name="file-text" size={18} /></span>
            <div class="modio-placeholder-copy">
              <strong>{importFile.name}</strong>
              <p class="dlg-hint">
                {t("modio.import.file_ready", {
                  size: formatBytes(importFile.size, locale),
                })}
              </p>
            </div>
          </div>
          <button
            class="btn sm"
            type="button"
            onclick={clearSelectedFile}
            disabled={importing}
          >
            {t("modio.import.file_clear")}
          </button>
        </div>
      {:else}
        <textarea
          class="dlg-textarea modio-textarea"
          rows="7"
          spellcheck="false"
          aria-label={t("modio.import.placeholder")}
          placeholder={t("modio.import.placeholder")}
          bind:value={importContent}
          disabled={importing || settings.readOnly}
        ></textarea>
      {/if}
    </div>
    {#if settings.readOnly}
      <p class="dlg-notice warning">
        <Icon name="info" size={14} />
        <span>{t("tools.read_only")}</span>
      </p>
    {/if}
    {#if importError}
      <p class="dlg-error" role="alert">
        <Icon name="error" size={14} />
        <span>{t("modio.import.error", { message: importError })}</span>
      </p>
    {/if}
    {#if importResult}
      <div class="dlg-panel" role="status">
        <div class="dlg-result-head">
          <span class="dlg-result-mark"><Icon name="check" size={12} /></span>
          <span class="dlg-result-title">{t("modio.import.result_title")}</span>
        </div>
        <p class="dlg-summary">
          {t("modio.import.summary", {
            active: importResult.active.length,
            inactive: importResult.inactive.length,
            missing: importResult.missing.length,
            skipped: importResult.skipped.length,
          })}
        </p>
        {#if importResult.mode === "append"}
          <p class="dlg-summary">
            {t("modio.import.summary_append", {
              appended: importResult.appended.length,
              already_active: importResult.already_active.length,
            })}
          </p>
        {/if}
        {#if importResult.missing.length > 0}
          <div class="dlg-list">
            <span class="dlg-list-label">{t("modio.import.missing_list")}</span>
            {#if importResult.missing_items.length > 0}
              <div class="modio-missing">
                <ul class="modio-missing-list">
                  {#each importResult.missing_items as item (item.package_id)}
                    <li class="modio-missing-item">
                      <span class="modio-missing-name">
                        {#if item.name}
                          <strong>{item.name}</strong>
                        {/if}
                        <code class="dlg-code">{item.package_id}</code>
                      </span>
                      {#if item.published_file_id}
                        <a
                          class="link"
                          href={`https://steamcommunity.com/sharedfiles/filedetails/?id=${item.published_file_id}`}
                          target="_blank"
                          rel="noopener noreferrer"
                        >
                          {t("detail.open_steam")}
                        </a>
                        <button
                          class="btn sm"
                          type="button"
                          disabled={!steamStatus.canSubscribe}
                          title={steamStatus.canSubscribe
                            ? undefined
                            : t(steamStatus.subscriptionHint)}
                          onclick={() => void requestSubscribe([item.published_file_id!])}
                        >
                          {t("integrations.steam.subscribe")}
                        </button>
                        <button
                          class="btn sm"
                          type="button"
                          disabled={!steam?.download}
                          title={steam?.download
                            ? undefined
                            : t("integrations.steam.download.unavailable")}
                          onclick={() => void requestDownload([item.published_file_id!])}
                        >
                          {t("integrations.steam.download_cap")}
                        </button>
                      {:else}
                        <span class="dlg-hint">{t("modio.import.missing_manual")}</span>
                      {/if}
                    </li>
                  {/each}
                </ul>
                {#if missingPfids.length > 0}
                  <div class="modio-missing-actions">
                    <button
                      class="btn sm"
                      type="button"
                      disabled={!steamStatus.canSubscribe}
                      title={steamStatus.canSubscribe
                        ? undefined
                        : t(steamStatus.subscriptionHint)}
                      onclick={() => void requestSubscribe(missingPfids)}
                    >
                      {t("integrations.steam.subscribe")} ({missingPfids.length})
                    </button>
                  </div>
                {/if}
              </div>
            {:else}
              <code class="dlg-code">{importResult.missing.join(", ")}</code>
            {/if}
          </div>
        {/if}
        {#if importResult.skipped.length > 0}
          <div class="dlg-list">
            <span class="dlg-list-label">{t("modio.import.skipped_list")}</span>
            <code class="dlg-code">{importResult.skipped.join(", ")}</code>
          </div>
        {/if}
        <p class="dlg-note">
          <Icon name="info" size={13} />
          <span>{t("modio.import.needs_save")}</span>
        </p>
      </div>
    {/if}
  {:else if tab === "export"}
    <p class="dlg-hint">
      {exportFormat === "share" ? t("modio.export.hint_share") : t("modio.export.hint")}
    </p>
    <div class="dlg-panel">
      <div class="dlg-field">
        <span>{t("modio.export.format_label")}</span>
        <div
          class="modio-formats"
          role="group"
          aria-label={t("modio.export.format_label")}
        >
          <label class="modio-radio">
            <input
              type="radio"
              value="modsconfig"
              bind:group={exportFormat}
              onchange={onExportFormatChanged}
              disabled={exporting}
            />
            <span>{t("modio.export.format.modsconfig")}</span>
          </label>
          <label class="modio-radio">
            <input
              type="radio"
              value="share"
              bind:group={exportFormat}
              onchange={onExportFormatChanged}
              disabled={exporting}
            />
            <span>{t("modio.export.format.share")}</span>
          </label>
        </div>
      </div>
    </div>
    {#if exportResult}
      <div class="dlg-panel">
        <div class="dlg-result-head">
          <span class="dlg-result-mark"><Icon name="check" size={12} /></span>
          <span class="dlg-result-title">
            {exportFormat === "share"
              ? t("modio.export.output_label_share")
              : t("modio.export.output_label")}
          </span>
        </div>
        <textarea
          class="dlg-textarea dlg-mono modio-export-area"
          rows="10"
          readonly
          spellcheck="false"
          aria-label={exportFormat === "share"
            ? t("modio.export.output_label_share")
            : t("modio.export.output_label")}
          bind:this={exportArea}
          value={exportResult.content}
        ></textarea>
      </div>
    {:else}
      <div class="dlg-panel">
        <div class="modio-placeholder">
          <span class="modio-placeholder-icon"><Icon name="file-text" size={18} /></span>
          <div class="modio-placeholder-copy">
            <strong>
              {exportFormat === "share" ? "riman-share-list.txt" : "ModsConfig.xml"}
            </strong>
            <p class="dlg-hint">
              {exportFormat === "share"
                ? t("modio.export.hint_share")
                : t("modio.export.hint")}
            </p>
          </div>
        </div>
      </div>
    {/if}
    {#if exportError}
      <p class="dlg-error" role="alert">
        <Icon name="error" size={14} />
        <span>{t("modio.export.error", { message: exportError })}</span>
      </p>
    {/if}
  {:else}
    <p class="dlg-hint">{t("modio.steam.hint")}</p>
    {#if steamLoading}
      <p class="dlg-hint modio-loading">
        <Icon name="refresh" size={14} class="spin" />
        <span>{t("integrations.loading")}</span>
      </p>
    {:else}
      <input
        class="dlg-input modio-steam-input"
        type="text"
        spellcheck="false"
        autocomplete="off"
        aria-label={t("integrations.steam.collection.placeholder")}
        placeholder={t("integrations.steam.collection.placeholder")}
        bind:value={steamInput}
        disabled={steamBusy || settings.readOnly || !canImportCollection}
      />
      {#if steam && !steam.metadata}
        <p class="dlg-notice warning">
          <Icon name="info" size={14} />
          <span>{t("integrations.steam.collection.unavailable")}</span>
        </p>
      {/if}
    {/if}
    {#if steamError}
      <p class="dlg-error" role="alert">
        <Icon name="error" size={14} />
        <span>{steamError}</span>
      </p>
    {/if}
    {#if steamResult}
      <div class="dlg-panel" role="status">
        <div class="dlg-result-head">
          <span class="dlg-result-mark"><Icon name="check" size={12} /></span>
          <span class="dlg-result-title">{t("integrations.steam.collection.result_title")}</span>
        </div>
        <p class="dlg-summary">
          {t("integrations.steam.collection.summary", {
            collections: steamResult.collections.length,
            members: steamResult.members.length,
            appended: steamResult.appended.length,
            already_active: steamResult.already_active.length,
            not_installed: steamResult.not_installed.length,
            skipped_invalid: steamResult.skipped_invalid.length,
          })}
        </p>
        {#if steamResult.not_installed.length > 0}
          <div class="modio-missing">
            <span class="dlg-list-label">{t("integrations.steam.subscribe.missing_title")}</span>
            <ul class="modio-missing-list">
              {#each steamResult.not_installed as pfid (pfid)}
                <li class="modio-missing-item">
                  <code class="dlg-code">{pfid}</code>
                  <a
                    class="link"
                    href={`https://steamcommunity.com/sharedfiles/filedetails/?id=${pfid}`}
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    {t("detail.open_steam")}
                  </a>
                  <button
                    class="btn sm"
                    type="button"
                    disabled={!steamStatus.canSubscribe}
                    title={steamStatus.canSubscribe
                      ? undefined
                      : t(steamStatus.subscriptionHint)}
                    onclick={() => void requestSubscribe([pfid])}
                  >
                    {t("integrations.steam.subscribe")}
                  </button>
                </li>
              {/each}
            </ul>
            <div class="modio-missing-actions">
              <button
                class="btn sm"
                type="button"
                disabled={!steamStatus.canSubscribe}
                title={steamStatus.canSubscribe
                  ? undefined
                  : t(steamStatus.subscriptionHint)}
                onclick={() => void requestSubscribe([...(steamResult?.not_installed ?? [])])}
              >
                {t("integrations.steam.subscribe")} ({steamResult.not_installed.length})
              </button>
            </div>
          </div>
        {/if}
      </div>
    {/if}
  {/if}
</Modal>

{#if confirmSub}
  <ConfirmDialog
    title={t(subscriptionTitleKey(confirmSub.action))}
    message={t(subscriptionMessageKey(confirmSub.action), { count: confirmSub.pfids.length })}
    confirmLabel={t(subscriptionConfirmKey(confirmSub.action))}
    onconfirm={confirmSubscription}
    oncancel={() => (confirmSub = null)}
  />
{/if}

<style>
  .modio-toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: 10px;
  }

  .modio-format-field {
    flex: 1 1 220px;
  }

  .modio-mode-field {
    flex: 0 1 220px;
  }

  .modio-missing-name {
    display: inline-flex;
    align-items: baseline;
    flex-wrap: wrap;
    gap: 6px;
    min-width: 0;
  }

  .modio-missing-name strong {
    color: var(--text);
    font-weight: 600;
  }

  .modio-formats {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 14px;
    min-height: 32px;
  }

  .modio-radio {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--text);
    font-size: 12.5px;
    cursor: pointer;
  }

  .modio-radio input {
    margin: 0;
    accent-color: var(--accent);
  }

  .modio-file {
    position: relative;
    flex: 0 0 auto;
    overflow: hidden;
    cursor: pointer;
  }

  .modio-file.disabled {
    opacity: 0.45;
    pointer-events: none;
    cursor: not-allowed;
  }

  .modio-file input {
    position: absolute;
    inset: 0;
    opacity: 0;
    cursor: pointer;
  }

  .modio-textarea {
    min-height: 120px;
  }

  .modio-export-area {
    min-height: 180px;
  }

  .modio-steam-input {
    width: 100%;
  }

  .modio-missing {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-top: 6px;
  }

  .modio-missing-list {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 4px;
    max-height: 180px;
    overflow-y: auto;
  }

  .modio-missing-item {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .modio-missing-actions {
    display: flex;
    gap: 8px;
  }

  .modio-loading {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .modio-save-file {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
  }

  .modio-placeholder {
    display: flex;
    align-items: flex-start;
    gap: 10px;
  }

  .modio-placeholder-icon {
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

  .modio-placeholder-copy {
    min-width: 0;
  }

  .modio-placeholder-copy strong {
    color: var(--text);
    font-size: 12.5px;
  }

  .modio-placeholder-copy p {
    margin: 4px 0 0;
  }
</style>