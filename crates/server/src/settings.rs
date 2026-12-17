//! `/api/settings` 与 `/api/bootstrap` 的设置摘要：把 `settings.json`（与 Python 版
//! 逐字同名的字段）和 `ui-prefs.json`（Rust 独有的界面偏好）投影成前端契约
//! `SettingsSummary`（`apps/desktop/src/lib/types.ts`）。
//!
//! 字段映射：
//!
//! | 前端字段 | 落盘位置 | 说明 |
//! |---|---|---|
//! | `theme` | `ui-prefs.json` 的 `theme` | `dark` / `light`；Python 版没有对应字段 |
//! | `show_tags` | `ui-prefs.json` 的 `show_tags` | 列表行尾是否显示用户标签 |
//! | `locale` | `settings.json` 的 `language` | `zh` ↔ `zh_CN`，`en` ↔ `en_US`；其他语言读作 `en` |
//! | `mod_type_filter` | `settings.json` 的 `mod_type_filter` | 同名 |
//! | `show_startup_impact` | `settings.json` 的 `mod_list_startup_impact` | 前端叫 `show_*` |
//! | `sorting_algorithm` | `settings.json` 的 `sorting_algorithm` | `Topological` / `Alphabetical` |
//! | 5 个排序 / 扫描开关 | `settings.json` 同名键 | P0（ADR 0012 D6）：`use_moddependencies_as_loadTheseBefore`、`use_alternative_package_ids_as_satisfying_dependencies`、`prefer_versioned_about_tags`、`case_insensitive_about_xml_lookup`、`check_dependencies_on_sort` |
//! | `run_args` | 当前实例的 `instances.<name>.run_args` | P1：直启 / 协议启动透传参数 |
//! | `launch_via_steam_protocol` | 当前实例的 `instances.<name>.launch_via_steam_protocol` | P1：true 走 `steam://`，false 直启 |
//! | `auto_run_todds_before_launch` / `backup_saves_on_launch` / `auto_backup_retention_count` | `settings.json` 同名键 | P1：启动前 TODDS 与存档备份 |
//! | `max_backups` / `clear_moves_dlc` | `settings.json` 同名键 | P1：排序写回备份上限与清除语义 |
//! | 20 个 `external_*` 字段 | `settings.json` 同名键 | P2（ADR 0016 D7）：五个库的来源 / 路径 / URL / 仓库 |
//! | `steamcmd_auto_clear_depot_cache` / `steam_client_integration` | 当前实例的同名字段 | P4（ADR 0018 D2 / D4）：删 SteamCMD 模组时清残留、启动就绪 |
//! | `steam_mods_update_check` | `settings.json` 同名键 | P4（ADR 0018 D7）：刷新列表后自动检查 Workshop 更新 |
//! | `steamcmd_path` / `download_proxy` / `steamcmd_download_url` / `steamcmd_validate_downloads` / `steamcmd_delete_before_update` | `settings.json` 同名键 | ADR 0024：SteamCMD 外部集成（路径 / 代理与镜像 / 下载参数） |
//! | `todds_path` / `todds_preset` / `todds_custom_command` / `todds_active_mods_target` / `todds_dry_run` / `todds_overwrite` / `auto_delete_orphaned_dds` | `settings.json` 同名键 | ADR 0024：TODDS 外部集成（路径 / 预设与参数） |
//! | （只写）`steam_apikey` | `settings.json` 同名键 | ADR 0024：Steam WebAPI key；PATCH 接收，摘要与响应不回显（H12） |

use std::collections::BTreeMap;

use rimsort_core::Paths;
use rimsort_core::settings::{Settings, UiPrefs, UiPrefsStore, UiTheme};
use serde::Serialize;
use serde_json::Value;

use crate::error::ApiError;

/// 前端 `SettingsSummary`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SettingsSummary {
    pub theme: UiTheme,
    /// `en` / `zh`。
    pub locale: &'static str,
    pub mod_type_filter: bool,
    pub show_tags: bool,
    pub show_startup_impact: bool,
    /// ADR 0030 P1：界面显示与搜索行为接线字段（均为 settings.json 已有键）。
    pub color_background_instead_of_text_toggle: bool,
    pub include_mod_notes_in_mod_name_filter: bool,
    /// D6 存档对比开关：内部读取，不进入 `SettingsSummary` 的对外 4 字段白名单。
    #[serde(skip)]
    pub show_save_comparison_indicators: bool,
    pub enable_backup_before_update: bool,
    pub enable_themes: bool,
    pub sorting_algorithm: String,
    /// 以下 5 个开关与 `settings.json` 同名（ADR 0012 D6 / P0）。
    #[allow(non_snake_case)]
    pub use_moddependencies_as_loadTheseBefore: bool,
    pub use_alternative_package_ids_as_satisfying_dependencies: bool,
    pub prefer_versioned_about_tags: bool,
    pub case_insensitive_about_xml_lookup: bool,
    pub check_dependencies_on_sort: bool,
    /// 以下 7 个字段为 P1（ADR 0012 D7）：启动、备份与清除语义。
    pub run_args: String,
    pub launch_via_steam_protocol: bool,
    pub auto_run_todds_before_launch: bool,
    pub backup_saves_on_launch: bool,
    pub auto_backup_retention_count: i64,
    pub max_backups: i64,
    pub clear_moves_dlc: bool,
    /// 以下 20 个字段为 P2（ADR 0016 D7）：五个外部库的元数据来源。
    pub external_steam_metadata_source: String,
    pub external_steam_metadata_file_path: String,
    pub external_steam_metadata_repo: String,
    pub external_steam_metadata_url: String,
    pub external_community_rules_metadata_source: String,
    pub external_community_rules_file_path: String,
    pub external_community_rules_repo: String,
    pub external_community_rules_url: String,
    pub external_no_version_warning_metadata_source: String,
    pub external_no_version_warning_file_path: String,
    pub external_no_version_warning_repo_path: String,
    pub external_no_version_warning_url: String,
    pub external_use_this_instead_metadata_source: String,
    pub external_use_this_instead_file_path: String,
    pub external_use_this_instead_repo_path: String,
    pub external_use_this_instead_url: String,
    pub external_rimworld_versions_metadata_source: String,
    pub external_rimworld_versions_file_path: String,
    pub external_rimworld_versions_repo_path: String,
    pub external_rimworld_versions_url: String,
    /// 以下 3 个字段为 P4（ADR 0018）：Steam 收尾。
    pub steamcmd_auto_clear_depot_cache: bool,
    pub steam_client_integration: bool,
    pub steam_mods_update_check: bool,
    /// 以下 3 个字段为 ADR 0024：SteamCMD 外部集成（全局设置）。
    pub steamcmd_path: String,
    /// 显式下载代理（`http://` / `https://`）；空串跟随系统 / 环境变量（ADR 0024 P1）。
    pub download_proxy: String,
    /// SteamCMD 压缩包镜像地址；空串使用平台官方地址（ADR 0024 P1）。
    pub steamcmd_download_url: String,
    pub steamcmd_validate_downloads: bool,
    pub steamcmd_delete_before_update: bool,
    /// 以下 7 个字段为 ADR 0024：TODDS 外部集成（全局设置）。
    pub todds_path: String,
    pub todds_preset: String,
    pub todds_custom_command: String,
    pub todds_active_mods_target: bool,
    pub todds_dry_run: bool,
    pub todds_overwrite: bool,
    pub auto_delete_orphaned_dds: bool,
}

/// `SettingsSummary` / `settings.json` 同名的 20 个外部元数据来源字段。
pub const EXTERNAL_SETTING_KEYS: [&str; 20] = [
    "external_steam_metadata_source",
    "external_steam_metadata_file_path",
    "external_steam_metadata_repo",
    "external_steam_metadata_url",
    "external_community_rules_metadata_source",
    "external_community_rules_file_path",
    "external_community_rules_repo",
    "external_community_rules_url",
    "external_no_version_warning_metadata_source",
    "external_no_version_warning_file_path",
    "external_no_version_warning_repo_path",
    "external_no_version_warning_url",
    "external_use_this_instead_metadata_source",
    "external_use_this_instead_file_path",
    "external_use_this_instead_repo_path",
    "external_use_this_instead_url",
    "external_rimworld_versions_metadata_source",
    "external_rimworld_versions_file_path",
    "external_rimworld_versions_repo_path",
    "external_rimworld_versions_url",
];

