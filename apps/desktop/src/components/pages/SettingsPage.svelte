<script lang="ts">
  import IntegrationsPanel from "../IntegrationsPanel.svelte";
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { status } from "$lib/stores/status.svelte";
  import { INSTANCE_PATH_KEYS, mergeDetectedPaths, type PathKey } from "$lib/paths";
  import type { InstancePaths, InstancePathsPatch, SettingsSummary } from "$lib/types";
  import Icon, { type IconName } from "$lib/ui/Icon.svelte";

  type SectionId = "general" | "sorting" | "launch" | "backup" | "paths" | "integrations" | "sources";

  interface SectionDef {
    id: SectionId;
    icon: IconName;
    labelKey: string;
    hintKey: string;
    /** 面板标题下的说明。 */
    descKey: string;
  }

  const GENERAL_SECTION: SectionDef = {
    id: "general",
    icon: "sun",
    labelKey: "settings.section.general",
    hintKey: "settings.rail_hint.general",
    descKey: "settings.desc.general",
  };

  const SECTIONS: readonly SectionDef[] = [
    GENERAL_SECTION,
    {
      id: "sorting",
      icon: "sort",
      labelKey: "settings.section.sorting",
      hintKey: "settings.rail_hint.sorting",
      descKey: "settings.desc.sorting",
    },
    {
      id: "launch",
      icon: "play",
      labelKey: "settings.section.launch",
      hintKey: "settings.rail_hint.launch",
      descKey: "settings.desc.launch",
    },
    {
      id: "backup",
      icon: "archive",
      labelKey: "settings.section.backup",
      hintKey: "settings.rail_hint.backup",
      descKey: "settings.desc.backup",
    },
    {
      id: "paths",
      icon: "folder",
      labelKey: "settings.paths",
      hintKey: "settings.rail_hint.paths",
      descKey: "settings.paths.hint",
    },
    {
      id: "integrations",
      icon: "wrench",
      labelKey: "settings.section.integrations",
      hintKey: "settings.rail_hint.integrations",
      descKey: "integrations.hint",
    },
    {
      id: "sources",
      icon: "database",
      labelKey: "settings.section.sources",
      hintKey: "settings.rail_hint.sources",
      descKey: "settings.desc.sources",
    },
  ];

  const SECTION_STORAGE_KEY = "rimsort.settings.section";

  function restoreSection(): SectionId {
    try {
      const stored = localStorage.getItem(SECTION_STORAGE_KEY);
      if (stored && SECTIONS.some((item) => item.id === stored)) return stored as SectionId;
    } catch {
      // 隐私模式 / 配额满：回落到默认分组。
    }
    return "general";
  }

  const PATH_KEYS = INSTANCE_PATH_KEYS;

  let section = $state<SectionId>(restoreSection());
  let bodyEl = $state<HTMLDivElement | null>(null);
  const currentSection = $derived(SECTIONS.find((item) => item.id === section) ?? GENERAL_SECTION);

  function selectSection(next: SectionId): void {
    if (next === section) return;
    section = next;
    try {
      localStorage.setItem(SECTION_STORAGE_KEY, next);
    } catch {
      // 忽略本地偏好写入失败。
    }
    bodyEl?.scrollTo({ top: 0 });
  }

  let draft = $state<SettingsSummary>({ ...settings.data });
  let saving = $state(false);

  type StringSettingKey = {
    [K in keyof SettingsSummary]: SettingsSummary[K] extends string ? K : never;
  }[keyof SettingsSummary];

  interface MetadataSourceDef {
    id: string;
    labelKey: string;
    sourceKey: StringSettingKey;
    fileKey: StringSettingKey;
    urlKey: StringSettingKey;
    repoKey: StringSettingKey;
  }

  const SOURCE_OPTIONS = [
    { value: "Configured URL", labelKey: "settings.sources.option.url" },
    { value: "Configured git repository", labelKey: "settings.sources.option.git" },
    { value: "Configured file path", labelKey: "settings.sources.option.file" },
    { value: "Disabled", labelKey: "settings.sources.option.disabled" },
  ] as const;

  const METADATA_SOURCES: readonly MetadataSourceDef[] = [
    {
      id: "steam",
      labelKey: "settings.sources.steam",
      sourceKey: "external_steam_metadata_source",
      fileKey: "external_steam_metadata_file_path",
      urlKey: "external_steam_metadata_url",
      repoKey: "external_steam_metadata_repo",
    },
    {
      id: "community_rules",
      labelKey: "settings.sources.community_rules",
      sourceKey: "external_community_rules_metadata_source",
      fileKey: "external_community_rules_metadata_file_path",
      urlKey: "external_community_rules_metadata_url",
      repoKey: "external_community_rules_metadata_repo",
    },
    {
      id: "no_version_warning",
      labelKey: "settings.sources.no_version_warning",
      sourceKey: "external_no_version_warning_metadata_source",
      fileKey: "external_no_version_warning_file_path",
      urlKey: "external_no_version_warning_url",
      repoKey: "external_no_version_warning_repo_path",
    },
    {
      id: "use_this_instead",
      labelKey: "settings.sources.use_this_instead",
      sourceKey: "external_use_this_instead_metadata_source",
      fileKey: "external_use_this_instead_file_path",
      urlKey: "external_use_this_instead_url",
      repoKey: "external_use_this_instead_repo_path",
    },
    {
      id: "rimworld_versions",
      labelKey: "settings.sources.rimworld_versions",
      sourceKey: "external_rimworld_versions_metadata_source",
      fileKey: "external_rimworld_versions_file_path",
      urlKey: "external_rimworld_versions_url",
      repoKey: "external_rimworld_versions_repo_path",
    },
  ];

  function getString(key: StringSettingKey): string {
    return draft[key];
  }

  function setString(key: StringSettingKey, value: string): void {
    (draft as unknown as Record<string, unknown>)[key] = value;
  }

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
      status.set(t("status.failed", { message: errorMessage(error) }), "error");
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
      const merged = mergeDetectedPaths(pathDraft, detected);
      if (merged.found === 0) {
        status.set(t("settings.paths.autodetect_none"), "error");
        return;
      }
      pathDraft = merged.paths;
      if (merged.changed > 0) {
        status.set(t("settings.paths.autodetect_done"), "success");
      } else {
        status.set(t("settings.paths.autodetect_same"), "success");
      }
    } catch (error) {
      status.set(t("status.failed", { message: errorMessage(error) }), "error");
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
        status.set(t("settings.paths.saved"), "success");
      } else {
        await app.refreshBootstrap();
        status.set(t("settings.saved"), "success");
      }
    } catch (error) {
      status.set(t("status.failed", { message: errorMessage(error) }), "error");
    } finally {
      saving = false;
    }
  }
