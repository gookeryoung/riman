<script lang="ts">
  import { onMount } from "svelte";

  import NavRail from "./components/NavRail.svelte";
  import ShellHeader from "./components/ShellHeader.svelte";
  import SortWarningsDialog from "./components/SortWarningsDialog.svelte";
  import StatusBar from "./components/StatusBar.svelte";
  import ToastStack from "./components/ToastStack.svelte";
  import DragLayer from "./components/DragLayer.svelte";
import MigrationWizard from "./components/MigrationWizard.svelte";
  import DatabasePage from "./components/pages/DatabasePage.svelte";
  import LogPage from "./components/pages/LogPage.svelte";
  import ModsPage from "./components/pages/ModsPage.svelte";
  import RulesPage from "./components/pages/RulesPage.svelte";
  import SettingsPage from "./components/pages/SettingsPage.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { drag } from "$lib/stores/drag.svelte";
  import { mods } from "$lib/stores/mods.svelte";
import { navigation } from "$lib/stores/navigation.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { status } from "$lib/stores/status.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { ListId, PageId, ServerEvent, SteamWorkshopUpdateDetail, Task } from "$lib/types";
  import { isSortWarningsDetail } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  const page = $derived(navigation.page);
  let warningTask = $state<Task | null>(null);
  const warningDetail = $derived(
    warningTask && isSortWarningsDetail(warningTask.detail) ? warningTask.detail : null,
  );
  let launching = $state(false);

  let disposed = false;
  let pumping = false;
  let loadHistorySynced = false;
  let eventsController: AbortController | null = null;
  const completedTasks = new Set<string>();

  onMount(() => {
    void app.init();
    return () => {
      disposed = true;
      eventsController?.abort();
      drag.cancel();
    };
  });

  // 应用启动后静默同步一次加载耗时（ADR 0042 F9）；失败不影响启动与界面。
  $effect(() => {
    if (app.connection !== "ready" || loadHistorySynced) return;
    loadHistorySynced = true;
    const api = getApi();
    if (typeof api.syncLoadHistory !== "function") return;
    void api.syncLoadHistory().catch(() => {});
  });

  $effect(() => {
    if (app.connection !== "ready" || app.demo || pumping || disposed) return;
    pumping = true;
    void pumpEvents().finally(() => {
      pumping = false;
    });
  });

  /** SSE 断线后 2 秒重连；连接错误只写状态栏，不打断已经渲染的列表。 */
  async function pumpEvents(): Promise<void> {
    while (!disposed && app.connection === "ready" && !app.demo) {
      const controller = new AbortController();
      eventsController = controller;
      try {
        await getApi().subscribeEvents(handleEvent, controller.signal);
      } catch (error) {
        if (disposed || controller.signal.aborted) return;
        status.set(errorMessage(error), "error", 4000);
      }
      if (disposed) return;
      await new Promise((resolve) => setTimeout(resolve, 2000));
    }
  }

  function handleEvent(event: ServerEvent): void {
    if (event.type === "task") {
      tasks.upsert(event.task);
      if (event.task.status === "succeeded" || event.task.status === "failed") {
        void onTaskFinished(event.task);
      }
      return;
    }
    if (event.type === "mods_changed") {
      void mods.refreshAll();
      void app.refreshBootstrap();
      return;
    }
    if (event.type === "dbs_changed") {
      void app.refreshBootstrap();
      return;
    }
    if (event.type === "migration_progress") {
      app.handleMigrationProgress(event);
      return;
    }
    status.set(t("status.failed", { message: event.message }), "error");
    toasts.push(event.message, "error");
  }

  async function onTaskFinished(task: Task): Promise<void> {
    if (completedTasks.has(task.id)) return;
    completedTasks.add(task.id);

    try {
      await mods.refreshAll();
      await app.refreshBootstrap();
    } catch {
      // 刷新失败不覆盖任务本身的结论，状态栏仍以任务为准。
    }

    if (task.status === "failed") {
      status.set(t("status.failed", { message: task.message }), "error");
      toasts.push(task.message, "error");
      return;
    }

    const kind = task.kind.toLowerCase();
    if (kind.includes("launch")) {
      status.set(t("status.launched"), "success");
      toasts.push(t("status.launched"), "success");
    } else if (kind.includes("apply") || kind.includes("save")) {
      mods.dirty = false;
      status.set(t("status.saved"), "success");
    } else if (kind.includes("sort")) {
      const detail = isSortWarningsDetail(task.detail) ? task.detail : null;
      if (detail?.order_changed) mods.dirty = true;
      status.set(t("status.sorted"), "success");
      if (detail && detail.total > 0) warningTask = task;
    } else if (kind === "workshop_update") {
      const detail = task.detail as unknown as SteamWorkshopUpdateDetail | null | undefined;
      if (detail && typeof detail.checked === "number") {
        toasts.push(
          t("integrations.steam.update_check.done", {
            checked: detail.checked,
            updated: detail.updated,
            failed: detail.failed_pfids?.length ?? 0,
          }),
          "success",
        );
      }
      status.set(task.message || t("status.ready"));
    } else if (kind === "steamworks") {
      toasts.push(t("integrations.steam.subscribe.done"), "success");
      status.set(task.message || t("status.ready"));
    } else status.set(task.message || t("status.ready"));
  }

  function focusSearch(): void {
    const input = document.querySelector<HTMLInputElement>("[data-global-search]");
    input?.focus();
    input?.select();
  }

  function focusList(list: ListId): void {
    // 作用域为「全部」时保持两栏同时过滤，不跟随聚焦列表切换。
    if (mods.searchScope === "all") return;
    mods.setSearchScope(list);
  }

  async function refresh(): Promise<void> {
    await app.refreshAll();
  }

  async function restore(): Promise<void> {
    // 拖拽会先乐观更新再落盘；「还原」丢弃本地视图，重新以 server 为准。
    await mods.refreshAll();
    await app.refreshBootstrap();
    status.set(t("status.restored"), "success");
  }

  async function sort(): Promise<void> {
    if (settings.readOnly) return;
    try {
      status.set(t("status.sorting"), "info", 0);
      const ref = await getApi().startSort();
      if (app.demo) {
        await tasks.load();
        const task = tasks.items.find((item) => item.id === ref.task_id) ?? null;
        const detail = task && isSortWarningsDetail(task.detail) ? task.detail : null;
        await mods.refreshAll();
        await app.refreshBootstrap();
        if (detail?.order_changed) mods.dirty = true;
        status.set(t("status.sorted"), "success");
        if (task && detail && detail.total > 0) warningTask = task;
      }
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
    }
  }

  async function save(): Promise<void> {
    if (!mods.dirty) return;
    if (settings.readOnly) {
      toasts.push(t("settings.read_only", { reason: settings.readOnlyReason ?? "" }), "error");
      return;
    }
    try {
      status.set(t("status.saving"), "info", 0);
      await getApi().applySort();
      if (app.demo) {
        mods.dirty = false;
        status.set(t("status.saved"), "success");
      }
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
    }
  }

  async function launch(): Promise<void> {
    if (settings.readOnly) {
      toasts.push(t("settings.read_only", { reason: settings.readOnlyReason ?? "" }), "error");
      return;
    }
    if (launching || tasks.running.length > 0) return;
    launching = true;
    try {
      status.set(t("status.launching"), "info", 0);
      const result = await getApi().launchGame();
      await tasks.load();
      if (app.demo) {
        const task = tasks.items.find((item) => item.id === result.task_id);
        if (task) await onTaskFinished(task);
        else status.set(t("status.launched"), "success");
      }
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
    } finally {
      launching = false;
    }
  }

  function onWindowKeydown(event: KeyboardEvent): void {
    if (event.defaultPrevented) return;
    if (app.migrationHealth) return;
    const modifier = event.ctrlKey || event.metaKey;
    const key = event.key.toLowerCase();

    if (modifier && key === "f") {
      event.preventDefault();
      focusSearch();
      return;
    }
    if (modifier && key === "s") {
      event.preventDefault();
      void save();
      return;
    }
    if (event.key === "F5") {
      event.preventDefault();
      void refresh();
      return;
    }
    if (!modifier && event.key === "/") {
      const target = event.target;
      if (
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        target instanceof HTMLSelectElement
      ) {
        return;
      }
      event.preventDefault();
      focusSearch();
      return;
    }
    if (modifier && ["1", "2", "3", "4"].includes(event.key)) {
      const pages: readonly PageId[] = ["mods", "rules", "databases", "log"];
      const next = pages[Number(event.key) - 1];
      if (next) {
        event.preventDefault();
        navigation.go(next);
      }
    }
  }

  function onBeforeUnload(event: BeforeUnloadEvent): void {
    if (!mods.dirty) return;
    event.preventDefault();
    event.returnValue = "";
  }
