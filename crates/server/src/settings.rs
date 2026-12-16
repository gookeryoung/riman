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

/// 通过校验的 `PATCH /api/settings` 请求；只含白名单字段。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SettingsPatch {
    pub theme: Option<UiTheme>,
    pub locale: Option<&'static str>,
    pub mod_type_filter: Option<bool>,
    pub show_tags: Option<bool>,
    pub show_startup_impact: Option<bool>,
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
    }

    /// 在当前摘要上叠加补丁，得到响应与内存快照的新值。
    pub fn apply_to(&self, current: &SettingsSummary) -> SettingsSummary {
        SettingsSummary {
            theme: self.theme.unwrap_or(current.theme),
            locale: self.locale.unwrap_or(current.locale),
            mod_type_filter: self.mod_type_filter.unwrap_or(current.mod_type_filter),
            show_tags: self.show_tags.unwrap_or(current.show_tags),
            show_startup_impact: self
                .show_startup_impact
                .unwrap_or(current.show_startup_impact),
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
        }
    }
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
        if patch.run_args.is_some() || patch.launch_via_steam_protocol.is_some() {
            let has_non_default = patch
                .run_args
                .as_deref()
                .is_some_and(|args| !args.trim().is_empty())
                || patch.launch_via_steam_protocol == Some(true);
            let current_name = settings.current_instance.clone();
            match settings.instances.get_mut(&current_name) {
                Some(instance) => {
                    if let Some(value) = &patch.run_args {
                        instance.run_args = value.clone();
                    }
                    if let Some(value) = patch.launch_via_steam_protocol {
                        instance.launch_via_steam_protocol = value;
                    }
                }
                None if has_non_default => {
                    return Err(ApiError::conflict(
                        "当前没有活动实例，无法保存启动参数或启动方式",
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
}
