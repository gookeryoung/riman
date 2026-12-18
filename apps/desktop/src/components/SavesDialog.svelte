<script lang="ts">
  import { onDestroy, onMount } from "svelte";

  import ConfirmDialog from "./ConfirmDialog.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { formatBytes, formatUnix } from "$lib/format";
  import { i18n, t } from "$lib/i18n/index.svelte";
  import { groupSaveMods } from "$lib/saveView";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import type { SaveDetail, SaveListItem } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  let items = $state<SaveListItem[]>([]);
  let available = $state(true);
  let loading = $state(true);
  let loadError = $state<string | null>(null);
  let selectedId = $state<string | null>(null);
  let detail = $state<SaveDetail | null>(null);
  let detailLoading = $state(false);
  let detailError = $state<string | null>(null);
  let confirming = $state(false);
  let applying = $state(false);
  let notice = $state<string | null>(null);
  let alive = true;
  onDestroy(() => {
    alive = false;
  });

  const locale = $derived(i18n.locale === "zh" ? "zh-CN" : "en-US");
  const grouped = $derived(groupSaveMods(detail?.mods ?? []));
  const missingCount = $derived(
    detail ? detail.mods.filter((item) => item.group === "missing").length : 0,
  );

  async function load(): Promise<void> {
    loading = true;
    loadError = null;
    try {
      const result = await getApi().listSaves();
      if (!alive) return;
      available = result.available;
      items = result.items;
      if (selectedId && !items.some((item) => item.id === selectedId)) {
        selectedId = null;
        detail = null;
        detailError = null;
        notice = null;
      }
    } catch (error) {
      if (!alive) return;
      loadError = errorMessage(error);
    } finally {
      if (alive) loading = false;
    }
  }

  async function loadDetail(id: string): Promise<void> {
    selectedId = id;
    detail = null;
    detailError = null;
    notice = null;
    detailLoading = true;
    try {
      const result = await getApi().getSaveDetail(id);
      if (!alive || selectedId !== id) return;
      detail = result;
    } catch (error) {
      if (!alive || selectedId !== id) return;
      detailError = errorMessage(error);
    } finally {
      if (alive && selectedId === id) detailLoading = false;
    }
  }

  function toggle(id: string): void {
    if (selectedId === id) {
      selectedId = null;
      detail = null;
      detailError = null;
      notice = null;
      return;
    }
    void loadDetail(id);
  }

  async function apply(): Promise<void> {
    const target = detail;
    if (!target || applying || settings.readOnly) return;
    confirming = false;
    applying = true;
    notice = null;
    try {
      const result = await mods.applySaveOrder(target.active_order);
      if (!alive || !result.ok) return;
      if (!result.changed) {
        notice = result.stale ? t("saves.stale_unchanged") : t("saves.unchanged");
      } else if (result.stale) {
        notice = t("saves.stale");
      } else {
        notice = t("saves.applied");
      }
    } finally {
      if (alive) applying = false;
    }
  }

  function closeDialog(): void {
    if (applying) return;
    onclose();
  }

  onMount(() => {
    void load();
  });
</script>

