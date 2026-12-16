<script lang="ts">
  import { onMount } from "svelte";

  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import type { CheckReport } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  let loading = $state(true);
  let error = $state<string | null>(null);
  let report = $state<CheckReport | null>(null);

  async function run(): Promise<void> {
    loading = true;
    error = null;
    try {
      report = await getApi().checkMods();
    } catch (caught) {
      error = errorMessage(caught);
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    void run();
  });

  function openMod(id: string | null): void {
    if (!id) return;
    onclose();
    void mods.select(id);
  }

  function reasonLabel(code: string): string {
    const key = `detail.reason.${code}`;
    const label = t(key);
    return label === key ? code : label;
  }

  const otherCount = $derived(report?.unknown_active_paths ?? 0);
</script>

{#snippet footer()}
  <button class="btn ghost" onclick={() => void run()} disabled={loading}>
    <Icon name="refresh" size={14} class={loading ? "spin" : ""} />
    {t("check.refresh")}
  </button>
  <button class="btn primary" onclick={onclose}>{t("action.close")}</button>
{/snippet}

<Modal
  title={report ? t("check.title", { count: report.total_issues }) : t("action.check")}
  onclose={onclose}
  wide
  footer={footer}
>
  {#if loading}
    <div class="check-state">
      <Icon name="refresh" size={20} class="spin" />
      <span>{t("check.loading")}</span>
    </div>
  {:else if error}
    <div class="check-state check-error">
      <Icon name="warning" size={20} />
      <span>{t("check.error", { message: error })}</span>
      <button class="btn" onclick={() => void run()}>{t("action.retry")}</button>
    </div>
  {:else if report}
    <p class="field-hint check-subtitle">{t("check.subtitle")}</p>

    <div class="check-stats">
      <div class="check-stat">
        <span class="check-stat-value">{report.active_mods}</span>
        <span class="check-stat-label">{t("check.stats.active")}</span>
      </div>
      <div class="check-stat">
        <span class="check-stat-value">{report.inactive_mods}</span>
        <span class="check-stat-label">{t("check.stats.inactive")}</span>
      </div>
      <div class="check-stat" class:warn={report.total_issues > 0} class:ok={report.total_issues === 0}>
        <span class="check-stat-value">{report.total_issues}</span>
        <span class="check-stat-label">{t("check.stats.issues")}</span>
      </div>
    </div>

    {#if report.total_issues === 0}
      <div class="check-clean">
        <span class="check-clean-icon"><Icon name="check" size={22} /></span>
        <div>
          <div class="check-clean-title">{t("check.clean.title")}</div>
          <p class="check-clean-body">
            {t("check.clean.body", { active: report.active_mods, inactive: report.inactive_mods })}
          </p>
        </div>
      </div>
    {:else}
      {#if report.missing_dependencies.length > 0}
        <div class="detail-section check-section">
          <div class="check-section-head">
            <span class="check-section-icon danger"><Icon name="warning" size={14} /></span>
            <span class="sort-warning-section-title">
              {t("check.section.dependencies", { count: report.missing_dependencies.length })}
            </span>
          </div>
          <ul class="check-list">
            {#each report.missing_dependencies as item, index (`${item.owner_id}-${item.declared_package_id}-${index}`)}
              <li class="check-item">
                <div class="check-row-main">
                  <button class="link check-mod-link" onclick={() => openMod(item.owner_id)}>
                    {item.owner_name}
                  </button>
                  <span class="check-id">{item.owner_package_id}</span>
                  <span class="check-scope" class:active={item.owner_active} class:inactive={!item.owner_active}>
                    {t(item.owner_active ? "check.scope.active" : "check.scope.inactive")}
                  </span>
                  <span class="tag-chip {item.kind === 'not_active' ? 'warning' : 'danger'}">
                    {t(item.kind === "not_active" ? "check.dep.not_active" : "check.dep.missing")}
                  </span>
                </div>
                <div class="check-row-detail">
                  <span>{t("check.dep.needs")}</span>
                  <span class="tag-chip soft">
                    {item.declared_name ?? item.declared_package_id}
                  </span>
                  <span class="check-id">{item.declared_package_id}</span>
                  {#if item.kind === "not_active" && item.resolved_id}
                    <span class="check-arrow">→</span>
                    <span>{t("check.dep.resolved")}</span>
                    <button class="link" onclick={() => openMod(item.resolved_id)}>
                      {item.resolved_name ?? item.resolved_package_id ?? item.declared_package_id}
                    </button>
                    <span class="check-id">
                      {item.resolved_package_id ?? item.declared_package_id}
                    </span>
                  {/if}
                </div>
              </li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if report.incompatibilities.length > 0}
        <div class="detail-section check-section">
          <div class="check-section-head">
            <span class="check-section-icon danger"><Icon name="error" size={14} /></span>
            <span class="sort-warning-section-title">
              {t("check.section.incompatibilities", { count: report.incompatibilities.length })}
            </span>
          </div>
          <ul class="check-list">
            {#each report.incompatibilities as pair, index (`${pair.left_id}-${pair.right_id}-${index}`)}
              <li class="check-item">
                <div class="check-row-main">
                  <button class="link check-mod-link" onclick={() => openMod(pair.left_id)}>
                    {pair.left_name}
                  </button>
                  <span class="check-times">×</span>
                  <button class="link check-mod-link" onclick={() => openMod(pair.right_id)}>
                    {pair.right_name}
                  </button>
                  <span class="tag-chip {pair.both_active ? 'danger' : 'warning'}">
                    {t(pair.both_active ? "check.incompat.both_active" : "check.incompat.potential")}
                  </span>
                  <span class="check-scope" class:active={pair.left_active} class:inactive={!pair.left_active}>
                    {t(pair.left_active ? "check.scope.active" : "check.scope.inactive")}
                  </span>
                  <span class="check-scope" class:active={pair.right_active} class:inactive={!pair.right_active}>
                    {t(pair.right_active ? "check.scope.active" : "check.scope.inactive")}
                  </span>
                </div>
                <div class="check-row-detail">
                  <span class="check-id">{pair.left_package_id}</span>
                  <span class="check-arrow">↔</span>
                  <span class="check-id">{pair.right_package_id}</span>
                </div>
              </li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if report.load_order_violations.length > 0}
        <div class="detail-section check-section">
          <div class="check-section-head">
            <span class="check-section-icon warning"><Icon name="sort" size={14} /></span>
            <span class="sort-warning-section-title">
              {t("check.section.load_order", { count: report.load_order_violations.length })}
            </span>
          </div>
          <ul class="check-list">
            {#each report.load_order_violations as item, index (`${item.owner_id}-${item.target_id}-${index}`)}
              <li class="check-item">
                <div class="check-row-main">
                  <button class="link check-mod-link" onclick={() => openMod(item.owner_id)}>
                    {item.owner_name}
                  </button>
                  <span class="check-id">{item.owner_package_id}</span>
                  <span class="tag-chip warning">{t("check.load_order.tag")}</span>
                </div>
                <div class="check-row-detail">
                  <span>
                    {t(item.kind === "load_after" ? "check.order.load_after" : "check.order.load_before", {
                      target: item.target_name,
                    })}
                  </span>
                  <span class="check-id">{item.target_package_id}</span>
                </div>
              </li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if report.cycles.length > 0}
        <div class="detail-section check-section">
          <div class="check-section-head">
            <span class="check-section-icon danger"><Icon name="error" size={14} /></span>
            <span class="sort-warning-section-title">
              {t("check.section.cycles", { count: report.cycles.length })}
            </span>
          </div>
          <ul class="check-list">
            {#each report.cycles as cycle, index (`cycle-${index}`)}
              <li class="check-item">
                <div class="check-row-main">
                  <span class="tag-chip danger">{t("check.cycle.label")}</span>
                </div>
                <div class="check-row-detail check-cycle-path">
                  {#each cycle.nodes as node, nodeIndex (`${node.package_id}-${nodeIndex}`)}
                    {#if nodeIndex > 0}
                      <span class="check-arrow">→</span>
                    {/if}
                    {#if node.id}
                      <button class="link" onclick={() => openMod(node.id)}>{node.name}</button>
                    {:else}
                      <span>{node.name}</span>
                    {/if}
                  {/each}
                </div>
              </li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if report.invalid_mods.length > 0}
        <div class="detail-section check-section">
          <div class="check-section-head">
            <span class="check-section-icon danger"><Icon name="warning" size={14} /></span>
            <span class="sort-warning-section-title">
              {t("check.section.invalid", { count: report.invalid_mods.length })}
            </span>
          </div>
          <ul class="check-list">
            {#each report.invalid_mods as item, index (`${item.id}-${index}`)}
              <li class="check-item">
                <div class="check-row-main">
                  <button class="link check-mod-link" onclick={() => openMod(item.id)}>{item.name}</button>
                  <span class="tag-chip danger">{reasonLabel(item.reason)}</span>
                  <span class="check-scope" class:active={item.active} class:inactive={!item.active}>
                    {t(item.active ? "check.scope.active" : "check.scope.inactive")}
                  </span>
                </div>
                <div class="check-row-detail">
                  {#if item.package_id}
                    <span class="check-id">{item.package_id}</span>
                  {/if}
                  <span class="check-id">{item.id}</span>
                </div>
              </li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if report.duplicate_packages.length > 0}
        <div class="detail-section check-section">
          <div class="check-section-head">
            <span class="check-section-icon warning"><Icon name="layers" size={14} /></span>
            <span class="sort-warning-section-title">
              {t("check.section.duplicates", { count: report.duplicate_packages.length })}
            </span>
          </div>
          <ul class="check-list">
            {#each report.duplicate_packages as item, index (`${item.duplicate_id}-${index}`)}
              <li class="check-item">
                <div class="check-row-main">
                  <span class="tag-chip warning">{item.package_id}</span>
                  <span class="check-note">{t("check.duplicates.note")}</span>
                </div>
                <div class="check-row-detail">
                  <span class="check-label">{t("check.duplicates.kept")}</span>
                  <button class="link" onclick={() => openMod(item.kept_id)}>{item.kept_name}</button>
                  <span class="check-scope" class:active={item.kept_active} class:inactive={!item.kept_active}>
                    {t(item.kept_active ? "check.scope.active" : "check.scope.inactive")}
                  </span>
                  <span class="check-arrow">·</span>
                  <span class="check-label">{t("check.duplicates.ignored")}</span>
                  <button class="link" onclick={() => openMod(item.duplicate_id)}>{item.duplicate_name}</button>
                  <span class="check-scope" class:active={item.duplicate_active} class:inactive={!item.duplicate_active}>
                    {t(item.duplicate_active ? "check.scope.active" : "check.scope.inactive")}
                  </span>
                </div>
              </li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if otherCount > 0}
        <div class="detail-section check-section">
          <div class="check-section-head">
            <span class="check-section-icon warning"><Icon name="info" size={14} /></span>
            <span class="sort-warning-section-title">{t("check.section.other")}</span>
          </div>
          <ul class="check-list">
            <li class="check-item">
              <div class="check-row-main">
                <span>{t("check.unknown_paths", { count: otherCount })}</span>
              </div>
            </li>
          </ul>
        </div>
      {/if}

      <p class="field-hint check-total-hint">{t("check.total_hint")}</p>
    {/if}
  {/if}
</Modal>