<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import Modal from "$lib/ui/Modal.svelte";
  import type { SortWarningsDetail } from "$lib/types";

  interface Props {
    detail: SortWarningsDetail;
    onclose: () => void;
  }

  let { detail, onclose }: Props = $props();

  function reasonLabel(code: string): string {
    const key = `detail.reason.${code}`;
    const label = t(key);
    return label === key ? code : label;
  }

  function openOwner(id: string | null): void {
    if (!id) return;
    onclose();
    void mods.select(id);
  }
</script>

{#snippet footer()}
  <button class="btn primary" onclick={onclose}>{t("sort.warnings.dismiss")}</button>
{/snippet}

<Modal
  title={t("sort.warnings.title", { count: detail.total })}
  onclose={onclose}
  wide
  footer={footer}
>
  <p class="field-hint">{t("sort.warnings.hint")}</p>

  {#if detail.missing_dependencies.length > 0}
    <div class="detail-section">
      <div class="sort-warning-section-title">
        {t("sort.warnings.missing", { count: detail.missing_dependencies.length })}
      </div>
      <ul class="sort-warning-list">
        {#each detail.missing_dependencies as item, index (`${item.owner_package_id}#${index}`)}
          <li class="sort-warning-item">
            {#if item.owner_id}
              <button class="link" onclick={() => openOwner(item.owner_id)}>{item.owner_name}</button>
            {:else}
              <span>{item.owner_name}</span>
            {/if}
            <span class="sort-warning-id">{item.owner_package_id}</span>
            <span>{t("sort.warnings.owner_needs")}</span>
            <span class="tag-chip danger">{item.declared_package_id}</span>
          </li>
        {/each}
      </ul>
    </div>
  {/if}

  {#if detail.incompatibilities.length > 0}
    <div class="detail-section">
      <div class="sort-warning-section-title">
        {t("sort.warnings.incompatible", { count: detail.incompatibilities.length })}
      </div>
      <ul class="sort-warning-list">
        {#each detail.incompatibilities as pair, index (`${pair.left_package_id}#${index}`)}
          <li class="sort-warning-item">
            <span>{pair.left_name}</span>
            <span class="sort-warning-id">{pair.left_package_id}</span>
            <span>×</span>
            <span>{pair.right_name}</span>
            <span class="sort-warning-id">{pair.right_package_id}</span>
          </li>
        {/each}
      </ul>
    </div>
  {/if}

  {#if detail.invalid_mods.length > 0}
    <div class="detail-section">
      <div class="sort-warning-section-title">
        {t("sort.warnings.invalid", { count: detail.invalid_mods.length })}
      </div>
      <ul class="sort-warning-list">
        {#each detail.invalid_mods as item, index (`${item.id}#${index}`)}
          <li class="sort-warning-item">
            <span class="tag-chip danger">{reasonLabel(item.reason)}</span>
            <span class="sort-warning-id">{item.id}</span>
          </li>
        {/each}
      </ul>
    </div>
  {/if}

  {#if detail.unknown_active_paths > 0 || detail.ignored_inferred_edges > 0}
    <div class="detail-section">
      <ul class="sort-warning-list">
        {#if detail.unknown_active_paths > 0}
          <li class="sort-warning-item">
            {t("sort.warnings.unknown_paths", { count: detail.unknown_active_paths })}
          </li>
        {/if}
        {#if detail.ignored_inferred_edges > 0}
          <li class="sort-warning-item">
            {t("sort.warnings.ignored_edges", { count: detail.ignored_inferred_edges })}
          </li>
        {/if}
      </ul>
    </div>
  {/if}
</Modal>