pub const EXTERNAL_SOURCE_VALUES: [&str; 4] = [
    "Configured URL",
    "Configured git repository",
    "Configured file path",
    "Disabled",
];

fn normalize_source(source: &str) -> String {
    let trimmed = source.trim();
    if rimsort_core::db::source::is_configured_file_source(trimmed) {
        "Configured file path".to_string()
    } else {
        trimmed.to_string()
    }
}

/// `language`（Python 口径 `en_US` / `zh_CN` / …）→ 前端 `locale`。
pub fn locale_from_language(language: &str) -> &'static str {
    if language.trim().to_ascii_lowercase().starts_with("zh") {
        "zh"
    } else {
        "en"
    }
}

/// 前端 `locale` → 写回 `settings.json` 的 `language`；未知取值返回 `None`。
pub fn language_for_locale(locale: &str) -> Option<&'static str> {
    match locale {
        "zh" => Some("zh_CN"),
        "en" => Some("en_US"),
        _ => None,
    }
}

pub fn valid_sorting_algorithm(value: &str) -> bool {
    matches!(value, "Topological" | "Alphabetical")
}

impl SettingsSummary {
    /// 从磁盘设置与界面偏好拼出摘要。
    pub fn from_settings(settings: &Settings, prefs: &UiPrefs) -> Self {
        let instance = settings.active_instance();
        Self {
            theme: prefs.theme,
            locale: locale_from_language(&settings.language),
            mod_type_filter: settings.mod_type_filter,
            show_tags: prefs.show_tags,
            show_startup_impact: settings.mod_list_startup_impact,
            color_background_instead_of_text_toggle: settings
                .color_background_instead_of_text_toggle,
            include_mod_notes_in_mod_name_filter: settings.include_mod_notes_in_mod_name_filter,
            show_save_comparison_indicators: settings.show_save_comparison_indicators,
            enable_backup_before_update: settings.enable_backup_before_update,
            enable_themes: settings.enable_themes,
            sorting_algorithm: settings.sorting_algorithm.clone(),
            use_moddependencies_as_loadTheseBefore: settings.use_moddependencies_as_loadTheseBefore,
            use_alternative_package_ids_as_satisfying_dependencies: settings
                .use_alternative_package_ids_as_satisfying_dependencies,
            prefer_versioned_about_tags: settings.prefer_versioned_about_tags,
            case_insensitive_about_xml_lookup: settings.case_insensitive_about_xml_lookup,
            check_dependencies_on_sort: settings.check_dependencies_on_sort,
            run_args: instance
                .map(|item| item.run_args.clone())
                .unwrap_or_default(),
            launch_via_steam_protocol: instance
                .map(|item| item.launch_via_steam_protocol)
                .unwrap_or(false),
            auto_run_todds_before_launch: settings.auto_run_todds_before_launch,
            backup_saves_on_launch: settings.backup_saves_on_launch,
            auto_backup_retention_count: settings.auto_backup_retention_count,
            max_backups: settings.max_backups,
            clear_moves_dlc: settings.clear_moves_dlc,
            external_steam_metadata_source: normalize_source(
                &settings.external_steam_metadata_source,
            ),
            external_steam_metadata_file_path: settings.external_steam_metadata_file_path.clone(),
            external_steam_metadata_repo: settings.external_steam_metadata_repo.clone(),
            external_steam_metadata_url: settings.external_steam_metadata_url.clone(),
            external_community_rules_metadata_source: normalize_source(
                &settings.external_community_rules_metadata_source,
            ),
            external_community_rules_file_path: settings.external_community_rules_file_path.clone(),
            external_community_rules_repo: settings.external_community_rules_repo.clone(),
            external_community_rules_url: settings.external_community_rules_url.clone(),
            external_no_version_warning_metadata_source: normalize_source(
                &settings.external_no_version_warning_metadata_source,
            ),
            external_no_version_warning_file_path: settings
                .external_no_version_warning_file_path
                .clone(),
            external_no_version_warning_repo_path: settings
                .external_no_version_warning_repo_path
                .clone(),
            external_no_version_warning_url: settings.external_no_version_warning_url.clone(),
            external_use_this_instead_metadata_source: normalize_source(
                &settings.external_use_this_instead_metadata_source,
            ),
            external_use_this_instead_file_path: settings
                .external_use_this_instead_file_path
                .clone(),
            external_use_this_instead_repo_path: settings
                .external_use_this_instead_repo_path
                .clone(),
            external_use_this_instead_url: settings.external_use_this_instead_url.clone(),
            external_rimworld_versions_metadata_source: normalize_source(
                &settings.external_rimworld_versions_metadata_source,
            ),
            external_rimworld_versions_file_path: settings
                .external_rimworld_versions_file_path
                .clone(),
            external_rimworld_versions_repo_path: settings
                .external_rimworld_versions_repo_path
                .clone(),
            external_rimworld_versions_url: settings.external_rimworld_versions_url.clone(),
            steamcmd_auto_clear_depot_cache: instance
                .map(|item| item.steamcmd_auto_clear_depot_cache)
                .unwrap_or(true),
            steam_client_integration: instance
                .map(|item| item.steam_client_integration)
                .unwrap_or(false),
            steam_mods_update_check: settings.steam_mods_update_check,
            steamcmd_path: settings.steamcmd_path.clone(),
            download_proxy: settings.download_proxy.clone(),
            steamcmd_download_url: settings.steamcmd_download_url.clone(),
            steamcmd_validate_downloads: settings.steamcmd_validate_downloads,
            steamcmd_delete_before_update: settings.steamcmd_delete_before_update,
            todds_path: settings.todds_path.clone(),
            todds_preset: settings.todds_preset.clone(),
            todds_custom_command: settings.todds_custom_command.clone(),
            todds_active_mods_target: settings.todds_active_mods_target,
            todds_dry_run: settings.todds_dry_run,
            todds_overwrite: settings.todds_overwrite,
            auto_delete_orphaned_dds: settings.auto_delete_orphaned_dds,
        }
    }

    /// 设置文件读不出来时的兜底：`Settings::default()` 的字段 + 已存的界面偏好。
    pub fn defaults(prefs: &UiPrefs) -> Self {
        Self::from_settings(&Settings::default(), prefs)
    }
}

/// 从磁盘重新读取设置摘要（切换实例后同步 `run_args` 等实例相关字段）。
pub fn load_summary(paths: &Paths) -> SettingsSummary {
    let prefs = UiPrefsStore::new(paths).load();
    match rimsort_core::SettingsStore::new(paths.clone()).load() {
        Ok(loaded) => SettingsSummary::from_settings(&loaded.settings, &prefs),
        Err(_) => SettingsSummary::defaults(&prefs),
    }
}

fn is_external_setting_key(key: &str) -> bool {
    EXTERNAL_SETTING_KEYS.contains(&key)
}

