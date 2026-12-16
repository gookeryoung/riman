<script lang="ts">
  import IntegrationsPanel from "../IntegrationsPanel.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { InstancePaths, InstancePathsPatch, SettingsSummary } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  type PathKey = keyof Omit<InstancePaths, "name">;
  const PATH_KEYS: readonly PathKey[] = [
    "game_folder",
    "config_folder",
    "local_folder",
    "workshop_folder",
  ];

  let draft = $state<SettingsSummary>({ ...settings.data });
  let saving = $state(false);

  let savedPaths = $state<InstancePaths | null>(null);
  let pathDraft = $state<Record<PathKey, string>>({
    game_folder: "",
    config_folder: "",
    local_folder: "",
    workshop_folder: "",
  });
  let loadingPaths = $state(true);
  let detecting = $state(false);
  let loadedInstance = $state<string | null>(null);

  // 页头切换实例后，路径表单跟着读新实例的 4 个字段。
  $effect(() => {
    const name = app.bootstrap?.instance.name ?? "";
    if (!name || name === loadedInstance) return;
    loadedInstance = name;
    void loadPaths();
  });

  async function loadPaths(): Promise<void> {
    loadingPaths = true;
    try {
      const current = await getApi().getInstance();
      savedPaths = current;
      pathDraft = {
        game_folder: current.game_folder,
        config_folder: current.config_folder,
        local_folder: current.local_folder,
        workshop_folder: current.workshop_folder,
      };
    } catch (error) {
      toasts.push(errorMessage(error), "error");
    } finally {
      loadingPaths = false;
    }
  }

  /** 只提交真的改过的路径字段；没改动返回 null。 */
  function pathsPatch(): InstancePathsPatch | null {
    if (!savedPaths) return null;
    const patch: InstancePathsPatch = {};
    let changed = false;
    for (const key of PATH_KEYS) {
      const next = pathDraft[key].trim();
      if (next !== savedPaths[key]) {
        patch[key] = next;
        changed = true;
      }
    }
    return changed ? patch : null;
  }

  async function autodetect(): Promise<void> {
    detecting = true;
    try {
      const detected = await getApi().detectInstancePaths();
      let filled = 0;
      const next = { ...pathDraft };
      for (const key of PATH_KEYS) {
        const candidate = detected[key];
        if (candidate && !next[key].trim()) {
          next[key] = candidate;
          filled += 1;
        }
      }
      pathDraft = next;
      toasts.push(
        t(filled > 0 ? "settings.paths.autodetect_done" : "settings.paths.autodetect_none"),
        filled > 0 ? "success" : "info",
      );
    } catch (error) {
      toasts.push(errorMessage(error), "error");
    } finally {
      detecting = false;
    }
  }

  async function save(): Promise<void> {
    saving = true;
    try {
      await settings.save({ ...draft });
      const patch = pathsPatch();
      if (patch) {
        savedPaths = await getApi().patchInstancePaths(patch);
        await app.refreshAll();
        toasts.push(t("settings.paths.saved"), "success");
      } else {
        await app.refreshBootstrap();
        toasts.push(t("settings.saved"), "success");
      }
    } catch (error) {
      toasts.push(errorMessage(error), "error");
    } finally {
      saving = false;
    }
  }
</script>

