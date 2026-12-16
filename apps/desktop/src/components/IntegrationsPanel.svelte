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
    GitHubPullRequestResult,
    GitHubStatus,
    SteamCollectionImportResult,
    SteamStatus,
    ToddsAction,
    ToddsStatus,
    UpdateCheckResult,
  } from "$lib/types";

  let steam = $state<SteamStatus | null>(null);
  let github = $state<GitHubStatus | null>(null);
  let todds = $state<ToddsStatus | null>(null);
  let loadingStatus = $state(true);

  let steamError = $state<string | null>(null);
  let gitError = $state<string | null>(null);
  let githubError = $state<string | null>(null);
  let toddsError = $state<string | null>(null);
  let busy = $state<string | null>(null);

  let pfids = $state("");
  let collectionInput = $state("");
  let collectionResult = $state<SteamCollectionImportResult | null>(null);

  let gitUrl = $state("");
  let gitBranch = $state("");

  let updateResult = $state<UpdateCheckResult | null>(null);

  let prOwner = $state("");
  let prRepo = $state("");
  let prBase = $state("");
  let prHead = $state("");
  let prTitle = $state("");
  let prBody = $state("");
  let prPath = $state("");
  let prContent = $state("");
  let prResult = $state<GitHubPullRequestResult | null>(null);

  const canDownload = $derived(Boolean(steam?.download));
  const canImport = $derived(Boolean(steam?.metadata));
  const canCheckUpdate = $derived(Boolean(github?.update_check_enabled));
  const canCreatePr = $derived(Boolean(github?.token_configured));
  const canRunTodds = $derived(Boolean(todds?.available));

  onMount(() => {
    void loadStatuses();
  });

  async function loadStatuses(): Promise<void> {
    loadingStatus = true;
    const [steamResult, githubResult, toddsResult] = await Promise.allSettled([
      getApi().getSteamStatus(),
      getApi().getGithubStatus(),
      getApi().getToddsStatus(),
    ]);
    if (steamResult.status === "fulfilled") steam = steamResult.value;
    else steamError = errorMessage(steamResult.reason);
    if (githubResult.status === "fulfilled") github = githubResult.value;
    else githubError = errorMessage(githubResult.reason);
    if (toddsResult.status === "fulfilled") todds = toddsResult.value;
    else toddsError = errorMessage(toddsResult.reason);
    loadingStatus = false;
  }

  async function submitDownload(): Promise<void> {
    steamError = null;
    const ids = pfids
      .split(/[\s,;]+/)
      .map((value) => value.trim())
      .filter(Boolean);
    if (ids.length === 0 || ids.some((id) => !/^\d+$/.test(id))) {
      steamError = t("integrations.steam.download.empty");
      return;
    }
    busy = "steam-download";
    try {
      await getApi().downloadSteam(ids);
      const message = t("integrations.steam.download.queued", { count: ids.length });
      toasts.push(message, "success");
      status.set(message, "info", 4000);
    } catch (error) {
      steamError = errorMessage(error);
      toasts.push(steamError, "error");
    } finally {
      busy = null;
    }
  }

  async function submitCollection(): Promise<void> {
    steamError = null;
    const value = collectionInput.trim();
    if (!value) {
      steamError = t("integrations.steam.collection.empty");
      return;
    }
    busy = "steam-collection";
    try {
      const result = await getApi().importSteamCollection(value);
      collectionResult = result;
      if (result.appended.length > 0) mods.dirty = true;
      await Promise.all([mods.refreshAll(), app.refreshBootstrap()]);
      const message = t("integrations.steam.collection.done", { count: result.appended.length });
      toasts.push(message, "success");
      status.set(message, "info", 4000);
    } catch (error) {
      steamError = errorMessage(error);
      toasts.push(steamError, "error");
    } finally {
      busy = null;
    }
  }

  async function submitGit(): Promise<void> {
    gitError = null;
    const url = gitUrl.trim();
    if (!url) {
      gitError = t("integrations.git.empty");
      return;
    }
    busy = "git-install";
    try {
      await getApi().installGit({ url, branch: gitBranch.trim() || undefined });
      toasts.push(t("integrations.git.queued"), "success");
      status.set(t("integrations.git.queued"), "info", 4000);
    } catch (error) {
      gitError = errorMessage(error);
      toasts.push(gitError, "error");
    } finally {
      busy = null;
    }
  }

  async function checkUpdate(): Promise<void> {
    githubError = null;
    updateResult = null;
    busy = "github-update";
    try {
      updateResult = await getApi().checkGithubUpdate();
    } catch (error) {
      githubError = errorMessage(error);
      toasts.push(githubError, "error");
    } finally {
      busy = null;
    }
  }

  async function submitPullRequest(): Promise<void> {
    githubError = null;
    if (
      !prOwner.trim() ||
      !prRepo.trim() ||
      !prHead.trim() ||
      !prTitle.trim() ||
      !prPath.trim() ||
      !prContent
    ) {
      githubError = t("integrations.github.pr.missing");
      return;
    }
    busy = "github-pr";
    try {
      const result = await getApi().createGithubPullRequest({
        owner: prOwner.trim(),
        repo: prRepo.trim(),
        base: prBase.trim() || undefined,
        head: prHead.trim(),
        title: prTitle.trim(),
        body: prBody.trim() || undefined,
        files: [{ path: prPath.trim(), content: prContent }],
      });
      prResult = result;
      toasts.push(t("integrations.github.pr.done", { number: result.number }), "success");
    } catch (error) {
      githubError = errorMessage(error);
      toasts.push(githubError, "error");
    } finally {
      busy = null;
    }
  }

  async function submitTodds(action: ToddsAction): Promise<void> {
    toddsError = null;
    busy = `todds-${action}`;
    try {
      await getApi().runTodds(action);
      const message = t(
        action === "clean" ? "integrations.todds.clean.queued" : "integrations.todds.optimize.queued",
      );
      toasts.push(message, "success");
      status.set(message, "info", 4000);
    } catch (error) {
      toddsError = errorMessage(error);
      toasts.push(toddsError, "error");
    } finally {
      busy = null;
    }
  }
