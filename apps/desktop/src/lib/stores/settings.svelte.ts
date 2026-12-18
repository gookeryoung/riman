import { getApi } from "../client";
import { i18n } from "../i18n/index.svelte";
import { theme } from "../theme.svelte";
import type { SettingsPatch, SettingsSummary, ThemeName } from "../types";

const DEFAULTS: SettingsSummary = {
  theme: "light",
  locale: "zh",
  mod_type_filter: true,
  show_tags: false,
  show_startup_impact: false,
  color_background_instead_of_text_toggle: true,
  include_mod_notes_in_mod_name_filter: false,
  enable_backup_before_update: true,
  enable_themes: true,
  sorting_algorithm: "Topological",
  use_moddependencies_as_loadTheseBefore: false,
  use_alternative_package_ids_as_satisfying_dependencies: true,
  prefer_versioned_about_tags: true,
  case_insensitive_about_xml_lookup: false,
  check_dependencies_on_sort: true,
  run_args: "",
  launch_via_steam_protocol: false,
  auto_run_todds_before_launch: false,
  backup_saves_on_launch: false,
  auto_backup_retention_count: 10,
  max_backups: 30,
  clear_moves_dlc: false,
  external_steam_metadata_source: "Configured URL",
  external_steam_metadata_file_path: "",
  external_steam_metadata_url:
    "https://github.com/RimSort/Steam-Workshop-Database/archive/refs/heads/main.zip",
  external_steam_metadata_repo: "https://github.com/RimSort/Steam-Workshop-Database",
  external_community_rules_metadata_source: "Configured URL",
  external_community_rules_file_path: "",
  external_community_rules_url:
    "https://github.com/RimSort/Community-Rules-Database/archive/refs/heads/main.zip",
  external_community_rules_repo: "https://github.com/RimSort/Community-Rules-Database",
  external_no_version_warning_metadata_source: "Configured URL",
  external_no_version_warning_file_path: "",
  external_no_version_warning_url:
    "https://github.com/emipa606/NoVersionWarning/archive/refs/heads/main.zip",
  external_no_version_warning_repo_path: "https://github.com/emipa606/NoVersionWarning",
  external_use_this_instead_metadata_source: "Configured URL",
  external_use_this_instead_file_path: "",
  external_use_this_instead_url:
    "https://github.com/emipa606/UseThisInstead/archive/refs/heads/main.zip",
  external_use_this_instead_repo_path: "https://github.com/emipa606/UseThisInstead",
  external_rimworld_versions_metadata_source: "Configured URL",
  external_rimworld_versions_file_path: "",
  external_rimworld_versions_url:
    "https://github.com/bukforks/rimworld-versions/archive/refs/heads/main.zip",
  external_rimworld_versions_repo_path: "https://github.com/bukforks/rimworld-versions",
  steamcmd_auto_clear_depot_cache: true,
  steam_client_integration: false,
  steam_mods_update_check: false,
  steamcmd_path: "",
  download_proxy: "",
  steamcmd_download_url: "",
  steamcmd_validate_downloads: true,
  steamcmd_delete_before_update: false,
  todds_path: "",
  todds_preset: "optimized",
  todds_custom_command: "",
  todds_active_mods_target: true,
  todds_dry_run: false,
  todds_overwrite: false,
  auto_delete_orphaned_dds: false,
};

class SettingsStore {
  data = $state<SettingsSummary>({ ...DEFAULTS });
  readOnly = $state(false);
  readOnlyReason = $state<string | null>(null);

  /** 把 server 的摘要应用到界面；主题与语言立即生效。 */
  apply(next: SettingsSummary): void {
    this.data = { ...this.data, ...next };
    theme.apply(this.data.enable_themes ? this.data.theme : "light");
    i18n.setLocale(this.data.locale);
  }

  async save(patch: SettingsPatch): Promise<void> {
    const next = await getApi().patchSettings(patch);
    this.apply(next);
  }

  /** 主题切换：先本地生效，再写回 server，避免侧栏开关与设置页 / bootstrap 不一致。 */
  async setTheme(next: ThemeName): Promise<void> {
    if (!this.data.enable_themes) return;
    this.apply({ ...this.data, theme: next });
    try {
      this.apply(await getApi().patchSettings({ theme: next }));
    } catch {
      // 只读模式或离线：保留本地切换效果，不打断操作。
    }
  }
}

export const settings = new SettingsStore();