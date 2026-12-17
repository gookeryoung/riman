<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { status } from "$lib/stores/status.svelte";
  import type { InstanceList, InstanceTaskSuccessDetail, Task, TaskDetail, TaskRef } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  let list = $state<InstanceList | null>(null);
  let loading = $state(true);
  let busy = $state(false);
  let newName = $state("");
  let cloneFrom = $state("");
  let copyLocal = $state(true);
  let copyWorkshop = $state(false);
  let archive = $state("");
  let restoreName = $state("");
  let restoreOverwrite = $state(false);
  let lastBackup = $state<string | null>(null);
  let alive = true;

  onDestroy(() => {
    alive = false;
  });

  onMount(() => {
    void refresh();
  });

  function isSuccessDetail(detail: TaskDetail | null | undefined): detail is InstanceTaskSuccessDetail {
    return Boolean(
      detail &&
        typeof detail === "object" &&
        "name" in detail &&
        typeof (detail as { name?: unknown }).name === "string",
    );
  }

  async function refresh(): Promise<void> {
    try {
      list = await getApi().listInstances();
    } catch (error) {
      status.set(t("status.failed", { message: errorMessage(error) }), "error");
    } finally {
      loading = false;
    }
  }

  async function pollTask(id: string): Promise<Task | null> {
    while (alive) {
      try {
        const { items } = await getApi().listTasks();
        const found = items.find((item) => item.id === id);
        if (!found) return null;
        if (found.status !== "queued" && found.status !== "running") return found;
      } catch {
        return null;
      }
      await new Promise((resolve) => setTimeout(resolve, 400));
    }
    return null;
  }

  async function finishTask(taskId: string): Promise<void> {
    const task = await pollTask(taskId);
    if (!alive) return;
    if (!task) {
      status.set(t("settings.instances.error.unknown"), "error");
      await refresh();
      return;
    }
    const detail = task.detail;
    if (task.status === "succeeded") {
      if (isSuccessDetail(detail) && detail.action === "backup" && detail.file) {
        lastBackup = detail.file;
        archive = detail.file;
      }
      let message = task.message || t("settings.instances.done");
      if (
        isSuccessDetail(detail) &&
        detail.action === "restore" &&
        detail.cleared_paths &&
        detail.cleared_paths > 0
      ) {
        message += `（${t("settings.instances.cleared_paths", { count: detail.cleared_paths })}）`;
      }
      status.set(message, "success");
    } else if (task.status === "failed") {
      status.set(task.message || t("settings.instances.error.failed"), "error");
    } else {
      status.set(task.message || t("settings.instances.error.cancelled"), "error");
    }
    await refresh();
  }

  async function confirmAndRun(
    confirmText: string,
    action: () => Promise<TaskRef>,
  ): Promise<void> {
    if (!window.confirm(confirmText)) return;
    busy = true;
    try {
      const { task_id } = await action();
      await finishTask(task_id);
    } catch (error) {
      status.set(t("status.failed", { message: errorMessage(error) }), "error");
    } finally {
      busy = false;
    }
  }

  async function createOrClone(): Promise<void> {
    const name = newName.trim();
    if (!name) {
      status.set(t("settings.instances.error.name_required"), "error");
      return;
    }
    const source = cloneFrom.trim();
    const confirmText = source
      ? t("settings.instances.confirm.clone", { name, source })
      : t("settings.instances.confirm.create", { name });
    await confirmAndRun(confirmText, () =>
      getApi().createInstance({
        name,
        ...(source ? { clone_from: source } : {}),
        copy_local_mods: copyLocal,
        copy_workshop: copyWorkshop,
      }),
    );
    if (!busy) {
      newName = "";
      cloneFrom = "";
    }
  }

  async function backup(name: string): Promise<void> {
    await confirmAndRun(t("settings.instances.confirm.backup", { name }), () =>
      getApi().backupInstance(name),
    );
  }

  async function restore(): Promise<void> {
    const file = archive.trim();
    if (!file) {
      status.set(t("settings.instances.error.archive_required"), "error");
      return;
    }
    const target = restoreName.trim();
    await confirmAndRun(t("settings.instances.confirm.restore", { name: target || file }), () =>
      getApi().restoreInstance({
        archive: file,
        ...(target ? { name: target } : {}),
        overwrite: restoreOverwrite,
      }),
    );
  }

  async function remove(name: string): Promise<void> {
    await confirmAndRun(t("settings.instances.confirm.delete", { name }), () =>
      getApi().deleteInstance(name),
    );
  }

  function useLastBackup(): void {
    if (lastBackup) archive = lastBackup;
  }
