<script lang="ts">
  import { onMount } from "svelte";

  import ConfirmDialog from "./ConfirmDialog.svelte";
  import {
    CHECK_CATEGORIES,
    emptyCheckReport,
    filterCheckReport,
    isCheckFilterActive,
    type CheckCategoryFilter,
    type CheckSeverityFilter,
  } from "$lib/checkFilter";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import {
    FIX_PLAN_CATEGORIES,
    fixPlanActionCategory,
    fixPlanActionKey,
  } from "$lib/fixPlan";
  import { t } from "$lib/i18n/index.svelte";
  import { runModDelete } from "$lib/modDelete";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import type {
    CheckReport,
    CheckSeverity,
    FixPlan,
    FixPlanAction,
    FixPlanCategory,
    FixPlanRequest,
  } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  let loading = $state(true);
  let error = $state<string | null>(null);
  let report = $state<CheckReport | null>(null);
  let selectedInvalid = $state<string[]>([]);
  let pendingCleanup = $state(false);
  let cleaning = $state(false);
  let plan = $state<FixPlan | null>(null);
  // 当前报告下的全部候选动作（生成方案时的完整计划），勾选列表基于它渲染（ADR 0037 P1）。
  let candidates = $state<FixPlanAction[]>([]);
  let excludedActions = $state<string[]>([]);
  let planCategories = $state<Record<FixPlanCategory, boolean>>({
    dependency: true,
    duplicate: true,
    load_order: true,
  });
  let planRefreshing = $state(false);
  let planSeq = 0;
  let planError = $state<string | null>(null);
  let planNotice = $state<string | null>(null);
  let generating = $state(false);
  let applying = $state(false);
  // 仅影响展示的严重度 / 类别筛选；修复计划与完整性勾选仍基于完整报告（ADR 0040 D6）。
  let severityFilter = $state<CheckSeverityFilter>("all");
  let categoryFilter = $state<CheckCategoryFilter>("all");
  const checkFilter = $derived({ severity: severityFilter, category: categoryFilter });
  const view = $derived(filterCheckReport(report ?? emptyCheckReport(), checkFilter));
  const filterActive = $derived(isCheckFilterActive(checkFilter));

  function resetFilter(): void {
    severityFilter = "all";
    categoryFilter = "all";
  }

  function resetPlan(): void {
    planSeq += 1;
    plan = null;
    candidates = [];
    excludedActions = [];
    planCategories = { dependency: true, duplicate: true, load_order: true };
    planRefreshing = false;
    generating = false;
    planError = null;
    planNotice = null;
  }

  async function run(showLoading = true): Promise<void> {
    if (showLoading) loading = true;
    resetPlan();
    error = null;
    try {
      const next = await getApi().checkMods();
      report = next;
      const remaining = new Set(next.invalid_mods.map((item) => item.id));
      selectedInvalid = selectedInvalid.filter((id) => remaining.has(id));
    } catch (caught) {
      error = errorMessage(caught);
    } finally {
      if (showLoading) loading = false;
    }
  }

  async function generatePlan(): Promise<void> {
    if (generating || applying || planRefreshing) return;
    generating = true;
    planError = null;
    planNotice = null;
    excludedActions = [];
    planCategories = { dependency: true, duplicate: true, load_order: true };
    const seq = ++planSeq;
    try {
      const next = await getApi().checkFixPlan();
      if (seq !== planSeq) return;
      candidates = next.actions;
      plan = next;
    } catch (caught) {
      if (seq !== planSeq) return;
      planError = errorMessage(caught);
    } finally {
      if (seq === planSeq) generating = false;
    }
  }

  async function requestPlan(): Promise<void> {
    const seq = ++planSeq;
    planRefreshing = true;
    planError = null;
    try {
      const enabled = FIX_PLAN_CATEGORIES.filter((category) => planCategories[category]);
      const request: FixPlanRequest =
        enabled.length === FIX_PLAN_CATEGORIES.length && excludedActions.length === 0
          ? {}
          : { categories: [...enabled], exclude: [...excludedActions] };
      const next = await getApi().checkFixPlan(request);
      if (seq !== planSeq) return;
      plan = next;
    } catch (caught) {
      if (seq !== planSeq) return;
      planError = errorMessage(caught);
    } finally {
      if (seq === planSeq) planRefreshing = false;
    }
  }

  async function togglePlanCategory(category: FixPlanCategory, on: boolean): Promise<void> {
    if (planRefreshing || applying) return;
    planCategories = { ...planCategories, [category]: on };
    await requestPlan();
  }

  async function togglePlanAction(key: string, checked: boolean): Promise<void> {
    if (planRefreshing || applying) return;
    excludedActions = checked
      ? excludedActions.filter((value) => value !== key)
      : [...excludedActions, key];
    await requestPlan();
  }

  async function applyPlan(): Promise<void> {
    if (!plan || applying || planRefreshing || plan.actions.length === 0) return;
    const next = plan;
    applying = true;
    planError = null;
    planNotice = null;
    try {
      const result = await mods.applyFixPlan(next.active);
      if (!result.ok) return;
      if (result.stale) {
        resetPlan();
        await run(false);
        planNotice = t("check.fix.stale");
        return;
      }
      resetPlan();
      report = next.after;
      const remaining = new Set(next.after.invalid_mods.map((item) => item.id));
      selectedInvalid = selectedInvalid.filter((id) => remaining.has(id));
    } finally {
      applying = false;
    }
  }

  function actionText(action: FixPlanAction): string {
    switch (action.kind) {
      case "enable":
        return t("check.fix.action.enable", {
          name: action.name,
          package: action.package_id,
          owner: action.owner_package_id,
        });
      case "disable":
        return t("check.fix.action.disable", { name: action.name, package: action.package_id });
      case "replace":
        return t("check.fix.action.replace", { name: action.name, package: action.package_id });
      case "reorder":
        return t("check.fix.action.reorder", { moved: action.moved });
    }
  }

  onMount(() => {
    void run();
  });

  function openMod(id: string | null): void {
    if (!id) return;
    onclose();
    void mods.revealMod(id);
  }

  function toggleInvalid(id: string, checked: boolean): void {
    if (checked) {
      if (!selectedInvalid.includes(id)) selectedInvalid = [...selectedInvalid, id];
    } else {
      selectedInvalid = selectedInvalid.filter((value) => value !== id);
    }
  }

  function toggleAllInvalid(): void {
    selectedInvalid = allInvalidSelected ? [] : [...invalidIds];
  }

  function requestCleanup(): void {
    if (cleanupDisabled) return;
    pendingCleanup = true;
  }

  async function confirmCleanup(): Promise<void> {
    const ids = [...selectedInvalidIds];
    pendingCleanup = false;
    if (ids.length === 0) return;
    cleaning = true;
    try {
      const ok = await runModDelete("delete", ids);
      if (ok) await run(false);
    } finally {
      cleaning = false;
    }
  }

  function closeDialog(): void {
    if (pendingCleanup || applying) return;
    onclose();
  }

  function codeTitle(code: string): string {
    const key = `check.code.${code}.title`;
    const label = t(key);
    return label === key ? code : label;
  }

  function codeHint(code: string): string {
    const key = `check.code.${code}.hint`;
    const label = t(key);
    return label === key ? "" : label;
  }

  function severityLabel(severity: CheckSeverity): string {
    return t(`check.severity.${severity}`);
  }

  function severityTone(severity: CheckSeverity): string {
    return severity === "error" ? "danger" : severity;
  }

  function scopeLabel(active: boolean): string {
    return t(active ? "check.scope.active" : "check.scope.inactive");
  }

  function fieldLabel(field: string): string {
    const key = `check.field.${field}`;
    const label = t(key);
    return label === key ? field : label;
  }

  const dependencyHasError = $derived(
    Boolean(
      view.cycles.length > 0 ||
        view.missing_dependencies.some(
          (item) => item.kind === "not_active" || item.owner_active,
        ),
    ),
  );
  const compatibilityHasError = $derived(
    Boolean(view.incompatibilities.some((pair) => pair.both_active)),
  );
  const configurationHasError = $derived(
    Boolean(view.config_issues.some((issue) => issue.severity === "error")),
  );
  const configurationHasWarning = $derived(
    Boolean(
      view.unknown_active_paths > 0 ||
        view.config_issues.some((issue) => issue.severity === "warning"),
    ),
  );
  const configurationCount = $derived(
    view.config_issues.length + view.unknown_active_paths,
  );
  const dependencyCount = $derived(
    view.missing_dependencies.length + view.cycles.length,
  );
  const invalidIds = $derived(
    report ? [...new Set(report.invalid_mods.map((item) => item.id))] : [],
  );
  const selectedInvalidIds = $derived(invalidIds.filter((id) => selectedInvalid.includes(id)));
  const allInvalidSelected = $derived(
    invalidIds.length > 0 && selectedInvalidIds.length === invalidIds.length,
  );
  const cleanupDisabled = $derived(
    settings.readOnly || cleaning || selectedInvalidIds.length === 0,
  );
  const cleanupTitle = $derived(
    settings.readOnly
      ? t("mods.delete.readonly")
      : selectedInvalidIds.length === 0
        ? t("check.integrity.no_selection")
        : t("check.integrity.cleanup", { count: selectedInvalidIds.length }),
  );
  const fixAvailable = $derived(
    Boolean(
      report &&
        (report.missing_dependencies.some(
          (item) => item.kind === "not_active" && item.owner_active,
        ) ||
          report.duplicate_packages.some((item) => item.duplicate_active) ||
          report.load_order_violations.length > 0),
    ),
  );
