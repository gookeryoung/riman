<script lang="ts">
  import { onDestroy, onMount } from "svelte";

  import ConfirmDialog from "./ConfirmDialog.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { nativeInstallAppUpdate, type InstallAppUpdateFn } from "$lib/runtime";
  import { settings } from "$lib/stores/settings.svelte";
  import { status } from "$lib/stores/status.svelte";
  import { steamStatus } from "$lib/stores/steam.svelte";
  import { toolsStatus } from "$lib/stores/tools.svelte";
  import type {
    GitHubPullRequestResult,
    GitHubStatus,
    SettingsPatch,
    SteamAcfImportResult,
    SteamStatus,
    Task,
    ToddsAction,
    ToddsStatus,
    ToddsUpdateCheck,
    UpdateCheckResult,
  } from "$lib/types";

  let steam = $state<SteamStatus | null>(null);
  let github = $state<GitHubStatus | null>(null);
  let todds = $state<ToddsStatus | null>(null);
  let loadingStatus = $state(true);

  let steamError = $state<string | null>(null);
  let steamcmdError = $state<string | null>(null);
  let gitError = $state<string | null>(null);
  let githubError = $state<string | null>(null);
  let toddsError = $state<string | null>(null);
  let busy = $state<string | null>(null);
  let steamcmdPath = $state("");
  let downloadProxy = $state("");
  let steamcmdDownloadUrl = $state("");
  let steamApiKey = $state("");
  let toddsPath = $state("");
  let toddsCustomCommand = $state("");
  let pendingSteamcmdReinstall = $state(false);
  let toddsUpdate = $state<ToddsUpdateCheck | null>(null);
  let pendingToddsUpdate = $state(false);
  let destroyed = false;

  let pfids = $state("");
  let gitUrl = $state("");
  let gitBranch = $state("");

  let updateResult = $state<UpdateCheckResult | null>(null);
  let updateDownloading = $state(false);
  let updateMessage = $state("");
  const nativeInstallUpdate = nativeInstallAppUpdate();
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
  const canInstallUpdate = $derived(Boolean(nativeInstallUpdate));
  const canCreatePr = $derived(Boolean(github?.token_configured));
  const canRunTodds = $derived(Boolean(todds?.available));
  const toddsManaged = $derived(Boolean(todds?.managed));
  const tools = $derived(toolsStatus.data);
  const steamcmdAvailable = $derived(Boolean(tools?.steamcmd.available));
  const steamcmdManaged = $derived(Boolean(tools?.steamcmd.managed));

  onMount(() => {
    steamcmdPath = settings.data.steamcmd_path;
    downloadProxy = settings.data.download_proxy;
    steamcmdDownloadUrl = settings.data.steamcmd_download_url;
    toddsPath = settings.data.todds_path;
    toddsCustomCommand = settings.data.todds_custom_command;
    void loadStatuses();
  });

  onDestroy(() => {
    destroyed = true;
  });

  async function loadStatuses(): Promise<void> {
    loadingStatus = true;
    const [steamResult, githubResult, toddsResult] = await Promise.allSettled([
      getApi().getSteamStatus(),
      getApi().getGithubStatus(),
      getApi().getToddsStatus(),
      toolsStatus.load(),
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
    // 同步共享 store（模组页 / 列表 / 状态栏都读它），让订阅门控立即解除。
    await Promise.allSettled([steamStatus.load(), toolsStatus.load()]);
  }

  async function ensureSteam(): Promise<void> {
    steamError = null;
    busy = "steam-ensure";
    try {
      const result = await getApi().ensureSteam();
      const message = t(
        result.started
          ? "integrations.steam.ensure.started"
          : result.steam_running
            ? "integrations.steam.ensure.rechecked"
            : "integrations.steam.ensure.running",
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

  async function saveSteamcmdPath(): Promise<void> {
    steamcmdError = null;
    const trimmed = steamcmdPath.trim();
    if (trimmed.length > 2048 || /[\u0000\r\n]/.test(trimmed)) {
      steamcmdError = t("integrations.steamcmd.path.invalid");
      status.set(t("status.failed", { message: steamcmdError }), "error");
      return;
    }
    busy = "steamcmd-path";
    try {
      await settings.save({ steamcmd_path: trimmed });
      steamcmdPath = trimmed;
      status.set(t("integrations.steamcmd.path.saved"), "success", 3000);
      await Promise.allSettled([steamStatus.load(), toolsStatus.load()]);
    } catch (error) {
      steamcmdError = errorMessage(error);
      status.set(t("status.failed", { message: steamcmdError }), "error");
    } finally {
      busy = null;
    }
  }

  function validEndpointField(value: string): boolean {
    if (value.length > 2048) return false;
    if (value === "") return true;
    if (/[\s\u0000-\u001f\u007f\\]/.test(value)) return false;
    const match = /^https?:\/\/([^/?#]+)/.exec(value);
    if (!match) return false;
    const authority = match[1] ?? "";
    return authority.length > 0 && !authority.startsWith(":") && !authority.includes("@");
  }

  async function saveSteamcmdNetwork(): Promise<void> {
    steamcmdError = null;
    const proxy = downloadProxy.trim();
    const mirror = steamcmdDownloadUrl.trim();
    if (
      /[\u0000-\u001f\u007f\\]/.test(downloadProxy) ||
      /[\u0000-\u001f\u007f\\]/.test(steamcmdDownloadUrl) ||
      !validEndpointField(proxy) ||
      !validEndpointField(mirror)
    ) {
      steamcmdError = t("integrations.steamcmd.network.invalid");
      status.set(t("status.failed", { message: steamcmdError }), "error");
      return;
    }
    busy = "steamcmd-network";
    try {
      await settings.save({ download_proxy: proxy, steamcmd_download_url: mirror });
      downloadProxy = proxy;
      steamcmdDownloadUrl = mirror;
      status.set(t("integrations.steamcmd.network.saved"), "success", 3000);
    } catch (error) {
      steamcmdError = errorMessage(error);
      status.set(t("status.failed", { message: steamcmdError }), "error");
    } finally {
      busy = null;
    }
  }

  async function saveSteamcmdOption(
    patch: Partial<Pick<SettingsPatch, "steamcmd_validate_downloads" | "steamcmd_delete_before_update">>,
  ): Promise<void> {
    steamcmdError = null;
    busy = "steamcmd-options";
    try {
      await settings.save(patch);
    } catch (error) {
      steamcmdError = errorMessage(error);
      status.set(t("status.failed", { message: steamcmdError }), "error");
    } finally {
      busy = null;
    }
  }

  async function importLegacySteamApiKey(): Promise<void> {
    steamError = null;
    busy = "steam-apikey-import";
    try {
      const result = await getApi().importLegacySteamApiKey();
      if (result.imported) {
        status.set(t("integrations.steam.apikey.imported"), "success", 4000);
        await refreshSteamStatus();
      } else {
        status.set(t("integrations.steam.apikey.import_none"), "info", 5000);
      }
    } catch (error) {
      steamError = errorMessage(error);
      status.set(t("status.failed", { message: steamError }), "error");
    } finally {
      busy = null;
    }
  }

  async function saveSteamApiKey(): Promise<void> {
    steamError = null;
    const trimmed = steamApiKey.trim();
    const invalidLength = trimmed.length > 0 && trimmed.length !== 32;
    if (trimmed.length > 256 || /[\u0000-\u001f\u007f]/.test(trimmed) || invalidLength) {
      steamError = t("integrations.steam.apikey.invalid");
      status.set(t("status.failed", { message: steamError }), "error");
      return;
    }
    busy = "steam-apikey";
    try {
      await settings.save({ steam_apikey: trimmed });
      steamApiKey = "";
      status.set(t("integrations.steam.apikey.saved"), "success", 3000);
      await refreshSteamStatus();
    } catch (error) {
      steamError = errorMessage(error);
      status.set(t("status.failed", { message: steamError }), "error");
    } finally {
      busy = null;
    }
  }

  async function saveToddsPath(): Promise<void> {
    toddsError = null;
    const trimmed = toddsPath.trim();
    if (trimmed.length > 2048 || /[\u0000\r\n]/.test(trimmed)) {
      toddsError = t("integrations.todds.path.invalid");
      status.set(t("status.failed", { message: toddsError }), "error");
      return;
    }
    busy = "todds-path";
    try {
      await settings.save({ todds_path: trimmed });
      toddsPath = trimmed;
      toddsUpdate = null;
      status.set(t("integrations.todds.path.saved"), "success", 3000);
      await refreshToddsStatus();
    } catch (error) {
      toddsError = errorMessage(error);
      status.set(t("status.failed", { message: toddsError }), "error");
    } finally {
      busy = null;
    }
  }

  async function refreshToddsStatus(): Promise<void> {
    try {
      todds = await getApi().getToddsStatus();
    } catch {
      // 状态刷新失败保留旧值。
    }
    await toolsStatus.load();
  }

  async function saveToddsCustomCommand(): Promise<void> {
    toddsError = null;
    const trimmed = toddsCustomCommand.trim();
    if (trimmed.length > 2048 || /[\u0000\r\n]/.test(trimmed)) {
      toddsError = t("integrations.todds.custom_command.invalid");
      status.set(t("status.failed", { message: toddsError }), "error");
      return;
    }
    busy = "todds-options";
    try {
      await settings.save({ todds_custom_command: trimmed });
      toddsCustomCommand = trimmed;
      status.set(t("integrations.todds.custom_command.saved"), "success", 3000);
    } catch (error) {
      toddsError = errorMessage(error);
      status.set(t("status.failed", { message: toddsError }), "error");
    } finally {
      busy = null;
    }
  }

  async function saveToddsOption(
    patch: Partial<
      Pick<
        SettingsPatch,
        | "todds_preset"
        | "todds_active_mods_target"
        | "todds_dry_run"
        | "todds_overwrite"
        | "auto_delete_orphaned_dds"
      >
    >,
  ): Promise<void> {
    toddsError = null;
    busy = "todds-options";
    try {
      await settings.save(patch);
    } catch (error) {
      toddsError = errorMessage(error);
      status.set(t("status.failed", { message: toddsError }), "error");
    } finally {
      busy = null;
    }
  }

  async function installSteamcmd(reinstall: boolean): Promise<void> {
    steamcmdError = null;
    busy = "steamcmd-install";
    try {
      await getApi().installSteamCmd(reinstall);
      status.set(t("integrations.steamcmd.install.queued"), "success", 4000);
    } catch (error) {
      steamcmdError = errorMessage(error);
      status.set(t("status.failed", { message: steamcmdError }), "error");
    } finally {
      busy = null;
    }
  }

  function requestSteamcmdInstall(): void {
    if (steamcmdManaged) {
      pendingSteamcmdReinstall = true;
      return;
    }
    void installSteamcmd(false);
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
    if (!updateDownloading) updateMessage = "";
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

  async function downloadAndInstallUpdate(): Promise<void> {
    githubError = null;
    if (!updateResult?.available) return;
    if (!nativeInstallUpdate) {
      githubError = t("integrations.github.update.no_native");
      return;
    }
    busy = "github-update-download";
    updateMessage = t("integrations.github.update.downloading");
    try {
      const task = await getApi().downloadGithubUpdate();
      updateDownloading = true;
      void watchUpdateDownload(task.task_id, nativeInstallUpdate);
    } catch (error) {
      updateMessage = "";
      githubError = errorMessage(error);
      status.set(t("status.failed", { message: githubError }), "error");
    } finally {
      busy = null;
    }
  }

  async function watchUpdateDownload(
    taskId: string,
    install: InstallAppUpdateFn,
  ): Promise<void> {
    for (let attempt = 0; attempt < 900 && !destroyed; attempt += 1) {
      await new Promise((resolve) => setTimeout(resolve, 800));
      if (destroyed) return;
      let task: Task | undefined;
      try {
        const response = await getApi().listTasks();
        task = response.items.find((item) => item.id === taskId);
      } catch (error) {
        if (destroyed) return;
        updateDownloading = false;
        updateMessage = "";
        githubError = errorMessage(error);
        return;
      }
      if (!task) continue;
      if (task.status === "running" || task.status === "queued") {
        if (task.message) updateMessage = task.message;
        continue;
      }
      updateDownloading = false;
      if (task.status === "cancelled") {
        updateMessage = "";
        status.set(t("integrations.github.update.cancelled"), "info", 4000);
        return;
      }
      if (task.status === "failed") {
        updateMessage = "";
        githubError = task.message || t("integrations.github.update.failed");
        status.set(t("status.failed", { message: githubError }), "error");
        return;
      }
      updateMessage = t("integrations.github.update.installing");
      try {
        const outcome = await install();
        status.set(
          t(
            outcome === "appimage_replaced"
              ? "integrations.github.update.appimage_restart"
              : "integrations.github.update.installer_started",
          ),
          "success",
          5000,
        );
      } catch (error) {
        updateMessage = "";
        githubError = errorMessage(error);
        status.set(t("status.failed", { message: githubError }), "error");
      }
      return;
    }
    if (!destroyed) {
      updateDownloading = false;
      updateMessage = "";
      githubError = t("integrations.github.update.timeout");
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

  async function openToddsFolder(): Promise<void> {
    toddsError = null;
    busy = "todds-open";
    try {
      await getApi().openToddsFolder();
      status.set(t("integrations.todds.open.done"), "success", 3000);
    } catch (error) {
      toddsError = errorMessage(error);
      status.set(t("status.failed", { message: toddsError }), "error");
    } finally {
      busy = null;
    }
  }

  async function checkToddsUpdate(): Promise<void> {
    toddsError = null;
    busy = "todds-update-check";
    try {
      const result = await getApi().checkToddsUpdate();
      toddsUpdate = result;
      const message = result.update_available
        ? t("integrations.todds.update_check.available", {
            latest: result.latest_version,
            installed: result.installed_version ?? t("integrations.todds.version_unknown"),
          })
        : t("integrations.todds.update_check.up_to_date", {
            version: result.latest_version,
          });
      status.set(message, "success", 4000);
    } catch (error) {
      toddsError = errorMessage(error);
      status.set(t("status.failed", { message: toddsError }), "error");
    } finally {
      busy = null;
    }
  }

  async function installTodds(reinstall: boolean): Promise<void> {
    toddsError = null;
    busy = "todds-install";
    try {
      const task = await getApi().installTodds(reinstall);
      status.set(t("integrations.todds.install.queued"), "success", 4000);
      void watchToddsInstall(task.task_id);
    } catch (error) {
      toddsError = errorMessage(error);
      status.set(t("status.failed", { message: toddsError }), "error");
    } finally {
      busy = null;
    }
  }

  async function watchToddsInstall(taskId: string): Promise<void> {
    // 安装 / 更新是后台任务：轮询到终态后刷新 TODDS 状态（状态栏另有 10 秒轮询兜底）。
    for (let attempt = 0; attempt < 120 && !destroyed; attempt += 1) {
      await new Promise((resolve) => setTimeout(resolve, 800));
      if (destroyed) return;
      try {
        const response = await getApi().listTasks();
        const task = response.items.find((item) => item.id === taskId);
        if (!task || task.status === "running" || task.status === "queued") continue;
        await refreshToddsStatus();
        if (task.status === "failed") {
          toddsError = task.message;
          status.set(t("status.failed", { message: task.message }), "error");
        } else if (task.status === "succeeded") {
          toddsUpdate = null;
          status.set(task.message || t("integrations.todds.install.done"), "success", 4000);
        }
        return;
      } catch {
        return;
      }
    }
  }

  function requestToddsInstall(): void {
    if (toddsManaged) {
      pendingToddsUpdate = true;
      return;
    }
    void installTodds(false);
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
          disabled={busy !== null || !canEnsureSteam}
        >
          {steam?.steam_running && steam.steamworks !== "ready"
            ? t("integrations.steam.ensure.recheck")
            : t("integrations.steam.ensure.action")}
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
      {#if steam && !steam.metadata}
        <div class="result apikey-guide">
          <p class="result-title">{t("integrations.steam.apikey.guide_title")}</p>
          <ol class="guide-steps">
            <li>{t("integrations.steam.apikey.guide_step1")}</li>
            <li>{t("integrations.steam.apikey.guide_step2")}</li>
            <li>{t("integrations.steam.apikey.guide_step3")}</li>
          </ol>
        </div>
      {/if}
      <div class="row">
        <input
          class="text-input grow"
          type="password"
          spellcheck="false"
          autocomplete="off"
          aria-label={t("integrations.steam.apikey.placeholder")}
          placeholder={t("integrations.steam.apikey.placeholder")}
          bind:value={steamApiKey}
          disabled={busy !== null || settings.readOnly}
        />
        <button
          class="btn"
          onclick={() => void saveSteamApiKey()}
          disabled={busy !== null || settings.readOnly}
        >
          {t("integrations.steam.apikey.save")}
        </button>
      </div>
      <div class="row">
        <a
          class="btn api-key-link"
          href="https://steamcommunity.com/dev/apikey"
          target="_blank"
          rel="noopener noreferrer"
        >
          {t("integrations.steam.apikey.get")}
        </a>
        <button
          class="btn"
          onclick={() => void importLegacySteamApiKey()}
          disabled={busy !== null || settings.readOnly}
        >
          {t("integrations.steam.apikey.import_legacy")}
        </button>
      </div>
      <p class="field-hint">{t("integrations.steam.apikey.hint")}</p>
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
      <h3>{t("integrations.steamcmd.title")}</h3>
      <p class="field-hint">{t("integrations.steamcmd.hint")}</p>
      <div class="cap-row">
        <span class="cap" class:ok={steamcmdAvailable}>
          {t("integrations.steamcmd.title")}
          {steamcmdAvailable
            ? t("integrations.steamcmd.available")
            : t("integrations.steamcmd.unavailable")}
        </span>
        <span class="cap" class:ok={steamcmdManaged}>{t("integrations.steamcmd.managed")}</span>
      </div>
      <div class="row">
        <input
          class="text-input grow"
          type="text"
          spellcheck="false"
          autocomplete="off"
          aria-label={t("integrations.steamcmd.path.label")}
          placeholder={t("integrations.steamcmd.path.placeholder")}
          bind:value={steamcmdPath}
          disabled={busy !== null || settings.readOnly}
        />
        <button
          class="btn"
          onclick={() => void saveSteamcmdPath()}
          disabled={busy !== null || settings.readOnly}
        >
          {t("integrations.steamcmd.path.save")}
        </button>
      </div>
      <p class="field-hint">{t("integrations.steamcmd.network.hint")}</p>
      <div class="row">
        <input
          class="text-input grow"
          type="text"
          spellcheck="false"
          autocomplete="off"
          aria-label={t("integrations.steamcmd.network.proxy.label")}
          placeholder={t("integrations.steamcmd.network.proxy.placeholder")}
          bind:value={downloadProxy}
          disabled={busy !== null || settings.readOnly}
        />
      </div>
      <div class="row">
        <input
          class="text-input grow"
          type="text"
          spellcheck="false"
          autocomplete="off"
          aria-label={t("integrations.steamcmd.network.mirror.label")}
          placeholder={t("integrations.steamcmd.network.mirror.placeholder")}
          bind:value={steamcmdDownloadUrl}
          disabled={busy !== null || settings.readOnly}
        />
        <button
          class="btn"
          onclick={() => void saveSteamcmdNetwork()}
          disabled={busy !== null || settings.readOnly}
        >
          {t("integrations.steamcmd.network.save")}
        </button>
      </div>
      <label class="toggle-row">
        <input
          class="settings-switch"
          type="checkbox"
          checked={settings.data.steamcmd_validate_downloads}
          disabled={busy !== null || settings.readOnly}
          onchange={(event) =>
            void saveSteamcmdOption({
              steamcmd_validate_downloads: (event.currentTarget as HTMLInputElement).checked,
            })}
        />
        <span>{t("integrations.steamcmd.options.validate")}</span>
      </label>
      <label class="toggle-row">
        <input
          class="settings-switch"
          type="checkbox"
          checked={settings.data.steamcmd_delete_before_update}
          disabled={busy !== null || settings.readOnly}
          onchange={(event) =>
            void saveSteamcmdOption({
              steamcmd_delete_before_update: (event.currentTarget as HTMLInputElement).checked,
            })}
        />
        <span>{t("integrations.steamcmd.options.delete_before_update")}</span>
      </label>
      <div class="row">
        <button
          class="btn"
          onclick={requestSteamcmdInstall}
          disabled={busy !== null || settings.readOnly}
        >
          {steamcmdManaged
            ? t("integrations.steamcmd.reinstall")
            : t("integrations.steamcmd.install")}
        </button>
      </div>
      {#if steamcmdError}
        <p class="error" role="alert">{steamcmdError}</p>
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
          disabled={busy !== null || updateDownloading || !canCheckUpdate}
        >
          {busy === "github-update"
            ? t("integrations.github.update.checking")
            : t("integrations.github.update.action")}
        </button>
        {#if updateResult?.available}
          <button
            class="btn"
            onclick={() => void downloadAndInstallUpdate()}
            disabled={busy !== null || updateDownloading || !canCheckUpdate || !canInstallUpdate}
          >
            {updateDownloading
              ? t("integrations.github.update.downloading")
              : t("integrations.github.update.install")}
          </button>
        {/if}
        {#if github && !github.update_check_enabled}
          <span class="field-hint">{t("integrations.github.update.disabled")}</span>
        {/if}
      </div>
      {#if updateMessage}
        <p class="field-hint" role="status">{updateMessage}</p>
      {/if}
      {#if updateResult?.available && !canInstallUpdate}
        <p class="field-hint">{t("integrations.github.update.no_native")}</p>
      {/if}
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
      <div class="cap-row">
        <span class="cap" class:ok={todds?.available}>
          TODDS
          {todds?.available ? t("integrations.status.available") : t("integrations.status.unavailable")}
        </span>
        <span class="cap" class:ok={toddsManaged}>{t("integrations.todds.managed")}</span>
        {#if todds?.installed_version}
          <span class="cap ok">
            {t("integrations.todds.version_cap", { version: todds.installed_version })}
          </span>
        {/if}
      </div>
      <div class="row">
        <input
          class="text-input grow"
          type="text"
          spellcheck="false"
          autocomplete="off"
          aria-label={t("integrations.todds.path.label")}
          placeholder={t("integrations.todds.path.placeholder")}
          bind:value={toddsPath}
          disabled={busy !== null || settings.readOnly}
        />
        <button
          class="btn"
          onclick={() => void saveToddsPath()}
          disabled={busy !== null || settings.readOnly}
        >
          {t("integrations.todds.path.save")}
        </button>
        <button
          class="btn"
          onclick={() => void openToddsFolder()}
          disabled={busy !== null}
        >
          {t("integrations.todds.open_folder")}
        </button>
      </div>
      <div class="row">
        <select
          class="text-input"
          aria-label={t("integrations.todds.preset.label")}
          value={settings.data.todds_preset}
          disabled={busy !== null || settings.readOnly}
          onchange={(event) =>
            void saveToddsOption({
              todds_preset: (event.currentTarget as HTMLSelectElement).value,
            })}
        >
          <option value="optimized">{t("integrations.todds.preset.optimized")}</option>
          <option value="custom">{t("integrations.todds.preset.custom")}</option>
        </select>
        <span class="field-hint">{t("integrations.todds.preset.label")}</span>
      </div>
      {#if settings.data.todds_preset === "custom"}
        <div class="row">
          <input
            class="text-input grow"
            type="text"
            spellcheck="false"
            autocomplete="off"
            aria-label={t("integrations.todds.custom_command.placeholder")}
            placeholder={t("integrations.todds.custom_command.placeholder")}
            bind:value={toddsCustomCommand}
            disabled={busy !== null || settings.readOnly}
          />
          <button
            class="btn"
            onclick={() => void saveToddsCustomCommand()}
            disabled={busy !== null || settings.readOnly}
          >
            {t("integrations.todds.custom_command.save")}
          </button>
        </div>
      {/if}
      <label class="toggle-row">
        <input
          class="settings-switch"
          type="checkbox"
          checked={settings.data.todds_active_mods_target}
          disabled={busy !== null || settings.readOnly}
          onchange={(event) =>
            void saveToddsOption({
              todds_active_mods_target: (event.currentTarget as HTMLInputElement).checked,
            })}
        />
        <span>{t("integrations.todds.options.active_mods_target")}</span>
      </label>
      <label class="toggle-row">
        <input
          class="settings-switch"
          type="checkbox"
          checked={settings.data.todds_dry_run}
          disabled={busy !== null || settings.readOnly}
          onchange={(event) =>
            void saveToddsOption({
              todds_dry_run: (event.currentTarget as HTMLInputElement).checked,
            })}
        />
        <span>{t("integrations.todds.options.dry_run")}</span>
      </label>
      <label class="toggle-row">
        <input
          class="settings-switch"
          type="checkbox"
          checked={settings.data.todds_overwrite}
          disabled={busy !== null || settings.readOnly}
          onchange={(event) =>
            void saveToddsOption({
              todds_overwrite: (event.currentTarget as HTMLInputElement).checked,
            })}
        />
        <span>{t("integrations.todds.options.overwrite")}</span>
      </label>
      <label class="toggle-row">
        <input
          class="settings-switch"
          type="checkbox"
          checked={settings.data.auto_delete_orphaned_dds}
          disabled={busy !== null || settings.readOnly}
          onchange={(event) =>
            void saveToddsOption({
              auto_delete_orphaned_dds: (event.currentTarget as HTMLInputElement).checked,
            })}
        />
        <span>{t("integrations.todds.options.delete_orphaned_dds")}</span>
      </label>
      <div class="row">
        <button
          class="btn"
          onclick={requestToddsInstall}
          disabled={busy !== null || settings.readOnly}
        >
          {toddsManaged ? t("integrations.todds.update") : t("integrations.todds.install")}
        </button>
        <button
          class="btn"
          onclick={() => void checkToddsUpdate()}
          disabled={busy !== null}
        >
          {t("integrations.todds.update_check")}
        </button>
      </div>
      {#if toddsUpdate}
        <p class="field-hint" role="status">
          {toddsUpdate.update_available
            ? t("integrations.todds.update_check.available", {
                latest: toddsUpdate.latest_version,
                installed: toddsUpdate.installed_version ?? t("integrations.todds.version_unknown"),
              })
            : t("integrations.todds.update_check.up_to_date", {
                version: toddsUpdate.latest_version,
              })}
        </p>
      {/if}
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

{#if pendingSteamcmdReinstall}
  <ConfirmDialog
    title={t("integrations.steamcmd.reinstall.confirm_title")}
    message={t("integrations.steamcmd.reinstall.confirm_message")}
    confirmLabel={t("integrations.steamcmd.reinstall")}
    onconfirm={() => {
      pendingSteamcmdReinstall = false;
      void installSteamcmd(true);
    }}
    oncancel={() => (pendingSteamcmdReinstall = false)}
  />
{/if}

{#if pendingToddsUpdate}
  <ConfirmDialog
    title={t("integrations.todds.update.confirm_title")}
    message={t("integrations.todds.update.confirm_message")}
    confirmLabel={t("integrations.todds.update")}
    onconfirm={() => {
      pendingToddsUpdate = false;
      void installTodds(true);
    }}
    oncancel={() => (pendingToddsUpdate = false)}
  />
{/if}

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

  .api-key-link {
    text-decoration: none;
  }

  .guide-steps {
    margin: 0;
    padding-left: 18px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    color: var(--muted);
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