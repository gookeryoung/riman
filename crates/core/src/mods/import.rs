//! 外部模组列表（ModsConfig / `.rws` 存档 / 工坊合集 / Rentry）与当前扫描结果匹配。
//!
//! 口径对齐 Python `metadata_controller.get_mods_from_list`：packageId 小写比较，
//! `_steam` 后缀按来源优先级挑候选；无效模组进 `skipped`，未安装进 `missing`。

use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;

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
}

/// 匹配结果：`active_paths` 供调用方替换内存激活顺序，摘要返回前端。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModImportPlan {
    pub active_paths: Vec<PathBuf>,
    pub summary: ModImportSummary,
}

/// 把外部 packageId 列表匹配到当前扫描结果。
///
/// `package_ids` 允许重复与大小写差异；`_steam` 后缀会同时尝试去除后的 id。
pub fn resolve_import(mods: &[ListedMod], package_ids: &[String]) -> ModImportPlan {
    let mut active_paths = Vec::new();
    let mut active_hashes = Vec::new();
    let mut active_path_set: BTreeSet<PathBuf> = BTreeSet::new();
    let mut missing = Vec::new();
    let mut missing_seen = HashSet::new();
    let mut skipped = Vec::new();
    let mut skipped_seen = HashSet::new();

    for raw_id in package_ids {
        let normalized = raw_id.to_lowercase();
        let is_steam = normalized.contains("_steam");
        let target = normalized.replace("_steam", "");
        let mut candidates: Vec<&ListedMod> = mods
            .iter()
            .filter(|item| item.valid && mod_matches(item, &normalized, &target, is_steam))
            .collect();
        if candidates.is_empty() {
            let invalid = mods
                .iter()
                .any(|item| !item.valid && mod_matches(item, &normalized, &target, is_steam));
            if invalid {
                if skipped_seen.insert(normalized) {
                    skipped.push(raw_id.clone());
                }
            } else if missing_seen.insert(normalized) {
                missing.push(raw_id.clone());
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
        if active_path_set.insert(chosen.path.clone()) {
            active_paths.push(chosen.path.clone());
            active_hashes.push(chosen.path_hash.clone());
        }
    }

    let inactive = mods
        .iter()
        .filter(|item| !active_path_set.contains(&item.path))
        .map(|item| item.path_hash.clone())
        .collect();

    ModImportPlan {
        active_paths,
        summary: ModImportSummary {
            active: active_hashes,
            inactive,
            missing,
            skipped,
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
}
