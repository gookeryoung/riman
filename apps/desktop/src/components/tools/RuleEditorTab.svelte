<script lang="ts">
  import { onMount } from "svelte";

  import { t } from "$lib/i18n/index.svelte";
  import { ruleView, type RuleSide, type RuleTarget } from "$lib/rules";
  import { rules } from "$lib/stores/rules.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import type { RulesSource } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  let query = $state("");
  let onlyRules = $state(false);
  let targetInputs = $state<Record<RuleSide, string>>({
    loadAfter: "",
    loadBefore: "",
    incompatibleWith: "",
  });
  let message = $state<{ kind: "error" | "info"; text: string } | null>(null);
  const sources: RulesSource[] = ["community", "user"];

  const selectedId = $derived(rules.selectedPackageId);
  const selectedMod = $derived(rules.selectedMod);
  const rule = $derived(rules.ruleFor(selectedId));
  const view = $derived(ruleView(rule));
  const document = $derived(rules.document);
  const dirty = $derived(rules.isDirty);
  const counts = $derived(rules.counts);

  const filteredMods = $derived.by(() => {
    const needle = query.trim().toLowerCase();
    return rules.allMods
      .filter((mod) => {
        if (onlyRules && !rules.hasRule(mod.package_id)) return false;
        if (!needle) return true;
        return (
          mod.name.toLowerCase().includes(needle) ||
          mod.package_id.toLowerCase().includes(needle)
        );
      })
      .sort((a, b) => a.name.localeCompare(b.name, "zh-Hans-CN"));
  });

  function suggest(value: string, existing: readonly { id: string }[]): string[] {
    const needle = value.trim().toLowerCase();
    if (!needle) return [];
    const used = new Set(existing.map((target) => target.id));
    return rules.allMods
      .filter((mod) => {
        const id = mod.package_id.toLowerCase();
        return !used.has(id) && (id.includes(needle) || mod.name.toLowerCase().includes(needle));
      })
      .slice(0, 40)
      .map((mod) => mod.package_id);
  }

  const afterSuggestions = $derived(suggest(targetInputs.loadAfter, view.loadAfter));
  const beforeSuggestions = $derived(suggest(targetInputs.loadBefore, view.loadBefore));
  const incompatibleSuggestions = $derived(
    suggest(targetInputs.incompatibleWith, view.incompatibleWith),
  );

  function installedName(packageId: string): string | undefined {
    const key = packageId.trim().toLowerCase();
    return rules.allMods.find((mod) => mod.package_id.toLowerCase() === key)?.name;
  }

  function add(side: RuleSide): void {
    const value = targetInputs[side].trim();
    message = null;
    if (!value.includes(".")) {
      message = { kind: "error", text: t("rules.invalid_target") };
      return;
    }
    if (value.toLowerCase() === selectedId) {
      message = { kind: "error", text: t("rules.self_target") };
      return;
    }
    if (!rules.addTarget(side, value, installedName(value))) {
      message = { kind: "error", text: t("rules.duplicate_target") };
      return;
    }
    targetInputs[side] = "";
  }

  function onTargetKeydown(event: KeyboardEvent, side: RuleSide): void {
    if (event.key === "Enter") {
      event.preventDefault();
      add(side);
    }
  }

  function switchSource(source: RulesSource): void {
    if (source === rules.source) return;
    rules.setSource(source);
    message = null;
    targetInputs = { loadAfter: "", loadBefore: "", incompatibleWith: "" };
  }

  onMount(() => {
    void rules.ensureLoaded();
  });
</script>

