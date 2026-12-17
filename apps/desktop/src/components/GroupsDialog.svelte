<script lang="ts">
  import { onMount } from "svelte";

  import ConfirmDialog from "./ConfirmDialog.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { COLOR_PRESETS, isPresetSelected, isValidHexColor } from "$lib/modaux";
  import { safeCssColor } from "$lib/format";
  import { groups } from "$lib/stores/groups.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import Modal from "$lib/ui/Modal.svelte";
  import type { ModGroupItem } from "$lib/types";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  let newName = $state("");
  let newColor = $state<string | null>("#4c9aff");
  let busy = $state(false);
  let editingId = $state<number | null>(null);
  let editName = $state("");
  let editColor = $state<string | null>(null);
  let pendingDelete = $state<ModGroupItem | null>(null);

  onMount(() => {
    void groups.load();
  });

  const readOnly = $derived(settings.readOnly);

  function validName(raw: string): string | null {
    const name = raw.trim();
    if (!name) {
      toasts.push(t("groups.dialog.name_empty"), "error");
      return null;
    }
    if (name.length > 40) {
      toasts.push(t("groups.dialog.name_long"), "error");
      return null;
    }
    return name;
  }

  async function create(): Promise<void> {
    if (busy || readOnly) return;
    const name = validName(newName);
    if (!name) return;
    busy = true;
    const ok = await groups.create(name, newColor);
    busy = false;
    if (ok) {
      newName = "";
      newColor = "#4c9aff";
    }
  }

  function startEdit(group: ModGroupItem): void {
    editingId = group.id;
    editName = group.name;
    editColor = group.color;
  }

  function cancelEdit(): void {
    editingId = null;
  }

  async function saveEdit(id: number): Promise<void> {
    if (busy || readOnly) return;
    const name = validName(editName);
    if (!name) return;
    const color = editColor && isValidHexColor(editColor) ? editColor : null;
    busy = true;
    const ok = await groups.update(id, { name, color });
    busy = false;
    if (ok) editingId = null;
  }

  async function move(id: number, delta: -1 | 1): Promise<void> {
    if (busy || readOnly) return;
    const ids = groups.items.map((item) => item.id);
    const index = ids.indexOf(id);
    const target = index + delta;
    if (index < 0 || target < 0 || target >= ids.length) return;
    const next = [...ids];
    next[index] = ids[target]!;
    next[target] = ids[index]!;
    busy = true;
    await groups.reorder(next);
    busy = false;
  }

  async function confirmDelete(): Promise<void> {
    const group = pendingDelete;
    pendingDelete = null;
    if (!group || busy) return;
    busy = true;
    const ok = await groups.remove(group.id);
    busy = false;
    if (!ok) return;
    for (const state of [mods.active, mods.inactive]) {
      if (state.query.group === group.id) state.setQuery({ group: null });
    }
    await mods.refreshAll();
  }
</script>