macro_rules! set_external_field {
    ($target:expr, $key:expr, $value:expr) => {
        match $key {
            "external_steam_metadata_source" => {
                $target.external_steam_metadata_source = $value.to_string()
            }
            "external_steam_metadata_file_path" => {
                $target.external_steam_metadata_file_path = $value.to_string()
            }
            "external_steam_metadata_repo" => {
                $target.external_steam_metadata_repo = $value.to_string()
            }
            "external_steam_metadata_url" => {
                $target.external_steam_metadata_url = $value.to_string()
            }
            "external_community_rules_metadata_source" => {
                $target.external_community_rules_metadata_source = $value.to_string()
            }
            "external_community_rules_file_path" => {
                $target.external_community_rules_file_path = $value.to_string()
            }
            "external_community_rules_repo" => {
                $target.external_community_rules_repo = $value.to_string()
            }
            "external_community_rules_url" => {
                $target.external_community_rules_url = $value.to_string()
            }
            "external_no_version_warning_metadata_source" => {
                $target.external_no_version_warning_metadata_source = $value.to_string()
            }
            "external_no_version_warning_file_path" => {
                $target.external_no_version_warning_file_path = $value.to_string()
            }
            "external_no_version_warning_repo_path" => {
                $target.external_no_version_warning_repo_path = $value.to_string()
            }
            "external_no_version_warning_url" => {
                $target.external_no_version_warning_url = $value.to_string()
            }
            "external_use_this_instead_metadata_source" => {
                $target.external_use_this_instead_metadata_source = $value.to_string()
            }
            "external_use_this_instead_file_path" => {
                $target.external_use_this_instead_file_path = $value.to_string()
            }
            "external_use_this_instead_repo_path" => {
                $target.external_use_this_instead_repo_path = $value.to_string()
            }
            "external_use_this_instead_url" => {
                $target.external_use_this_instead_url = $value.to_string()
            }
            "external_rimworld_versions_metadata_source" => {
                $target.external_rimworld_versions_metadata_source = $value.to_string()
            }
            "external_rimworld_versions_file_path" => {
                $target.external_rimworld_versions_file_path = $value.to_string()
            }
            "external_rimworld_versions_repo_path" => {
                $target.external_rimworld_versions_repo_path = $value.to_string()
            }
            "external_rimworld_versions_url" => {
                $target.external_rimworld_versions_url = $value.to_string()
            }
            _ => {}
        }
    };
}

struct ExternalSourceFields<'a> {
    label: &'static str,
    source: (&'a str, &'static str),
    url: (&'a str, &'static str),
    repo: (&'a str, &'static str),
    file_path: (&'a str, &'static str),
}

fn external_source_fields(settings: &Settings) -> [ExternalSourceFields<'_>; 5] {
    [
        ExternalSourceFields {
            label: "Steam 元数据",
            source: (
                &settings.external_steam_metadata_source,
                "external_steam_metadata_source",
            ),
            url: (
                &settings.external_steam_metadata_url,
                "external_steam_metadata_url",
            ),
            repo: (
                &settings.external_steam_metadata_repo,
                "external_steam_metadata_repo",
            ),
            file_path: (
                &settings.external_steam_metadata_file_path,
                "external_steam_metadata_file_path",
            ),
        },
        ExternalSourceFields {
            label: "社区规则",
            source: (
                &settings.external_community_rules_metadata_source,
                "external_community_rules_metadata_source",
            ),
            url: (
                &settings.external_community_rules_url,
                "external_community_rules_url",
            ),
            repo: (
                &settings.external_community_rules_repo,
                "external_community_rules_repo",
            ),
            file_path: (
                &settings.external_community_rules_file_path,
                "external_community_rules_file_path",
            ),
        },
        ExternalSourceFields {
            label: "免版本警告",
            source: (
                &settings.external_no_version_warning_metadata_source,
                "external_no_version_warning_metadata_source",
            ),
            url: (
                &settings.external_no_version_warning_url,
                "external_no_version_warning_url",
            ),
            repo: (
                &settings.external_no_version_warning_repo_path,
                "external_no_version_warning_repo_path",
            ),
            file_path: (
                &settings.external_no_version_warning_file_path,
                "external_no_version_warning_file_path",
            ),
        },
        ExternalSourceFields {
            label: "Use This Instead",
            source: (
                &settings.external_use_this_instead_metadata_source,
                "external_use_this_instead_metadata_source",
            ),
            url: (
                &settings.external_use_this_instead_url,
                "external_use_this_instead_url",
            ),
            repo: (
                &settings.external_use_this_instead_repo_path,
                "external_use_this_instead_repo_path",
            ),
            file_path: (
                &settings.external_use_this_instead_file_path,
                "external_use_this_instead_file_path",
            ),
        },
        ExternalSourceFields {
            label: "版本兼容库",
            source: (
                &settings.external_rimworld_versions_metadata_source,
                "external_rimworld_versions_metadata_source",
            ),
            url: (
                &settings.external_rimworld_versions_url,
                "external_rimworld_versions_url",
            ),
            repo: (
                &settings.external_rimworld_versions_repo_path,
                "external_rimworld_versions_repo_path",
            ),
            file_path: (
                &settings.external_rimworld_versions_file_path,
                "external_rimworld_versions_file_path",
            ),
        },
    ]
}

fn normalize_settings_sources(settings: &mut Settings) {
    let normalized: [String; 5] = [
        normalize_source(&settings.external_steam_metadata_source),
        normalize_source(&settings.external_community_rules_metadata_source),
        normalize_source(&settings.external_no_version_warning_metadata_source),
        normalize_source(&settings.external_use_this_instead_metadata_source),
        normalize_source(&settings.external_rimworld_versions_metadata_source),
    ];
    settings.external_steam_metadata_source = normalized[0].clone();
    settings.external_community_rules_metadata_source = normalized[1].clone();
    settings.external_no_version_warning_metadata_source = normalized[2].clone();
    settings.external_use_this_instead_metadata_source = normalized[3].clone();
    settings.external_rimworld_versions_metadata_source = normalized[4].clone();
}

/// 按最终来源组合校验五个外部库（ADR 0016 D7）；不检查网络可达或文件存在。
pub fn validate_external_sources(settings: &Settings) -> Result<(), String> {
    for fields in external_source_fields(settings) {
        let (source, source_field) = fields.source;
        let source_trimmed = source.trim();
        match source_trimmed {
            "Configured URL" => {
                let (raw, field) = fields.url;
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(format!("{field} 不能为空（来源为 Configured URL）"));
                }
                let lower = trimmed.to_ascii_lowercase();
                let rest = if lower.starts_with("https://") {
                    &trimmed["https://".len()..]
                } else if lower.starts_with("http://") {
                    &trimmed["http://".len()..]
                } else {
                    return Err(format!("{field} 只支持 http:// 或 https:// 地址"));
                };
                if rest.is_empty() || rest.starts_with('/') {
                    return Err(format!("{field} 不是有效的 http(s) 地址"));
                }
            }
            "Configured git repository" => {
                let (raw, field) = fields.repo;
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(format!(
                        "{field} 不能为空（来源为 Configured git repository）"
                    ));
                }
                if trimmed.chars().any(char::is_whitespace) {
                    return Err(format!("{field} 不是有效的 Git 仓库地址"));
                }
                if let Some((scheme, rest)) = trimmed.split_once("://") {
                    let scheme = scheme.to_ascii_lowercase();
                    if !matches!(scheme.as_str(), "http" | "https" | "file") {
                        return Err(format!("{field} 只支持 http(s) / file:// Git 仓库地址"));
                    }
                    if rest.is_empty() || (scheme != "file" && rest.starts_with('/')) {
                        return Err(format!("{field} 不是有效的 Git 仓库地址"));
                    }
                }
            }
            "Configured file path" => {
                let (raw, field) = fields.file_path;
                if raw.trim().is_empty() {
                    return Err(format!("{field} 不能为空（来源为 Configured file path）"));
                }
            }
            "Disabled" => {}
            other => {
                return Err(format!(
                    "{source_field} 只接受 Configured URL / Configured git repository / Configured file path / Disabled，收到 {other}"
                ));
            }
        }
        let _ = fields.label;
    }
    Ok(())
}

