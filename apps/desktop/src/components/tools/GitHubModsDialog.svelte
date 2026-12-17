<script lang="ts">
  import { onDestroy, onMount } from "svelte";

  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { GitHubModItem, GitHubModTaskDetail, Task } from "$lib/types";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    onclose: () => void;
  }

  interface VersionChoice {
    value: string;
    label: string;
  }

  let { onclose }: Props = $props();

  let alive = true;
  let items = $state<GitHubModItem[]>([]);
  let versions = $state<Record<string, string>>({});
  let assets = $state<Record<string, string>>({});
  let loading = $state(false);
  let checking = $state(false);
  let installing = $state(false);
  let switchingId = $state<string | null>(null);
  let patchingId = $state<string | null>(null);
  let error = $state<string | null>(null);
  let installError = $state<string | null>(null);
  let url = $state("");
  let versionInput = $state("");
  let assetInput = $state("");
  let overwrite = $state(false);

  const readonly = $derived(settings.readOnly);
  const busy = $derived(installing || switchingId !== null || checking);
  const checkDisabled = $derived(busy || readonly || loading || items.length === 0);
  const installDisabled = $derived(installing || switchingId !== null || readonly);

  function delay(ms: number): Promise<void> {
    return new Promise((resolve) => setTimeout(resolve, ms));
  }

  async function waitForTask(id: string): Promise<Task | null> {
    while (alive) {
      try {
        const { items: taskItems } = await getApi().listTasks();
        const found = taskItems.find((item) => item.id === id);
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

  function defaultVersion(item: GitHubModItem): string {
    return item.latest_version ?? item.installed_version ?? "HEAD";
  }

  function versionChoices(item: GitHubModItem): VersionChoice[] {
    const choices: VersionChoice[] = [{ value: "HEAD", label: t("github.mods.head") }];
    for (const release of item.releases) {
      choices.push({
        value: release.tag,
        label: release.prerelease ? `${release.tag} · pre` : release.tag,
      });
    }
    const installed = item.installed_version;
    if (installed && !choices.some((choice) => choice.value === installed)) {
      choices.push({ value: installed, label: installed });
    }
    return choices;
  }

  async function load(showLoading = true): Promise<void> {
    if (showLoading) loading = true;
    try {
      const view = await getApi().listGithubMods();
      if (!alive) return;
      items = view.items;
      error = null;
    } catch (cause) {
      if (!alive) return;
      error = errorMessage(cause);
    } finally {
      if (showLoading && alive) loading = false;
    }
  }

  onMount(() => {
    void load();
  });

  onDestroy(() => {
    alive = false;
  });

  async function install(): Promise<void> {
    if (readonly || installing || switchingId !== null) return;
    installError = null;
    const trimmedUrl = url.trim();
    if (!/^https?:\/\/(www\.)?github\.com\/[^/\s]+\/[^/\s]+/i.test(trimmedUrl)) {
      installError = t("github.mods.install.invalid_url");
      return;
    }
    installing = true;
    try {
      const ref = await getApi().installGithubMod({
        url: trimmedUrl,
        ...(versionInput.trim() ? { version: versionInput.trim() } : {}),
        ...(assetInput.trim() ? { asset: assetInput.trim() } : {}),
        overwrite,
      });
      const task = await waitForTask(ref.task_id);
      if (!alive) return;
      if (!task) {
        installError = t("github.mods.task_missing");
        return;
      }
      if (task.status === "cancelled") {
        toasts.push(task.message || t("github.mods.install.failed"), "info");
        return;
      }
      if (task.status === "failed") {
        installError = task.message || t("github.mods.install.failed");
        toasts.push(installError, "error");
        return;
      }
      const detail = (task.detail ?? null) as GitHubModTaskDetail | null;
      toasts.push(
        detail
          ? t("github.mods.install.done", {
              name: detail.owner_repo,
              version: detail.version,
            })
          : t("github.mods.install.submit"),
        "success",
      );
      url = "";
      versionInput = "";
      assetInput = "";
      overwrite = false;
      await Promise.all([mods.refreshAll(), app.refreshBootstrap()]);
      await load(false);
    } catch (cause) {
      if (!alive) return;
      installError = errorMessage(cause);
    } finally {
      if (alive) installing = false;
    }
  }

  async function check(): Promise<void> {
    if (checkDisabled) return;
    checking = true;
    error = null;
    try {
      const view = await getApi().checkGithubMods();
      if (!alive) return;
      items = view.items;
    } catch (cause) {
      if (!alive) return;
      error = errorMessage(cause);
      toasts.push(`${t("github.mods.check.failed")}: ${error}`, "error");
    } finally {
      if (alive) checking = false;
    }
  }

  async function toggleAuto(item: GitHubModItem): Promise<void> {
    if (readonly || patchingId !== null) return;
    patchingId = item.id;
    try {
      const view = await getApi().setGithubModAutoUpdate(item.id, !item.auto_update);
      if (!alive) return;
      items = items.map((value) => (value.id === view.item.id ? view.item : value));
    } catch (cause) {
      if (!alive) return;
      toasts.push(`${t("github.mods.patch_failed")}: ${errorMessage(cause)}`, "error");
    } finally {
      if (alive) patchingId = null;
    }
  }

  async function switchVersion(item: GitHubModItem): Promise<void> {
    if (busy || readonly || patchingId !== null) return;
    const selectedTag = versions[item.id] ?? defaultVersion(item);
    const selectedRelease = item.releases.find((release) => release.tag === selectedTag);
    const assetChoices = selectedRelease?.assets ?? [];
    const chosenAsset =
      assetChoices.length > 1 ? assets[item.id] || assetChoices[0]?.name || "" : "";
    switchingId = item.id;
    error = null;
    try {
      const ref = await getApi().switchGithubMod(item.id, {
        version: selectedTag,
        ...(chosenAsset ? { asset: chosenAsset } : {}),
      });
      const task = await waitForTask(ref.task_id);
      if (!alive) return;
      if (!task) {
        error = t("github.mods.task_missing");
        return;
      }
      if (task.status === "cancelled") {
        toasts.push(task.message || t("github.mods.switch.failed"), "info");
        return;
      }
      if (task.status === "failed") {
        error = task.message || t("github.mods.switch.failed");
        toasts.push(error, "error");
        return;
      }
      const detail = (task.detail ?? null) as GitHubModTaskDetail | null;
      toasts.push(
        detail
          ? t("github.mods.switch.done", { name: detail.owner_repo, version: detail.version })
          : t("github.mods.switch"),
        "success",
      );
      await Promise.all([mods.refreshAll(), app.refreshBootstrap()]);
      await load(false);
    } catch (cause) {
      if (!alive) return;
      error = errorMessage(cause);
      toasts.push(`${t("github.mods.switch.failed")}: ${error}`, "error");
    } finally {
      if (alive) switchingId = null;
    }
  }
</script>

{#snippet footer()}
  <button
    class="btn ghost"
    type="button"
    disabled={installing || switchingId !== null}
    onclick={() => load(false)}
  >
    {t("github.mods.reload")}
  </button>
  <button class="btn primary" type="button" onclick={onclose}>
    {t("github.mods.close")}
  </button>
{/snippet}

<Modal
  title={t("github.mods.title")}
  description={t("github.mods.description")}
  width="860px"
  {onclose}
  footer={footer}
>
  {#if readonly}
    <p class="field-hint readonly-note">{t("github.mods.readonly")}</p>
  {/if}

  <section class="install-box">
    <h3 class="section-title">{t("github.mods.install.title")}</h3>
    <div class="form-grid">
      <label class="field url-field">
        <span class="field-label">{t("github.mods.install.url")}</span>
        <input
          class="input"
          type="text"
          bind:value={url}
          placeholder={t("github.mods.install.url_placeholder")}
          disabled={installDisabled}
          onkeydown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              void install();
            }
          }}
        />
      </label>
      <label class="field">
        <span class="field-label">{t("github.mods.install.version")}</span>
        <input
          class="input"
          type="text"
          bind:value={versionInput}
          placeholder={t("github.mods.install.version_placeholder")}
          disabled={installDisabled}
        />
      </label>
      <label class="field">
        <span class="field-label">{t("github.mods.install.asset")}</span>
        <input
          class="input"
          type="text"
          bind:value={assetInput}
          placeholder={t("github.mods.install.asset_placeholder")}
          disabled={installDisabled}
        />
      </label>
    </div>
    <div class="install-actions">
      <label class="check-line">
        <input type="checkbox" bind:checked={overwrite} disabled={installDisabled} />
        <span>{t("github.mods.install.overwrite")}</span>
      </label>
      <button class="btn primary" type="button" disabled={installDisabled} onclick={install}>
        {installing ? t("github.mods.install.installing") : t("github.mods.install.submit")}
      </button>
    </div>
    {#if installError}
      <p class="error-banner" role="alert">{installError}</p>
    {/if}
  </section>

  <div class="list-head">
    <h3 class="section-title">
      {t("github.mods.tracked", { count: items.length })}
    </h3>
    <button
      class="btn"
      type="button"
      title={checkDisabled ? (readonly ? t("github.mods.readonly") : t("github.mods.check.action")) : ""}
      disabled={checkDisabled}
      onclick={check}
    >
      {checking ? t("github.mods.check.checking") : t("github.mods.check.action")}
    </button>
  </div>

  {#if error}
    <p class="error-banner" role="alert">{error}</p>
  {/if}

  {#if loading}
    <p class="field-hint loading">{t("github.mods.loading")}</p>
  {:else if items.length === 0}
    <p class="field-hint empty">{t("github.mods.empty")}</p>
  {:else}
    <ul class="mod-list">
      {#each items as item (item.id)}
        {@const selectedTag = versions[item.id] ?? defaultVersion(item)}
        {@const selectedRelease = item.releases.find((release) => release.tag === selectedTag)}
        {@const assetChoices = selectedRelease?.assets ?? []}
        {@const options = versionChoices(item)}
        <li class="mod-row">
          <div class="row-head">
            <div class="row-title">
              <span class="mod-name">{item.name}</span>
              <span class="repo">{item.owner_repo}</span>
            </div>
            <div class="row-badges">
              {#if item.has_update}
                <span class="badge warning">{t("github.mods.update_available")}</span>
              {:else if item.latest_version}
                <span class="badge success">{t("github.mods.up_to_date")}</span>
              {/if}
              {#if !item.installed}
                <span class="badge danger">{t("github.mods.not_installed")}</span>
              {/if}
            </div>
          </div>

          <div class="row-meta">
            <span>{t("github.mods.installed", { version: item.installed_version })}</span>
            {#if item.latest_version}
              <span>{t("github.mods.latest", { version: item.latest_version })}</span>
            {/if}
            {#if item.check_error}
              <span class="check-error">
                {t("github.mods.check.error", { code: item.check_error })}
              </span>
            {/if}
          </div>

          {#if item.release_notes}
            <p class="notes" title={item.release_notes}>{item.release_notes}</p>
          {/if}

          <div class="row-actions">
            <label class="toggle">
              <input
                type="checkbox"
                checked={item.auto_update}
                disabled={readonly || patchingId === item.id}
                onchange={() => toggleAuto(item)}
              />
              <span>{t("github.mods.auto_update")}</span>
            </label>
            <div class="switch-controls">
              <label class="inline-field">
                <span>{t("github.mods.version")}</span>
                <select
                  class="input compact"
                  value={selectedTag}
                  disabled={busy || readonly}
                  onchange={(event) => {
                    versions[item.id] = event.currentTarget.value;
                    assets[item.id] = "";
                  }}
                >
                  {#each options as option (option.value)}
                    <option value={option.value}>{option.label}</option>
                  {/each}
                </select>
              </label>
              {#if assetChoices.length > 1}
                <label class="inline-field">
                  <span>{t("github.mods.asset")}</span>
                  <select
                    class="input compact"
                    value={assets[item.id] ?? assetChoices[0]?.name ?? ""}
                    disabled={busy || readonly}
                    onchange={(event) => {
                      assets[item.id] = event.currentTarget.value;
                    }}
                  >
                    {#each assetChoices as asset (asset.name)}
                      <option value={asset.name}>{asset.name}</option>
                    {/each}
                  </select>
                </label>
              {/if}
              <button
                class="btn"
                type="button"
                disabled={busy || readonly || patchingId !== null}
                onclick={() => switchVersion(item)}
              >
                {switchingId === item.id ? t("github.mods.switching") : t("github.mods.switch")}
              </button>
            </div>
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</Modal>

<style>
  .readonly-note {
    margin: 0 0 12px;
    padding: 8px 10px;
    border-radius: 6px;
    background: var(--warn-bg, rgba(217, 119, 6, 0.12));
    color: var(--warn-text, inherit);
  }

  .install-box {
    padding: 12px;
    border: 1px solid var(--border, #d4d4d8);
    border-radius: 8px;
    margin-bottom: 16px;
  }

  .section-title {
    margin: 0;
    font-size: 13px;
    font-weight: 600;
  }

  .form-grid {
    display: grid;
    grid-template-columns: minmax(0, 1.4fr) minmax(0, 1fr) minmax(0, 1fr);
    gap: 10px;
    margin-top: 10px;
  }

  @media (max-width: 720px) {
    .form-grid {
      grid-template-columns: 1fr;
    }
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .field-label {
    font-size: 12px;
    opacity: 0.8;
  }

  .install-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: 10px;
  }

  .check-line {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    cursor: pointer;
  }

  .error-banner {
    margin: 10px 0 0;
  }

  .list-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 10px;
  }

  .loading,
  .empty {
    margin: 8px 0;
  }

  .mod-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .mod-row {
    padding: 10px 12px;
    border: 1px solid var(--border, #d4d4d8);
    border-radius: 8px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .row-head {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 8px;
  }

  .row-title {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
    flex-wrap: wrap;
  }

  .mod-name {
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .repo {
    font-size: 12px;
    opacity: 0.7;
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  }

  .row-badges {
    display: flex;
    gap: 6px;
    flex-shrink: 0;
  }

  .badge {
    font-size: 11px;
    padding: 2px 6px;
    border-radius: 999px;
    white-space: nowrap;
  }

  .badge.warning {
    background: rgba(217, 119, 6, 0.15);
  }

  .badge.success {
    background: rgba(22, 163, 74, 0.15);
  }

  .badge.danger {
    background: rgba(220, 38, 38, 0.15);
  }

  .row-meta {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    font-size: 12px;
    opacity: 0.85;
  }

  .check-error {
    opacity: 1;
    color: var(--danger, #dc2626);
  }

  .notes {
    margin: 0;
    font-size: 12px;
    opacity: 0.75;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    white-space: pre-wrap;
  }

  .row-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px 12px;
    margin-top: 2px;
  }

  .toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    cursor: pointer;
    min-width: 0;
  }

  .switch-controls {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .inline-field {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    min-width: 0;
  }

  .input.compact {
    height: 28px;
    padding: 0 6px;
    font-size: 12px;
    max-width: 200px;
  }
</style>