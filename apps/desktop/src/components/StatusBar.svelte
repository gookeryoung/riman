<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { status } from "$lib/stores/status.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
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
</style>