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
  let convertingId = $state<string | null>(null);
  let patchingId = $state<string | null>(null);
  let error = $state<string | null>(null);
  let installError = $state<string | null>(null);
  let url = $state("");
  let versionInput = $state("");
  let assetInput = $state("");
  let overwrite = $state(false);

  const readonly = $derived(settings.readOnly);
  const busy = $derived(
    installing || switchingId !== null || convertingId !== null || checking,
  );
  const checkDisabled = $derived(busy || readonly || loading || items.length === 0);
  const installDisabled = $derived(
    installing || switchingId !== null || convertingId !== null || readonly,
  );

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
      const pending = view.items.filter(
        (item) =>
          item.auto_update && item.installed && item.has_update && Boolean(item.latest_version),
      );
      if (pending.length === 0) return;
      let updated = 0;
      let failed = 0;
      for (const item of pending) {
        if (!alive) return;
        const tag = item.latest_version ?? "";
        if (!tag) continue;
        const release = item.releases.find((value) => value.tag === tag);
        const asset = release?.assets[0]?.name;
        switchingId = item.id;
        try {
          const ref = await getApi().switchGithubMod(item.id, {
            version: tag,
            ...(asset ? { asset } : {}),
          });
          const task = await waitForTask(ref.task_id);
          if (!alive) return;
          if (task?.status === "succeeded") updated += 1;
          else failed += 1;
        } catch {
          failed += 1;
        }
        switchingId = null;
      }
      if (!alive) return;
      if (failed > 0) {
        toasts.push(
          t("github.mods.auto.partial", { updated, failed }),
          updated > 0 ? "info" : "error",
        );
      } else {
        toasts.push(t("github.mods.auto.done", { count: updated }), "success");
      }
      await Promise.all([mods.refreshAll(), app.refreshBootstrap()]);
      await load(false);
    } catch (cause) {
      if (!alive) return;
      error = errorMessage(cause);
      toasts.push(`${t("github.mods.check.failed")}: ${error}`, "error");
    } finally {
      if (alive) {
        switchingId = null;
        checking = false;
      }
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

  async function convertToGit(item: GitHubModItem): Promise<void> {
    if (busy || readonly || patchingId !== null) return;
    if (!window.confirm(t("github.mods.convert.confirm", { name: item.owner_repo }))) return;
    convertingId = item.id;
    error = null;
    try {
      const ref = await getApi().convertGithubMod(item.id);
      const task = await waitForTask(ref.task_id);
      if (!alive) return;
      if (!task) {
        error = t("github.mods.task_missing");
        return;
      }
      if (task.status === "cancelled") {
        toasts.push(task.message || t("github.mods.convert.failed"), "info");
        return;
      }
      if (task.status === "failed") {
        error = task.message || t("github.mods.convert.failed");
        toasts.push(error, "error");
        return;
      }
      toasts.push(t("github.mods.convert.done", { name: item.owner_repo }), "success");
      await Promise.all([mods.refreshAll(), app.refreshBootstrap()]);
      await load(false);
    } catch (cause) {
      if (!alive) return;
      error = errorMessage(cause);
      toasts.push(`${t("github.mods.convert.failed")}: ${error}`, "error");
    } finally {
      if (alive) convertingId = null;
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
    disabled={
      installing || switchingId !== null || convertingId !== null || checking
    }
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
    <p class="field-hint gm-readonly-note">{t("github.mods.readonly")}</p>
  {/if}

  <section class="gm-install-box">
    <h3 class="gm-section-title">{t("github.mods.install.title")}</h3>
    <div class="gm-form-grid">
      <label class="gm-field gm-url-field">
        <span class="gm-field-label">{t("github.mods.install.url")}</span>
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
      <label class="gm-field">
        <span class="gm-field-label">{t("github.mods.install.version")}</span>
        <input
          class="input"
          type="text"
          bind:value={versionInput}
          placeholder={t("github.mods.install.version_placeholder")}
          disabled={installDisabled}
        />
      </label>
      <label class="gm-field">
        <span class="gm-field-label">{t("github.mods.install.asset")}</span>
        <input
          class="input"
          type="text"
          bind:value={assetInput}
          placeholder={t("github.mods.install.asset_placeholder")}
          disabled={installDisabled}
        />
      </label>
    </div>
    <div class="gm-install-actions">
      <label class="gm-check-line">
        <input type="checkbox" bind:checked={overwrite} disabled={installDisabled} />
        <span>{t("github.mods.install.overwrite")}</span>
      </label>
      <button class="btn primary" type="button" disabled={installDisabled} onclick={install}>
        {installing ? t("github.mods.install.installing") : t("github.mods.install.submit")}
      </button>
    </div>
    {#if installError}
      <p class="gm-error" role="alert">{installError}</p>
    {/if}
  </section>

  <div class="gm-list-head">
    <h3 class="gm-section-title">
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
    <p class="gm-error" role="alert">{error}</p>
  {/if}

  {#if loading}
    <p class="field-hint gm-loading">{t("github.mods.loading")}</p>
  {:else if items.length === 0}
    <p class="field-hint gm-empty">{t("github.mods.empty")}</p>
  {:else}
    <ul class="gm-list">
      {#each items as item (item.id)}
        {@const selectedTag = versions[item.id] ?? defaultVersion(item)}
        {@const selectedRelease = item.releases.find((release) => release.tag === selectedTag)}
        {@const assetChoices = selectedRelease?.assets ?? []}
        {@const options = versionChoices(item)}
        <li class="gm-row">
          <div class="gm-row-head">
            <div class="gm-row-title">
              <span class="gm-name">{item.name}</span>
              <span class="gm-repo">{item.owner_repo}</span>
            </div>
            <div class="gm-row-badges">
              {#if item.has_update}
                <span class="gm-pill gm-pill-warning">{t("github.mods.update_available")}</span>
              {:else if item.latest_version}
                <span class="gm-pill gm-pill-ok">{t("github.mods.up_to_date")}</span>
              {/if}
              {#if !item.installed}
                <span class="gm-pill gm-pill-danger">{t("github.mods.not_installed")}</span>
              {/if}
            </div>
          </div>

          <div class="gm-row-meta">
            <span>{t("github.mods.installed", { version: item.installed_version })}</span>
            {#if item.latest_version}
              <span>{t("github.mods.latest", { version: item.latest_version })}</span>
            {/if}
            {#if item.check_error}
              <span class="gm-check-error">
                {t("github.mods.check.error", { code: item.check_error })}
              </span>
            {/if}
          </div>

          {#if item.release_notes}
            <p class="gm-notes" title={item.release_notes}>{item.release_notes}</p>
          {/if}

          <div class="gm-row-actions">
            <label class="gm-toggle">
              <input
                type="checkbox"
                checked={item.auto_update}
                disabled={readonly || patchingId === item.id}
                onchange={() => toggleAuto(item)}
              />
              <span>{t("github.mods.auto_update")}</span>
            </label>
            <div class="gm-switch-controls">
              <label class="gm-inline-field">
                <span>{t("github.mods.version")}</span>
                <select
                  class="input gm-compact"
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
                <label class="gm-inline-field">
                  <span>{t("github.mods.asset")}</span>
                  <select
                    class="input gm-compact"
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
                title={t("github.mods.convert.confirm", { name: item.owner_repo })}
                onclick={() => convertToGit(item)}
              >
                {convertingId === item.id ? t("github.mods.converting") : t("github.mods.convert")}
              </button>
            </div>
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</Modal>

<style>
  .gm-readonly-note {
    margin: 0 0 12px;
    padding: 8px 10px;
    border-radius: var(--radius);
    background: var(--warning-soft);
    color: var(--warning);
  }

  .gm-install-box {
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    margin-bottom: 16px;
  }

  .gm-section-title {
    margin: 0;
    font-size: 12.5px;
    font-weight: 650;
    color: var(--muted);
  }

  .gm-form-grid {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 10px;
    margin-top: 10px;
  }

  .gm-url-field {
    grid-column: 1 / -1;
  }

  @media (max-width: 620px) {
    .gm-form-grid {
      grid-template-columns: 1fr;
    }

    .gm-url-field {
      grid-column: auto;
    }
  }

  .gm-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .gm-field-label {
    font-size: 11.5px;
    color: var(--muted);
  }

  .gm-install-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: 10px;
  }

  .gm-check-line {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--muted);
    cursor: pointer;
  }

  .gm-error {
    margin: 10px 0 0;
    padding: 8px 10px;
    border-radius: var(--radius);
    background: var(--danger-soft);
    color: var(--danger);
    font-size: 12px;
  }

  .gm-list-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 10px;
  }

  .gm-loading,
  .gm-empty {
    margin: 8px 0;
  }

  .gm-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .gm-row {
    height: auto;
    align-items: stretch;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    background: var(--panel);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .gm-row-head {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 8px;
  }

  .gm-row-title {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
    flex-wrap: wrap;
  }

  .gm-name {
    font-weight: 600;
    color: var(--text);
    overflow-wrap: anywhere;
  }

  .gm-repo {
    font-size: 11.5px;
    color: var(--muted);
    font-family: var(--mono);
  }

  .gm-row-badges {
    display: flex;
    gap: 6px;
    flex-shrink: 0;
  }

  .gm-pill {
    display: inline-flex;
    align-items: center;
    font-size: 11px;
    line-height: 1;
    padding: 3px 7px;
    border-radius: 999px;
    white-space: nowrap;
  }

  .gm-pill-warning {
    background: var(--warning-soft);
    color: var(--warning);
  }

  .gm-pill-ok {
    background: var(--ok-soft);
    color: var(--ok);
  }

  .gm-pill-danger {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .gm-row-meta {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    font-size: 12px;
    color: var(--muted);
  }

  .gm-check-error {
    color: var(--danger);
  }

  .gm-notes {
    margin: 0;
    padding: 0;
    border: 0;
    background: transparent;
    font-size: 12px;
    color: var(--muted);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    white-space: pre-wrap;
  }

  .gm-row-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px 12px;
    margin-top: 2px;
  }

  .gm-toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--muted);
    cursor: pointer;
    min-width: 0;
  }

  .gm-switch-controls {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .gm-inline-field {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--muted);
    min-width: 0;
  }

  .gm-compact {
    height: 28px;
    padding: 0 6px;
    font-size: 12px;
    max-width: 200px;
  }
</style>
