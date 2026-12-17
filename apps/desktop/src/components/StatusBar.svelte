<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { status } from "$lib/stores/status.svelte";
  import { steamStatus } from "$lib/stores/steam.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { toolsStatus } from "$lib/stores/tools.svelte";
  import Icon from "$lib/ui/Icon.svelte";

  interface Props {
    onopenerror?: () => void;
  }

  let { onopenerror }: Props = $props();

  const task = $derived(tasks.primary);
  const progress = $derived(
    task?.progress === null || task?.progress === undefined ? null : Math.round(task.progress),
  );
  const counts = $derived(app.bootstrap?.counts ?? null);
  // 消息自动清空后回到中性「就绪」，不带成功 / 失败图标。
  const kind = $derived(status.message ? status.kind : "info");
  const taskKind = $derived(task ? taskKindLabel(task.kind) : "");
  const tools = $derived(toolsStatus.data);
  const steam = $derived(tools?.steam ?? null);

  type ToolLevel = "ok" | "warn" | "off";

  const steamChip = $derived.by(() => {
    if (!steam) {
      return {
        level: "off" as ToolLevel,
        title: `${t("status.tools.steam")}：${t("status.tools.loading")}`,
      };
    }
    const running = t("status.tools.steam.running");
    const notRunning = t("status.tools.steam.not_running");
    if (!steam.running) {
      return {
        level: "off" as ToolLevel,
        title: `${t("status.tools.steam")}：${notRunning}`,
      };
    }
    if (!steam.integration_enabled) {
      return {
        level: "warn" as ToolLevel,
        title: `${t("status.tools.steam")}：${running} · ${t("status.tools.steam.integration_off")}`,
      };
    }
    if (steam.steamworks === "ready") {
      return {
        level: "ok" as ToolLevel,
        title: `${t("status.tools.steam")}：${running} · ${t("status.tools.steam.ready")}`,
      };
    }
    return {
      level: "warn" as ToolLevel,
      title: `${t("status.tools.steam")}：${running} · ${t("status.tools.steam.not_ready")}`,
    };
  });

  const steamcmdChip = $derived.by(() => {
    if (!tools) {
      return {
        level: "off" as ToolLevel,
        title: `${t("status.tools.steamcmd")}：${t("status.tools.loading")}`,
      };
    }
    const state = tools.steamcmd.available
      ? tools.steamcmd.managed
        ? t("status.tools.steamcmd.managed")
        : t("status.tools.available")
      : t("status.tools.unavailable");
    return {
      level: (tools.steamcmd.available ? "ok" : "off") as ToolLevel,
      title: `${t("status.tools.steamcmd")}：${state}`,
    };
  });

  const toddsChip = $derived.by(() => {
    if (!tools) {
      return {
        level: "off" as ToolLevel,
        title: `${t("status.tools.todds")}：${t("status.tools.loading")}`,
      };
    }
    return {
      level: (tools.todds.available ? "ok" : "off") as ToolLevel,
      title: `${t("status.tools.todds")}：${
        tools.todds.available ? t("status.tools.available") : t("status.tools.unavailable")
      }`,
    };
  });

  function refreshTools(): void {
    if (typeof document !== "undefined" && document.visibilityState === "hidden") return;
    void toolsStatus.load();
    void steamStatus.load();
  }

  function onVisibilityChange(): void {
    if (document.visibilityState === "visible") refreshTools();
  }

  let timer: ReturnType<typeof setInterval> | null = null;
  onMount(() => {
    refreshTools();
    timer = setInterval(refreshTools, 10_000);
    document.addEventListener("visibilitychange", onVisibilityChange);
  });
  onDestroy(() => {
    if (timer !== null) clearInterval(timer);
    document.removeEventListener("visibilitychange", onVisibilityChange);
  });

  function taskKindLabel(value: string): string {
    const key = `task.kind.${value}`;
    const label = t(key);
    return label === key ? value : label;
  }
</script>

<div class="status-bar">
  {#if kind === "error" && onopenerror}
    <button
      class="status-text status-link"
      title={t("status.open_log")}
      aria-label={`${status.message} · ${t("status.open_log")}`}
      onclick={onopenerror}
    >
      <span class="status-icon error"><Icon name="close" size={12} /></span>
      <span class="status-label">{status.message}</span>
    </button>
  {:else}
    <span class="status-text" class:error={kind === "error"}>
      {#if kind === "success"}
        <span class="status-icon success"><Icon name="check" size={12} /></span>
      {:else if kind === "error"}
        <span class="status-icon error"><Icon name="close" size={12} /></span>
      {/if}
      <span class="status-label">{status.message || t("status.ready")}</span>
    </span>
  {/if}

  {#if task}
    <div class="task" title={task.message}>
      <span>{t("task.running", { kind: taskKind, progress: progress ?? 0 })}</span>
      <div class="progress">
        <span style:width={`${progress ?? 0}%`}></span>
      </div>
      <button
        class="icon-btn"
        title={t("task.cancel")}
        aria-label={t("task.cancel")}
        onclick={() => void tasks.cancel(task.id)}
      >
        <Icon name="close" size={13} />
      </button>
    </div>
  {/if}

  <div class="tool-status" role="group" aria-label={t("status.tools.label")}>
    <span
      class="tool-chip"
      class:ok={steamChip.level === "ok"}
      class:warn={steamChip.level === "warn"}
      title={steamChip.title}
      aria-label={steamChip.title}
    >
      <span class="tool-dot"></span>Steam
    </span>
    <span
      class="tool-chip"
      class:ok={steamcmdChip.level === "ok"}
      title={steamcmdChip.title}
      aria-label={steamcmdChip.title}
    >
      <span class="tool-dot"></span>SteamCMD
    </span>
    <span
      class="tool-chip"
      class:ok={toddsChip.level === "ok"}
      title={toddsChip.title}
      aria-label={toddsChip.title}
    >
      <span class="tool-dot"></span>TODDS
    </span>
  </div>

  {#if counts}
    <span class="status-meta">
      {t("stats.active", { count: counts.active })} · {t("stats.inactive", { count: counts.inactive })}
    </span>
  {/if}
</div>

<style>
  .status-text {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
  }

  .status-label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .status-icon {
    flex: none;
    display: inline-flex;
    align-items: center;
  }

  .status-icon.success {
    color: var(--ok);
  }

  .status-icon.error {
    color: var(--danger);
  }

  .tool-status {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding-left: 10px;
    border-left: 1px solid var(--border);
  }

  .tool-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--muted);
    white-space: nowrap;
    cursor: default;
  }

  .tool-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--danger);
    flex: none;
  }

  .tool-chip.ok .tool-dot {
    background: var(--ok);
  }

  .tool-chip.warn .tool-dot {
    background: var(--warning);
  }

  .tool-chip.ok {
    color: var(--text, inherit);
  }
</style>