</script>

<section class="page-card settings-card wide">
  <h2 class="card-title">{t("settings.section.integrations")}</h2>
  <p class="field-hint">{t("integrations.hint")}</p>
  {#if loadingStatus}
    <p class="field-hint">{t("integrations.loading")}</p>
  {/if}

  <div class="integrations-grid">
    <article class="integration">
      <h3>{t("integrations.steam.title")}</h3>
      <div class="cap-row">
        <span class="cap" class:ok={steam?.metadata}>
          {t("integrations.steam.metadata")}
          {steam?.metadata ? t("integrations.status.available") : t("integrations.status.unavailable")}
        </span>
        <span class="cap" class:ok={steam?.download}>
          {t("integrations.steam.download_cap")}
          {steam?.download ? t("integrations.status.available") : t("integrations.status.unavailable")}
        </span>
      </div>

      <div class="row">
        <input
          type="text"
          spellcheck="false"
          autocomplete="off"
          aria-label={t("integrations.steam.download.placeholder")}
          placeholder={t("integrations.steam.download.placeholder")}
          bind:value={pfids}
          disabled={busy !== null || settings.readOnly || !canDownload}
        />
        <button
          class="btn"
          onclick={() => void submitDownload()}
          disabled={busy !== null || settings.readOnly || !canDownload}
        >
          {t("integrations.steam.download.action")}
        </button>
      </div>
      {#if steam && !steam.download}
        <p class="field-hint">{t("integrations.steam.download.unavailable")}</p>
      {/if}

      <div class="row">
        <input
          type="text"
          spellcheck="false"
          autocomplete="off"
          aria-label={t("integrations.steam.collection.placeholder")}
          placeholder={t("integrations.steam.collection.placeholder")}
          bind:value={collectionInput}
          disabled={busy !== null || settings.readOnly || !canImport}
        />
        <button
          class="btn"
          onclick={() => void submitCollection()}
          disabled={busy !== null || settings.readOnly || !canImport}
        >
          {t("integrations.steam.collection.action")}
        </button>
      </div>
      {#if steam && !steam.metadata}
        <p class="field-hint">{t("integrations.steam.collection.unavailable")}</p>
      {/if}
      {#if collectionResult}
        <div class="result" role="status">
          <p class="result-title">{t("integrations.steam.collection.result_title")}</p>
          <p>
            {t("integrations.steam.collection.summary", {
              collections: collectionResult.collections.length,
              members: collectionResult.members.length,
              appended: collectionResult.appended.length,
              already_active: collectionResult.already_active.length,
              not_installed: collectionResult.not_installed.length,
              skipped_invalid: collectionResult.skipped_invalid.length,
            })}
          </p>
        </div>
      {/if}
      {#if steamError}
        <p class="error" role="alert">{steamError}</p>
      {/if}
    </article>

    <article class="integration">
      <h3>{t("integrations.git.title")}</h3>
      <p class="field-hint">{t("integrations.git.hint")}</p>
      <div class="row">
        <input
          class="grow"
          type="url"
          spellcheck="false"
          autocomplete="off"
          aria-label={t("integrations.git.url.placeholder")}
          placeholder={t("integrations.git.url.placeholder")}
          bind:value={gitUrl}
          disabled={busy !== null || settings.readOnly}
        />
      </div>
      <div class="row">
        <input
          class="grow"
          type="text"
          spellcheck="false"
          autocomplete="off"
          aria-label={t("integrations.git.branch.placeholder")}
          placeholder={t("integrations.git.branch.placeholder")}
          bind:value={gitBranch}
          disabled={busy !== null || settings.readOnly}
        />
        <button
          class="btn"
          onclick={() => void submitGit()}
          disabled={busy !== null || settings.readOnly}
        >
          {t("integrations.git.action")}
        </button>
      </div>
      {#if gitError}
        <p class="error" role="alert">{gitError}</p>
      {/if}
    </article>

    <article class="integration">
      <h3>{t("integrations.github.title")}</h3>
      <p class="field-hint">
        {#if github?.token_configured}
          {t("integrations.github.token", {
            masked: github.token_masked ?? "",
            source: github.token_source,
          })}
        {:else}
          {t("integrations.github.token_none")}
        {/if}
      </p>
      <div class="row">
        <button
          class="btn"
          onclick={() => void checkUpdate()}
          disabled={busy !== null || !canCheckUpdate}
        >
          {busy === "github-update"
            ? t("integrations.github.update.checking")
            : t("integrations.github.update.action")}
        </button>
        {#if github && !github.update_check_enabled}
          <span class="field-hint">{t("integrations.github.update.disabled")}</span>
        {/if}
      </div>
      {#if updateResult}
        <div class="result" role="status">
          {#if updateResult.available}
            <p class="result-title">
              {t("integrations.github.update.available", {
                version: updateResult.latest_version ?? "",
                current: updateResult.current_version,
              })}
            </p>
            {#if updateResult.name || updateResult.published_at}
              <p class="field-hint">
                {[updateResult.name, updateResult.published_at].filter(Boolean).join(" · ")}
              </p>
            {/if}
            {#if updateResult.notes}
              <p>{updateResult.notes}</p>
            {/if}
          {:else}
            <p>{t("integrations.github.update.up_to_date", { version: updateResult.current_version })}</p>
          {/if}
        </div>
      {/if}

      <details class="pr-details">
        <summary>{t("integrations.github.pr.title")}</summary>
        <div class="pr-form">
          <div class="row">
            <input
              type="text"
              spellcheck="false"
              autocomplete="off"
              aria-label={t("integrations.github.pr.owner")}
              placeholder={t("integrations.github.pr.owner")}
              bind:value={prOwner}
              disabled={busy !== null || settings.readOnly || !canCreatePr}
            />
            <input
              type="text"
              spellcheck="false"
              autocomplete="off"
              aria-label={t("integrations.github.pr.repo")}
              placeholder={t("integrations.github.pr.repo")}
              bind:value={prRepo}
              disabled={busy !== null || settings.readOnly || !canCreatePr}
            />
          </div>
          <div class="row">
            <input
              type="text"
              spellcheck="false"
              autocomplete="off"
              aria-label={t("integrations.github.pr.base")}
              placeholder={t("integrations.github.pr.base")}
              bind:value={prBase}
              disabled={busy !== null || settings.readOnly || !canCreatePr}
            />
            <input
              type="text"
              spellcheck="false"
              autocomplete="off"
              aria-label={t("integrations.github.pr.head")}
              placeholder={t("integrations.github.pr.head")}
              bind:value={prHead}
              disabled={busy !== null || settings.readOnly || !canCreatePr}
            />
          </div>
          <input
            type="text"
            spellcheck="false"
            autocomplete="off"
            aria-label={t("integrations.github.pr.title_field")}
            placeholder={t("integrations.github.pr.title_field")}
            bind:value={prTitle}
            disabled={busy !== null || settings.readOnly || !canCreatePr}
          />
          <textarea
            rows="2"
            aria-label={t("integrations.github.pr.body")}
            placeholder={t("integrations.github.pr.body")}
            bind:value={prBody}
            disabled={busy !== null || settings.readOnly || !canCreatePr}
          ></textarea>
          <input
            type="text"
            spellcheck="false"
            autocomplete="off"
            aria-label={t("integrations.github.pr.path")}
            placeholder={t("integrations.github.pr.path")}
            bind:value={prPath}
            disabled={busy !== null || settings.readOnly || !canCreatePr}
          />
          <textarea
            rows="4"
            aria-label={t("integrations.github.pr.content")}
            placeholder={t("integrations.github.pr.content")}
            bind:value={prContent}
            disabled={busy !== null || settings.readOnly || !canCreatePr}
          ></textarea>
          <div class="row">
            <button
              class="btn primary"
              onclick={() => void submitPullRequest()}
              disabled={busy !== null || settings.readOnly || !canCreatePr}
            >
              {busy === "github-pr"
                ? t("integrations.github.pr.creating")
                : t("integrations.github.pr.action")}
            </button>
          </div>
          {#if github && !github.token_configured}
            <p class="field-hint">{t("integrations.github.pr.unavailable")}</p>
          {/if}
        </div>
      </details>
      {#if prResult}
        <div class="result" role="status">
          <p class="result-title">
            {t("integrations.github.pr.result", { number: prResult.number, title: prResult.title })}
          </p>
          <p>
            <a href={prResult.html_url} target="_blank" rel="noreferrer">
              {t("integrations.github.pr.open")}
            </a>
          </p>
        </div>
      {/if}
      {#if githubError}
        <p class="error" role="alert">{githubError}</p>
      {/if}
    </article>

    <article class="integration">
      <h3>{t("integrations.todds.title")}</h3>
      <p class="field-hint">{t("integrations.todds.hint")}</p>
      <div class="row">
        <span class="cap" class:ok={todds?.available}>
          TODDS
          {todds?.available ? t("integrations.status.available") : t("integrations.status.unavailable")}
        </span>
      </div>
      <div class="row">
        <button
          class="btn primary"
          onclick={() => void submitTodds("optimize")}
          disabled={busy !== null || settings.readOnly || !canRunTodds}
        >
          {t("integrations.todds.optimize")}
        </button>
        <button
          class="btn"
          onclick={() => void submitTodds("clean")}
          disabled={busy !== null || settings.readOnly || !canRunTodds}
        >
          {t("integrations.todds.clean")}
        </button>
      </div>
      {#if todds && !todds.available}
        <p class="field-hint">{t("integrations.todds.unavailable")}</p>
      {/if}
      {#if toddsError}
        <p class="error" role="alert">{toddsError}</p>
      {/if}
    </article>
  </div>
</section>

<style>
  .integrations-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
  }

  .integration {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }

  .integration h3 {
    margin: 0;
    font-size: 12.5px;
    font-weight: 650;
  }

  .integration input,
  .integration textarea {
    min-width: 0;
  }

  .row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .row input:not(.grow) {
    flex: 1 1 140px;
  }

  .row .grow {
    flex: 1 1 180px;
  }

  .integration > .row > input[type="text"]:only-child,
  .pr-form > input,
  .pr-form > textarea {
    width: 100%;
    box-sizing: border-box;
  }

  .pr-form {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-top: 8px;
  }

  .pr-details summary {
    cursor: pointer;
    font-size: 12px;
    color: var(--accent);
  }

  .cap-row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .cap {
    font-size: 11px;
    border: 1px solid var(--border);
    border-radius: 999px;
    padding: 1px 8px;
    color: var(--muted);
  }

  .cap.ok {
    color: var(--ok);
  }

  .result {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--panel-2);
    padding: 8px 10px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12px;
  }

  .result p {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .result-title {
    font-weight: 600;
  }

  .result a {
    color: var(--accent);
    overflow-wrap: anywhere;
  }

  .error {
    margin: 0;
    color: var(--danger);
    font-size: 12px;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  @media (max-width: 900px) {
    .integrations-grid {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>