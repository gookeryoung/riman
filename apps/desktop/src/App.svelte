<script lang="ts">
  import { onMount } from "svelte";

  import ActionBar from "./components/ActionBar.svelte";
  import AppHeader from "./components/AppHeader.svelte";
  import ConfirmDialog from "./components/ConfirmDialog.svelte";
  import DetailPanel from "./components/DetailPanel.svelte";
  import DragLayer from "./components/DragLayer.svelte";
  import SettingsDialog from "./components/SettingsDialog.svelte";
  import Sidebar from "./components/Sidebar.svelte";
  import StatusBar from "./components/StatusBar.svelte";
  import ToastStack from "./components/ToastStack.svelte";
  import ToolsDialog from "./components/ToolsDialog.svelte";
  import ModList from "$lib/list/ModList.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { drag } from "$lib/stores/drag.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { selection } from "$lib/stores/selection.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { status } from "$lib/stores/status.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { ListId, ServerEvent, Task } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  let sidebarList = $state<ListId>("inactive");
  let sidebarOpen = $state(false);
  let detailOpen = $state(false);
  let settingsOpen = $state(false);
  let toolsOpen = $state(false);
  let confirmClear = $state(false);

  let disposed = false;
  let pumping = false;
  let eventsController: AbortController | null = null;
  const completedTasks = new Set<string>();

  $effect(() => {
    if (mods.selectedId) detailOpen = true;
  });

  onMount(() => {
    void app.init();
    return () => {
      disposed = true;
      eventsController?.abort();
      drag.cancel();
    };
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
    if (kind.includes("apply") || kind.includes("save")) status.set(t("status.saved"));
    else if (kind.includes("sort")) status.set(t("status.sorted"));
    else status.set(task.message || t("status.ready"));
  }

  function openFilters(list: ListId): void {
    sidebarList = list;
    sidebarOpen = true;
  }

  function focusSearch(): void {
    const target = selection.list;
    document.querySelector<HTMLInputElement>(`[data-search="${target}"]`)?.focus();
  }

  function closeDetail(): void {
    detailOpen = false;
    void mods.select(null);
  }

  async function refresh(): Promise<void> {
    await app.refreshAll();
  }

  async function restore(): Promise<void> {
    // 拖拽会先乐观更新再落盘；「还原」丢弃本地视图，重新以 server 为准。
    await mods.refreshAll();
    await app.refreshBootstrap();
    status.set(t("status.restored"));
  }

  async function sort(): Promise<void> {
    if (settings.readOnly) return;
    try {
      status.set(t("status.sorting"), "info", 0);
      await getApi().startSort();
      if (app.demo) {
        await mods.refreshAll();
        await app.refreshBootstrap();
        status.set(t("status.sorted"));
      }
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
    }
  }

  async function save(): Promise<void> {
    if (settings.readOnly) {
      toasts.push(t("settings.read_only", { reason: settings.readOnlyReason ?? "" }), "error");
      return;
    }
    try {
      status.set(t("status.saving"), "info", 0);
      await getApi().applySort();
      if (app.demo) status.set(t("status.saved"));
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
    }
  }

  function onWindowKeydown(event: KeyboardEvent): void {
    if (event.defaultPrevented) return;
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
    if (event.key === "Escape") {
      if (settingsOpen) settingsOpen = false;
      else if (toolsOpen) toolsOpen = false;
      else if (confirmClear) confirmClear = false;
      else if (detailOpen) closeDetail();
    }
  }
</script>

<svelte:window onkeydown={onWindowKeydown} />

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
{:else if app.connection === "connecting"}
  <div class="connection-error">
    <Icon name="refresh" size={28} class="spin" />
    <p class="connection-message">{t("list.loading")}</p>
  </div>
{:else}
  <div class="app">
    <AppHeader
      onrefresh={() => void refresh()}
      onsettings={() => (settingsOpen = true)}
      ontools={() => (toolsOpen = true)}
      onshowfilters={() => (sidebarOpen = !sidebarOpen)}
    />

    <div class="workspace">
      <div class="lists">
        <ModList list="active" onopenfilters={openFilters} />
        <ModList list="inactive" onopenfilters={openFilters} />
      </div>

      <DetailPanel open={detailOpen} onclose={closeDetail} />

      <Sidebar
        list={sidebarList}
        open={sidebarOpen}
        onlistchange={(list) => (sidebarList = list)}
        onclose={() => (sidebarOpen = false)}
      />
    </div>

    <ActionBar
      onrefresh={() => void refresh()}
      onclear={() => (confirmClear = true)}
      onrestore={() => void restore()}
      onsort={() => void sort()}
      onsave={() => void save()}
      onsettings={() => (settingsOpen = true)}
    />

    <StatusBar />
  </div>

  <ToastStack />
  <DragLayer />

  {#if settingsOpen}
    <SettingsDialog onclose={() => (settingsOpen = false)} />
  {/if}

  {#if toolsOpen}
    <ToolsDialog onclose={() => (toolsOpen = false)} />
  {/if}

  {#if confirmClear}
    <ConfirmDialog
      title={t("confirm.clear.title")}
      message={t("confirm.clear.body")}
      confirmLabel={t("confirm.clear.confirm")}
      danger
      onconfirm={() => {
        confirmClear = false;
        void mods.clearActive();
      }}
      oncancel={() => (confirmClear = false)}
    />
  {/if}
{/if}