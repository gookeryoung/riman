<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import type { ListId } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  interface Props {
    scope: ListId;
    onscopechange: (scope: ListId) => void;
    onsearch: (value: string) => void;
    onrefresh: () => void;
  }

  let { scope, onscopechange, onsearch, onrefresh }: Props = $props();

  const busy = $derived(mods.active.loading || mods.inactive.loading);
  const counts = $derived(app.bootstrap?.counts ?? null);
  const state = $derived(scope === "active" ? mods.active : mods.inactive);
  const query = $derived(state.query.query);
</script>

<header class="shell-header">
  <div class="brand">
    <svg
      class="brand-mark"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="1.7"
      stroke-linejoin="round"
      aria-hidden="true"
    >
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

  <div class="header-search">
    <Icon name="search" size={14} />
    <select
      class="search-scope"
      aria-label={t("header.search_scope")}
      value={scope}
      onchange={(event) => onscopechange(event.currentTarget.value as ListId)}
    >
      <option value="active">{t("list.active", { count: counts?.active ?? 0 })}</option>
      <option value="inactive">{t("list.inactive", { count: counts?.inactive ?? 0 })}</option>
    </select>
    <input
      class="global-search-input"
      data-global-search
      type="search"
      spellcheck="false"
      autocomplete="off"
      placeholder={t("header.search_placeholder")}
      aria-label={t("header.search_placeholder")}
      value={query}
      oninput={(event) => onsearch(event.currentTarget.value)}
      onkeydown={(event) => {
        if (event.key === "Escape" && query) {
          event.preventDefault();
          event.stopPropagation();
          onsearch("");
        }
      }}
    />
    {#if query}
      <button
        class="icon-btn tiny"
        title={t("action.clear")}
        aria-label={t("action.clear")}
        onclick={() => onsearch("")}
      >
        <Icon name="close" size={12} />
      </button>
    {/if}
    <kbd class="search-kbd">{t("shortcut.search")}</kbd>
  </div>

  <div class="header-utils">
    <button
      class="icon-btn"
      title={`${t("action.refresh")} · ${t("shortcut.refresh")}`}
      aria-label={t("action.refresh")}
      onclick={onrefresh}
      disabled={busy}
    >
      <Icon name="refresh" size={16} class={busy ? "spin" : ""} />
    </button>
  </div>
</header>