/// 通过校验的 `PATCH /api/settings` 请求；只含白名单字段。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SettingsPatch {
    pub theme: Option<UiTheme>,
    pub locale: Option<&'static str>,
    pub mod_type_filter: Option<bool>,
    pub show_tags: Option<bool>,
    pub show_startup_impact: Option<bool>,
    pub color_background_instead_of_text_toggle: Option<bool>,
    pub include_mod_notes_in_mod_name_filter: Option<bool>,
    pub enable_backup_before_update: Option<bool>,
    pub enable_themes: Option<bool>,
    pub sorting_algorithm: Option<String>,
    #[allow(non_snake_case)]
    pub use_moddependencies_as_loadTheseBefore: Option<bool>,
    pub use_alternative_package_ids_as_satisfying_dependencies: Option<bool>,
    pub prefer_versioned_about_tags: Option<bool>,
    pub case_insensitive_about_xml_lookup: Option<bool>,
    pub check_dependencies_on_sort: Option<bool>,
    pub run_args: Option<String>,
    pub launch_via_steam_protocol: Option<bool>,
    pub auto_run_todds_before_launch: Option<bool>,
    pub backup_saves_on_launch: Option<bool>,
    pub auto_backup_retention_count: Option<i64>,
    pub max_backups: Option<i64>,
    pub clear_moves_dlc: Option<bool>,
    /// 五个外部库的 20 个同名字段（键必须在 [`EXTERNAL_SETTING_KEYS`] 内）。
    pub external: BTreeMap<String, String>,
    /// P4（ADR 0018）：Steam 收尾字段。
    pub steamcmd_auto_clear_depot_cache: Option<bool>,
    pub steam_client_integration: Option<bool>,
    pub steam_mods_update_check: Option<bool>,
    /// ADR 0024：SteamCMD 外部集成字段。
    pub steamcmd_path: Option<String>,
    pub download_proxy: Option<String>,
    pub steamcmd_download_url: Option<String>,
    pub steamcmd_validate_downloads: Option<bool>,
    pub steamcmd_delete_before_update: Option<bool>,
    /// ADR 0024：Steam WebAPI key（只写，响应与摘要不回显，H12）。
    pub steam_apikey: Option<String>,
    /// ADR 0024：TODDS 外部集成字段。
    pub todds_path: Option<String>,
    pub todds_preset: Option<String>,
    pub todds_custom_command: Option<String>,
    pub todds_active_mods_target: Option<bool>,
    pub todds_dry_run: Option<bool>,
    pub todds_overwrite: Option<bool>,
    pub auto_delete_orphaned_dds: Option<bool>,
}

impl SettingsPatch {
    /// 逐键校验：未知键、类型不符、枚举越界都报 `Err(面向用户的原因)`。
    pub fn parse(value: &Value) -> Result<Self, String> {
        let Some(map) = value.as_object() else {
            return Err("请求体必须是 JSON 对象".to_string());
        };
        let mut patch = Self::default();
        for (key, value) in map {
            match key.as_str() {
                "theme" => {
                    let raw = expect_str(key, value)?;
                    patch.theme = Some(
                        UiTheme::parse(raw)
                            .ok_or_else(|| format!("theme 只接受 dark / light，收到 {raw}"))?,
                    );
                }
                "locale" => {
                    let raw = expect_str(key, value)?;
                    patch.locale = Some(match raw {
                        "zh" => "zh",
                        "en" => "en",
                        other => return Err(format!("locale 只接受 en / zh，收到 {other}")),
                    });
                }
                "mod_type_filter" => patch.mod_type_filter = Some(expect_bool(key, value)?),
                "show_tags" => patch.show_tags = Some(expect_bool(key, value)?),
                "show_startup_impact" => patch.show_startup_impact = Some(expect_bool(key, value)?),
                "color_background_instead_of_text_toggle" => {
                    patch.color_background_instead_of_text_toggle = Some(expect_bool(key, value)?);
                }
                "include_mod_notes_in_mod_name_filter" => {
                    patch.include_mod_notes_in_mod_name_filter = Some(expect_bool(key, value)?);
                }
                "enable_backup_before_update" => {
                    patch.enable_backup_before_update = Some(expect_bool(key, value)?);
                }
                "enable_themes" => patch.enable_themes = Some(expect_bool(key, value)?),
                "sorting_algorithm" => {
                    let raw = expect_str(key, value)?;
                    if !valid_sorting_algorithm(raw) {
                        return Err(format!(
                            "sorting_algorithm 只接受 Topological / Alphabetical，收到 {raw}"
                        ));
                    }
                    patch.sorting_algorithm = Some(raw.to_string());
                }
                "use_moddependencies_as_loadTheseBefore" => {
                    patch.use_moddependencies_as_loadTheseBefore = Some(expect_bool(key, value)?);
                }
                "use_alternative_package_ids_as_satisfying_dependencies" => {
                    patch.use_alternative_package_ids_as_satisfying_dependencies =
                        Some(expect_bool(key, value)?);
                }
                "prefer_versioned_about_tags" => {
                    patch.prefer_versioned_about_tags = Some(expect_bool(key, value)?);
                }
                "case_insensitive_about_xml_lookup" => {
                    patch.case_insensitive_about_xml_lookup = Some(expect_bool(key, value)?);
                }
                "check_dependencies_on_sort" => {
                    patch.check_dependencies_on_sort = Some(expect_bool(key, value)?);
                }
                "run_args" => {
                    let raw = expect_str(key, value)?;
                    if raw.chars().count() > 4096 {
                        return Err("run_args 过长（最多 4096 个字符）".to_string());
                    }
                    patch.run_args = Some(raw.to_string());
                }
                "launch_via_steam_protocol" => {
                    patch.launch_via_steam_protocol = Some(expect_bool(key, value)?);
                }
                "auto_run_todds_before_launch" => {
                    patch.auto_run_todds_before_launch = Some(expect_bool(key, value)?);
                }
                "backup_saves_on_launch" => {
                    patch.backup_saves_on_launch = Some(expect_bool(key, value)?);
                }
                "auto_backup_retention_count" => {
                    let count = expect_i64(key, value)?;
                    if !(-1..=999).contains(&count) {
                        return Err(format!(
                            "auto_backup_retention_count 必须在 -1 到 999 之间，收到 {count}"
                        ));
                    }
                    patch.auto_backup_retention_count = Some(count);
                }
                "max_backups" => {
                    let count = expect_i64(key, value)?;
                    if !(1..=10).contains(&count) {
                        return Err(format!("max_backups 必须在 1 到 10 之间，收到 {count}"));
                    }
                    patch.max_backups = Some(count);
                }
                "clear_moves_dlc" => {
                    patch.clear_moves_dlc = Some(expect_bool(key, value)?);
                }
                "steamcmd_auto_clear_depot_cache" => {
                    patch.steamcmd_auto_clear_depot_cache = Some(expect_bool(key, value)?);
                }
                "steam_client_integration" => {
                    patch.steam_client_integration = Some(expect_bool(key, value)?);
                }
                "steam_mods_update_check" => {
                    patch.steam_mods_update_check = Some(expect_bool(key, value)?);
                }
                "steamcmd_path" => {
                    let raw = expect_str(key, value)?;
                    if raw.chars().count() > 2048 {
                        return Err("steamcmd_path 过长（最多 2048 个字符）".to_string());
                    }
                    if raw.chars().any(|ch| matches!(ch, '\0' | '\r' | '\n')) {
                        return Err("steamcmd_path 包含非法控制字符".to_string());
                    }
                    patch.steamcmd_path = Some(raw.trim().to_string());
                }
                "download_proxy" => {
                    patch.download_proxy = Some(validate_endpoint_field("download_proxy", value)?);
                }
                "steamcmd_download_url" => {
                    patch.steamcmd_download_url =
                        Some(validate_endpoint_field("steamcmd_download_url", value)?);
                }
                "steamcmd_validate_downloads" => {
                    patch.steamcmd_validate_downloads = Some(expect_bool(key, value)?);
                }
                "steamcmd_delete_before_update" => {
                    patch.steamcmd_delete_before_update = Some(expect_bool(key, value)?);
                }
                "steam_apikey" => {
                    let raw = expect_str(key, value)?;
                    let trimmed = raw.trim();
                    if trimmed.chars().count() > 256 {
                        return Err("steam_apikey 过长（最多 256 个字符）".to_string());
                    }
                    if trimmed.chars().any(char::is_control) {
                        return Err("steam_apikey 包含非法控制字符".to_string());
                    }
                    if !trimmed.is_empty() && trimmed.chars().count() != 32 {
                        return Err("steam_apikey 应为 32 个字符（留空可清除）".to_string());
                    }
                    patch.steam_apikey = Some(trimmed.to_string());
                }
                "todds_path" => {
                    let raw = expect_str(key, value)?;
                    if raw.chars().count() > 2048 {
                        return Err("todds_path 过长（最多 2048 个字符）".to_string());
                    }
                    if raw.chars().any(|ch| matches!(ch, '\0' | '\r' | '\n')) {
                        return Err("todds_path 包含非法控制字符".to_string());
                    }
                    patch.todds_path = Some(raw.trim().to_string());
                }
                "todds_preset" => {
                    let raw = expect_str(key, value)?;
                    let preset = raw.trim();
                    if !matches!(preset, "optimized" | "custom") {
                        return Err(format!(
                            "todds_preset 只接受 optimized / custom，收到 {preset}"
                        ));
                    }
                    patch.todds_preset = Some(preset.to_string());
                }
                "todds_custom_command" => {
                    let raw = expect_str(key, value)?;
                    if raw.chars().count() > 2048 {
                        return Err("todds_custom_command 过长（最多 2048 个字符）".to_string());
                    }
                    if raw.chars().any(|ch| matches!(ch, '\0' | '\r' | '\n')) {
                        return Err("todds_custom_command 包含非法控制字符".to_string());
                    }
                    patch.todds_custom_command = Some(raw.trim().to_string());
                }
                "todds_active_mods_target" => {
                    patch.todds_active_mods_target = Some(expect_bool(key, value)?);
                }
                "todds_dry_run" => {
                    patch.todds_dry_run = Some(expect_bool(key, value)?);
                }
                "todds_overwrite" => {
                    patch.todds_overwrite = Some(expect_bool(key, value)?);
                }
                "auto_delete_orphaned_dds" => {
                    patch.auto_delete_orphaned_dds = Some(expect_bool(key, value)?);
                }
                other if is_external_setting_key(other) => {
                    let raw = expect_str(other, value)?;
                    if raw.chars().count() > 2048 {
                        return Err(format!("{other} 过长（最多 2048 个字符）"));
                    }
                    if raw.chars().any(|ch| matches!(ch, '\0' | '\r' | '\n')) {
                        return Err(format!("{other} 包含非法控制字符"));
                    }
                    if other.ends_with("_metadata_source") {
                        let source = raw.trim();
                        if !EXTERNAL_SOURCE_VALUES.contains(&source) {
                            return Err(format!(
                                "{other} 只接受 Configured URL / Configured git repository / Configured file path / Disabled，收到 {source}"
                            ));
                        }
                        patch.external.insert(other.to_string(), source.to_string());
                    } else {
                        patch.external.insert(other.to_string(), raw.to_string());
                    }
                }
                other => return Err(format!("未知的设置字段：{other}")),
            }
        }
        Ok(patch)
    }

