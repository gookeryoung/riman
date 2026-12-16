<script lang="ts">
  import { onMount } from "svelte";

  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { status } from "$lib/stores/status.svelte";
  import type {
    GitHubPullRequestResult,
    GitHubStatus,
    SteamAcfImportResult,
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
  let gitUrl = $state("");
  let gitBranch = $state("");

  let updateResult = $state<UpdateCheckResult | null>(null);
  let acfResult = $state<SteamAcfImportResult | null>(null);
  let acfInput = $state<HTMLInputElement | null>(null);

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
  const canEnsureSteam = $derived(Boolean(settings.data.steam_client_integration));
  const canCheckWorkshop = $derived(Boolean(steam?.metadata));
  const steamworksLabel = $derived(
    steam ? t(`integrations.steam.steamworks_state.${steam.steamworks}`) : "",
  );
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
      status.set(message, "success", 4000);
    } catch (error) {
      steamError = errorMessage(error);
      status.set(t("status.failed", { message: steamError }), "error");
    } finally {
      busy = null;
    }
  }

  async function refreshSteamStatus(): Promise<void> {
    try {
      steam = await getApi().getSteamStatus();
    } catch {
      // 状态刷新失败保留旧值，错误已由动作本身提示。
    }
  }

  async function ensureSteam(): Promise<void> {
    steamError = null;
    busy = "steam-ensure";
    try {
      const result = await getApi().ensureSteam();
      const message = t(
        result.started ? "integrations.steam.ensure.started" : "integrations.steam.ensure.running",
      );
      status.set(message, "success", 4000);
    } catch (error) {
      steamError = errorMessage(error);
      status.set(t("status.failed", { message: steamError }), "error");
    } finally {
      busy = null;
    }
    await refreshSteamStatus();
  }

  async function clearDepotCache(): Promise<void> {
    steamError = null;
    acfResult = null;
    busy = "steam-depotcache";
    try {
      const result = await getApi().clearSteamDepotCache();
      status.set(
        t(
          result.cleared
            ? "integrations.steam.depotcache.done"
            : "integrations.steam.depotcache.nothing",
        ),
        "success",
        4000,
      );
    } catch (error) {
      steamError = errorMessage(error);
      status.set(t("status.failed", { message: steamError }), "error");
    } finally {
      busy = null;
    }
  }

  async function importAcf(result: SteamAcfImportResult): Promise<void> {
    acfResult = result;
    const message = result.applied
      ? t("integrations.steam.acf.done", {
          before: result.items_installed_before,
          after: result.items_installed_after,
        })
      : t("integrations.steam.acf.unchanged", { count: result.items_installed_after });
    status.set(message, "success", 4000);
  }

  async function onAcfSelected(event: Event): Promise<void> {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    if (!file) return;
    steamError = null;
    acfResult = null;
    busy = "steam-acf";
    try {
      const content = await file.text();
      const result = await getApi().importSteamAcf(content);
      await importAcf(result);
    } catch (error) {
      steamError = errorMessage(error);
      status.set(t("status.failed", { message: steamError }), "error");
    } finally {
      busy = null;
      input.value = "";
    }
  }

  async function checkWorkshopUpdates(): Promise<void> {
    steamError = null;
    busy = "steam-update-check";
    try {
      await getApi().checkWorkshopUpdates();
      status.set(t("integrations.steam.update_check.queued"), "success", 4000);
    } catch (error) {
      steamError = errorMessage(error);
      status.set(t("status.failed", { message: steamError }), "error");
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
      const message = t("integrations.git.queued");
      status.set(message, "success", 4000);
    } catch (error) {
      gitError = errorMessage(error);
      status.set(t("status.failed", { message: gitError }), "error");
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
      status.set(t("status.failed", { message: githubError }), "error");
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
      status.set(t("integrations.github.pr.done", { number: result.number }), "success", 4000);
    } catch (error) {
      githubError = errorMessage(error);
      status.set(t("status.failed", { message: githubError }), "error");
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
      status.set(message, "success", 4000);
    } catch (error) {
      toddsError = errorMessage(error);
      status.set(t("status.failed", { message: toddsError }), "error");
    } finally {
      busy = null;
    }
  }
</script>

