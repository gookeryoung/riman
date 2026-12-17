<script lang="ts">
  import { onMount } from "svelte";

  import { getApi } from "$lib/client";
  import ConfirmDialog from "./ConfirmDialog.svelte";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import Modal from "$lib/ui/Modal.svelte";
  import type { ModTagCount } from "$lib/types";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  let items = $state<ModTagCount[]>([]);
  let loading = $state(true);
  let busy = $state(false);
  let editingTag = $state<string | null>(null);
  let editValue = $state("");
  let pendingDelete = $state<ModTagCount | null>(null);

  const readOnly = $derived(settings.readOnly);

  async function load(): Promise<void> {
    loading = true;
    try {
      const response = await getApi().listTags();
      items = response.items;
    } catch (error) {
      toasts.push(errorMessage(error), "error");
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    void load();
  });

  function startEdit(tag: string): void {
    editingTag = tag;
    editValue = tag;
  }

  async function refreshMods(): Promise<void> {
    await mods.refreshAll();
    await mods.reloadKnownTags();
  }

  async function saveEdit(from: string): Promise<void> {
    if (busy || readOnly) return;
    const to = editValue.trim();
    if (!to) {
      toasts.push(t("tags.dialog.name_empty"), "error");
      return;
    }
    if (to === from) {
      editingTag = null;
      return;
    }
    busy = true;
    try {
      const response = await getApi().renameTag(from, to);
      editingTag = null;
      await load();
      await refreshMods();
      toasts.push(t("tags.dialog.renamed", { count: response.renamed }), "success");
    } catch (error) {
      toasts.push(errorMessage(error), "error");
    } finally {
      busy = false;
    }
  }

  async function confirmDelete(): Promise<void> {
    const target = pendingDelete;
    pendingDelete = null;
    if (!target || busy) return;
    busy = true;
    try {
      const response = await getApi().deleteTag(target.tag);
      await load();
      await refreshMods();
      toasts.push(t("tags.dialog.deleted", { count: response.deleted }), "success");
    } catch (error) {
      toasts.push(errorMessage(error), "error");
    } finally {
      busy = false;
    }
  }
</script>

{#snippet footer()}
  <button class="btn primary" type="button" onclick={onclose}>{t("action.close")}</button>
{/snippet}

<Modal
  title={t("tags.dialog.title")}
  description={t("tags.dialog.description")}
  {onclose}
  {footer}
>
  {#if loading}
    <p class="dlg-hint">{t("tags.dialog.loading")}</p>
  {:else if items.length === 0}
    <p class="dlg-hint">{t("tags.dialog.empty")}</p>
  {:else}
    <ul class="tag-list">
      {#each items as item (item.tag)}
        <li class="tag-row">
          {#if editingTag === item.tag}
            <div class="tag-edit">
              <input
                class="dlg-input"
                type="text"
                bind:value={editValue}
                aria-label={t("tags.dialog.rename_placeholder")}
                placeholder={t("tags.dialog.rename_placeholder")}
                disabled={busy || readOnly}
                onkeydown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    void saveEdit(item.tag);
                  }
                }}
              />
              <button
                class="btn sm primary"
                type="button"
                onclick={() => void saveEdit(item.tag)}
                disabled={busy || readOnly}
              >
                {t("tags.dialog.save")}
              </button>
              <button class="btn sm ghost" type="button" onclick={() => (editingTag = null)}>
                {t("action.cancel")}
              </button>
            </div>
          {:else}
            <span class="tag-chip">{item.tag}</span>
            <span class="tag-count">{t("tags.dialog.count", { count: item.count })}</span>
            <div class="tag-actions">
              <button
                class="btn sm ghost"
                type="button"
                title={t("tags.dialog.rename")}
                onclick={() => startEdit(item.tag)}
                disabled={busy || readOnly}
              >
                {t("tags.dialog.rename")}
              </button>
              <button
                class="icon-btn danger"
                type="button"
                title={t("tags.dialog.delete")}
                aria-label={t("tags.dialog.delete")}
                onclick={() => (pendingDelete = item)}
                disabled={busy || readOnly}
              >
                <Icon name="trash" size={14} />
              </button>
            </div>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</Modal>

{#if pendingDelete}
  <ConfirmDialog
    title={t("tags.dialog.delete_title")}
    message={t("tags.dialog.delete_confirm", {
      tag: pendingDelete.tag,
      count: pendingDelete.count,
    })}
    confirmLabel={t("tags.dialog.delete")}
    danger
    onconfirm={() => void confirmDelete()}
    oncancel={() => (pendingDelete = null)}
  />
{/if}

<style>
  .tag-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .tag-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 36px;
    padding: 6px 8px;
    border: 1px solid var(--border-soft);
    border-radius: 8px;
    background: var(--panel);
    font-size: 12px;
  }

  .tag-count {
    flex: 1 1 auto;
    color: var(--muted);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }

  .tag-actions {
    display: flex;
    flex: 0 0 auto;
    align-items: center;
    gap: 4px;
  }

  .tag-edit {
    display: flex;
    flex: 1 1 auto;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .tag-edit .dlg-input {
    flex: 1 1 auto;
  }

  .icon-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    padding: 0;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--muted);
    cursor: pointer;
  }

  .icon-btn:hover:not(:disabled) {
    background: var(--hover);
  }

  .icon-btn.danger:hover:not(:disabled) {
    color: var(--danger);
  }

  .icon-btn:disabled {
    opacity: 0.4;
    cursor: default;
  }
</style>