    /// 是否改到了 `ui-prefs.json` 的字段。
    pub fn touches_ui_prefs(&self) -> bool {
        self.theme.is_some() || self.show_tags.is_some()
    }

    /// 是否改到了 `settings.json` 的字段。
    pub fn touches_settings(&self) -> bool {
        self.locale.is_some()
            || self.mod_type_filter.is_some()
            || self.show_startup_impact.is_some()
            || self.color_background_instead_of_text_toggle.is_some()
            || self.include_mod_notes_in_mod_name_filter.is_some()
            || self.enable_backup_before_update.is_some()
            || self.enable_themes.is_some()
            || self.sorting_algorithm.is_some()
            || self.use_moddependencies_as_loadTheseBefore.is_some()
            || self
                .use_alternative_package_ids_as_satisfying_dependencies
                .is_some()
            || self.prefer_versioned_about_tags.is_some()
            || self.case_insensitive_about_xml_lookup.is_some()
            || self.check_dependencies_on_sort.is_some()
            || self.run_args.is_some()
            || self.launch_via_steam_protocol.is_some()
            || self.auto_run_todds_before_launch.is_some()
            || self.backup_saves_on_launch.is_some()
            || self.auto_backup_retention_count.is_some()
            || self.max_backups.is_some()
            || self.clear_moves_dlc.is_some()
            || self.steamcmd_auto_clear_depot_cache.is_some()
            || self.steam_client_integration.is_some()
            || self.steam_mods_update_check.is_some()
            || self.steamcmd_path.is_some()
            || self.download_proxy.is_some()
            || self.steamcmd_download_url.is_some()
            || self.steamcmd_validate_downloads.is_some()
            || self.steamcmd_delete_before_update.is_some()
            || self.steam_apikey.is_some()
            || self.todds_path.is_some()
            || self.todds_preset.is_some()
            || self.todds_custom_command.is_some()
            || self.todds_active_mods_target.is_some()
            || self.todds_dry_run.is_some()
            || self.todds_overwrite.is_some()
            || self.auto_delete_orphaned_dds.is_some()
            || !self.external.is_empty()
    }

    /// 在当前摘要上叠加补丁，得到响应与内存快照的新值。
    pub fn apply_to(&self, current: &SettingsSummary) -> SettingsSummary {
        let mut next = SettingsSummary {
            theme: self.theme.unwrap_or(current.theme),
            locale: self.locale.unwrap_or(current.locale),
            mod_type_filter: self.mod_type_filter.unwrap_or(current.mod_type_filter),
            show_tags: self.show_tags.unwrap_or(current.show_tags),
            show_startup_impact: self
                .show_startup_impact
                .unwrap_or(current.show_startup_impact),
            color_background_instead_of_text_toggle: self
                .color_background_instead_of_text_toggle
                .unwrap_or(current.color_background_instead_of_text_toggle),
            include_mod_notes_in_mod_name_filter: self
                .include_mod_notes_in_mod_name_filter
                .unwrap_or(current.include_mod_notes_in_mod_name_filter),
            show_save_comparison_indicators: current.show_save_comparison_indicators,
            enable_backup_before_update: self
                .enable_backup_before_update
                .unwrap_or(current.enable_backup_before_update),
            enable_themes: self.enable_themes.unwrap_or(current.enable_themes),
            sorting_algorithm: self
                .sorting_algorithm
                .clone()
                .unwrap_or_else(|| current.sorting_algorithm.clone()),
            use_moddependencies_as_loadTheseBefore: self
                .use_moddependencies_as_loadTheseBefore
                .unwrap_or(current.use_moddependencies_as_loadTheseBefore),
            use_alternative_package_ids_as_satisfying_dependencies: self
                .use_alternative_package_ids_as_satisfying_dependencies
                .unwrap_or(current.use_alternative_package_ids_as_satisfying_dependencies),
            prefer_versioned_about_tags: self
                .prefer_versioned_about_tags
                .unwrap_or(current.prefer_versioned_about_tags),
            case_insensitive_about_xml_lookup: self
                .case_insensitive_about_xml_lookup
                .unwrap_or(current.case_insensitive_about_xml_lookup),
            check_dependencies_on_sort: self
                .check_dependencies_on_sort
                .unwrap_or(current.check_dependencies_on_sort),
            run_args: self
                .run_args
                .clone()
                .unwrap_or_else(|| current.run_args.clone()),
            launch_via_steam_protocol: self
                .launch_via_steam_protocol
                .unwrap_or(current.launch_via_steam_protocol),
            auto_run_todds_before_launch: self
                .auto_run_todds_before_launch
                .unwrap_or(current.auto_run_todds_before_launch),
            backup_saves_on_launch: self
                .backup_saves_on_launch
                .unwrap_or(current.backup_saves_on_launch),
            auto_backup_retention_count: self
                .auto_backup_retention_count
                .unwrap_or(current.auto_backup_retention_count),
            max_backups: self.max_backups.unwrap_or(current.max_backups),
            clear_moves_dlc: self.clear_moves_dlc.unwrap_or(current.clear_moves_dlc),
            external_steam_metadata_source: current.external_steam_metadata_source.clone(),
            external_steam_metadata_file_path: current.external_steam_metadata_file_path.clone(),
            external_steam_metadata_repo: current.external_steam_metadata_repo.clone(),
            external_steam_metadata_url: current.external_steam_metadata_url.clone(),
            external_community_rules_metadata_source: current
                .external_community_rules_metadata_source
                .clone(),
            external_community_rules_file_path: current.external_community_rules_file_path.clone(),
            external_community_rules_repo: current.external_community_rules_repo.clone(),
            external_community_rules_url: current.external_community_rules_url.clone(),
            external_no_version_warning_metadata_source: current
                .external_no_version_warning_metadata_source
                .clone(),
            external_no_version_warning_file_path: current
                .external_no_version_warning_file_path
                .clone(),
            external_no_version_warning_repo_path: current
                .external_no_version_warning_repo_path
                .clone(),
            external_no_version_warning_url: current.external_no_version_warning_url.clone(),
            external_use_this_instead_metadata_source: current
                .external_use_this_instead_metadata_source
                .clone(),
            external_use_this_instead_file_path: current
                .external_use_this_instead_file_path
                .clone(),
            external_use_this_instead_repo_path: current
                .external_use_this_instead_repo_path
                .clone(),
            external_use_this_instead_url: current.external_use_this_instead_url.clone(),
            external_rimworld_versions_metadata_source: current
                .external_rimworld_versions_metadata_source
                .clone(),
            external_rimworld_versions_file_path: current
                .external_rimworld_versions_file_path
                .clone(),
            external_rimworld_versions_repo_path: current
                .external_rimworld_versions_repo_path
                .clone(),
            external_rimworld_versions_url: current.external_rimworld_versions_url.clone(),
            steamcmd_auto_clear_depot_cache: self
                .steamcmd_auto_clear_depot_cache
                .unwrap_or(current.steamcmd_auto_clear_depot_cache),
            steam_client_integration: self
                .steam_client_integration
                .unwrap_or(current.steam_client_integration),
            steam_mods_update_check: self
                .steam_mods_update_check
                .unwrap_or(current.steam_mods_update_check),
            steamcmd_path: self
                .steamcmd_path
                .clone()
                .unwrap_or_else(|| current.steamcmd_path.clone()),
            download_proxy: self
                .download_proxy
                .clone()
                .unwrap_or_else(|| current.download_proxy.clone()),
            steamcmd_download_url: self
                .steamcmd_download_url
                .clone()
                .unwrap_or_else(|| current.steamcmd_download_url.clone()),
            steamcmd_validate_downloads: self
                .steamcmd_validate_downloads
                .unwrap_or(current.steamcmd_validate_downloads),
            steamcmd_delete_before_update: self
                .steamcmd_delete_before_update
                .unwrap_or(current.steamcmd_delete_before_update),
            todds_path: self
                .todds_path
                .clone()
                .unwrap_or_else(|| current.todds_path.clone()),
            todds_preset: self
                .todds_preset
                .clone()
                .unwrap_or_else(|| current.todds_preset.clone()),
            todds_custom_command: self
                .todds_custom_command
                .clone()
                .unwrap_or_else(|| current.todds_custom_command.clone()),
            todds_active_mods_target: self
                .todds_active_mods_target
                .unwrap_or(current.todds_active_mods_target),
            todds_dry_run: self.todds_dry_run.unwrap_or(current.todds_dry_run),
            todds_overwrite: self.todds_overwrite.unwrap_or(current.todds_overwrite),
            auto_delete_orphaned_dds: self
                .auto_delete_orphaned_dds
                .unwrap_or(current.auto_delete_orphaned_dds),
        };
        for (key, value) in &self.external {
            set_external_field!(next, key.as_str(), value);
        }
        next
    }
}

