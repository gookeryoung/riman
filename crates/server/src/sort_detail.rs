//! 排序警告的前端脱敏视图（ADR 0012 D6 / I4）。
//!
//! `SortWarnings` 是领域层结构，带 `PathBuf`（无效模组、未知激活路径）。HTTP 面不能
//! 下发绝对路径：无效模组映射为 `path_hash`，未知激活路径只回数量。该模块只做协议
//! 视图，不产生新的排序规则（H5）。

use std::collections::HashMap;
use std::path::Path;

use rimsort_core::hash::path_hash;
use rimsort_core::sort::{InvalidModReason, SortWarnings};
use rimsort_core::{ListedMod, PackageId};
use serde::Serialize;

/// `Task.detail` 的排序警告视图（`apps/desktop/src/lib/types.ts` 的 `SortWarningsDetail`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SortWarningsDetail {
    /// `check_dependencies_on_sort=false` 时为空（与 Python 行为一致，不检查缺失依赖）。
    pub missing_dependencies: Vec<MissingDependencyView>,
    pub incompatibilities: Vec<IncompatibilityView>,
    pub invalid_mods: Vec<InvalidModView>,
    /// 未知激活路径只回数量，不下发路径。
    pub unknown_active_paths: usize,
    /// 因与显式规则冲突而丢弃的推断边数量。
    pub ignored_inferred_edges: usize,
    /// 前端判断是否弹警告面板用的总数（已剔除被设置抑制的缺失依赖）。
    pub total: usize,
    /// 排序后的激活顺序与排序前不同；为 `false` 时前端不标未保存。
    pub order_changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MissingDependencyView {
    pub owner_package_id: String,
    pub owner_name: String,
    /// 依赖方已安装时的 `path_hash`，用于跳转详情；未知为 `null`。
    pub owner_id: Option<String>,
    pub declared_package_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IncompatibilityView {
    pub left_package_id: String,
    pub left_name: String,
    pub right_package_id: String,
    pub right_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InvalidModView {
    /// 无效模组的 `path_hash`（不是真实路径）。
    pub id: String,
    /// `missing.about` 或 `duplicate.packageid`。
    pub reason: &'static str,
}

impl SortWarningsDetail {
    pub fn from_warnings(
        warnings: &SortWarnings,
        mods: &[ListedMod],
        check_dependencies_on_sort: bool,
    ) -> Self {
        let mods_by_path: HashMap<&Path, &ListedMod> = mods
            .iter()
            .map(|item| (item.path.as_path(), item))
            .collect();
        let mods_by_package: HashMap<&str, &ListedMod> = mods
            .iter()
            .filter_map(|item| item.package_id().map(|id| (id.as_str(), item)))
            .collect();

        let missing_dependencies: Vec<MissingDependencyView> = if check_dependencies_on_sort {
            warnings
                .missing_dependencies
                .iter()
                .map(|dependency| {
                    let owner = mods_by_package.get(dependency.owner.as_str()).copied();
                    MissingDependencyView {
                        owner_package_id: dependency.owner.as_str().to_string(),
                        owner_name: owner
                            .map(|item| item.name().to_string())
                            .unwrap_or_else(|| dependency.owner.as_str().to_string()),
                        owner_id: owner.map(|item| item.path_hash.clone()),
                        declared_package_id: dependency.declared.as_str().to_string(),
                    }
                })
                .collect()
        } else {
            Vec::new()
        };

        let name_of = |package_id: &PackageId| -> String {
            mods_by_package
                .get(package_id.as_str())
                .map(|item| item.name().to_string())
                .unwrap_or_else(|| package_id.as_str().to_string())
        };

        let incompatibilities: Vec<IncompatibilityView> = warnings
            .incompatibilities
            .iter()
            .map(|(left, right)| IncompatibilityView {
                left_package_id: left.as_str().to_string(),
                left_name: name_of(left),
                right_package_id: right.as_str().to_string(),
                right_name: name_of(right),
            })
            .collect();

        let invalid_mods: Vec<InvalidModView> = warnings
            .invalid_mods
            .iter()
            .map(|invalid| InvalidModView {
                id: mod_id(&invalid.path, &mods_by_path),
                reason: invalid_reason_code(invalid.reason),
            })
            .collect();

        let unknown_active_paths = warnings.unknown_active_paths.len();
        let ignored_inferred_edges = warnings.ignored_inferred_edges;
        let total = missing_dependencies.len()
            + incompatibilities.len()
            + invalid_mods.len()
            + unknown_active_paths
            + ignored_inferred_edges;

        Self {
            missing_dependencies,
            incompatibilities,
            invalid_mods,
            unknown_active_paths,
            ignored_inferred_edges,
            total,
            order_changed: false,
        }
    }
}

fn mod_id(path: &Path, mods_by_path: &HashMap<&Path, &ListedMod>) -> String {
    mods_by_path
        .get(path)
        .map(|item| item.path_hash.clone())
        .unwrap_or_else(|| path_hash(path))
}

fn invalid_reason_code(reason: InvalidModReason) -> &'static str {
    match reason {
        InvalidModReason::NoAboutXml => "missing.about",
        InvalidModReason::DuplicatePackageId => "duplicate.packageid",
    }
}

/// 便于测试构造：把无效路径映射为 `path_hash`，绝不输出原始路径。
#[cfg(test)]
mod tests {
    use super::*;
    use rimsort_core::sort::{InvalidMod, MissingDependency};
    use rimsort_core::{AboutXml, ModType, Rules};
    use std::path::PathBuf;

    fn listed(path: &str, package_id: &str, name: &str) -> ListedMod {
        ListedMod {
            path: PathBuf::from(path),
            path_hash: path_hash(Path::new(path)),
            mod_type: ModType::Local,
            published_file_id: None,
            about: Some(AboutXml {
                package_id: PackageId::new(package_id),
                name: name.to_string(),
                authors: Vec::new(),
                mod_version: None,
                supported_versions: Vec::new(),
                url: None,
                description: None,
                mod_icon_path: None,
                rules: Rules::default(),
            }),
            valid: true,
            invalid_reason: None,
        }
    }

    #[test]
    fn maps_package_ids_and_path_hashes_without_leaking_paths() {
        let mods = vec![
            listed("C:/Mods/Owner.Mod", "Owner.Mod", "Owner"),
            listed("C:/Mods/Broken.Mod", "Broken.Mod", "Broken"),
        ];
        let warnings = SortWarnings {
            missing_dependencies: vec![MissingDependency {
                owner: PackageId::new("Owner.Mod"),
                declared: PackageId::new("Missing.Lib"),
            }],
            invalid_mods: vec![
                InvalidMod {
                    path: PathBuf::from("C:/Mods/Broken.Mod"),
                    reason: InvalidModReason::NoAboutXml,
                },
                InvalidMod {
                    path: PathBuf::from("C:/Mods/Dupe.Mod"),
                    reason: InvalidModReason::DuplicatePackageId,
                },
            ],
            unknown_active_paths: vec![PathBuf::from("C:/Secret/A"), PathBuf::from("C:/Secret/B")],
            incompatibilities: vec![(PackageId::new("Owner.Mod"), PackageId::new("Broken.Mod"))],
            ignored_inferred_edges: 3,
        };

        let detail = SortWarningsDetail::from_warnings(&warnings, &mods, true);
        assert_eq!(detail.missing_dependencies.len(), 1);
        let missing = &detail.missing_dependencies[0];
        assert_eq!(missing.owner_package_id, "Owner.Mod");
        assert_eq!(missing.owner_name, "Owner");
        assert_eq!(
            missing.owner_id.as_deref(),
            Some(path_hash(Path::new("C:/Mods/Owner.Mod")).as_str())
        );
        assert_eq!(missing.declared_package_id, "Missing.Lib");

        assert_eq!(detail.incompatibilities[0].left_name, "Owner");
        assert_eq!(detail.incompatibilities[0].right_name, "Broken");

        let id = |path: &str| path_hash(Path::new(path));
        assert_eq!(detail.invalid_mods[0].id, id("C:/Mods/Broken.Mod"));
        assert_eq!(detail.invalid_mods[0].reason, "missing.about");
        assert_eq!(detail.invalid_mods[1].id, id("C:/Mods/Dupe.Mod"));
        assert_eq!(detail.invalid_mods[1].reason, "duplicate.packageid");
        assert_eq!(detail.unknown_active_paths, 2);
        assert_eq!(detail.ignored_inferred_edges, 3);
        assert_eq!(detail.total, 1 + 1 + 2 + 2 + 3);

        let json = serde_json::to_string(&detail).expect("序列化");
        assert!(!json.contains("C:/"), "不得泄露真实路径：{json}");
        assert!(!json.contains("Secret"), "不得泄露真实路径：{json}");
    }

    #[test]
    fn dependency_check_off_suppresses_only_missing_dependencies() {
        let mods = vec![listed("C:/Mods/Owner.Mod", "Owner.Mod", "Owner")];
        let warnings = SortWarnings {
            missing_dependencies: vec![MissingDependency {
                owner: PackageId::new("Owner.Mod"),
                declared: PackageId::new("Missing.Lib"),
            }],
            invalid_mods: vec![InvalidMod {
                path: PathBuf::from("C:/Mods/Broken.Mod"),
                reason: InvalidModReason::NoAboutXml,
            }],
            ignored_inferred_edges: 1,
            ..SortWarnings::default()
        };

        let detail = SortWarningsDetail::from_warnings(&warnings, &mods, false);
        assert!(detail.missing_dependencies.is_empty());
        assert_eq!(detail.invalid_mods.len(), 1);
        assert_eq!(detail.total, 1 + 1);
    }
}