</script>

<div class="page">
  <div class="page-header">
    <div class="page-heading">
      <h1 class="page-title">{t("settings.title")}</h1>
      <p class="page-sub">{t("settings.subtitle")}</p>
    </div>
  </div>

  {#if settings.readOnly}
    <div class="read-only-banner">
      {t("settings.read_only", { reason: settings.readOnlyReason ?? "" })}
    </div>
  {/if}

  <div class="settings-layout">
    <aside class="settings-rail" aria-label={t("settings.rail_aria")}>
      <div class="settings-rail-list">
        {#each SECTIONS as item (item.id)}
          <button
            class="settings-rail-item"
            class:active={section === item.id}
            aria-current={section === item.id ? "page" : undefined}
            title={t(item.hintKey)}
            onclick={() => selectSection(item.id)}
          >
            <span class="settings-rail-icon"><Icon name={item.icon} size={15} /></span>
            <span class="settings-rail-copy">
              <strong>{t(item.labelKey)}</strong>
              <small>{t(item.hintKey)}</small>
            </span>
          </button>
        {/each}
      </div>
    </aside>

    <div class="settings-body" bind:this={bodyEl}>
      <header class="settings-pane-head">
        <div class="settings-pane-title">
          <h2>
            <span class="settings-pane-glyph"><Icon name={currentSection.icon} size={15} /></span>
            {t(currentSection.labelKey)}
          </h2>
          <p>{t(currentSection.descKey)}</p>
        </div>
      </header>

      {#if section === "integrations"}
        <IntegrationsPanel />
      {:else}
        <div class="settings-cards">
          {#if section === "general"}
            <section class="settings-card">
              <h3 class="settings-card-title">{t("settings.card.appearance")}</h3>
              <div class="settings-row">
                <span class="settings-label" id="settings-theme-label">
                  {t("settings.theme")}
                </span>
                <div
                  class="settings-segmented"
                  role="group"
                  aria-labelledby="settings-theme-label"
                >
                  <button
                    type="button"
                    class:active={draft.theme === "light"}
                    disabled={saving || settings.readOnly}
                    onclick={() => (draft.theme = "light")}
                  >
                    {t("settings.theme.light")}
                  </button>
                  <button
                    type="button"
                    class:active={draft.theme === "dark"}
                    disabled={saving || settings.readOnly}
                    onclick={() => (draft.theme = "dark")}
                  >
                    {t("settings.theme.dark")}
                  </button>
                </div>
              </div>

              <div class="settings-row">
                <span class="settings-label" id="settings-language-label">
                  {t("settings.language")}
                </span>
                <div
                  class="settings-segmented"
                  role="group"
                  aria-labelledby="settings-language-label"
                >
                  <button
                    type="button"
                    class:active={draft.locale === "zh"}
                    disabled={saving || settings.readOnly}
                    onclick={() => (draft.locale = "zh")}
                  >
                    {t("settings.language.zh")}
                  </button>
                  <button
                    type="button"
                    class:active={draft.locale === "en"}
                    disabled={saving || settings.readOnly}
                    onclick={() => (draft.locale = "en")}
                  >
                    {t("settings.language.en")}
                  </button>
                </div>
              </div>
            </section>

            <section class="settings-card">
              <h3 class="settings-card-title">{t("settings.card.list_display")}</h3>
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">{t("settings.mod_type_filter")}</span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.mod_type_filter}
                  disabled={saving || settings.readOnly}
                />
              </label>
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">{t("settings.show_tags")}</span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.show_tags}
                  disabled={saving || settings.readOnly}
                />
              </label>
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">{t("settings.startup_impact")}</span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.show_startup_impact}
                  disabled={saving || settings.readOnly}
                />
              </label>
            </section>
          {:else if section === "sorting"}
            <section class="settings-card">
              <h3 class="settings-card-title">{t("settings.card.sorting")}</h3>
              <div class="settings-row">
                <span class="settings-label" id="settings-algorithm-label">
                  {t("settings.sorting_algorithm")}
                </span>
                <div
                  class="settings-segmented"
                  role="group"
                  aria-labelledby="settings-algorithm-label"
                >
                  <button
                    type="button"
                    class:active={draft.sorting_algorithm === "Topological"}
                    disabled={saving || settings.readOnly}
                    onclick={() => (draft.sorting_algorithm = "Topological")}
                  >
                    {t("settings.algorithm.topological")}
                  </button>
                  <button
                    type="button"
                    class:active={draft.sorting_algorithm === "Alphabetical"}
                    disabled={saving || settings.readOnly}
                    onclick={() => (draft.sorting_algorithm = "Alphabetical")}
                  >
                    {t("settings.algorithm.alphabetical")}
                  </button>
                </div>
              </div>
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">{t("settings.use_moddependencies")}</span>
                  <span class="settings-hint">{t("settings.sort_hint.use_moddependencies")}</span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.use_moddependencies_as_loadTheseBefore}
                  disabled={saving || settings.readOnly}
                />
              </label>
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">{t("settings.use_alternative_package_ids")}</span>
                  <span class="settings-hint">
                    {t("settings.sort_hint.use_alternative_package_ids")}
                  </span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.use_alternative_package_ids_as_satisfying_dependencies}
                  disabled={saving || settings.readOnly}
                />
              </label>
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">{t("settings.check_dependencies_on_sort")}</span>
                  <span class="settings-hint">
                    {t("settings.sort_hint.check_dependencies_on_sort")}
                  </span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.check_dependencies_on_sort}
                  disabled={saving || settings.readOnly}
                />
              </label>
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">{t("settings.prefer_versioned_about_tags")}</span>
                  <span class="settings-hint">
                    {t("settings.sort_hint.prefer_versioned_about_tags")}
                  </span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.prefer_versioned_about_tags}
                  disabled={saving || settings.readOnly}
                />
              </label>
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">
                    {t("settings.case_insensitive_about_xml_lookup")}
                  </span>
                  <span class="settings-hint">
                    {t("settings.sort_hint.case_insensitive_about_xml_lookup")}
                  </span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.case_insensitive_about_xml_lookup}
                  disabled={saving || settings.readOnly}
                />
              </label>
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">{t("settings.clear_moves_dlc")}</span>
                  <span class="settings-hint">{t("settings.clear_moves_dlc_hint")}</span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.clear_moves_dlc}
                  disabled={saving || settings.readOnly}
                />
              </label>
            </section>
          {:else if section === "launch"}
            <section class="settings-card">
              <h3 class="settings-card-title">{t("settings.card.launch")}</h3>
              <div class="settings-row settings-row-input">
                <div class="settings-row-copy">
                  <label class="settings-label" for="settings-run-args">
                    {t("settings.run_args")}
                  </label>
                  <p class="settings-hint">{t("settings.run_args_hint")}</p>
                </div>
                <input
                  id="settings-run-args"
                  class="settings-input"
                  type="text"
                  spellcheck="false"
                  autocomplete="off"
                  maxlength="4096"
                  bind:value={draft.run_args}
                  disabled={saving || settings.readOnly}
                />
              </div>
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">{t("settings.steam_client_integration")}</span>
                  <span class="settings-hint">
                    {t("settings.steam_client_integration_hint")}
                  </span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.steam_client_integration}
                  disabled={saving || settings.readOnly}
                />
              </label>
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">{t("settings.launch_via_steam_protocol")}</span>
                  <span class="settings-hint">
                    {t("settings.launch_via_steam_protocol_hint")}
                  </span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.launch_via_steam_protocol}
                  disabled={saving || settings.readOnly}
                />
              </label>
              {#if draft.launch_via_steam_protocol && !draft.steam_client_integration}
                <p class="settings-hint settings-warning" role="alert">
                  {t("settings.launch_protocol_requires_integration")}
                </p>
              {/if}
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">{t("settings.auto_run_todds_before_launch")}</span>
                  <span class="settings-hint">
                    {t("settings.auto_run_todds_before_launch_hint")}
                  </span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.auto_run_todds_before_launch}
                  disabled={saving || settings.readOnly}
                />
              </label>
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">{t("settings.steamcmd_auto_clear_depot_cache")}</span>
                  <span class="settings-hint">
                    {t("settings.steamcmd_auto_clear_depot_cache_hint")}
                  </span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.steamcmd_auto_clear_depot_cache}
                  disabled={saving || settings.readOnly}
                />
              </label>
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">{t("settings.steam_mods_update_check")}</span>
                  <span class="settings-hint">
                    {t("settings.steam_mods_update_check_hint")}
                  </span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.steam_mods_update_check}
                  disabled={saving || settings.readOnly}
                />
              </label>
            </section>
          {:else if section === "backup"}
            <section class="settings-card">
              <h3 class="settings-card-title">{t("settings.card.backup")}</h3>
              <label class="settings-row settings-row-toggle">
                <span class="settings-row-copy">
                  <span class="settings-label">{t("settings.backup_saves_on_launch")}</span>
                  <span class="settings-hint">{t("settings.backup_saves_on_launch_hint")}</span>
                </span>
                <input
                  class="settings-switch"
                  type="checkbox"
                  bind:checked={draft.backup_saves_on_launch}
                  disabled={saving || settings.readOnly}
                />
              </label>
              <div class="settings-row">
                <div class="settings-row-copy">
                  <label class="settings-label" for="settings-auto-backup-retention">
                    {t("settings.auto_backup_retention_count")}
                  </label>
                  <p class="settings-hint">
                    {t("settings.auto_backup_retention_count_hint")}
                  </p>
                </div>
                <input
                  id="settings-auto-backup-retention"
                  class="settings-input settings-input-number"
                  type="number"
                  min="-1"
                  max="999"
                  step="1"
                  bind:value={draft.auto_backup_retention_count}
                  disabled={saving || settings.readOnly}
                />
              </div>
              <div class="settings-row">
                <div class="settings-row-copy">
                  <label class="settings-label" for="settings-max-backups">
                    {t("settings.max_backups")}
                  </label>
                  <p class="settings-hint">{t("settings.max_backups_hint")}</p>
                </div>
                <input
                  id="settings-max-backups"
                  class="settings-input settings-input-number"
                  type="number"
                  min="1"
                  max="10"
                  step="1"
                  bind:value={draft.max_backups}
                  disabled={saving || settings.readOnly}
                />
              </div>
            </section>
          {:else if section === "paths"}
            <section class="settings-card">
              <div class="settings-card-head">
                <h3 class="settings-card-title">{t("settings.card.paths")}</h3>
                <button
                  type="button"
                  class="btn sm"
                  onclick={() => void autodetect()}
                  disabled={loadingPaths || saving || detecting || settings.readOnly}
                >
                  <Icon name="refresh" size={13} />
                  {t("settings.paths.autodetect")}
                </button>
              </div>
              {#if loadingPaths}
                <p class="settings-card-note">{t("settings.paths.loading")}</p>
              {:else}
                <div class="settings-row settings-row-stack">
                  <label class="settings-label" for="settings-game-folder">
                    {t("settings.paths.game")}
                  </label>
                  <input
                    id="settings-game-folder"
                    class="settings-input"
                    type="text"
                    spellcheck="false"
                    autocomplete="off"
                    bind:value={pathDraft.game_folder}
                    disabled={saving || settings.readOnly}
                  />
                </div>
                <div class="settings-row settings-row-stack">
                  <label class="settings-label" for="settings-config-folder">
                    {t("settings.paths.config")}
                  </label>
                  <input
                    id="settings-config-folder"
                    class="settings-input"
                    type="text"
                    spellcheck="false"
                    autocomplete="off"
                    bind:value={pathDraft.config_folder}
                    disabled={saving || settings.readOnly}
                  />
                </div>
                <div class="settings-row settings-row-stack">
                  <label class="settings-label" for="settings-local-folder">
                    {t("settings.paths.local")}
                  </label>
                  <input
                    id="settings-local-folder"
                    class="settings-input"
                    type="text"
                    spellcheck="false"
                    autocomplete="off"
                    bind:value={pathDraft.local_folder}
                    disabled={saving || settings.readOnly}
                  />
                </div>
                <div class="settings-row settings-row-stack">
                  <label class="settings-label" for="settings-workshop-folder">
                    {t("settings.paths.workshop")}
                  </label>
                  <input
                    id="settings-workshop-folder"
                    class="settings-input"
                    type="text"
                    spellcheck="false"
                    autocomplete="off"
                    bind:value={pathDraft.workshop_folder}
                    disabled={saving || settings.readOnly}
                  />
                </div>
              {/if}
            </section>
          {:else if section === "sources"}
            {#each METADATA_SOURCES as card (card.id)}
              {@const sourceValue = getString(card.sourceKey)}
              <section class="settings-card">
                <h3 class="settings-card-title">{t(card.labelKey)}</h3>
                <div class="settings-row">
                  <label class="settings-label" for={`settings-source-${card.id}`}>
                    {t("settings.sources.source")}
                  </label>
                  <select
                    id={`settings-source-${card.id}`}
                    class="settings-input"
                    value={sourceValue}
                    disabled={saving || settings.readOnly}
                    onchange={(event) => setString(card.sourceKey, event.currentTarget.value)}
                  >
                    {#each SOURCE_OPTIONS as option (option.value)}
                      <option value={option.value}>{t(option.labelKey)}</option>
                    {/each}
                  </select>
                </div>
                {#if sourceValue === "Configured URL"}
                  <div class="settings-row settings-row-stack">
                    <label class="settings-label" for={`settings-url-${card.id}`}>
                      {t("settings.sources.url")}
                    </label>
                    <input
                      id={`settings-url-${card.id}`}
                      class="settings-input"
                      type="text"
                      spellcheck="false"
                      autocomplete="off"
                      maxlength="2048"
                      value={getString(card.urlKey)}
                      disabled={saving || settings.readOnly}
                      oninput={(event) => setString(card.urlKey, event.currentTarget.value)}
                    />
                  </div>
                {:else if sourceValue === "Configured git repository"}
                  <div class="settings-row settings-row-stack">
                    <label class="settings-label" for={`settings-repo-${card.id}`}>
                      {t("settings.sources.repo")}
                    </label>
                    <input
                      id={`settings-repo-${card.id}`}
                      class="settings-input"
                      type="text"
                      spellcheck="false"
                      autocomplete="off"
                      maxlength="2048"
                      value={getString(card.repoKey)}
                      disabled={saving || settings.readOnly}
                      oninput={(event) => setString(card.repoKey, event.currentTarget.value)}
                    />
                  </div>
                {:else if sourceValue === "Configured file path"}
                  <div class="settings-row settings-row-stack">
                    <label class="settings-label" for={`settings-file-${card.id}`}>
                      {t("settings.sources.file_path")}
                    </label>
                    <input
                      id={`settings-file-${card.id}`}
                      class="settings-input"
                      type="text"
                      spellcheck="false"
                      autocomplete="off"
                      maxlength="2048"
                      value={getString(card.fileKey)}
                      disabled={saving || settings.readOnly}
                      oninput={(event) => setString(card.fileKey, event.currentTarget.value)}
                    />
                  </div>
                {:else}
                  <p class="settings-card-note">{t("settings.sources.disabled")}</p>
                {/if}
              </section>
            {/each}
          {/if}
        </div>

        <div class="settings-actions">
          <button
            type="button"
            class="btn primary"
            onclick={() => void save()}
            disabled={saving || settings.readOnly}
          >
            <Icon name="check" size={15} />
            {t("settings.save")}
          </button>
        </div>
      {/if}
    </div>
  </div>
</div>