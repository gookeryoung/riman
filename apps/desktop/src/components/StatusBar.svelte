<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { status } from "$lib/stores/status.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import Icon from "$lib/ui/Icon.svelte";

  const task = $derived(tasks.primary);
  const progress = $derived(
    task?.progress === null || task?.progress === undefined ? null : Math.round(task.progress),
  );
  const counts = $derived(app.bootstrap?.counts ?? null);
</script>

<div class="status-bar">
  <span class="status-text" class:error={status.kind === "error"}>
    {status.message || t("status.ready")}
  </span>

  {#if task}
    <div class="task" title={task.message}>
      <span>{t("task.running", { kind: task.kind, progress: progress ?? 0 })}</span>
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