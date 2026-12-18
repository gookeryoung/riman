//! 外部模组列表（ModsConfig / `.rws` 存档 / 工坊合集 / Rentry）与当前扫描结果匹配。
//!
//! 口径对齐 Python `metadata_controller.get_mods_from_list`：packageId 小写比较，
//! `_steam` 后缀按来源优先级挑候选；无效模组进 `skipped`，未安装进 `missing`。
//! ADR 0039 P0 起支持 `replace` / `append` 两种导入模式与缺失项元数据。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::mods::model::{ListedMod, ModType};

const SOURCE_PRIORITY_STEAM: &[ModType] = &[
    ModType::SteamWorkshop,
    ModType::Local,
    ModType::SteamCmd,
    ModType::Git,
    ModType::Ludeon,
    ModType::Unknown,
];

const SOURCE_PRIORITY_DEFAULT: &[ModType] = &[
    ModType::Ludeon,
    ModType::Local,
    ModType::SteamCmd,
    ModType::Git,
    ModType::SteamWorkshop,
    ModType::Unknown,
];

/// 导入模式（ADR 0039 D2）：缺省 `replace`，`append` 只追加未激活的有效模组。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportMode {
    Replace,
    Append,
}

/// 外部列表中的一条记录：packageId 必填，名称与工坊编号可来自分享清单。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModImportItem {
    pub package_id: String,
    pub name: Option<String>,
    pub published_file_id: Option<String>,
}

impl ModImportItem {
    /// 从纯 packageId（ModsConfig / `.rws`）构造，无名称与工坊编号。
    pub fn from_package_id(package_id: impl Into<String>) -> Self {
        Self {
            package_id: package_id.into(),
            name: None,
            published_file_id: None,
        }
    }
}

/// 未安装项的展示信息；与 `missing` 去重列表一一对应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModImportMissingItem {
    pub package_id: String,
    pub name: Option<String>,
    pub published_file_id: Option<String>,
}

/// 导入摘要；`active` / `inactive` 只含 `path_hash`，`missing` / `skipped` 为原始 packageId。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModImportSummary {
    /// 匹配并启用的模组（按导入列表顺序去重）。
    pub active: Vec<String>,
    /// 其余已扫模组（按扫描顺序）。
    pub inactive: Vec<String>,
    /// 未匹配到任何已安装模组的 packageId（去重保序）。
    pub missing: Vec<String>,
    /// 匹配到但扫描无效的 packageId（去重保序）。
    pub skipped: Vec<String>,
    /// `append` 新增的 `path_hash`（按导入顺序）；`replace` 为空。
    pub appended: Vec<String>,
    /// `append` 时已在激活列表里的 `path_hash`；`replace` 为空。
    pub already_active: Vec<String>,
    /// 缺失项元数据（名称 / 工坊编号来自分享清单，其余为 `None`）。
    pub missing_items: Vec<ModImportMissingItem>,
}

/// 匹配结果：`active_paths` 供调用方更新内存激活顺序，摘要返回前端。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModImportPlan {
    pub active_paths: Vec<PathBuf>,
    pub summary: ModImportSummary,
}

/// 把外部 packageId 列表匹配到当前扫描结果（等价于 `replace` 模式）。
///
/// `package_ids` 允许重复与大小写差异；`_steam` 后缀会同时尝试去除后的 id。
pub fn resolve_import(mods: &[ListedMod], package_ids: &[String]) -> ModImportPlan {
    let items: Vec<ModImportItem> = package_ids
        .iter()
        .cloned()
        .map(ModImportItem::from_package_id)
        .collect();
    resolve_import_with_mode(mods, &items, &[], ImportMode::Replace)
}