/// 校验可选的下载端点字段（代理 / SteamCMD 镜像）：空串允许；非空必须以 http(s)
/// 开头、不含空白 / 控制字符、不携带用户凭据（ADR 0024 P1）。
fn validate_endpoint_field(key: &str, value: &Value) -> Result<String, String> {
    let raw = expect_str(key, value)?;
    if raw.chars().any(|ch| ch.is_control() || ch == '\\') {
        return Err(format!("{key} 不能包含反斜杠或控制字符"));
    }
    let trimmed = raw.trim();
    if trimmed.chars().count() > 2048 {
        return Err(format!("{key} 过长（最多 2048 个字符）"));
    }
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(format!("{key} 不能包含空白字符"));
    }
    let Some(rest) = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
    else {
        return Err(format!("{key} 必须以 http:// 或 https:// 开头"));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.starts_with(':') {
        return Err(format!("{key} 缺少主机名"));
    }
    if authority.contains('@') {
        return Err(format!("{key} 不能携带用户名或密码"));
    }
    Ok(trimmed.to_string())
}

fn expect_str<'a>(key: &str, value: &'a Value) -> Result<&'a str, String> {
    value.as_str().ok_or_else(|| format!("{key} 必须是字符串"))
}

fn expect_bool(key: &str, value: &Value) -> Result<bool, String> {
    value.as_bool().ok_or_else(|| format!("{key} 必须是布尔值"))
}

fn expect_i64(key: &str, value: &Value) -> Result<i64, String> {
    value.as_i64().ok_or_else(|| format!("{key} 必须是整数"))
}

