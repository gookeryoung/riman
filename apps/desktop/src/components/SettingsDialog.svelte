<script lang="ts">
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { SettingsSummary } from "$lib/types";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  let draft = $state<SettingsSummary>({ ...settings.data });
  let saving = $state(false);

  async function save(): Promise<void> {
    saving = true;
    try {
      await settings.save({ ...draft });
      toasts.push(t("settings.saved"), "success");
      onclose();
    } catch (error) {
      toasts.push(errorMessage(error), "error");
    } finally {
      saving = false;
    }
  }
</script>

{#snippet footer()}
  <button class="btn" onclick={onclose} disabled={saving}>{t("action.cancel")}</button>
  <button class="btn primary" onclick={() => void save()} disabled={saving || settings.readOnly}>
    {t("settings.save")}
  </button>
{/snippet}

<Modal title={t("settings.title")} {onclose} footer={footer}>
  {#if settings.readOnly}
    <div class="read-only-banner">
      {t("settings.read_only", { reason: settings.readOnlyReason ?? "" })}
    </div>
  {/if}

  <div class="field">
    <label for="settings-theme">{t("settings.theme")}</label>
    <select id="settings-theme" bind:value={draft.theme}>
      <option value="dark">{t("settings.theme.dark")}</option>
      <option value="light">{t("settings.theme.light")}</option>
    </select>
  </div>

  <div class="field">
    <label for="settings-language">{t("settings.language")}</label>
    <select id="settings-language" bind:value={draft.locale}>
      <option value="zh">{t("settings.language.zh")}</option>
      <option value="en">{t("settings.language.en")}</option>
    </select>
  </div>

  <div class="field">
    <label for="settings-algorithm">{t("settings.sorting_algorithm")}</label>
    <select id="settings-algorithm" bind:value={draft.sorting_algorithm}>
      <option value="Topological">Topological</option>
      <option value="Alphabetical">Alphabetical</option>
    </select>
  </div>

  <label class="check-row toggle-row">
    <input type="checkbox" bind:checked={draft.mod_type_filter} />
    <span>{t("settings.mod_type_filter")}</span>
  </label>
  <label class="check-row toggle-row">
    <input type="checkbox" bind:checked={draft.show_tags} />
    <span>{t("settings.show_tags")}</span>
  </label>
  <label class="check-row toggle-row">
    <input type="checkbox" bind:checked={draft.show_startup_impact} />
    <span>{t("settings.startup_impact")}</span>
  </label>
</Modal>