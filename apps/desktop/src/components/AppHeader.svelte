<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import Icon from "$lib/ui/Icon.svelte";

  interface Props {
    onrefresh: () => void;
    onsettings: () => void;
    ontools: () => void;
    onshowfilters: () => void;
  }

  let { onrefresh, onsettings, ontools, onshowfilters }: Props = $props();

  const busy = $derived(mods.active.loading || mods.inactive.loading);
</script>

<header class="app-header">
  <div class="brand">
    <svg class="brand-mark" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" aria-hidden="true">
      <path d="M12 3 3 7.5 12 12l9-4.5z" />
      <path d="m3 12 9 4.5 9-4.5" />
      <path d="m3 16.5 9 4.5 9-4.5" />
    </svg>
    <span class="brand-title">{t("app.title")}</span>
    <span class="brand-sub">{t("app.subtitle")}</span>
  </div>

  <span class="instance">
    {t("app.instance", { name: app.bootstrap?.instance.name ?? "—" })}
  </span>

  {#if app.demo}
    <span class="badge-demo">{t("app.demo")}</span>
  {/if}

  <div class="header-spacer"></div>

  <button
    class="icon-btn header-filter"
    title={t("filter.title")}
    aria-label={t("filter.title")}
    onclick={onshowfilters}
  >
    <Icon name="filter" size={16} />
  </button>
  <button
    class="icon-btn"
    title={t("tools.title")}
    aria-label={t("tools.title")}
    onclick={ontools}
  >
    <Icon name="wrench" size={16} />
  </button>
  <button
    class="icon-btn"
    title={`${t("action.refresh")} · ${t("shortcut.refresh")}`}
    aria-label={t("action.refresh")}
    onclick={onrefresh}
    disabled={busy}
  >
    <Icon name="refresh" size={16} class={busy ? "spin" : ""} />
  </button>
  <button
    class="icon-btn"
    title={t("action.settings")}
    aria-label={t("action.settings")}
    onclick={onsettings}
  >
    <Icon name="settings" size={16} />
  </button>
</header>