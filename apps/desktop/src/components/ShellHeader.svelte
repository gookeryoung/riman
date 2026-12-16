<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { SearchScope } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  interface Props {
    scope: SearchScope;
    onscopechange: (scope: SearchScope) => void;
    onsearch: (value: string) => void;
    onrefresh: () => void;
  }

  let { scope, onscopechange, onsearch, onrefresh }: Props = $props();

  const busy = $derived(mods.active.loading || mods.inactive.loading);
  const counts = $derived(app.bootstrap?.counts ?? null);
  const state = $derived(scope === "inactive" ? mods.inactive : mods.active);
  // 作用域为「全部」时两栏搜索词保持同步，显示活动列表的查询即可。
  const query = $derived(state.query.query);

  async function onInstanceChange(event: Event): Promise<void> {
    const select = event.currentTarget as HTMLSelectElement;
    const next = select.value;
    if (mods.dirty) {
      select.value = app.instances?.current ?? app.bootstrap?.instance.name ?? "";
      toasts.push(t("instance.unsaved"), "error");
      return;
    }
    const ok = await app.switchInstance(next);
    if (!ok && app.instances) select.value = app.instances.current;
  }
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

  {#if app.instances && app.instances.items.length > 1}
    <select
      class="instance instance-select"
      aria-label={t("instance.switch_aria")}
      title={mods.dirty ? t("instance.unsaved") : t("instance.switch_aria")}
      value={app.instances.current}
      disabled={app.switching}
      onchange={(event) => void onInstanceChange(event)}
    >
      {#each app.instances.items as item (item.name)}
        <option value={item.name}>{t("app.instance", { name: item.name })}</option>
      {/each}
    </select>
  {:else}
    <span class="instance">
      {t("app.instance", { name: app.bootstrap?.instance.name ?? "—" })}
    </span>
  {/if}

  {#if app.demo}
    <span class="badge-demo">{t("app.demo")}</span>
  {/if}

  <div class="header-search">
    <Icon name="search" size={14} />
    <select
      class="search-scope"
      aria-label={t("header.search_scope")}
      value={scope}
      onchange={(event) => onscopechange(event.currentTarget.value as SearchScope)}
    >
      <option value="all">{t("list.all", { count: counts?.total ?? 0 })}</option>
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

<style>
  .instance-select {
    height: 24px;
    padding: 0 18px 0 6px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background-color: transparent;
    background-position: right 4px center;
    cursor: pointer;
  }

  .instance-select:disabled {
    opacity: 0.6;
    cursor: default;
  }
</style>