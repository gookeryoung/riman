<script lang="ts">
  import { onDestroy } from "svelte";

  import ConfirmDialog from "../ConfirmDialog.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type {
    Task,
    ZipConflictDetail,
    ZipConflictPolicy,
    ZipInstallDetail,
  } from "$lib/types";
  import Modal from "$lib/ui/Modal.svelte";
  import {
    ZIP_CONFLICT_POLICIES,
    deriveZipNameFromUrl,
    isZipConflictDetail,
    readZipFile,
    validateZipFileName,
    validateZipUrl,
    zipConflictLabelKey,
  } from "$lib/zipInstall";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  const MAX_ZIP_BYTES = 64 * 1024 * 1024;

  let alive = true;
  let sourceMode = $state<"url" | "file">("url");
  let url = $state("");
  let fileName = $state<string | null>(null);
  let fileBytes = $state<Uint8Array | null>(null);
  let conflict = $state<ZipConflictPolicy>("abort");
  let submitting = $state(false);
  let confirmOpen = $state(false);
  let error = $state<string | null>(null);
  let conflictDetail = $state<ZipConflictDetail | null>(null);
  let result = $state<ZipInstallDetail | null>(null);

  const readonly = $derived(settings.readOnly);

  const validationError = $derived.by(() => {
    if (sourceMode === "url") {
      const code = validateZipUrl(url);
      if (code === "empty") return t("zip.install.validation.empty");
      if (code === "invalid") return t("zip.install.validation.url_invalid");
      if (!deriveZipNameFromUrl(url)) return t("zip.install.validation.url_invalid");
      return null;
    }
    if (!fileBytes || !fileName) return t("zip.install.validation.no_file");
    if (fileBytes.length > MAX_ZIP_BYTES) return t("zip.install.validation.file_too_large");
    const nameError = validateZipFileName(fileName);
    if (nameError === "too_long") return t("zip.install.validation.too_long");
    if (nameError === "invalid") return t("zip.install.validation.invalid");
    if (nameError === "empty") return t("zip.install.validation.no_file");
    return null;
  });

  const submitDisabled = $derived(
    readonly || submitting || validationError !== null,
  );

  const sourceLabel = $derived(
    sourceMode === "url" ? url.trim() : (fileName ?? ""),
  );
  const policyLabel = $derived(t(zipConflictLabelKey(conflict)));
  const confirmMessage = $derived(
    t("zip.install.confirm_body", { policy: policyLabel, source: sourceLabel }),
  );

  function delay(ms: number): Promise<void> {
    return new Promise((resolve) => setTimeout(resolve, ms));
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

  async function onFileChange(event: Event): Promise<void> {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    error = null;
    conflictDetail = null;
    result = null;
    if (!file) {
      fileName = null;
      fileBytes = null;
      return;
    }
    if (file.size > MAX_ZIP_BYTES) {
      fileName = file.name;
      fileBytes = null;
      error = t("zip.install.validation.file_too_large");
      return;
    }
    try {
      const bytes = await readZipFile(file);
      if (!alive) return;
      fileName = file.name;
      fileBytes = bytes;
    } catch (cause) {
      if (!alive) return;
      fileName = null;
      fileBytes = null;
      error = errorMessage(cause);
    }
  }

  function requestConfirm(): void {
    if (submitDisabled) return;
    confirmOpen = true;
  }

  async function runInstall(): Promise<void> {
    submitting = true;
    error = null;
    conflictDetail = null;
    result = null;
    try {
      const api = getApi();
      const ref =
        sourceMode === "url"
          ? await api.installZipFromUrl({ url: url.trim(), conflict })
          : await api.installZipUpload(fileName ?? "", fileBytes ?? new Uint8Array(), conflict);
      await tasks.load();
      const task = await waitForTask(ref.task_id);
      if (!alive) return;
      if (!task) {
        error = t("zip.install.task_missing");
        return;
      }
      if (task.status === "cancelled") {
        toasts.push(task.message || t("zip.install.cancelled"), "info");
        return;
      }
      if (task.status === "failed") {
        if (isZipConflictDetail(task.detail)) {
          conflictDetail = task.detail;
          return;
        }
        error = task.message || t("zip.install.failed");
        toasts.push(error, "error");
        return;
      }
      const detail = (task.detail ?? null) as ZipInstallDetail | null;
      if (detail && Array.isArray(detail.installed)) {
        result = detail;
        toasts.push(
          t("zip.install.success", {
            installed: detail.installed.length,
            skipped: detail.skipped_files,
            overwritten: detail.overwritten_files,
          }),
          "success",
        );
        await Promise.all([mods.refreshAll(), app.refreshBootstrap()]);
      } else {
        result = { installed: [], skipped_files: 0, overwritten_files: 0 };
        toasts.push(t("mods.zip_install.action"), "success");
        await Promise.all([mods.refreshAll(), app.refreshBootstrap()]);
      }
    } catch (cause) {
      if (!alive) return;
      error = errorMessage(cause);
      toasts.push(error, "error");
    } finally {
      if (alive) submitting = false;
    }
  }

  onDestroy(() => {
    alive = false;
  });
</script>

{#snippet footer()}
  <button class="btn ghost" type="button" onclick={onclose}>{t("zip.install.close")}</button>
  <button
    class="btn primary"
    type="button"
    disabled={submitDisabled}
    onclick={requestConfirm}
  >
    {t("zip.install.submit")}
  </button>
{/snippet}

<Modal
  title={t("zip.install.title")}
  description={t("zip.install.description")}
  onclose={onclose}
  width="640px"
  footer={footer}
>
  {#if readonly}
    <p class="field-hint readonly-note">{t("zip.install.readonly")}</p>
  {/if}

  <div class="source-tabs" role="tablist">
    <button
      class="tab"
      class:active={sourceMode === "url"}
      type="button"
      role="tab"
      aria-selected={sourceMode === "url"}
      disabled={submitting}
      onclick={() => {
        sourceMode = "url";
        error = null;
        conflictDetail = null;
        result = null;
      }}
    >
      {t("zip.install.source.url")}
    </button>
    <button
      class="tab"
      class:active={sourceMode === "file"}
      type="button"
      role="tab"
      aria-selected={sourceMode === "file"}
      disabled={submitting}
      onclick={() => {
        sourceMode = "file";
        error = null;
        conflictDetail = null;
        result = null;
      }}
    >
      {t("zip.install.source.file")}
    </button>
  </div>

  {#if sourceMode === "url"}
    <label class="field">
      <span class="field-label">{t("zip.install.url.label")}</span>
      <input
        class="input"
        type="url"
        defaultvalue={url}
        placeholder={t("zip.install.url.placeholder")}
        disabled={readonly || submitting}
        oninput={(event) => {
          url = (event.currentTarget as HTMLInputElement).value;
        }}
      />
    </label>
  {:else}
    <div class="field">
      <span class="field-label">{t("zip.install.file.label")}</span>
      <label class="file-pick">
        <input
          type="file"
          accept=".zip,application/zip"
          disabled={readonly || submitting}
          onchange={(event) => void onFileChange(event)}
        />
        <span class="file-name">{fileName ?? t("zip.install.file.none")}</span>
        <span class="file-action">{t("zip.install.file.choose")}</span>
      </label>
    </div>
  {/if}

  <label class="field">
    <span class="field-label">{t("zip.install.conflict.label")}</span>
    <select class="input" bind:value={conflict} disabled={readonly || submitting}>
      {#each ZIP_CONFLICT_POLICIES as policy (policy)}
        <option value={policy}>{t(zipConflictLabelKey(policy))}</option>
      {/each}
    </select>
    <span class="field-hint">{t("zip.install.conflict.hint")}</span>
  </label>

  {#if conflictDetail}
    <div class="conflict-banner" role="alert">
      <strong>{t("zip.install.conflict_title")}</strong>
      <p>
        {t("zip.install.conflict_body", { names: conflictDetail.conflicts.join("、") })}
      </p>
    </div>
  {/if}

  {#if error}
    <p class="error-banner" role="alert">{error}</p>
  {:else if !conflictDetail && validationError && (sourceMode === "file" || url.length > 0)}
    <p class="field-hint error-text">{validationError}</p>
  {/if}

  {#if submitting}
    <p class="processing">{t("zip.install.processing")}</p>
  {/if}

  {#if result}
    <div class="result-box">
      <p class="result-summary">
        {t("zip.install.success", {
          installed: result.installed.length,
          skipped: result.skipped_files,
          overwritten: result.overwritten_files,
        })}
      </p>
      {#if result.installed.length > 0}
        <span class="field-label">{t("zip.install.installed_label")}</span>
        <ul class="result-list">
          {#each result.installed as name (name)}
            <li>{name}</li>
          {/each}
        </ul>
      {/if}
      {#if result.backup_name}
        <p class="field-hint">{t("zip.install.backup", { backup: result.backup_name })}</p>
      {/if}
    </div>
  {/if}
</Modal>

{#if confirmOpen}
  <ConfirmDialog
    title={t("zip.install.confirm_title")}
    message={confirmMessage}
    confirmLabel={t("zip.install.confirm_action")}
    danger={conflict === "overwrite"}
    onconfirm={() => {
      confirmOpen = false;
      void runInstall();
    }}
    oncancel={() => {
      confirmOpen = false;
    }}
  />
{/if}

<style>
  .readonly-note {
    margin: 0 0 10px;
    color: var(--warning);
  }

  .source-tabs {
    display: flex;
    gap: 4px;
    margin-bottom: 14px;
    padding: 3px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--surface-2);
    width: fit-content;
  }

  .tab {
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--muted);
    padding: 5px 12px;
    font-size: 12px;
    cursor: pointer;
  }

  .tab.active {
    background: var(--surface);
    color: var(--text);
    box-shadow: 0 1px 2px rgb(0 0 0 / 12%);
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 5px;
    margin-bottom: 14px;
  }

  .field-label {
    color: var(--text);
    font-size: 12px;
    font-weight: 600;
  }

  .input {
    width: 100%;
    box-sizing: border-box;
  }

  .file-pick {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    border: 1px dashed var(--border);
    border-radius: 8px;
    padding: 10px 12px;
    background: var(--surface-2);
    cursor: pointer;
  }

  .file-pick input {
    position: absolute;
    inset: 0;
    opacity: 0;
    cursor: pointer;
  }

  .file-name {
    color: var(--text);
    font-size: 12.5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .file-action {
    flex-shrink: 0;
    color: var(--accent);
    font-size: 12px;
  }

  .conflict-banner {
    border: 1px solid color-mix(in srgb, var(--warning) 45%, var(--border));
    background: color-mix(in srgb, var(--warning) 12%, var(--surface));
    border-radius: 8px;
    padding: 10px 12px;
    margin-bottom: 12px;
    color: var(--text);
    font-size: 12.5px;
  }

  .conflict-banner p {
    margin: 5px 0 0;
    line-height: 1.55;
  }

  .error-text {
    color: var(--danger);
    margin: 0 0 12px;
  }

  .processing {
    margin: 0 0 10px;
    color: var(--muted);
    font-size: 12px;
  }

  .result-box {
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--surface-2);
    padding: 10px 12px;
  }

  .result-summary {
    margin: 0 0 8px;
    color: var(--text);
    font-size: 12.5px;
    font-weight: 600;
  }

  .result-list {
    margin: 6px 0 0;
    padding-left: 18px;
    color: var(--text);
    font-size: 12.5px;
    line-height: 1.6;
  }
</style>