{#snippet footer()}
  <button class="btn primary" type="button" onclick={onclose}>{t("action.close")}</button>
{/snippet}

<Modal
  title={t("groups.dialog.title")}
  description={t("groups.dialog.description")}
  {onclose}
  {footer}
>
  {#if groups.items.length === 0}
    <p class="dlg-hint">{t("groups.dialog.empty")}</p>
  {:else}
    <ul class="group-list">
      {#each groups.items as group, index (group.id)}
        <li class="group-row">
          {#if editingId === group.id}
            <div class="group-edit">
              <div class="dlg-field-row">
                <input
                  class="dlg-input"
                  type="text"
                  maxlength="40"
                  bind:value={editName}
                  aria-label={t("groups.dialog.name_label")}
                  disabled={busy || readOnly}
                />
                <button
                  class="btn sm primary"
                  type="button"
                  onclick={() => void saveEdit(group.id)}
                  disabled={busy || readOnly}
                >
                  {t("groups.dialog.save")}
                </button>
                <button class="btn sm ghost" type="button" onclick={cancelEdit}>
                  {t("action.cancel")}
                </button>
              </div>
              <div class="group-colors">
                <div class="aux-color-presets" role="group" aria-label={t("groups.dialog.color_label")}>
                  {#each COLOR_PRESETS as preset (preset)}
                    <button
                      type="button"
                      class="color-swatch"
                      class:selected={editColor !== null && isPresetSelected(editColor, preset)}
                      style:--swatch-color={preset}
                      title={preset}
                      aria-label={preset}
                      aria-pressed={editColor !== null && isPresetSelected(editColor, preset)}
                      onclick={() => (editColor = preset)}
                      disabled={busy || readOnly}
                    ></button>
                  {/each}
                </div>
                <button
                  class="btn sm ghost"
                  type="button"
                  class:active={editColor === null}
                  onclick={() => (editColor = null)}
                  disabled={busy || readOnly}
                >
                  {t("groups.dialog.no_color")}
                </button>
              </div>
            </div>
          {:else}
            <span
              class="group-dot"
              class:empty={safeCssColor(group.color) === null}
              style:background={safeCssColor(group.color) ?? "transparent"}
            ></span>
            <span class="group-name" title={group.name}>{group.name}</span>
            <span class="group-count">{t("groups.dialog.count", { count: group.count })}</span>
            <div class="group-actions">
              <button
                class="icon-btn"
                type="button"
                title={t("groups.dialog.rename")}
                aria-label={t("groups.dialog.rename")}
                onclick={() => startEdit(group)}
                disabled={busy || readOnly}
              >
                <Icon name="file-text" size={14} />
              </button>
              <button
                class="icon-btn"
                type="button"
                title={t("groups.dialog.move_up")}
                aria-label={t("groups.dialog.move_up")}
                onclick={() => void move(group.id, -1)}
                disabled={busy || readOnly || index === 0}
              >
                <Icon name="chevron-up" size={14} />
              </button>
              <button
                class="icon-btn"
                type="button"
                title={t("groups.dialog.move_down")}
                aria-label={t("groups.dialog.move_down")}
                onclick={() => void move(group.id, 1)}
                disabled={busy || readOnly || index === groups.items.length - 1}
              >
                <Icon name="chevron-down" size={14} />
              </button>
              <button
                class="icon-btn danger"
                type="button"
                title={t("groups.dialog.delete")}
                aria-label={t("groups.dialog.delete")}
                onclick={() => (pendingDelete = group)}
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

  <div class="group-create">
    <div class="dlg-field-row">
      <input
        class="dlg-input"
        type="text"
        maxlength="40"
        placeholder={t("groups.dialog.new_placeholder")}
        aria-label={t("groups.dialog.new_placeholder")}
        bind:value={newName}
        disabled={busy || readOnly}
        onkeydown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            void create();
          }
        }}
      />
      <button
        class="btn sm primary"
        type="button"
        onclick={() => void create()}
        disabled={busy || readOnly || newName.trim().length === 0}
      >
        <Icon name="plus" size={13} />
        {t("groups.dialog.create")}
      </button>
    </div>
    <div class="group-colors">
      <div class="aux-color-presets" role="group" aria-label={t("groups.dialog.color_label")}>
        {#each COLOR_PRESETS as preset (preset)}
          <button
            type="button"
            class="color-swatch"
            class:selected={newColor !== null && isPresetSelected(newColor, preset)}
            style:--swatch-color={preset}
            title={preset}
            aria-label={preset}
            aria-pressed={newColor !== null && isPresetSelected(newColor, preset)}
            onclick={() => (newColor = preset)}
            disabled={busy || readOnly}
          ></button>
        {/each}
      </div>
      <button
        class="btn sm ghost"
        type="button"
        class:active={newColor === null}
        onclick={() => (newColor = null)}
        disabled={busy || readOnly}
      >
        {t("groups.dialog.no_color")}
      </button>
    </div>
  </div>
</Modal>

{#if pendingDelete}
  <ConfirmDialog
    title={t("groups.dialog.delete_title")}
    message={t("groups.dialog.delete_confirm", { name: pendingDelete.name })}
    confirmLabel={t("groups.dialog.delete")}
    danger
    onconfirm={() => void confirmDelete()}
    oncancel={() => (pendingDelete = null)}
  />
{/if}

<style>
  .group-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .group-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 38px;
    padding: 6px 8px;
    border: 1px solid var(--border-soft);
    border-radius: 8px;
    background: var(--panel);
    font-size: 12px;
  }

  .group-dot {
    flex: 0 0 auto;
    width: 12px;
    height: 12px;
    border-radius: 50%;
  }

  .group-dot.empty {
    border: 1px dashed var(--border);
  }

  .group-name {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    color: var(--text);
    font-weight: 600;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .group-count {
    flex: 0 0 auto;
    color: var(--muted);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }

  .group-actions {
    display: flex;
    flex: 0 0 auto;
    align-items: center;
    gap: 2px;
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
    color: var(--text);
  }

  .icon-btn.danger:hover:not(:disabled) {
    color: var(--danger);
  }

  .icon-btn:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .group-edit {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }

  .group-create {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 10px;
    border-top: 1px solid var(--border-soft);
  }

  .group-colors {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .btn.ghost.active {
    color: var(--text);
    box-shadow: inset 0 0 0 1px var(--accent);
  }
</style>