/// 按指定模式把外部条目匹配到当前扫描结果（ADR 0039 D2）。
///
/// `append` 保留 `existing_active` 原有顺序，只把未激活且有效的已匹配模组按导入顺序
/// 追加到末尾；已激活项进 `already_active`，重复项去重。
pub fn resolve_import_with_mode(
    mods: &[ListedMod],
    items: &[ModImportItem],
    existing_active: &[PathBuf],
    mode: ImportMode,
) -> ModImportPlan {
    let mut matched_paths = Vec::new();
    let mut matched_hashes = Vec::new();
    let mut matched_path_set: BTreeSet<PathBuf> = BTreeSet::new();
    let mut appended_paths = Vec::new();
    let mut appended_hashes = Vec::new();
    let mut appended_set: HashSet<PathBuf> = HashSet::new();
    let mut already_hashes = Vec::new();
    let mut already_set: HashSet<PathBuf> = HashSet::new();
    let existing_set: BTreeSet<PathBuf> = existing_active.iter().cloned().collect();
    let mut missing = Vec::new();
    let mut missing_items = Vec::new();
    let mut missing_seen = HashSet::new();
    let mut skipped = Vec::new();
    let mut skipped_seen = HashSet::new();

    for item in items {
        let raw_id = &item.package_id;
        let normalized = raw_id.to_lowercase();
        let is_steam = normalized.contains("_steam");
        let target = normalized.replace("_steam", "");
        let mut candidates: Vec<&ListedMod> = mods
            .iter()
            .filter(|candidate| {
                candidate.valid && mod_matches(candidate, &normalized, &target, is_steam)
            })
            .collect();
        if candidates.is_empty() {
            let invalid = mods.iter().any(|candidate| {
                !candidate.valid && mod_matches(candidate, &normalized, &target, is_steam)
            });
            if invalid {
                if skipped_seen.insert(normalized) {
                    skipped.push(raw_id.clone());
                }
            } else if missing_seen.insert(normalized) {
                missing.push(raw_id.clone());
                missing_items.push(ModImportMissingItem {
                    package_id: raw_id.clone(),
                    name: item
                        .name
                        .as_deref()
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .map(str::to_string),
                    published_file_id: item
                        .published_file_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|id| !id.is_empty() && id.chars().all(|ch| ch.is_ascii_digit()))
                        .map(str::to_string),
                });
            }
            continue;
        }
        let priority = if is_steam {
            SOURCE_PRIORITY_STEAM
        } else {
            SOURCE_PRIORITY_DEFAULT
        };
        candidates.sort_by(|left, right| {
            let left_rank = priority
                .iter()
                .position(|kind| *kind == left.mod_type)
                .unwrap_or(priority.len());
            let right_rank = priority
                .iter()
                .position(|kind| *kind == right.mod_type)
                .unwrap_or(priority.len());
            left_rank
                .cmp(&right_rank)
                .then_with(|| left.path.cmp(&right.path))
        });
        let chosen = candidates[0];
        match mode {
            ImportMode::Replace => {
                if matched_path_set.insert(chosen.path.clone()) {
                    matched_paths.push(chosen.path.clone());
                    matched_hashes.push(chosen.path_hash.clone());
                }
            }
            ImportMode::Append => {
                if existing_set.contains(&chosen.path) {
                    if already_set.insert(chosen.path.clone()) {
                        already_hashes.push(chosen.path_hash.clone());
                    }
                } else if appended_set.insert(chosen.path.clone()) {
                    appended_paths.push(chosen.path.clone());
                    appended_hashes.push(chosen.path_hash.clone());
                }
            }
        }
    }

    let final_paths = match mode {
        ImportMode::Replace => matched_paths,
        ImportMode::Append => {
            let mut paths = existing_active.to_vec();
            paths.extend(appended_paths);
            paths
        }
    };
    let final_set: BTreeSet<PathBuf> = final_paths.iter().cloned().collect();
    let active = match mode {
        ImportMode::Replace => matched_hashes,
        ImportMode::Append => {
            let hashes: HashMap<&Path, &str> = mods
                .iter()
                .map(|item| (item.path.as_path(), item.path_hash.as_str()))
                .collect();
            final_paths
                .iter()
                .filter_map(|path| hashes.get(path.as_path()).map(|hash| (*hash).to_string()))
                .collect()
        }
    };
    let inactive = mods
        .iter()
        .filter(|item| !final_set.contains(&item.path))
        .map(|item| item.path_hash.clone())
        .collect();

    ModImportPlan {
        active_paths: final_paths,
        summary: ModImportSummary {
            active,
            inactive,
            missing,
            skipped,
            appended: appended_hashes,
            already_active: already_hashes,
            missing_items,
        },
    }
}