{#snippet footer()}
  <button
    class="btn ghost"
    type="button"
    onclick={() => void load()}
    disabled={loading || applying}
  >
    <Icon name="refresh" size={14} />
    {t("saves.refresh")}
  </button>
  <button class="btn ghost" type="button" onclick={closeDialog} disabled={applying}>
    {t("action.close")}
  </button>
{/snippet}

<Modal
  title={t("saves.title")}
  description={t("saves.subtitle")}
  width="720px"
  onclose={closeDialog}
  footer={footer}
>
  {#if settings.readOnly}
    <p class="dlg-notice warning">
      <Icon name="info" size={14} />
      <span>{t("saves.read_only")}</span>
    </p>
  {/if}

  {#if loading}
    <p class="dlg-hint">{t("saves.loading")}</p>
  {:else if loadError}
    <p class="dlg-error" role="alert">
      <Icon name="error" size={14} />
      <span>{t("saves.load_error", { message: loadError })}</span>
    </p>
  {:else if !available}
    <div class="saves-empty">
      <span class="saves-empty-icon"><Icon name="bookmark" size={18} /></span>
      <p class="saves-empty-title">{t("saves.unavailable_title")}</p>
      <p class="dlg-hint">{t("saves.unavailable_body")}</p>
    </div>
  {:else if items.length === 0}
    <div class="saves-empty">
      <span class="saves-empty-icon"><Icon name="bookmark" size={18} /></span>
      <p class="saves-empty-title">{t("saves.empty_title")}</p>
      <p class="dlg-hint">{t("saves.empty_body")}</p>
    </div>
  {:else}
    <p class="dlg-hint saves-select-hint">{t("saves.select_hint")}</p>
    <ul class="saves-list">
      {#each items as item (item.id)}
        <li class="save-card">
          <button
            class="save-row"
            type="button"
            aria-expanded={selectedId === item.id}
            onclick={() => toggle(item.id)}
          >
            <span class="save-row-main">
              <span class="save-names">
                <span class="save-name">{item.name}</span>
                {#if item.colony && item.colony !== item.name}
                  <span class="save-colony">{item.colony}</span>
                {/if}
              </span>
              <span class="save-meta">
                <span>{formatUnix(item.modified_at, locale)}</span>
                <span aria-hidden="true">·</span>
                <span>{formatBytes(item.size, locale)}</span>
                <span aria-hidden="true">·</span>
                <span>{t("saves.mod_count", { count: item.mod_count })}</span>
                {#if item.game_version}
                  <span aria-hidden="true">·</span>
                  <span>{t("saves.game_version_value", { version: item.game_version })}</span>
                {/if}
              </span>
            </span>
            <Icon
              name={selectedId === item.id ? "chevron-up" : "chevron-down"}
              size={14}
              class="save-chevron"
            />
          </button>

          {#if selectedId === item.id}
            <div class="save-detail">
              {#if detailLoading}
                <p class="dlg-hint">{t("saves.details_loading")}</p>
              {:else if detailError}
                <div class="save-detail-error">
                  <p class="dlg-error" role="alert">
                    <Icon name="error" size={14} />
                    <span>{t("saves.details_error", { message: detailError })}</span>
                  </p>
                  <button class="btn sm" type="button" onclick={() => void loadDetail(item.id)}>
                    {t("saves.retry")}
                  </button>
                </div>
              {:else if detail}
                <div class="save-detail-head">
                  <div class="save-detail-summary">
                    <span>{t("saves.mod_count", { count: detail.mod_count })}</span>
                    <span>{t("saves.apply_count", { count: detail.active_order.length })}</span>
                    {#if missingCount > 0}
                      <span class="save-detail-missing">
                        {t("saves.missing_count", { count: missingCount })}
                      </span>
                    {/if}
                  </div>
                  <button
                    class="btn primary sm"
                    type="button"
                    disabled={settings.readOnly || applying}
                    onclick={() => (confirming = true)}
                  >
                    <Icon name="check" size={13} />
                    {applying ? t("saves.applying") : t("saves.apply")}
                  </button>
                </div>
                {#if detail.extra_active_count > 0}
                  <p class="dlg-hint save-extra">
                    {t("saves.extra_active", { count: detail.extra_active_count })}
                  </p>
                {/if}
                {#if notice}
                  <p class="save-notice" role="status">{notice}</p>
                {/if}
                {#if grouped.length === 0}
                  <p class="dlg-hint">{t("saves.details_empty")}</p>
                {:else}
                  <div class="save-groups">
                    {#each grouped as bucket (bucket.group)}
                      <section class="save-group save-group-{bucket.group}">
                        <div class="save-group-head">
                          <span class="save-group-title">{t(`saves.group.${bucket.group}`)}</span>
                          <span class="save-group-count">{bucket.items.length}</span>
                        </div>
                        <ul class="save-mod-list">
                          {#each bucket.items as mod (mod.package_id)}
                            <li class="save-mod">
                              <span class="save-mod-text">
                                <span class="save-mod-name">{mod.name}</span>
                                <span class="save-mod-package">{mod.package_id}</span>
                              </span>
                              {#if mod.invalid}
                                <span class="save-mod-badge">{t("saves.invalid_badge")}</span>
                              {/if}
                            </li>
                          {/each}
                        </ul>
                      </section>
                    {/each}
                  </div>
                {/if}
              {/if}
            </div>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</Modal>

{#if confirming && detail}
  <ConfirmDialog
    title={t("saves.apply_confirm_title")}
    message={t("saves.apply_confirm_body", {
      name: detail.colony || detail.name,
      count: detail.active_order.length,
      missing: missingCount,
    })}
    confirmLabel={t("saves.apply_confirm_action")}
    onconfirm={() => void apply()}
    oncancel={() => (confirming = false)}
  />
{/if}

<style>
  .saves-select-hint {
    margin: 0 0 10px;
  }

  .saves-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-height: 480px;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }

  .save-card {
    border: 1px solid var(--border);
    border-radius: 9px;
    background: var(--panel);
    overflow: hidden;
  }

  .save-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    width: 100%;
    padding: 10px 12px;
    border: 0;
    background: transparent;
    color: inherit;
    text-align: left;
    cursor: pointer;
  }

  .save-row:hover {
    background: var(--hover, rgba(0, 0, 0, 0.03));
  }

  .save-row-main {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .save-names {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
  }

  .save-name {
    color: var(--text);
    font-size: 13px;
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .save-colony {
    color: var(--muted);
    font-size: 11.5px;
    overflow-wrap: anywhere;
  }

  .save-meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 5px;
    color: var(--muted);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }

  .save-chevron {
    flex: none;
    color: var(--muted);
  }

  .save-detail {
    padding: 10px 12px 12px;
    border-top: 1px solid var(--border);
    background: var(--panel-2, transparent);
  }

  .save-detail-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .save-detail-summary {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    color: var(--muted);
    font-size: 11.5px;
  }

  .save-detail-missing {
    color: var(--danger, #b42318);
  }

  .save-detail-error {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }

  .save-extra {
    margin: 6px 0 0;
  }

  .save-notice {
    margin: 8px 0 0;
    padding: 7px 9px;
    border-radius: 7px;
    background: var(--accent-soft);
    color: var(--text);
    font-size: 11.5px;
    line-height: 1.55;
  }

  .save-groups {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin-top: 10px;
  }

  .save-group {
    border: 1px solid var(--border);
    border-radius: 8px;
    padding: 8px 10px;
  }

  .save-group-head {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-bottom: 6px;
  }

  .save-group-title {
    color: var(--text);
    font-size: 11.5px;
    font-weight: 600;
  }

  .save-group-count {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 18px;
    padding: 1px 5px;
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent);
    font-size: 10.5px;
    font-variant-numeric: tabular-nums;
  }

  .save-mod-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .save-mod {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 4px 0;
    border-top: 1px solid var(--border);
  }

  .save-mod:first-child {
    border-top: 0;
    padding-top: 0;
  }

  .save-mod-text {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .save-mod-name {
    color: var(--text);
    font-size: 12px;
    overflow-wrap: anywhere;
  }

  .save-mod-package {
    color: var(--muted);
    font-size: 10.5px;
    overflow-wrap: anywhere;
  }

  .save-mod-badge {
    flex: none;
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--danger-soft, rgba(180, 35, 24, 0.1));
    color: var(--danger, #b42318);
    font-size: 10.5px;
  }

  .saves-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 26px 16px;
    text-align: center;
  }

  .saves-empty-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 38px;
    height: 38px;
    border-radius: 10px;
    background: var(--accent-soft);
    color: var(--accent);
  }

  .saves-empty-title {
    margin: 0;
    color: var(--text);
    font-size: 13px;
    font-weight: 600;
  }

  .saves-empty .dlg-hint {
    max-width: 420px;
    margin: 0;
  }
</style>