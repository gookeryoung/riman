<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import Icon from "$lib/ui/Icon.svelte";

  interface Props {
    onrefresh: () => void;
    onclear: () => void;
    onrestore: () => void;
    onsort: () => void;
    onsave: () => void;
    onsettings: () => void;
  }

  let { onrefresh, onclear, onrestore, onsort, onsave, onsettings }: Props = $props();

  const busy = $derived(tasks.running.length > 0);
  const readOnly = $derived(settings.readOnly);
</script>

<div class="action-bar">
  <button class="btn" onclick={onrefresh} title={t("shortcut.refresh")} aria-label={t("action.refresh")}>
    <Icon name="refresh" size={15} />
    <span class="label">{t("action.refresh")}</span>
  </button>
  <button class="btn danger" onclick={onclear} disabled={readOnly} aria-label={t("action.clear")}>
    <Icon name="close" size={15} />
    <span class="label">{t("action.clear")}</span>
  </button>
  <button class="btn" onclick={onrestore} disabled={readOnly} aria-label={t("action.restore")}>
    <Icon name="chevron-left" size={15} />
    <span class="label">{t("action.restore")}</span>
  </button>

  <div class="spacer"></div>

  <button class="btn primary" onclick={onsort} disabled={readOnly || busy} aria-label={t("action.sort")}>
    <Icon name="sort" size={15} class={busy ? "spin" : ""} />
    <span class="label">{t("action.sort")}</span>
  </button>
  <button
    class="btn primary"
    onclick={onsave}
    disabled={readOnly || busy}
    title={`${t("action.save")} · ${t("shortcut.save")}`}
    aria-label={t("action.save")}
  >
    <Icon name="check" size={15} />
    <span class="label">{t("action.save")}</span>
  </button>
  <button class="icon-btn" title={t("action.settings")} aria-label={t("action.settings")} onclick={onsettings}>
    <Icon name="settings" size={16} />
  </button>
</div>