<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { formatUnix } from "$lib/format";
  import { app } from "$lib/stores/app.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import type { ListId } from "$lib/types";
  import FilterPanel from "./FilterPanel.svelte";
  import Icon from "$lib/ui/Icon.svelte";

  interface Props {
    list: ListId;
    open: boolean;
    onlistchange: (list: ListId) => void;
    onclose: () => void;
  }

  let { list, open, onlistchange, onclose }: Props = $props();

  const locale = $derived(settings.data.locale === "zh" ? "zh-CN" : "en-US");
  const counts = $derived(app.bootstrap?.counts ?? null);
</script>

<aside class="sidebar" class:open aria-label={t("view.sidebar")}>
  <div class="sidebar-head">
    <div class="sidebar-tabs" role="tablist" aria-label={t("filter.title")}>
      <button
        class="tab"
        class:active={list === "active"}
        role="tab"
        aria-selected={list === "active"}
        onclick={() => onlistchange("active")}
      >
        {t("list.active", { count: counts?.active ?? 0 })}
      </button>
      <button
        class="tab"
        class:active={list === "inactive"}
        role="tab"
        aria-selected={list === "inactive"}
        onclick={() => onlistchange("inactive")}
      >
        {t("list.inactive", { count: counts?.inactive ?? 0 })}
      </button>
    </div>
    <button
      class="icon-btn sidebar-close"
      aria-label={t("filter.close")}
      title={t("filter.close")}
      onclick={onclose}
    >
      <Icon name="close" size={15} />
    </button>
  </div>

  {#if settings.readOnly}
    <div class="read-only-banner">
      {t("settings.read_only", { reason: settings.readOnlyReason ?? "" })}
    </div>
  {/if}

  <div class="sidebar-scroll">
    <FilterPanel {list} />

    <div class="sep"></div>

    <div class="filter-group">
      <div class="filter-head">{t("view.sidebar")}</div>
      {#if counts}
        <div class="stat-grid">
          <span>{t("stats.label.total")}</span>
          <span class="value">{counts.total}</span>
          <span>{t("stats.label.active")}</span>
          <span class="value">{counts.active}</span>
          <span>{t("stats.label.inactive")}</span>
          <span class="value">{counts.inactive}</span>
          <span>{t("stats.label.warnings")}</span>
          <span class="value">{counts.warnings}</span>
          <span>{t("stats.label.errors")}</span>
          <span class="value">{counts.errors}</span>
        </div>
      {/if}
    </div>

    {#if app.bootstrap && app.bootstrap.dbs.length > 0}
      <div class="filter-group">
        <div class="filter-head">Databases</div>
        {#each app.bootstrap.dbs as db (db.key)}
          <div class="db-row">
            <div class="db-name">
              <span>{db.label}</span>
              <span class="db-meta">v{db.version}</span>
            </div>
            <div class="db-meta">
              {db.entries.toLocaleString(locale)} · {formatUnix(db.updated_at, locale)}
            </div>
          </div>
        {/each}
      </div>
    {/if}
  </div>
</aside>