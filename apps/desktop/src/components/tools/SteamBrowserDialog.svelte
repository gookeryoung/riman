<script lang="ts">
  import { onDestroy, onMount } from "svelte";

  import ConfirmDialog from "../ConfirmDialog.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { parseSteamInput } from "$lib/steamUrl";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { steamStatus } from "$lib/stores/steam.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { Task } from "$lib/types";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  type PendingAction = {
    action: "download" | "collection" | "resubscribe";
    pfids: string[];
    count: number;
    pfid: string;
    titleKey: string;
    bodyKey: string;
    confirmKey: string;
  };

  let alive = true;
  let rawInput = $state("");
  let downloadList = $state<string[]>([]);
  let action = $state<"download" | "collection" | "resubscribe" | null>(null);
  let pending = $state<PendingAction | null>(null);
  let error = $state<string | null>(null);

  const parsed = $derived(parseSteamInput(rawInput));
  const readonly = $derived(settings.readOnly);
  const busy = $derived(action !== null);
  const canDownload = $derived(Boolean(steamStatus.data?.download));
  const canSubscribe = $derived(steamStatus.canSubscribe);
  const hasRejected = $derived(parsed.rejected.length > 0);
  const hasOpenOnly = $derived(parsed.openOnlyUrls.length > 0);
  const openUrl = $derived(parsed.openUrl && !hasRejected ? parsed.openUrl : null);
  const collectionPfid = $derived(
    parsed.pfids.length === 1 && !hasRejected && !hasOpenOnly ? parsed.pfids[0] : null,
  );

  const addDisabled = $derived(busy || parsed.pfids.length === 0 || hasRejected);
  const addTitle = $derived(
    hasRejected
      ? t("steam.browser.rejected", { count: parsed.rejected.length })
      : parsed.pfids.length === 0
        ? t("steam.browser.download.no_input")
        : t("steam.browser.download.add"),
  );
  const collectionDisabled = $derived(busy || readonly || collectionPfid === null);
  const collectionTitle = $derived(
    readonly
      ? t("steam.browser.readonly")
      : collectionPfid === null
        ? t("steam.browser.collection.unavailable")
        : t("steam.browser.collection.action"),
  );
  const resubscribeDisabled = $derived(
    busy || readonly || !canSubscribe || parsed.pfids.length === 0 || hasRejected,
  );
  const resubscribeTitle = $derived(
    readonly
      ? t("steam.browser.readonly")
      : !canSubscribe
        ? t("steam.browser.resubscribe.unavailable")
        : parsed.pfids.length === 0 || hasRejected
          ? t("steam.browser.resubscribe.no_input")
          : t("steam.browser.resubscribe.action"),
  );
  const downloadDisabled = $derived(
    busy || readonly || !canDownload || downloadList.length === 0,
  );
  const downloadTitle = $derived(
    readonly
      ? t("steam.browser.readonly")
      : !canDownload
        ? t("steam.browser.download.unavailable")
        : downloadList.length === 0
          ? t("steam.browser.download.empty")
          : t("steam.browser.download.start"),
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

  async function refreshAfterChange(): Promise<void> {
    await Promise.all([mods.refreshAll(), app.refreshBootstrap()]);
  }

  function addToDownloadList(): void {
    if (addDisabled) return;
    const existing = new Set(downloadList);
    const added = parsed.pfids.filter((pfid) => !existing.has(pfid));
    if (added.length === 0) return;
    downloadList = [...downloadList, ...added];
    toasts.push(t("steam.browser.parsed", { count: added.length }), "info", 2200);
  }

  function removeFromList(pfid: string): void {
    downloadList = downloadList.filter((value) => value !== pfid);
  }

  function requestDownload(): void {
    if (downloadDisabled || downloadList.length === 0) return;
    pending = {
      action: "download",
      pfids: [...downloadList],
      count: downloadList.length,
      pfid: "",
      titleKey: "steam.browser.download.confirm_title",
      bodyKey: "steam.browser.download.confirm_body",
      confirmKey: "steam.browser.download.confirm",
    };
  }

  function requestCollection(): void {
    const pfid = collectionPfid;
    if (collectionDisabled || pfid === null || pfid === undefined) return;
    pending = {
      action: "collection",
      pfids: [pfid],
      count: 1,
      pfid,
      titleKey: "steam.browser.collection.confirm_title",
      bodyKey: "steam.browser.collection.confirm_body",
      confirmKey: "steam.browser.collection.confirm",
    };
  }

  function requestResubscribe(): void {
    if (resubscribeDisabled || parsed.pfids.length === 0) return;
    pending = {
      action: "resubscribe",
      pfids: [...parsed.pfids],
      count: parsed.pfids.length,
      pfid: "",
      titleKey: "steam.browser.resubscribe.confirm_title",
      bodyKey: "steam.browser.resubscribe.confirm_body",
      confirmKey: "steam.browser.resubscribe.confirm",
    };
  }

  async function runAction(request: PendingAction): Promise<void> {
    error = null;
    action = request.action;
    try {
      if (request.action === "collection") {
        const result = await getApi().importSteamCollection(request.pfid);
        if (!alive) return;
        if (result.appended.length > 0) mods.dirty = true;
        toasts.push(
          t("steam.browser.collection.done", {
            appended: result.appended.length,
            not_installed: result.not_installed.length,
            already: result.already_active.length,
          }),
          "success",
        );
        await refreshAfterChange();
        return;
      }
      if (request.action === "download") {
        const sent = [...request.pfids];
        const ref = await getApi().downloadSteam(sent);
        await tasks.load();
        const task = await waitForTask(ref.task_id);
        if (!alive) return;
        if (task?.status === "failed") {
          const message = t("steam.browser.action_failed", { message: task.message });
          error = message;
          toasts.push(message, "error");
        } else if (task?.status === "cancelled") {
          toasts.push(task.message || t("steam.browser.processing"), "info");
        } else {
          downloadList = downloadList.filter((pfid) => !sent.includes(pfid));
          toasts.push(t("steam.browser.download.done", { count: sent.length }), "success");
        }
        await refreshAfterChange();
        return;
      }
      const ref = await getApi().steamSubscription("resubscribe", request.pfids);
      await tasks.load();
      const task = await waitForTask(ref.task_id);
      if (!alive) return;
      if (task?.status === "failed") {
        const message = t("steam.browser.action_failed", { message: task.message });
        error = message;
        toasts.push(message, "error");
      } else if (task?.status === "cancelled") {
        toasts.push(task.message || t("steam.browser.processing"), "info");
      }
      await refreshAfterChange();
    } catch (cause) {
      if (!alive) return;
      const message = errorMessage(cause);
      error = message;
      toasts.push(message, "error");
    } finally {
      if (alive) action = null;
    }
  }

  async function confirmPending(): Promise<void> {
    const request = pending;
    pending = null;
    if (!request) return;
    await runAction(request);
  }

  onMount(() => {
    void steamStatus.load();
  });

  onDestroy(() => {
    alive = false;
  });
</script>

{#snippet footer()}
  <span class="foot-count">
    {t("steam.browser.download.count", { count: downloadList.length })}
  </span>
  <button class="btn ghost" type="button" onclick={onclose}>{t("action.close")}</button>
{/snippet}

<Modal
  title={t("steam.browser.title")}
  description={t("steam.browser.description")}
  onclose={onclose}
  width="760px"
  footer={footer}
>
  <div class="browser-input">
    <label class="field-label" for="steam-browser-input">{t("steam.browser.input_label")}</label>
    <textarea
      id="steam-browser-input"
      class="text-area"
      rows="3"
      placeholder={t("steam.browser.input_placeholder")}
      bind:value={rawInput}
      disabled={busy}
    ></textarea>
    <p class="field-hint">{t("steam.browser.input_hint")}</p>
  </div>

  {#if hasRejected}
    <p class="notice error" role="alert">
      {t("steam.browser.rejected", { count: parsed.rejected.length })}
    </p>
  {/if}
  {#if hasOpenOnly}
    <p class="notice">{t("steam.browser.open.open_only")}</p>
  {/if}

  {#if parsed.pfids.length > 0}
    <div class="parsed-row">
      <div class="pfid-chips">
        {#each parsed.pfids as pfid (pfid)}
          <span class="pfid-chip">{pfid}</span>
        {/each}
      </div>
      <span class="parsed-count">{t("steam.browser.parsed", { count: parsed.pfids.length })}</span>
    </div>
  {/if}

  <div class="action-row">
    {#if openUrl}
      <a class="btn ghost" href={openUrl} target="_blank" rel="noreferrer">
        {t("steam.browser.open.action")}
      </a>
    {:else}
      <button
        class="btn ghost"
        type="button"
        disabled
        title={t("steam.browser.open.unavailable")}
      >
        {t("steam.browser.open.action")}
      </button>
    {/if}
    <button
      class="btn ghost"
      type="button"
      title={addTitle}
      disabled={addDisabled}
      onclick={addToDownloadList}
    >
      {t("steam.browser.download.add")}
    </button>
    <button
      class="btn ghost"
      type="button"
      title={collectionTitle}
      disabled={collectionDisabled}
      onclick={requestCollection}
    >
      {t("steam.browser.collection.action")}
    </button>
    <button
      class="btn ghost"
      type="button"
      title={resubscribeTitle}
      disabled={resubscribeDisabled}
      onclick={requestResubscribe}
    >
      {t("steam.browser.resubscribe.action")}
    </button>
  </div>

  {#if readonly || !canDownload || !canSubscribe}
    <div class="hints">
      {#if readonly}
        <p class="field-hint">{t("steam.browser.readonly")}</p>
      {/if}
      {#if !canDownload}
        <p class="field-hint">{t("steam.browser.download.unavailable")}</p>
      {/if}
      {#if !canSubscribe}
        <p class="field-hint">{t("steam.browser.resubscribe.unavailable")}</p>
      {/if}
    </div>
  {/if}

  {#if error}
    <p class="error-banner" role="alert">{error}</p>
  {/if}

  <section class="download-box">
    <div class="box-head">
      <h3>{t("steam.browser.download.title")}</h3>
      <span class="box-count">{t("steam.browser.download.count", { count: downloadList.length })}</span>
      {#if downloadList.length > 0}
        <button
          class="btn ghost small"
          type="button"
          disabled={busy}
          onclick={() => (downloadList = [])}
        >
          {t("steam.browser.download.clear")}
        </button>
      {/if}
    </div>
    {#if downloadList.length === 0}
      <p class="field-hint">{t("steam.browser.download.empty")}</p>
    {:else}
      <div class="download-chips">
        {#each downloadList as pfid (pfid)}
          <span class="download-chip">
            {pfid}
            <button
              type="button"
              class="chip-remove"
              aria-label={t("steam.browser.download.remove", { pfid })}
              title={t("steam.browser.download.remove", { pfid })}
              disabled={busy}
              onclick={() => removeFromList(pfid)}
            >
              ×
            </button>
          </span>
        {/each}
      </div>
    {/if}
    <div class="download-actions">
      <button
        class="btn"
        type="button"
        title={downloadTitle}
        disabled={downloadDisabled}
        onclick={requestDownload}
      >
        {t("steam.browser.download.start")}
      </button>
      {#if busy}
        <span class="processing">{t("steam.browser.processing")}</span>
      {/if}
    </div>
  </section>
</Modal>

{#if pending}
  <ConfirmDialog
    title={t(pending.titleKey)}
    message={t(pending.bodyKey, {
      count: pending.count,
      pfid: pending.pfid,
      steamCount: 0,
    })}
    confirmLabel={t(pending.confirmKey)}
    onconfirm={() => void confirmPending()}
    oncancel={() => (pending = null)}
  />
{/if}

<style>
  .browser-input {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .field-label {
    color: var(--text);
    font-size: 12px;
    font-weight: 600;
  }

  .browser-input .field-hint {
    margin: 0;
  }

  .notice {
    margin: 8px 0 0;
    padding: 7px 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    color: var(--muted);
    font-size: 11.5px;
    line-height: 1.5;
  }

  .notice.error,
  .error-banner {
    border-color: var(--danger);
    color: var(--danger);
  }

  .error-banner {
    margin: 8px 0 0;
    padding: 8px 10px;
    border: 1px solid var(--danger);
    border-radius: 6px;
    font-size: 12px;
    line-height: 1.5;
  }

  .parsed-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 10px;
  }

  .pfid-chips,
  .download-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .pfid-chip,
  .download-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 22px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--bg);
    color: var(--text);
    font-size: 11px;
  }

  .parsed-count {
    color: var(--muted);
    font-size: 11px;
  }

  .action-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 12px;
  }

  .action-row .btn.ghost {
    border: 1px solid var(--border);
  }

  .action-row .btn.ghost:hover:not(:disabled) {
    border-color: var(--accent);
  }

  a.btn.ghost {
    text-decoration: none;
  }

  .hints {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin-top: 8px;
  }

  .hints .field-hint {
    margin: 0;
  }

  .download-box {
    margin-top: 14px;
    padding-top: 12px;
    border-top: 1px solid var(--border);
  }

  .box-head {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    margin-bottom: 8px;
  }

  .box-head h3 {
    margin: 0;
    color: var(--text);
    font-size: 12.5px;
    font-weight: 600;
  }

  .box-count {
    color: var(--muted);
    font-size: 11px;
  }

  .box-head .btn.small {
    margin-left: auto;
  }

  .btn.small {
    height: 24px;
    padding: 0 8px;
    font-size: 11px;
  }

  .download-box .field-hint {
    margin: 0;
  }

  .chip-remove {
    display: inline-grid;
    place-items: center;
    width: 16px;
    height: 16px;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: transparent;
    color: var(--muted);
    font-size: 13px;
    line-height: 1;
    cursor: pointer;
  }

  .chip-remove:hover:not(:disabled) {
    color: var(--danger);
  }

  .download-actions {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 10px;
  }

  .processing {
    color: var(--muted);
    font-size: 11.5px;
  }

  .foot-count {
    margin-right: auto;
    color: var(--muted);
    font-size: 11.5px;
  }
</style>