/// 把补丁落盘：界面偏好写 `ui-prefs.json`，其余字段读改写 `settings.json`
/// （写前备份，未知字段与键序由 `Settings` 保留）。返回落盘后的摘要。
pub fn persist(
    paths: &Paths,
    current: &SettingsSummary,
    patch: &SettingsPatch,
) -> Result<SettingsSummary, ApiError> {
    let next = patch.apply_to(current);

    if patch.touches_ui_prefs() {
        let prefs = UiPrefs {
            theme: next.theme,
            show_tags: next.show_tags,
        };
        UiPrefsStore::new(paths)
            .save(&prefs)
            .map_err(|err| ApiError::internal(format!("保存界面偏好失败：{err}")))?;
    }

    if patch.touches_settings() {
        let store = rimsort_core::SettingsStore::new(paths.clone());
        let loaded = store
            .load()
            .map_err(|err| ApiError::internal(format!("读取设置失败：{err}")))?;
        if let Some(read_only) = loaded.read_only {
            return Err(ApiError::conflict(format!(
                "设置处于只读模式：{}",
                read_only.reason
            )));
        }
        let mut settings = loaded.settings;
        if let Some(locale) = patch.locale {
            settings.language = language_for_locale(locale)
                .ok_or_else(|| ApiError::invalid_request("locale 只接受 en / zh"))?
                .to_string();
        }
        if let Some(value) = patch.mod_type_filter {
            settings.mod_type_filter = value;
        }
        if let Some(value) = patch.show_startup_impact {
            settings.mod_list_startup_impact = value;
        }
        if let Some(value) = patch.color_background_instead_of_text_toggle {
            settings.color_background_instead_of_text_toggle = value;
        }
        if let Some(value) = patch.include_mod_notes_in_mod_name_filter {
            settings.include_mod_notes_in_mod_name_filter = value;
        }
        if let Some(value) = patch.enable_backup_before_update {
            settings.enable_backup_before_update = value;
        }
        if let Some(value) = patch.enable_themes {
            settings.enable_themes = value;
        }
        if let Some(value) = &patch.sorting_algorithm {
            settings.sorting_algorithm = value.clone();
        }
        if let Some(value) = patch.use_moddependencies_as_loadTheseBefore {
            settings.use_moddependencies_as_loadTheseBefore = value;
        }
        if let Some(value) = patch.use_alternative_package_ids_as_satisfying_dependencies {
            settings.use_alternative_package_ids_as_satisfying_dependencies = value;
        }
        if let Some(value) = patch.prefer_versioned_about_tags {
            settings.prefer_versioned_about_tags = value;
        }
        if let Some(value) = patch.case_insensitive_about_xml_lookup {
            settings.case_insensitive_about_xml_lookup = value;
        }
        if let Some(value) = patch.check_dependencies_on_sort {
            settings.check_dependencies_on_sort = value;
        }
        if let Some(value) = patch.auto_run_todds_before_launch {
            settings.auto_run_todds_before_launch = value;
        }
        if let Some(value) = patch.backup_saves_on_launch {
            settings.backup_saves_on_launch = value;
        }
        if let Some(value) = patch.auto_backup_retention_count {
            settings.auto_backup_retention_count = value;
        }
        if let Some(value) = patch.max_backups {
            settings.max_backups = value;
        }
        if let Some(value) = patch.clear_moves_dlc {
            settings.clear_moves_dlc = value;
        }
        if let Some(value) = patch.steam_mods_update_check {
            settings.steam_mods_update_check = value;
        }
        if let Some(value) = &patch.steamcmd_path {
            settings.steamcmd_path = value.clone();
        }
        if let Some(value) = &patch.download_proxy {
            settings.download_proxy = value.clone();
        }
        if let Some(value) = &patch.steamcmd_download_url {
            settings.steamcmd_download_url = value.clone();
        }
        if let Some(value) = patch.steamcmd_validate_downloads {
            settings.steamcmd_validate_downloads = value;
        }
        if let Some(value) = patch.steamcmd_delete_before_update {
            settings.steamcmd_delete_before_update = value;
        }
        if let Some(value) = &patch.steam_apikey {
            settings.steam_apikey = value.clone();
        }
        if let Some(value) = &patch.todds_path {
            settings.todds_path = value.clone();
        }
        if let Some(value) = &patch.todds_preset {
            settings.todds_preset = value.clone();
        }
        if let Some(value) = &patch.todds_custom_command {
            settings.todds_custom_command = value.clone();
        }
        if let Some(value) = patch.todds_active_mods_target {
            settings.todds_active_mods_target = value;
        }
        if let Some(value) = patch.todds_dry_run {
            settings.todds_dry_run = value;
        }
        if let Some(value) = patch.todds_overwrite {
            settings.todds_overwrite = value;
        }
        if let Some(value) = patch.auto_delete_orphaned_dds {
            settings.auto_delete_orphaned_dds = value;
        }
        for (key, value) in &patch.external {
            set_external_field!(settings, key.as_str(), value);
        }
        if !patch.external.is_empty() {
            normalize_settings_sources(&mut settings);
            validate_external_sources(&settings).map_err(ApiError::invalid_request)?;
        }
        if patch.run_args.is_some()
            || patch.launch_via_steam_protocol.is_some()
            || patch.steam_client_integration.is_some()
            || patch.steamcmd_auto_clear_depot_cache.is_some()
        {
            let has_non_default = patch
                .run_args
                .as_deref()
                .is_some_and(|args| !args.trim().is_empty())
                || patch.launch_via_steam_protocol == Some(true)
                || patch.steam_client_integration == Some(true)
                || patch.steamcmd_auto_clear_depot_cache == Some(false);
            let current_name = settings.current_instance.clone();
            match settings.instances.get_mut(&current_name) {
                Some(instance) => {
                    if let Some(value) = &patch.run_args {
                        instance.run_args = value.clone();
                    }
                    if let Some(value) = patch.launch_via_steam_protocol {
                        instance.launch_via_steam_protocol = value;
                    }
                    if let Some(value) = patch.steam_client_integration {
                        instance.steam_client_integration = value;
                    }
                    if let Some(value) = patch.steamcmd_auto_clear_depot_cache {
                        instance.steamcmd_auto_clear_depot_cache = value;
                    }
                }
                None if has_non_default => {
                    return Err(ApiError::conflict(
                        "当前没有活动实例，无法保存启动参数、启动方式或 Steam 集成设置",
                    ));
                }
                None => {}
            }
        }
        store
            .save_with_backup(&settings)
            .map_err(|err| ApiError::internal(format!("保存设置失败：{err}")))?;
    }

    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn locale_maps_to_python_language_codes() {
        assert_eq!(language_for_locale("zh"), Some("zh_CN"));
        assert_eq!(language_for_locale("en"), Some("en_US"));
        assert_eq!(language_for_locale("fr"), None);
        assert_eq!(locale_from_language("zh_CN"), "zh");
        assert_eq!(locale_from_language("zh_TW"), "zh");
        assert_eq!(locale_from_language("en_US"), "en");
        assert_eq!(locale_from_language("ja_JP"), "en");
    }

    #[test]
    fn parse_rejects_unknown_keys_and_bad_values() {
        assert!(SettingsPatch::parse(&json!({ "nope": true })).is_err());
        assert!(SettingsPatch::parse(&json!({ "theme": "solarized" })).is_err());
        assert!(SettingsPatch::parse(&json!({ "locale": "fr" })).is_err());
        assert!(SettingsPatch::parse(&json!({ "show_tags": "yes" })).is_err());
        assert!(SettingsPatch::parse(&json!({ "sorting_algorithm": "Random" })).is_err());
        assert!(SettingsPatch::parse(&json!([])).is_err());
    }

    #[test]
    fn patch_applies_partially() {
        let current = SettingsSummary {
            theme: UiTheme::Dark,
            locale: "zh",
            mod_type_filter: true,
            show_tags: false,
            show_startup_impact: false,
            sorting_algorithm: "Topological".to_string(),
            use_moddependencies_as_loadTheseBefore: false,
            use_alternative_package_ids_as_satisfying_dependencies: true,
            prefer_versioned_about_tags: true,
            case_insensitive_about_xml_lookup: false,
            check_dependencies_on_sort: true,
            run_args: String::new(),
            launch_via_steam_protocol: false,
            auto_run_todds_before_launch: false,
            backup_saves_on_launch: false,
            auto_backup_retention_count: 10,
            max_backups: 3,
            clear_moves_dlc: false,
            ..SettingsSummary::defaults(&UiPrefs::default())
        };
        let patch =
            SettingsPatch::parse(&json!({ "theme": "light", "sorting_algorithm": "Alphabetical" }))
                .expect("合法补丁");
        assert!(patch.touches_ui_prefs());
        assert!(patch.touches_settings());
        let next = patch.apply_to(&current);
        assert_eq!(next.theme, UiTheme::Light);
        assert_eq!(next.locale, "zh");
        assert_eq!(next.sorting_algorithm, "Alphabetical");
        assert!(!next.show_tags);
        assert_eq!(next.max_backups, 3);
    }

    #[test]
    fn p1_fields_are_validated_and_applied() {
        for (key, value) in [
            ("auto_backup_retention_count", json!(-2)),
            ("auto_backup_retention_count", json!(1000)),
            ("auto_backup_retention_count", json!("10")),
            ("max_backups", json!(0)),
            ("max_backups", json!(11)),
            ("max_backups", json!(2.5)),
            ("backup_saves_on_launch", json!(1)),
            ("run_args", json!(12)),
        ] {
            let mut object = serde_json::Map::new();
            object.insert(key.to_string(), value.clone());
            assert!(
                SettingsPatch::parse(&Value::Object(object)).is_err(),
                "应拒绝 {key}={value}"
            );
        }
        let patch = SettingsPatch::parse(&json!({
            "run_args": "-quicktest",
            "launch_via_steam_protocol": true,
            "auto_run_todds_before_launch": true,
            "backup_saves_on_launch": true,
            "auto_backup_retention_count": -1,
            "max_backups": 10,
            "clear_moves_dlc": true
        }))
        .expect("P1 字段均应合法");
        assert_eq!(patch.max_backups, Some(10));
        assert_eq!(patch.auto_backup_retention_count, Some(-1));
        assert_eq!(patch.run_args.as_deref(), Some("-quicktest"));
    }

    #[test]
    fn p4_steam_fields_parse_and_apply() {
        for key in [
            "steamcmd_auto_clear_depot_cache",
            "steam_client_integration",
            "steam_mods_update_check",
        ] {
            let mut object = serde_json::Map::new();
            object.insert(key.to_string(), json!("yes"));
            assert!(
                SettingsPatch::parse(&Value::Object(object)).is_err(),
                "应拒绝非布尔的 {key}"
            );
        }
        let patch = SettingsPatch::parse(&json!({
            "steamcmd_auto_clear_depot_cache": false,
            "steam_client_integration": true,
            "steam_mods_update_check": true
        }))
        .expect("P4 字段均应合法");
        assert!(patch.touches_settings());
        let current = SettingsSummary::defaults(&UiPrefs::default());
        assert!(current.steamcmd_auto_clear_depot_cache);
        let next = patch.apply_to(&current);
        assert!(!next.steamcmd_auto_clear_depot_cache);
        assert!(next.steam_client_integration);
        assert!(next.steam_mods_update_check);
    }

    #[test]
    fn steamcmd_external_fields_parse_and_apply() {
        for (key, value) in [
            ("steamcmd_path", json!(123)),
            ("steamcmd_path", json!("C:/steamcmd\n")),
            ("steamcmd_path", json!("x".repeat(2049))),
            ("steamcmd_validate_downloads", json!("yes")),
            ("steamcmd_delete_before_update", json!(1)),
            ("download_proxy", json!(8080)),
            ("download_proxy", json!("socks5://127.0.0.1:1080")),
            ("download_proxy", json!("http://user:pass@127.0.0.1:8080")),
            ("download_proxy", json!("http://127.0.0.1:8080/a b")),
            ("download_proxy", json!("http://")),
            ("download_proxy", json!("x".repeat(2049))),
            ("steamcmd_download_url", json!("ftp://mirror/steamcmd.zip")),
            (
                "steamcmd_download_url",
                json!("https://mirror/steamcmd.zip?token=abc\n"),
            ),
            (
                "steamcmd_download_url",
                json!("https://user@mirror/steamcmd.zip"),
            ),
        ] {
            let mut object = serde_json::Map::new();
            object.insert(key.to_string(), value.clone());
            assert!(
                SettingsPatch::parse(&Value::Object(object)).is_err(),
                "应拒绝 {key}={value}"
            );
        }
        let patch = SettingsPatch::parse(&json!({
            "steamcmd_path": "  C:/steamcmd  ",
            "download_proxy": "  http://127.0.0.1:7890  ",
            "steamcmd_download_url": "https://mirror.example/steamcmd.zip",
            "steamcmd_validate_downloads": false,
            "steamcmd_delete_before_update": true
        }))
        .expect("SteamCMD 外部集成字段均应合法");
        assert!(patch.touches_settings());
        let current = SettingsSummary::defaults(&UiPrefs::default());
        assert_eq!(current.steamcmd_path, "");
        assert_eq!(current.download_proxy, "");
        assert_eq!(current.steamcmd_download_url, "");
        assert!(current.steamcmd_validate_downloads);
        assert!(!current.steamcmd_delete_before_update);
        let next = patch.apply_to(&current);
        assert_eq!(next.steamcmd_path, "C:/steamcmd");
        assert_eq!(next.download_proxy, "http://127.0.0.1:7890");
        assert_eq!(
            next.steamcmd_download_url,
            "https://mirror.example/steamcmd.zip"
        );
        assert!(!next.steamcmd_validate_downloads);
        assert!(next.steamcmd_delete_before_update);
        let cleared =
            SettingsPatch::parse(&json!({ "download_proxy": "", "steamcmd_download_url": "  " }))
                .expect("空串可清除");
        let cleared = cleared.apply_to(&next);
        assert_eq!(cleared.download_proxy, "");
        assert_eq!(cleared.steamcmd_download_url, "");
    }

    #[test]
    fn todds_and_steam_apikey_fields_parse_and_apply() {
        for (key, value) in [
            ("todds_path", json!(123)),
            ("todds_path", json!("C:/todds\n")),
            ("todds_path", json!("x".repeat(2049))),
            ("todds_preset", json!("fast")),
            ("todds_preset", json!(1)),
            ("todds_custom_command", json!("-p\n")),
            ("todds_custom_command", json!("x".repeat(2049))),
            ("todds_active_mods_target", json!("yes")),
            ("todds_dry_run", json!(1)),
            ("todds_overwrite", json!("no")),
            ("auto_delete_orphaned_dds", json!(0)),
            ("steam_apikey", json!(123)),
            ("steam_apikey", json!("short")),
            ("steam_apikey", json!("0123456789abcdef0123456789abcde\n")),
        ] {
            let mut object = serde_json::Map::new();
            object.insert(key.to_string(), value.clone());
            assert!(
                SettingsPatch::parse(&Value::Object(object)).is_err(),
                "应拒绝 {key}={value}"
            );
        }

        let patch = SettingsPatch::parse(&json!({
            "todds_path": "  C:/todds  ",
            "todds_preset": " custom ",
            "todds_custom_command": " -p -t 4 ",
            "todds_active_mods_target": false,
            "todds_dry_run": true,
            "todds_overwrite": true,
            "auto_delete_orphaned_dds": true,
            "steam_apikey": "  0123456789abcdef0123456789abcdef  "
        }))
        .expect("TODDS 与 API key 字段均应合法");
        assert!(patch.touches_settings());
        let current = SettingsSummary::defaults(&UiPrefs::default());
        assert_eq!(current.todds_path, "");
        assert_eq!(current.todds_preset, "optimized");
        let next = patch.apply_to(&current);
        assert_eq!(next.todds_path, "C:/todds");
        assert_eq!(next.todds_preset, "custom");
        assert_eq!(next.todds_custom_command, "-p -t 4");
        assert!(!next.todds_active_mods_target);
        assert!(next.todds_dry_run);
        assert!(next.todds_overwrite);
        assert!(next.auto_delete_orphaned_dds);

        // steam_apikey 只写：摘要 JSON 里绝不出现该键与值（H12）。
        let serialized = serde_json::to_string(&next).expect("摘要可序列化");
        assert!(!serialized.contains("steam_apikey"), "{serialized}");
        assert!(
            !serialized.contains("0123456789abcdef0123456789abcdef"),
            "{serialized}"
        );

        // 空串表示清除。
        let clear = SettingsPatch::parse(&json!({ "steam_apikey": "  " })).expect("空串合法");
        assert_eq!(clear.steam_apikey.as_deref(), Some(""));
    }

    #[test]
    fn p2_external_fields_parse_and_apply() {
        for (key, value) in [
            ("external_steam_metadata_source", json!("Configured Path")),
            ("external_steam_metadata_source", json!("Nope")),
            (
                "external_steam_metadata_url",
                json!("https://example.com\n"),
            ),
            ("external_steam_metadata_url", json!(123)),
            ("external_steam_metadata_url", json!("x".repeat(2049))),
        ] {
            let mut object = serde_json::Map::new();
            object.insert(key.to_string(), value.clone());
            assert!(
                SettingsPatch::parse(&Value::Object(object)).is_err(),
                "应拒绝 {key}={value}"
            );
        }

        let patch = SettingsPatch::parse(&json!({
            "external_steam_metadata_source": "Configured file path",
            "external_steam_metadata_file_path": " /tmp/steamDB.json ",
            "external_use_this_instead_metadata_source": "Disabled"
        }))
        .expect("合法外部字段补丁");
        assert!(patch.touches_settings());
        let current = SettingsSummary::defaults(&UiPrefs::default());
        let next = patch.apply_to(&current);
        assert_eq!(next.external_steam_metadata_source, "Configured file path");
        assert_eq!(
            next.external_steam_metadata_file_path,
            " /tmp/steamDB.json "
        );
        assert_eq!(next.external_use_this_instead_metadata_source, "Disabled");
        assert_eq!(
            next.external_community_rules_metadata_source,
            "Configured URL"
        );
    }

    #[test]
    fn external_sources_validate_final_combination() {
        let mut settings = Settings::default();
        assert!(validate_external_sources(&settings).is_ok());

        settings.external_steam_metadata_url = "  ".to_string();
        assert!(validate_external_sources(&settings).is_err());
        settings.external_steam_metadata_source = "Disabled".to_string();
        assert!(
            validate_external_sources(&settings).is_ok(),
            "Disabled 不校验其它字段"
        );

        settings.external_steam_metadata_source = "Configured URL".to_string();
        settings.external_steam_metadata_url = "ftp://example.com/a.zip".to_string();
        assert!(validate_external_sources(&settings).is_err());

        settings.external_steam_metadata_source = "Configured git repository".to_string();
        settings.external_steam_metadata_repo = String::new();
        assert!(validate_external_sources(&settings).is_err());
        settings.external_steam_metadata_repo = "git@github.com:RimSort/Steam.git".to_string();
        assert!(validate_external_sources(&settings).is_ok());

        settings.external_steam_metadata_source = "Configured file path".to_string();
        settings.external_steam_metadata_file_path = "  ".to_string();
        assert!(validate_external_sources(&settings).is_err());
        settings.external_steam_metadata_file_path = "/tmp/steamDB.json".to_string();
        assert!(validate_external_sources(&settings).is_ok());

        // 旧值在摘要里归一成 Configured file path。
        settings.external_community_rules_metadata_source = "Configured Path".to_string();
        let summary = SettingsSummary::from_settings(&settings, &UiPrefs::default());
        assert_eq!(
            summary.external_community_rules_metadata_source,
            "Configured file path"
        );
    }
}