fn mod_matches(item: &ListedMod, normalized: &str, target: &str, is_steam: bool) -> bool {
    let Some(package_id) = item.package_id() else {
        return false;
    };
    let lower = package_id.key();
    lower == normalized || (is_steam && lower == target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::model::{AboutXml, InvalidReason, ListedMod, ModType, Rules};
    use crate::mods::package_id::PackageId;

    fn listed(name: &str, package_id: Option<&str>, mod_type: ModType, valid: bool) -> ListedMod {
        let about = package_id.map(|raw| AboutXml {
            package_id: PackageId::new(raw),
            name: name.to_owned(),
            authors: Vec::new(),
            mod_version: None,
            supported_versions: Vec::new(),
            url: None,
            description: None,
            mod_icon_path: None,
            rules: Rules::default(),
        });
        ListedMod {
            path: PathBuf::from(format!("/mods/{name}")),
            path_hash: format!("hash-{name}"),
            mod_type,
            published_file_id: None,
            about,
            valid,
            invalid_reason: if valid {
                None
            } else {
                Some(InvalidReason::MissingAbout)
            },
        }
    }

    fn item(package_id: &str, name: Option<&str>, pfid: Option<&str>) -> ModImportItem {
        ModImportItem {
            package_id: package_id.to_string(),
            name: name.map(str::to_string),
            published_file_id: pfid.map(str::to_string),
        }
    }

    #[test]
    fn matches_case_insensitively_and_reports_missing_skipped() {
        let mods = vec![
            listed("rimworld", Some("Ludeon.RimWorld"), ModType::Ludeon, true),
            listed("broken", Some("brk.mod"), ModType::Local, false),
            listed("a", Some("auth.modA"), ModType::Local, true),
        ];
        let ids = vec![
            "ludeon.rimworld".to_string(),
            "BRK.MOD".to_string(),
            "auth.moda".to_string(),
            "auth.moda".to_string(),
            "nope.mod".to_string(),
        ];
        let plan = resolve_import(&mods, &ids);
        assert_eq!(
            plan.active_paths,
            vec![PathBuf::from("/mods/rimworld"), PathBuf::from("/mods/a")]
        );
        assert_eq!(plan.summary.active, vec!["hash-rimworld", "hash-a"]);
        assert_eq!(plan.summary.inactive, vec!["hash-broken"]);
        assert_eq!(plan.summary.missing, vec!["nope.mod"]);
        assert_eq!(plan.summary.skipped, vec!["BRK.MOD"]);
        assert_eq!(plan.summary.appended, Vec::<String>::new());
        assert_eq!(plan.summary.already_active, Vec::<String>::new());
        assert_eq!(
            plan.summary.missing_items,
            vec![ModImportMissingItem {
                package_id: "nope.mod".to_string(),
                name: None,
                published_file_id: None,
            }]
        );
    }

    #[test]
    fn steam_suffix_prefers_workshop_copy() {
        let mods = vec![
            listed("local", Some("someone.mod"), ModType::Local, true),
            listed(
                "workshop",
                Some("someone.mod"),
                ModType::SteamWorkshop,
                true,
            ),
        ];
        let plan = resolve_import(&mods, &["someone.mod_steam".to_string()]);
        assert_eq!(plan.active_paths, vec![PathBuf::from("/mods/workshop")]);
    }

    #[test]
    fn append_preserves_existing_order_and_is_idempotent() {
        let mods = vec![
            listed("a", Some("a.mod"), ModType::Local, true),
            listed("b", Some("b.mod"), ModType::Local, true),
            listed("c", Some("c.mod"), ModType::Local, true),
            listed("broken", Some("broken.mod"), ModType::Local, false),
        ];
        let existing = vec![PathBuf::from("/mods/a")];
        let items = vec![
            item("b.mod", Some("B"), Some("123")),
            item("A.MOD", None, None),
            item("broken.mod", None, None),
            item("missing.mod", Some("Missing"), Some("456")),
            item("b.mod", None, None),
        ];
        let plan = resolve_import_with_mode(&mods, &items, &existing, ImportMode::Append);
        assert_eq!(
            plan.active_paths,
            vec![PathBuf::from("/mods/a"), PathBuf::from("/mods/b")]
        );
        assert_eq!(plan.summary.active, vec!["hash-a", "hash-b"]);
        assert_eq!(plan.summary.inactive, vec!["hash-c", "hash-broken"]);
        assert_eq!(plan.summary.appended, vec!["hash-b"]);
        assert_eq!(plan.summary.already_active, vec!["hash-a"]);
        assert_eq!(plan.summary.skipped, vec!["broken.mod"]);
        assert_eq!(plan.summary.missing, vec!["missing.mod"]);
        assert_eq!(
            plan.summary.missing_items,
            vec![ModImportMissingItem {
                package_id: "missing.mod".to_string(),
                name: Some("Missing".to_string()),
                published_file_id: Some("456".to_string()),
            }]
        );

        let again = resolve_import_with_mode(&mods, &items, &plan.active_paths, ImportMode::Append);
        assert_eq!(again.active_paths, plan.active_paths);
        assert_eq!(again.summary.appended, Vec::<String>::new());
        assert_eq!(again.summary.already_active, vec!["hash-b", "hash-a"]);
    }
}