</script>

<div class="settings-cards">
  <section class="settings-card">
    <div class="settings-card-head">
      <h3 class="settings-card-title">{t("settings.instances.list_title")}</h3>
      <button
        type="button"
        class="btn sm"
        onclick={() => void refresh()}
        disabled={loading || busy}
      >
        <Icon name="refresh" size={13} />
        {t("settings.instances.refresh")}
      </button>
    </div>
    <p class="settings-hint">{t("settings.instances.list_hint")}</p>
    {#if loading && !list}
      <p class="settings-card-note">{t("settings.instances.loading")}</p>
    {:else if !list || list.items.length === 0}
      <p class="settings-card-note">{t("settings.instances.empty")}</p>
    {:else}
      <div class="instance-list">
        {#each list.items as item (item.name)}
          {@const isDefault = item.name.toLowerCase() === "default"}
          <div class="instance-row">
            <div class="instance-copy">
              <strong>{item.name}</strong>
              {#if item.current}
                <span class="instance-badge current">{t("settings.instances.badge.current")}</span>
              {/if}
              {#if isDefault}
                <span class="instance-badge">{t("settings.instances.badge.default")}</span>
              {/if}
            </div>
            <div class="instance-actions">
              <button
                type="button"
                class="btn sm"
                onclick={() => {
                  cloneFrom = item.name;
                  newName = "";
                }}
                disabled={busy || settings.readOnly}
              >
                {t("settings.instances.action.clone")}
              </button>
              <button
                type="button"
                class="btn sm"
                onclick={() => void backup(item.name)}
                disabled={busy || settings.readOnly}
              >
                {t("settings.instances.action.backup")}
              </button>
              <button
                type="button"
                class="btn sm"
                onclick={() => void remove(item.name)}
                disabled={busy || settings.readOnly || item.current || isDefault}
                title={item.current
                  ? t("settings.instances.delete_current_hint")
                  : isDefault
                    ? t("settings.instances.delete_default_hint")
                    : undefined}
              >
                {t("settings.instances.action.delete")}
              </button>
            </div>
          </div>
        {/each}
      </div>
    {/if}
  </section>

  <section class="settings-card">
    <h3 class="settings-card-title">{t("settings.instances.create_title")}</h3>
    <p class="settings-hint">{t("settings.instances.create_hint")}</p>
    <div class="settings-row settings-row-stack">
      <label class="settings-label" for="instance-new-name">
        {t("settings.instances.field.name")}
      </label>
      <input
        id="instance-new-name"
        class="settings-input"
        type="text"
        spellcheck="false"
        autocomplete="off"
        maxlength="64"
        bind:value={newName}
        disabled={busy || settings.readOnly}
      />
    </div>
    <div class="settings-row settings-row-stack">
      <label class="settings-label" for="instance-clone-from">
        {t("settings.instances.field.clone_from")}
      </label>
      <select
        id="instance-clone-from"
        class="settings-input"
        bind:value={cloneFrom}
        disabled={busy || settings.readOnly}
      >
        <option value="">{t("settings.instances.clone_from.blank")}</option>
        {#each list?.items ?? [] as item (item.name)}
          <option value={item.name}>{item.name}</option>
        {/each}
      </select>
      <p class="settings-hint">{t("settings.instances.field.clone_from_hint")}</p>
    </div>
    {#if cloneFrom}
      <label class="settings-row settings-row-toggle">
        <span class="settings-row-copy">
          <span class="settings-label">{t("settings.instances.field.copy_local_mods")}</span>
          <span class="settings-hint">{t("settings.instances.field.copy_local_mods_hint")}</span>
        </span>
        <input
          class="settings-switch"
          type="checkbox"
          bind:checked={copyLocal}
          disabled={busy || settings.readOnly}
        />
      </label>
      <label class="settings-row settings-row-toggle">
        <span class="settings-row-copy">
          <span class="settings-label">{t("settings.instances.field.copy_workshop")}</span>
          <span class="settings-hint">{t("settings.instances.field.copy_workshop_hint")}</span>
        </span>
        <input
          class="settings-switch"
          type="checkbox"
          bind:checked={copyWorkshop}
          disabled={busy || settings.readOnly}
        />
      </label>
    {/if}
    <div class="settings-row instance-submit-row">
      <button
        type="button"
        class="btn primary"
        onclick={() => void createOrClone()}
        disabled={busy || settings.readOnly}
      >
        <Icon name="plus" size={14} />
        {cloneFrom ? t("settings.instances.action.clone_submit") : t("settings.instances.action.create")}
      </button>
    </div>
  </section>

  <section class="settings-card">
    <h3 class="settings-card-title">{t("settings.instances.restore_title")}</h3>
    <p class="settings-hint">{t("settings.instances.restore_hint")}</p>
    <div class="settings-row settings-row-stack">
      <label class="settings-label" for="instance-restore-archive">
        {t("settings.instances.field.archive")}
      </label>
      <input
        id="instance-restore-archive"
        class="settings-input"
        type="text"
        spellcheck="false"
        autocomplete="off"
        maxlength="2048"
        placeholder={t("settings.instances.field.archive_placeholder")}
        bind:value={archive}
        disabled={busy || settings.readOnly}
      />
      {#if lastBackup}
        <button
          type="button"
          class="btn sm instance-link-btn"
          onclick={useLastBackup}
          disabled={busy || settings.readOnly}
        >
          {t("settings.instances.use_last_backup", { file: lastBackup })}
        </button>
      {/if}
    </div>
    <div class="settings-row settings-row-stack">
      <label class="settings-label" for="instance-restore-name">
        {t("settings.instances.field.restore_name")}
      </label>
      <input
        id="instance-restore-name"
        class="settings-input"
        type="text"
        spellcheck="false"
        autocomplete="off"
        maxlength="64"
        placeholder={t("settings.instances.field.restore_name_placeholder")}
        bind:value={restoreName}
        disabled={busy || settings.readOnly}
      />
    </div>
    <label class="settings-row settings-row-toggle">
      <span class="settings-row-copy">
        <span class="settings-label">{t("settings.instances.field.overwrite")}</span>
        <span class="settings-hint">{t("settings.instances.field.overwrite_hint")}</span>
      </span>
      <input
        class="settings-switch"
        type="checkbox"
        bind:checked={restoreOverwrite}
        disabled={busy || settings.readOnly}
      />
    </label>
    <div class="settings-row instance-submit-row">
      <button
        type="button"
        class="btn primary"
        onclick={() => void restore()}
        disabled={busy || settings.readOnly}
      >
        <Icon name="archive" size={14} />
        {t("settings.instances.action.restore")}
      </button>
    </div>
  </section>
</div>

<style>
  .instance-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .instance-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--surface-2);
  }

  .instance-copy {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    flex-wrap: wrap;
  }

  .instance-badge {
    display: inline-flex;
    align-items: center;
    padding: 1px 7px;
    border-radius: 999px;
    font-size: 11px;
    color: var(--muted);
    background: var(--surface-1);
    border: 1px solid var(--line);
  }

  .instance-badge.current {
    color: var(--ok);
    border-color: color-mix(in srgb, var(--ok) 45%, var(--line));
  }

  .instance-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .instance-submit-row {
    justify-content: flex-end;
  }

  .instance-link-btn {
    align-self: flex-start;
  }
</style>