</script>

<svelte:window onkeydown={onWindowKeydown} onbeforeunload={onBeforeUnload} />

{#if app.connection === "error"}
  <div class="connection-error">
    <Icon name="error" size={30} />
    <div class="connection-title">{t("status.offline")}</div>
    <p class="connection-message">{app.error ?? t("error.network")}</p>
    <button class="btn primary" onclick={() => void app.retry()}>
      <Icon name="refresh" size={15} />
      {t("action.retry")}
    </button>
  </div>
{:else if app.migrationHealth}
  <MigrationWizard />
{:else if app.connection === "connecting"}
  <div class="connection-error">
    <Icon name="refresh" size={28} class="spin" />
    <p class="connection-message">{t("list.loading")}</p>
  </div>
{:else}
  <div class="app">
    <ShellHeader
      scope={mods.searchScope}
      onscopechange={(scope) => mods.setSearchScope(scope)}
      onsearch={(value) => mods.setSearchQuery(value)}
      onrefresh={() => void refresh()}
    />

    <NavRail page={page} onselect={(next) => navigation.go(next)} />

    <main class="app-main">
      {#if page === "mods"}
        <ModsPage
          onsort={() => void sort()}
          onsave={() => void save()}
          onrun={() => void launch()}
          launching={launching}
          onrestore={() => void restore()}
          onfocuslist={focusList}
        />
      {:else if page === "rules"}
        <RulesPage />
      {:else if page === "databases"}
        <DatabasePage />
      {:else if page === "log"}
        <LogPage />
      {:else}
        <SettingsPage />
      {/if}
    </main>

    <StatusBar onopenerror={() => navigation.go("log")} />
  </div>

  <ToastStack />
  {#if warningDetail}
    <SortWarningsDialog detail={warningDetail} onclose={() => (warningTask = null)} />
  {/if}
  <DragLayer />
{/if}