<div class="rule-editor">
  <aside class="rule-sidebar">
    <div class="rule-sources">
      {#each sources as source (source)}
        <button
          class="rule-source"
          class:active={rules.source === source}
          onclick={() => switchSource(source)}
        >
          {t(`rules.source.${source}`)}
          {#if rules.dirty[source]}
            <span class="rule-dirty-dot" title={t("rules.dirty")}></span>
          {/if}
        </button>
      {/each}
    </div>

    <div class="rule-meta">
      <span>{t("rules.count", { mods: counts.mods, targets: counts.targets })}</span>
      {#if dirty}<span class="badge-dirty">{t("rules.dirty")}</span>{/if}
    </div>

    <label class="rule-search">
      <Icon name="search" size={14} />
      <input bind:value={query} placeholder={t("rules.search")} aria-label={t("rules.search")} />
      {#if query}
        <button class="icon-btn tiny" aria-label={t("action.clear")} onclick={() => (query = "")}>
          <Icon name="close" size={12} />
        </button>
      {/if}
    </label>

    <label class="check-row rule-only">
      <input type="checkbox" bind:checked={onlyRules} />
      <span>{t("rules.only_with_rules")}</span>
    </label>

    <div class="rule-mod-scroll">
      {#if rules.loading || rules.modsLoading}
        <div class="rule-placeholder">{t("list.loading")}</div>
      {:else if filteredMods.length === 0}
        <div class="rule-placeholder">{t("rules.no_mods")}</div>
      {:else}
        <ul class="rule-mod-list">
          {#each filteredMods as mod (mod.id)}
            <li>
              <button
                class="rule-mod"
                class:selected={selectedId === mod.package_id.toLowerCase()}
                onclick={() => rules.select(mod.package_id)}
              >
                <span class="rule-mod-name">{mod.name}</span>
                <span class="rule-mod-id">{mod.package_id}</span>
                {#if rules.hasRule(mod.package_id)}
                  <span class="rule-mark" title={t("rules.badge")}>
                    <Icon name="check" size={11} />
                  </span>
                {/if}
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  </aside>

  <section class="rule-main">
    {#if rules.error}
      <div class="rule-banner error">{t("rules.error", { message: rules.error })}</div>
    {:else if settings.readOnly}
      <div class="read-only-banner">{t("tools.read_only")}</div>
    {/if}

    {#if !document}
      <div class="rule-placeholder tall">{t("list.loading")}</div>
    {:else if !selectedId}
      <div class="rule-placeholder tall">{t("rules.empty")}</div>
    {:else}
      <header class="rule-head">
        <div class="rule-head-text">
          <div class="rule-head-name">{selectedMod?.name ?? selectedId}</div>
          <div class="rule-head-id">{selectedId}</div>
        </div>
        <div class="rule-head-badges">
          {#if view.loadTop}<span class="rule-chip">{t("rules.top")}</span>{/if}
          {#if view.loadBottom}<span class="rule-chip">{t("rules.bottom")}</span>{/if}
        </div>
      </header>

      <div class="rule-flags">
        <div class="rule-flag">
          <label class="check-row">
            <input
              type="checkbox"
              checked={view.loadTop}
              disabled={settings.readOnly}
              onchange={(event) => rules.setFlag("loadTop", event.currentTarget.checked)}
            />
            <span>{t("rules.load_top")}</span>
          </label>
          <input
            class="rule-comment-input"
            value={view.loadTopComment}
            placeholder={t("rules.comment")}
            aria-label={`${t("rules.load_top")} ${t("rules.comment")}`}
            disabled={settings.readOnly}
            onchange={(event) => rules.setFlagComment("loadTop", event.currentTarget.value)}
          />
        </div>
        <div class="rule-flag">
          <label class="check-row">
            <input
              type="checkbox"
              checked={view.loadBottom}
              disabled={settings.readOnly}
              onchange={(event) => rules.setFlag("loadBottom", event.currentTarget.checked)}
            />
            <span>{t("rules.load_bottom")}</span>
          </label>
          <input
            class="rule-comment-input"
            value={view.loadBottomComment}
            placeholder={t("rules.comment")}
            aria-label={`${t("rules.load_bottom")} ${t("rules.comment")}`}
            disabled={settings.readOnly}
            onchange={(event) => rules.setFlagComment("loadBottom", event.currentTarget.value)}
          />
        </div>
      </div>

      {#snippet targetSection(side: RuleSide, title: string, targets: RuleTarget[], suggestions: string[])}
        <section class="rule-section">
          <div class="rule-section-head">
            <h3>{title}</h3>
            <span class="rule-count">{targets.length}</span>
          </div>
          {#if targets.length === 0}
            <div class="rule-empty-targets">{t("rules.no_targets")}</div>
          {:else}
            <ul class="rule-targets">
              {#each targets as target (target.id)}
                <li class="rule-target">
                  <div class="rule-target-fields">
                    <input
                      class="rule-target-name-input"
                      value={target.name === target.id ? "" : target.name}
                      placeholder={target.id}
                      aria-label={`${title} ${t("rules.name")}`}
                      disabled={settings.readOnly}
                      onchange={(event) =>
                        rules.setTargetName(side, target.id, event.currentTarget.value)}
                    />
                    <span class="rule-target-id">{target.id}</span>
                    <input
                      class="rule-comment-input"
                      value={target.comment}
                      placeholder={t("rules.comment")}
                      aria-label={`${target.id} ${t("rules.comment")}`}
                      disabled={settings.readOnly}
                      onchange={(event) =>
                        rules.setTargetComment(side, target.id, event.currentTarget.value)}
                    />
                  </div>
                  <button
                    class="icon-btn tiny danger"
                    title={t("rules.remove")}
                    aria-label={t("rules.remove")}
                    disabled={settings.readOnly}
                    onclick={() => rules.removeTarget(side, target.id)}
                  >
                    <Icon name="trash" size={13} />
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
          <div class="rule-add">
            <input
              bind:value={targetInputs[side]}
              list={`rule-suggest-${side}`}
              placeholder={t("rules.add_placeholder")}
              aria-label={title}
              disabled={settings.readOnly}
              onkeydown={(event) => onTargetKeydown(event, side)}
            />
            <button class="btn" disabled={settings.readOnly} onclick={() => add(side)}>
              <Icon name="plus" size={13} />
              {t("rules.add")}
            </button>
            <datalist id={`rule-suggest-${side}`}>
              {#each suggestions as suggestion (suggestion)}
                <option value={suggestion}></option>
              {/each}
            </datalist>
          </div>
        </section>
      {/snippet}

      <div class="rule-sections">
        {@render targetSection("loadAfter", t("rules.load_after"), view.loadAfter, afterSuggestions)}
        {@render targetSection("loadBefore", t("rules.load_before"), view.loadBefore, beforeSuggestions)}
        {@render targetSection(
          "incompatibleWith",
          t("rules.incompatible_with"),
          view.incompatibleWith,
          incompatibleSuggestions,
        )}
      </div>

      {#if message}
        <div class="rule-message {message.kind}">{message.text}</div>
      {/if}
      <div class="rule-hint">{t("rules.target_hint")}</div>

      <footer class="rule-actions">
        <button
          class="btn"
          disabled={!dirty || rules.saving}
          onclick={() => rules.discard()}
        >
          {t("rules.discard")}
        </button>
        <button
          class="btn primary"
          disabled={!dirty || rules.saving || settings.readOnly}
          onclick={() => void rules.save()}
        >
          {rules.saving ? t("rules.saving") : t("rules.save")}
        </button>
      </footer>
    {/if}
  </section>
</div>