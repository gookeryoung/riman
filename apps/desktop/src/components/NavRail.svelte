<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { theme } from "$lib/theme.svelte";
  import type { PageId } from "$lib/types";
  import Icon, { type IconName } from "$lib/ui/Icon.svelte";

  interface Props {
    page: PageId;
    onselect: (page: PageId) => void;
  }

  let { page, onselect }: Props = $props();

  const items: readonly { id: PageId; label: string; icon: IconName }[] = [
    { id: "mods", label: "nav.mods", icon: "layers" },
    { id: "rules", label: "nav.rules", icon: "wrench" },
    { id: "databases", label: "nav.databases", icon: "database" },
    { id: "log", label: "nav.log", icon: "file-text" },
  ];

  const themeHint = $derived(
    theme.current === "dark" ? t("nav.theme_to_light") : t("nav.theme_to_dark"),
  );

  function toggleTheme(): void {
    const next = theme.current === "dark" ? "light" : "dark";
    void settings.setTheme(next);
  }
</script>

<nav class="nav-rail" aria-label={t("nav.title")}>
  <div class="rail-nav">
    {#each items as item (item.id)}
      <button
        class="rail-item"
        class:active={page === item.id}
        aria-current={page === item.id ? "page" : undefined}
        title={t(item.label)}
        onclick={() => onselect(item.id)}
      >
        <Icon name={item.icon} size={18} />
        <span class="rail-label">{t(item.label)}</span>
      </button>
    {/each}
  </div>

  <div class="rail-foot">
    <button
      class="rail-item"
      title={settings.data.enable_themes ? themeHint : t("settings.enable_themes_hint")}
      aria-label={themeHint}
      disabled={!settings.data.enable_themes}
      onclick={toggleTheme}
    >
      <Icon name={theme.current === "dark" ? "sun" : "moon"} size={17} />
      <span class="rail-label">
        {theme.current === "dark" ? t("settings.theme.dark") : t("settings.theme.light")}
      </span>
    </button>
    <button
      class="rail-item"
      class:active={page === "settings"}
      aria-current={page === "settings" ? "page" : undefined}
      title={t("nav.settings")}
      onclick={() => onselect("settings")}
    >
      <Icon name="settings" size={18} />
      <span class="rail-label">{t("nav.settings")}</span>
    </button>
  </div>
</nav>