</script>

{#snippet footer()}
  {#if report && fixAvailable}
    <button
      class="btn"
      type="button"
      onclick={() => void generatePlan()}
      disabled={loading || generating || applying}
    >
      <Icon name="wrench" size={14} class={generating ? "spin" : ""} />
      {generating ? t("check.fix.generating") : t("check.fix.generate")}
    </button>
  {/if}
  <button class="btn ghost" onclick={() => void run()} disabled={loading || applying}>
    <Icon name="refresh" size={14} class={loading ? "spin" : ""} />
    {t("check.refresh")}
  </button>
  <button class="btn primary" onclick={onclose} disabled={applying}>{t("action.close")}</button>
{/snippet}

<Modal
  title={report ? t("check.title", { count: report.total_issues }) : t("action.check")}
  description={report ? t("check.subtitle") : undefined}
  onclose={closeDialog}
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
    <div class="check-severity-stats">
      <span class="check-severity-stat danger">
        <b>{report.error_count}</b>
        {t("check.stats.errors")}
      </span>
      <span class="check-severity-stat warning">
        <b>{report.warning_count}</b>
        {t("check.stats.warnings")}
      </span>
      <span class="check-severity-stat info">
        <b>{report.info_count}</b>
        {t("check.stats.infos")}
      </span>
    </div>

    <div class="check-filter-bar">
      <label class="check-filter-field">
        <span>{t("check.filter.severity")}</span>
        <select bind:value={severityFilter} aria-label={t("check.filter.severity")}>
          <option value="all">{t("check.filter.all")}</option>
          <option value="error">{t("check.severity.error")}</option>
          <option value="warning">{t("check.severity.warning")}</option>
          <option value="info">{t("check.severity.info")}</option>
        </select>
      </label>
      <label class="check-filter-field">
        <span>{t("check.filter.category")}</span>
        <select bind:value={categoryFilter} aria-label={t("check.filter.category")}>
          <option value="all">{t("check.filter.all")}</option>
          {#each CHECK_CATEGORIES as category (category)}
            <option value={category}>{t(`check.category.${category}`)}</option>
          {/each}
        </select>
      </label>
      {#if filterActive}
        <span class="field-hint">
          {t("check.filter.count", { shown: view.total_issues, total: report.total_issues })}
        </span>
        <button class="btn ghost" type="button" onclick={resetFilter}>
          {t("check.filter.reset")}
        </button>
      {/if}
    </div>

    {#if planError}
      <p class="field-hint check-fix-note danger" role="alert">
        {t("check.fix.error", { message: planError })}
      </p>
    {/if}
    {#if planNotice}
      <p class="field-hint check-fix-note">{planNotice}</p>
    {/if}
    {#if plan}
      <div class="detail-section check-section check-fix-plan">
        <div class="check-section-head">
          <span class="check-section-icon warning"><Icon name="wrench" size={14} /></span>
          <span class="sort-warning-section-title">{t("check.fix.plan_title")}</span>
          <span class="check-section-count">{plan.actions.length}</span>
        </div>
        {#if candidates.length === 0}
          <p class="field-hint">{t("check.fix.none")}</p>
        {:else}
          <div class="check-fix-scope">
            <span class="check-fix-scope-label">{t("check.fix.scope_label")}</span>
            {#each FIX_PLAN_CATEGORIES as category (category)}
              {@const groupCount = candidates.filter(
                (action) => fixPlanActionCategory(action) === category,
              ).length}
              {#if groupCount > 0}
                <label class="check-fix-toggle">
                  <input
                    type="checkbox"
                    checked={planCategories[category]}
                    disabled={planRefreshing || applying}
                    onchange={(event) =>
                      void togglePlanCategory(
                        category,
                        (event.currentTarget as HTMLInputElement).checked,
                      )}
                  />
                  <span>{t(`check.fix.category.${category}`)}</span>
                  <span class="check-fix-count">{groupCount}</span>
                </label>
              {/if}
            {/each}
          </div>
          <ul class="check-list">
            {#each candidates as action, index (`fix-${index}`)}
              {@const category = fixPlanActionCategory(action)}
              {@const key = fixPlanActionKey(action)}
              {@const checked = planCategories[category] && !excludedActions.includes(key)}
              <li class="check-item" class:check-fix-off={!checked}>
                <label class="check-row-main check-fix-row">
                  <input
                    type="checkbox"
                    checked={checked}
                    disabled={!planCategories[category] || planRefreshing || applying}
                    onchange={(event) =>
                      void togglePlanAction(
                        key,
                        (event.currentTarget as HTMLInputElement).checked,
                      )}
                  />
                  <span class="tag-chip soft">{t(`check.fix.kind.${action.kind}`)}</span>
                  <span>{actionText(action)}</span>
                </label>
              </li>
            {/each}
          </ul>
          {#if plan.actions.length === 0}
            <p class="field-hint">{t("check.fix.none_selected")}</p>
          {/if}
          <div class="check-fix-summary">
            <span class="field-hint">
              {t("check.fix.remaining", { count: plan.after.total_issues })}
            </span>
            <button
              class="btn primary"
              type="button"
              disabled={applying || planRefreshing || plan.actions.length === 0}
              onclick={() => void applyPlan()}
            >
              {applying ? t("check.fix.applying") : t("check.fix.apply")}
            </button>
          </div>
        {/if}
      </div>
    {/if}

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
      {#if view.total_issues === 0}
        <div class="check-clean check-filter-empty">
          <span class="check-clean-icon"><Icon name="filter" size={20} /></span>
          <div>
            <div class="check-clean-title">{t("check.filter.empty")}</div>
            <button class="btn ghost" type="button" onclick={resetFilter}>
              {t("check.filter.reset")}
            </button>
          </div>
        </div>
      {:else}
      {#if view.version_issues.length > 0}
        <div class="detail-section check-section">
          <div class="check-section-head">
            <span class="check-section-icon warning"><Icon name="refresh" size={14} /></span>
            <span class="sort-warning-section-title">{t("check.category.version")}</span>
            <span class="check-section-count">{view.version_issues.length}</span>
          </div>
          <ul class="check-list">
            {#each view.version_issues as item, index (`${item.id}-${item.code}-${index}`)}
              <li class="check-item">
                <div class="check-row-main">
                  <span class="tag-chip warning">{severityLabel("warning")}</span>
                  <button class="link check-mod-link" onclick={() => openMod(item.id)}>
                    {item.name}
                  </button>
                  <span class="check-id">{item.package_id}</span>
                  <span class="check-scope" class:active={item.active} class:inactive={!item.active}>
                    {scopeLabel(item.active)}
                  </span>
                  <span class="tag-chip soft">{codeTitle(item.code)}</span>
                </div>
                <div class="check-row-detail">
                  {#if item.code === "version_mismatch"}
                    <span>
                      {t("check.version.supported", {
                        versions: item.supported_versions.join(", ") || "—",
                      })}
                    </span>
                    {#if report.game_version}
                      <span>{t("check.version.current", { version: report.game_version })}</span>
                    {/if}
                  {:else if item.replacement}
                    <span>{t("check.version.replacement", { name: item.replacement.name })}</span>
                    <span class="check-id">{item.replacement.package_id}</span>
                    <span class="check-id">
                      {t("check.version.workshop", { id: item.replacement.workshop_id })}
                    </span>
                    {#if item.replacement.versions.length > 0}
                      <span class="check-note">
                        {t("check.version.replacement_versions", {
                          versions: item.replacement.versions.join(", "),
                        })}
                      </span>
                    {/if}
                  {/if}
                </div>
                <div class="check-hint">
                  <Icon name="info" size={12} />
                  <span>{codeHint(item.code)}</span>
                </div>
              </li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if dependencyCount > 0}
        <div class="detail-section check-section">
          <div class="check-section-head">
            <span class="check-section-icon {dependencyHasError ? 'danger' : 'warning'}">
              <Icon name="layers" size={14} />
            </span>
            <span class="sort-warning-section-title">{t("check.category.dependency")}</span>
            <span class="check-section-count">{dependencyCount}</span>
          </div>
          <ul class="check-list">
            {#each view.missing_dependencies as item, index (`${item.owner_id}-${item.declared_package_id}-${index}`)}
              {@const severity: CheckSeverity =
                item.kind === "not_active" || item.owner_active ? "error" : "warning"}
              {@const code = item.kind === "not_active" ? "not_active" : "not_installed"}
              <li class="check-item">
                <div class="check-row-main">
                  <span class="tag-chip {severityTone(severity)}">{severityLabel(severity)}</span>
                  <button class="link check-mod-link" onclick={() => openMod(item.owner_id)}>
                    {item.owner_name}
                  </button>
                  <span class="check-id">{item.owner_package_id}</span>
                  <span
                    class="check-scope"
                    class:active={item.owner_active}
                    class:inactive={!item.owner_active}
                  >
                    {scopeLabel(item.owner_active)}
                  </span>
                  <span class="tag-chip soft">{codeTitle(code)}</span>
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
                <div class="check-hint">
                  <Icon name="info" size={12} />
                  <span>{codeHint(code)}</span>
                </div>
              </li>
            {/each}

            {#each view.cycles as cycle, index (`cycle-${index}`)}
              <li class="check-item">
                <div class="check-row-main">
                  <span class="tag-chip danger">{severityLabel("error")}</span>
                  <span class="tag-chip soft">{codeTitle("cycle")}</span>
                  <span class="check-scope active">{t("check.scope.active")}</span>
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
                <div class="check-hint">
                  <Icon name="info" size={12} />
                  <span>{codeHint("cycle")}</span>
                </div>
              </li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if view.incompatibilities.length > 0}
        <div class="detail-section check-section">
          <div class="check-section-head">
            <span class="check-section-icon {compatibilityHasError ? 'danger' : 'warning'}">
              <Icon name="error" size={14} />
            </span>
            <span class="sort-warning-section-title">{t("check.category.compatibility")}</span>
            <span class="check-section-count">{view.incompatibilities.length}</span>
          </div>
          <ul class="check-list">
            {#each view.incompatibilities as pair, index (`${pair.left_id}-${pair.right_id}-${index}`)}
              {@const severity: CheckSeverity = pair.both_active ? "error" : "warning"}
              {@const code = pair.both_active ? "incompatible_active" : "incompatible_potential"}
              <li class="check-item">
                <div class="check-row-main">
                  <span class="tag-chip {severityTone(severity)}">{severityLabel(severity)}</span>
                  <button class="link check-mod-link" onclick={() => openMod(pair.left_id)}>
                    {pair.left_name}
                  </button>
                  <span class="check-times">×</span>
                  <button class="link check-mod-link" onclick={() => openMod(pair.right_id)}>
                    {pair.right_name}
                  </button>
                  <span class="tag-chip soft">{codeTitle(code)}</span>
                  <span class="check-scope" class:active={pair.left_active} class:inactive={!pair.left_active}>
                    {scopeLabel(pair.left_active)}
                  </span>
                  <span class="check-scope" class:active={pair.right_active} class:inactive={!pair.right_active}>
                    {scopeLabel(pair.right_active)}
                  </span>
                </div>
                <div class="check-row-detail">
                  <span class="check-id">{pair.left_package_id}</span>
                  <span class="check-arrow">↔</span>
                  <span class="check-id">{pair.right_package_id}</span>
                </div>
                <div class="check-hint">
                  <Icon name="info" size={12} />
                  <span>{codeHint(code)}</span>
                </div>
              </li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if view.load_order_violations.length > 0}
        <div class="detail-section check-section">
          <div class="check-section-head">
            <span class="check-section-icon warning"><Icon name="sort" size={14} /></span>
            <span class="sort-warning-section-title">{t("check.category.load_order")}</span>
            <span class="check-section-count">{view.load_order_violations.length}</span>
          </div>
          <ul class="check-list">
            {#each view.load_order_violations as item, index (`${item.owner_id}-${item.target_id}-${index}`)}
              <li class="check-item">
                <div class="check-row-main">
                  <span class="tag-chip warning">{severityLabel("warning")}</span>
                  <button class="link check-mod-link" onclick={() => openMod(item.owner_id)}>
                    {item.owner_name}
                  </button>
                  <span class="check-id">{item.owner_package_id}</span>
                  <span class="check-scope active">{t("check.scope.active")}</span>
                  <span class="tag-chip soft">{codeTitle(item.kind)}</span>
                </div>
                <div class="check-row-detail">
                  <span>
                    {t(item.kind === "load_after" ? "check.order.load_after" : "check.order.load_before", {
                      target: item.target_name,
                    })}
                  </span>
                  <span class="check-id">{item.target_package_id}</span>
                </div>
                <div class="check-hint">
                  <Icon name="info" size={12} />
                  <span>{codeHint(item.kind)}</span>
                </div>
              </li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if view.invalid_mods.length > 0}
        <div class="detail-section check-section">
          <div class="check-section-head">
            <span class="check-section-icon danger"><Icon name="warning" size={14} /></span>
            <span class="sort-warning-section-title">{t("check.category.integrity")}</span>
            <span class="check-section-count">{view.invalid_mods.length}</span>
            <div class="check-section-actions">
              <button
                class="btn ghost"
                type="button"
                disabled={cleaning || invalidIds.length === 0}
                onclick={toggleAllInvalid}
              >
                {allInvalidSelected
                  ? t("check.integrity.clear_selection")
                  : t("check.integrity.select_all")}
              </button>
              <button
                class="btn ghost danger"
                type="button"
                title={cleanupTitle}
                disabled={cleanupDisabled}
                onclick={requestCleanup}
              >
                {cleaning
                  ? t("check.integrity.cleaning")
                  : t("check.integrity.cleanup", { count: selectedInvalidIds.length })}
              </button>
            </div>
          </div>
          <p class="field-hint check-integrity-hint">{t("check.integrity.note")}</p>
          <ul class="check-list">
            {#each view.invalid_mods as item, index (`${item.id}-${index}`)}
              <li class="check-item">
                <div class="check-row-main">
                  <input
                    type="checkbox"
                    checked={selectedInvalidIds.includes(item.id)}
                    disabled={cleaning || settings.readOnly}
                    aria-label={t("check.integrity.select_item", { name: item.name })}
                    onchange={(event) =>
                      toggleInvalid(item.id, (event.currentTarget as HTMLInputElement).checked)}
                  />
                  <span class="tag-chip danger">{severityLabel("error")}</span>
                  <button class="link check-mod-link" onclick={() => openMod(item.id)}>
                    {item.name}
                  </button>
                  <span class="tag-chip soft">{codeTitle(item.reason)}</span>
                  <span class="check-scope" class:active={item.active} class:inactive={!item.active}>
                    {scopeLabel(item.active)}
                  </span>
                </div>
                <div class="check-row-detail">
                  {#if item.package_id}
                    <span class="check-id">{item.package_id}</span>
                  {/if}
                  <span class="check-id">{item.id}</span>
                </div>
                <div class="check-hint">
                  <Icon name="info" size={12} />
                  <span>{codeHint(item.reason)}</span>
                </div>
              </li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if view.duplicate_packages.length > 0}
        <div class="detail-section check-section">
          <div class="check-section-head">
            <span class="check-section-icon warning"><Icon name="copy" size={14} /></span>
            <span class="sort-warning-section-title">{t("check.category.duplicate")}</span>
            <span class="check-section-count">{view.duplicate_packages.length}</span>
          </div>
          <ul class="check-list">
            {#each view.duplicate_packages as item, index (`${item.duplicate_id}-${index}`)}
              <li class="check-item">
                <div class="check-row-main">
                  <span class="tag-chip warning">{severityLabel("warning")}</span>
                  <span class="tag-chip soft">{item.package_id}</span>
                  <span class="tag-chip soft">{codeTitle("duplicate_package")}</span>
                  <span class="check-note">{t("check.duplicates.note")}</span>
                </div>
                <div class="check-row-detail">
                  <span class="check-label">{t("check.duplicates.kept")}</span>
                  <button class="link" onclick={() => openMod(item.kept_id)}>{item.kept_name}</button>
                  <span class="check-scope" class:active={item.kept_active} class:inactive={!item.kept_active}>
                    {scopeLabel(item.kept_active)}
                  </span>
                  <span class="check-arrow">·</span>
                  <span class="check-label">{t("check.duplicates.ignored")}</span>
                  <button class="link" onclick={() => openMod(item.duplicate_id)}>
                    {item.duplicate_name}
                  </button>
                  <span class="check-scope" class:active={item.duplicate_active} class:inactive={!item.duplicate_active}>
                    {scopeLabel(item.duplicate_active)}
                  </span>
                </div>
                <div class="check-hint">
                  <Icon name="info" size={12} />
                  <span>{codeHint("duplicate_package")}</span>
                </div>
              </li>
            {/each}
          </ul>
        </div>
      {/if}

      {#if configurationCount > 0}
        <div class="detail-section check-section">
          <div class="check-section-head">
            <span
              class="check-section-icon {configurationHasError
                ? 'danger'
                : configurationHasWarning
                  ? 'warning'
                  : 'info'}"
            >
              <Icon name="settings" size={14} />
            </span>
            <span class="sort-warning-section-title">{t("check.category.configuration")}</span>
            <span class="check-section-count">{configurationCount}</span>
          </div>
          <ul class="check-list">
            {#each view.config_issues as issue, index (`${issue.code}-${issue.package_id ?? issue.field ?? index}-${index}`)}
              <li class="check-item">
                <div class="check-row-main">
                  <span class="tag-chip {severityTone(issue.severity)}">
                    {severityLabel(issue.severity)}
                  </span>
                  <span class="tag-chip soft">{codeTitle(issue.code)}</span>
                  {#if issue.package_id}
                    <span class="check-id">{issue.package_id}</span>
                  {/if}
                  <span class="check-scope inactive">{t("check.scope.instance")}</span>
                </div>
                {#if issue.count !== undefined || issue.field}
                  <div class="check-row-detail">
                    {#if issue.count !== undefined}
                      <span>{t("check.config.count", { count: issue.count })}</span>
                    {/if}
                    {#if issue.field}
                      <span>{t("check.config.field", { field: fieldLabel(issue.field) })}</span>
                    {/if}
                  </div>
                {/if}
                <div class="check-hint">
                  <Icon name="info" size={12} />
                  <span>{codeHint(issue.code)}</span>
                </div>
              </li>
            {/each}

            {#if view.unknown_active_paths > 0}
              <li class="check-item">
                <div class="check-row-main">
                  <span class="tag-chip warning">{severityLabel("warning")}</span>
                  <span class="tag-chip soft">{codeTitle("unknown_active_path")}</span>
                  <span class="check-scope inactive">{t("check.scope.instance")}</span>
                </div>
                <div class="check-row-detail">
                  <span>{t("check.unknown_paths", { count: view.unknown_active_paths })}</span>
                </div>
                <div class="check-hint">
                  <Icon name="info" size={12} />
                  <span>{codeHint("unknown_active_path")}</span>
                </div>
              </li>
            {/if}
          </ul>
        </div>
      {/if}

      <p class="field-hint check-total-hint">{t("check.total_hint")}</p>
      {/if}
    {/if}
  {/if}
</Modal>

{#if pendingCleanup}
  <ConfirmDialog
    title={t("confirm.clean_invalid.title")}
    message={t("confirm.clean_invalid.body", { count: selectedInvalidIds.length })}
    confirmLabel={t("confirm.clean_invalid.confirm")}
    danger
    onconfirm={() => void confirmCleanup()}
    oncancel={() => (pendingCleanup = false)}
  />
{/if}

<style>
  .check-fix-scope {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 14px;
    margin-bottom: 8px;
  }

  .check-fix-scope-label {
    color: var(--muted);
    font-size: 11.5px;
  }

  .check-fix-toggle {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--text);
    font-size: 12px;
    cursor: pointer;
  }

  .check-fix-count {
    color: var(--muted);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }

  .check-fix-row {
    align-items: flex-start;
    cursor: pointer;
  }

  .check-fix-row input,
  .check-fix-toggle input {
    margin-top: 2px;
    accent-color: var(--accent);
  }

  .check-fix-off {
    opacity: 0.55;
  }
</style>