{#if loadingStatus}
  <p class="settings-card-note">{t("integrations.loading")}</p>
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
        <span class="cap" class:ok={steam?.steamworks === "ready"}>
          {t("integrations.steam.steamworks")} {steamworksLabel}
        </span>
        <span class="cap" class:ok={steam?.steam_running}>
          {t("integrations.steam.steam_running")}
          {steam?.steam_running
            ? t("integrations.steam.running")
            : t("integrations.steam.not_running")}
        </span>
      </div>

      <div class="row">
        <button
          class="btn"
          onclick={() => void ensureSteam()}
          disabled={busy !== null || !canEnsureSteam || Boolean(steam?.steam_running)}
        >
          {t("integrations.steam.ensure.action")}
        </button>
        <button
          class="btn"
          onclick={() => void clearDepotCache()}
          disabled={busy !== null || !canDownload}
        >
          {t("integrations.steam.depotcache.action")}
        </button>
        <button
          class="btn"
          onclick={() => acfInput?.click()}
          disabled={busy !== null || !canDownload}
        >
          {t("integrations.steam.acf.action")}
        </button>
        <input
          bind:this={acfInput}
          class="visually-hidden"
          type="file"
          accept=".acf,.txt,text/plain"
          tabindex="-1"
          aria-hidden="true"
          onchange={(event) => void onAcfSelected(event)}
        />
      </div>
      {#if !canEnsureSteam}
        <p class="field-hint">{t("integrations.steam.ensure.needs_integration")}</p>
      {/if}
      <div class="row">
        <button
          class="btn"
          onclick={() => void checkWorkshopUpdates()}
          disabled={busy !== null || !canCheckWorkshop}
        >
          {t("integrations.steam.update_check.action")}
        </button>
        {#if steam && !steam.metadata}
          <span class="field-hint">{t("integrations.steam.update_check.no_key")}</span>
        {/if}
      </div>
      {#if acfResult}
        <p class="field-hint" role="status">
          {acfResult.applied
            ? t("integrations.steam.acf.done", {
                before: acfResult.items_installed_before,
                after: acfResult.items_installed_after,
              })
            : t("integrations.steam.acf.unchanged", { count: acfResult.items_installed_after })}
        </p>
      {/if}

      <div class="row">
        <input
          class="text-input"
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
      {#if steamError}
        <p class="error" role="alert">{steamError}</p>
      {/if}
    </article>

    <article class="integration">
      <h3>{t("integrations.git.title")}</h3>
      <p class="field-hint">{t("integrations.git.hint")}</p>
      <div class="row">
        <input
          class="text-input grow"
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
          class="text-input grow"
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
              class="text-input"
              type="text"
              spellcheck="false"
              autocomplete="off"
              aria-label={t("integrations.github.pr.owner")}
              placeholder={t("integrations.github.pr.owner")}
              bind:value={prOwner}
              disabled={busy !== null || settings.readOnly || !canCreatePr}
            />
            <input
              class="text-input"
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
              class="text-input"
              type="text"
              spellcheck="false"
              autocomplete="off"
              aria-label={t("integrations.github.pr.base")}
              placeholder={t("integrations.github.pr.base")}
              bind:value={prBase}
              disabled={busy !== null || settings.readOnly || !canCreatePr}
            />
            <input
              class="text-input"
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
            class="text-input"
            type="text"
            spellcheck="false"
            autocomplete="off"
            aria-label={t("integrations.github.pr.title_field")}
            placeholder={t("integrations.github.pr.title_field")}
            bind:value={prTitle}
            disabled={busy !== null || settings.readOnly || !canCreatePr}
          />
          <textarea
            class="text-area"
            rows="2"
            aria-label={t("integrations.github.pr.body")}
            placeholder={t("integrations.github.pr.body")}
            bind:value={prBody}
            disabled={busy !== null || settings.readOnly || !canCreatePr}
          ></textarea>
          <input
            class="text-input"
            type="text"
            spellcheck="false"
            autocomplete="off"
            aria-label={t("integrations.github.pr.path")}
            placeholder={t("integrations.github.pr.path")}
            bind:value={prPath}
            disabled={busy !== null || settings.readOnly || !canCreatePr}
          />
          <textarea
            class="text-area"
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

<style>
  .integrations-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
  }

  .integration {
    border: 1px solid var(--border);
    border-radius: var(--radius-card);
    background: var(--panel);
    padding: 13px 15px;
    display: flex;
    flex-direction: column;
    gap: 9px;
    min-width: 0;
  }

  .integration h3 {
    margin: 0;
    padding-bottom: 8px;
    border-bottom: 1px solid var(--border);
    font-size: 13.5px;
    font-weight: 600;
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

  .pr-form .row input {
    flex: 1 1 0;
    width: auto;
  }

  .pr-form {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-top: 4px;
  }

  .pr-details summary {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 2px 0;
    list-style: none;
    cursor: pointer;
    font-size: 12px;
    color: var(--accent);
    user-select: none;
  }

  .pr-details summary::-webkit-details-marker {
    display: none;
  }

  .pr-details summary::before {
    content: "";
    width: 6px;
    height: 6px;
    border-right: 1.5px solid currentColor;
    border-bottom: 1.5px solid currentColor;
    transform: rotate(-45deg);
    transition: transform 120ms ease;
  }

  .pr-details[open] summary {
    margin-bottom: 4px;
  }

  .pr-details[open] summary::before {
    transform: rotate(45deg);
  }

  .cap-row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .cap {
    padding: 1px 8px;
    border: 1px solid color-mix(in srgb, var(--danger) 30%, transparent);
    border-radius: 999px;
    background: var(--danger-soft);
    color: var(--danger);
    font-size: 11px;
  }

  .cap.ok {
    border-color: color-mix(in srgb, var(--ok) 30%, transparent);
    background: var(--ok-soft);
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

  .visually-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
    border: 0;
  }

  @media (max-width: 900px) {
    .integrations-grid {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>