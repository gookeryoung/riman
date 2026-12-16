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
        }
    }

    /// 设置文件读不出来时的兜底：`Settings::default()` 的字段 + 已存的界面偏好。
    pub fn defaults(prefs: &UiPrefs) -> Self {
        Self::from_settings(&Settings::default(), prefs)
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
        }
    }
}

fn expect_str<'a>(key: &str, value: &'a Value) -> Result<&'a str, String> {
    value.as_str().ok_or_else(|| format!("{key} 必须是字符串"))
}

fn expect_bool(key: &str, value: &Value) -> Result<bool, String> {
    value.as_bool().ok_or_else(|| format!("{key} 必须是布尔值"))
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
    }
}