<div class="page page-scroll">
  <div class="page-header">
    <div class="page-heading">
      <h1 class="page-title">{t("settings.title")}</h1>
    </div>
  </div>

  {#if settings.readOnly}
    <div class="read-only-banner">
      {t("settings.read_only", { reason: settings.readOnlyReason ?? "" })}
    </div>
  {/if}

  <div class="settings-grid">
    <section class="page-card settings-card">
      <h2 class="card-title">{t("settings.section.general")}</h2>

      <div class="field">
        <label for="settings-theme">{t("settings.theme")}</label>
        <select id="settings-theme" bind:value={draft.theme}>
          <option value="light">{t("settings.theme.light")}</option>
          <option value="dark">{t("settings.theme.dark")}</option>
        </select>
      </div>

      <div class="field">
        <label for="settings-language">{t("settings.language")}</label>
        <select id="settings-language" bind:value={draft.locale}>
          <option value="zh">{t("settings.language.zh")}</option>
          <option value="en">{t("settings.language.en")}</option>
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
    </section>

    <section class="page-card settings-card">
      <h2 class="card-title">{t("settings.section.sorting")}</h2>
      <div class="field">
        <label for="settings-algorithm">{t("settings.sorting_algorithm")}</label>
        <select id="settings-algorithm" bind:value={draft.sorting_algorithm}>
          <option value="Topological">Topological</option>
          <option value="Alphabetical">Alphabetical</option>
        </select>
      </div>
      <label class="check-row toggle-row" title={t("settings.sort_hint.use_moddependencies")}>
        <input type="checkbox" bind:checked={draft.use_moddependencies_as_loadTheseBefore} />
        <span>{t("settings.use_moddependencies")}</span>
      </label>
      <p class="field-hint">{t("settings.sort_hint.use_moddependencies")}</p>
      <label
        class="check-row toggle-row"
        title={t("settings.sort_hint.use_alternative_package_ids")}
      >
        <input
          type="checkbox"
          bind:checked={draft.use_alternative_package_ids_as_satisfying_dependencies}
        />
        <span>{t("settings.use_alternative_package_ids")}</span>
      </label>
      <p class="field-hint">{t("settings.sort_hint.use_alternative_package_ids")}</p>
      <label class="check-row toggle-row">
        <input type="checkbox" bind:checked={draft.check_dependencies_on_sort} />
        <span>{t("settings.check_dependencies_on_sort")}</span>
      </label>
      <p class="field-hint">{t("settings.sort_hint.check_dependencies_on_sort")}</p>
      <label class="check-row toggle-row">
        <input type="checkbox" bind:checked={draft.prefer_versioned_about_tags} />
        <span>{t("settings.prefer_versioned_about_tags")}</span>
      </label>
      <p class="field-hint">{t("settings.sort_hint.prefer_versioned_about_tags")}</p>
      <label class="check-row toggle-row">
        <input type="checkbox" bind:checked={draft.case_insensitive_about_xml_lookup} />
        <span>{t("settings.case_insensitive_about_xml_lookup")}</span>
      </label>
      <p class="field-hint">{t("settings.sort_hint.case_insensitive_about_xml_lookup")}</p>
      <label class="check-row toggle-row">
        <input type="checkbox" bind:checked={draft.clear_moves_dlc} />
        <span>{t("settings.clear_moves_dlc")}</span>
      </label>
      <p class="field-hint">{t("settings.clear_moves_dlc_hint")}</p>
    </section>

    <section class="page-card settings-card">
      <h2 class="card-title">{t("settings.section.launch")}</h2>
      <div class="field">
        <label for="settings-run-args">{t("settings.run_args")}</label>
        <input
          id="settings-run-args"
          type="text"
          spellcheck="false"
          autocomplete="off"
          maxlength="4096"
          bind:value={draft.run_args}
          disabled={saving || settings.readOnly}
        />
        <p class="field-hint">{t("settings.run_args_hint")}</p>
      </div>
      <label class="check-row toggle-row">
        <input
          type="checkbox"
          bind:checked={draft.launch_via_steam_protocol}
          disabled={saving || settings.readOnly}
        />
        <span>{t("settings.launch_via_steam_protocol")}</span>
      </label>
      <p class="field-hint">{t("settings.launch_via_steam_protocol_hint")}</p>
      <label class="check-row toggle-row">
        <input
          type="checkbox"
          bind:checked={draft.auto_run_todds_before_launch}
          disabled={saving || settings.readOnly}
        />
        <span>{t("settings.auto_run_todds_before_launch")}</span>
      </label>
      <p class="field-hint">{t("settings.auto_run_todds_before_launch_hint")}</p>
    </section>

    <section class="page-card settings-card">
      <h2 class="card-title">{t("settings.section.backup")}</h2>
      <label class="check-row toggle-row">
        <input
          type="checkbox"
          bind:checked={draft.backup_saves_on_launch}
          disabled={saving || settings.readOnly}
        />
        <span>{t("settings.backup_saves_on_launch")}</span>
      </label>
      <p class="field-hint">{t("settings.backup_saves_on_launch_hint")}</p>
      <div class="field">
        <label for="settings-auto-backup-retention">{t("settings.auto_backup_retention_count")}</label>
        <input
          id="settings-auto-backup-retention"
          type="number"
          min="-1"
          max="999"
          step="1"
          bind:value={draft.auto_backup_retention_count}
          disabled={saving || settings.readOnly}
        />
        <p class="field-hint">{t("settings.auto_backup_retention_count_hint")}</p>
      </div>
      <div class="field">
        <label for="settings-max-backups">{t("settings.max_backups")}</label>
        <input
          id="settings-max-backups"
          type="number"
          min="1"
          max="10"
          step="1"
          bind:value={draft.max_backups}
          disabled={saving || settings.readOnly}
        />
        <p class="field-hint">{t("settings.max_backups_hint")}</p>
      </div>
    </section>

    <section class="page-card settings-card wide">
      <h2 class="card-title">{t("settings.paths")}</h2>
      <p class="field-hint">{t("settings.paths.hint")}</p>
      {#if loadingPaths}
        <p class="field-hint">{t("settings.paths.loading")}</p>
      {:else}
        <div class="settings-paths-grid">
          <div class="field">
            <label for="settings-game-folder">{t("settings.paths.game")}</label>
            <input
              id="settings-game-folder"
              type="text"
              spellcheck="false"
              autocomplete="off"
              bind:value={pathDraft.game_folder}
              disabled={saving || settings.readOnly}
            />
          </div>
          <div class="field">
            <label for="settings-config-folder">{t("settings.paths.config")}</label>
            <input
              id="settings-config-folder"
              type="text"
              spellcheck="false"
              autocomplete="off"
              bind:value={pathDraft.config_folder}
              disabled={saving || settings.readOnly}
            />
          </div>
          <div class="field">
            <label for="settings-local-folder">{t("settings.paths.local")}</label>
            <input
              id="settings-local-folder"
              type="text"
              spellcheck="false"
              autocomplete="off"
              bind:value={pathDraft.local_folder}
              disabled={saving || settings.readOnly}
            />
          </div>
          <div class="field">
            <label for="settings-workshop-folder">{t("settings.paths.workshop")}</label>
            <input
              id="settings-workshop-folder"
              type="text"
              spellcheck="false"
              autocomplete="off"
              bind:value={pathDraft.workshop_folder}
              disabled={saving || settings.readOnly}
            />
          </div>
        </div>
        <div class="paths-actions">
          <button
            class="btn"
            onclick={() => void autodetect()}
            disabled={saving || detecting || settings.readOnly}
          >
            {t("settings.paths.autodetect")}
          </button>
        </div>
      {/if}
    </section>

    <IntegrationsPanel />
  </div>

  <div class="settings-actions">
    <button class="btn primary" onclick={() => void save()} disabled={saving || settings.readOnly}>
      <Icon name="check" size={15} />
      {t("settings.save")}
    </button>
  </div>
</div>

<style>
  .settings-card .field input[type="number"] {
    max-width: 160px;
  }
</style>