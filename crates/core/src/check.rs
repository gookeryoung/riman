//! 模组健康检查：同时扫描活动与未活动模组，汇总依赖、冲突、加载顺序与无效条目问题。
//!
//! 领域结果带 `PathBuf` 供服务端映射为 `path_hash`；HTTP 视图与脱敏在 `crates/server`（I4 / H5）。
//! 规则合并复用排序层的 About → Community → User 口径，环检测复用 [`Sorter`]，避免两套判定分叉。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::mods::{ListedMod, ModDependency, PackageId};
use crate::sort::{ExternalRule, SortError, SortOptions, Sorter, merged_rules};

/// 依赖问题的类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DependencyIssueKind {
    /// 本地没有安装任何满足条件的模组（含备选 packageId）。
    NotInstalled,
    /// 本地已安装，但活动列表里没有启用。
    NotActive,
}

/// 一条依赖问题：活动模组依赖未启用 / 未安装，或未活动模组依赖未安装。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyIssue {
    pub owner: PackageId,
    pub owner_path: PathBuf,
    pub declared: PackageId,
    pub declared_name: Option<String>,
    pub kind: DependencyIssueKind,
    /// `NotActive` 时实际命中的本地模组（可能是备选 packageId）。
    pub resolved: Option<PackageId>,
    pub resolved_path: Option<PathBuf>,
}

/// 已安装模组之间的不兼容对（对称去重）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncompatibilityIssue {
    pub left: PackageId,
    pub left_path: PathBuf,
    pub right: PackageId,
    pub right_path: PathBuf,
    /// 两边都在活动列表里；`false` 表示至少一方未活动（潜在冲突）。
    pub both_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LoadOrderKind {
    /// `loadBefore`：当前顺序排在目标之后，违反规则。
    LoadBefore,
    /// `loadAfter`：当前顺序排在目标之前，违反规则。
    LoadAfter,
}

/// 活动列表当前顺序与显式加载顺序规则冲突。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadOrderIssue {
    pub owner: PackageId,
    pub owner_path: PathBuf,
    pub target: PackageId,
    pub target_path: PathBuf,
    pub kind: LoadOrderKind,
}

/// 无效模组条目（缺 About / XML 损坏 / 缺 packageId / 缺名称）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidModIssue {
    pub path: PathBuf,
    pub package_id: Option<PackageId>,
    pub name: String,
    /// 稳定错误码（`InvalidReason::code`），缺省 `missing.about`。
    pub reason: String,
}

/// 同一 packageId 的重复副本；按路径排序后的第一份被保留。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicatePackageIssue {
    pub package_id: PackageId,
    pub kept_path: PathBuf,
    pub kept_name: String,
    pub duplicate_path: PathBuf,
    pub duplicate_name: String,
}

/// 一次检查的完整领域结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckReport {
    pub active_mods: usize,
    pub inactive_mods: usize,
    pub invalid_mods: Vec<InvalidModIssue>,
    pub duplicate_packages: Vec<DuplicatePackageIssue>,
    pub missing_dependencies: Vec<DependencyIssue>,
    pub incompatibilities: Vec<IncompatibilityIssue>,
    pub load_order_violations: Vec<LoadOrderIssue>,
    pub cycles: Vec<Vec<PackageId>>,
    pub unknown_active_paths: usize,
}

/// 检查活动 + 未活动模组。
///
/// `active_order` 是当前激活列表（顺序用于加载顺序冲突检查）；`options` 与排序共享
/// 备选 packageId 与 modDependencies 推断开关。活动模组的依赖按激活集合判定：
/// 已安装但未启用归为 [`DependencyIssueKind::NotActive`]；未活动模组只在依赖完全未安装时报告。
pub fn check(
    mods: &[ListedMod],
    active_order: &[PathBuf],
    options: SortOptions,
    community: &BTreeMap<PackageId, ExternalRule>,
    user: &BTreeMap<PackageId, ExternalRule>,
) -> CheckReport {
    let mut by_path: BTreeMap<&Path, &ListedMod> = BTreeMap::new();
    for listed in mods {
        by_path.entry(listed.path.as_path()).or_insert(listed);
    }
    let active_paths: BTreeSet<&Path> = active_order.iter().map(PathBuf::as_path).collect();

    let mut invalid_mods: Vec<InvalidModIssue> = Vec::new();
    let mut duplicate_packages: Vec<DuplicatePackageIssue> = Vec::new();
    let mut canonical: BTreeMap<PackageId, &ListedMod> = BTreeMap::new();
    let mut canonical_by_path: BTreeMap<&Path, &ListedMod> = BTreeMap::new();

    for listed in by_path.values().copied() {
        if !listed.valid || listed.about.is_none() {
            let reason = listed
                .invalid_reason
                .as_ref()
                .map(|reason| reason.code().to_string())
                .unwrap_or_else(|| "missing.about".to_string());
            let package_id = if reason == "missing.packageid" {
                None
            } else {
                listed.package_id().cloned()
            };
            invalid_mods.push(InvalidModIssue {
                path: listed.path.clone(),
                package_id,
                name: listed.name().to_string(),
                reason,
            });
            continue;
        }
        let Some(about) = listed.about.as_ref() else {
            continue;
        };
        if let Some(kept) = canonical.get(&about.package_id).copied() {
            duplicate_packages.push(DuplicatePackageIssue {
                package_id: about.package_id.clone(),
                kept_path: kept.path.clone(),
                kept_name: kept.name().to_string(),
                duplicate_path: listed.path.clone(),
                duplicate_name: listed.name().to_string(),
            });
            continue;
        }
        canonical.insert(about.package_id.clone(), listed);
        canonical_by_path.insert(listed.path.as_path(), listed);
    }

    let mut active_path_index: BTreeMap<&Path, usize> = BTreeMap::new();
    let mut active_package_index: BTreeMap<PackageId, usize> = BTreeMap::new();
    for (index, path) in active_order.iter().enumerate() {
        let path = path.as_path();
        if active_path_index.contains_key(path) {
            continue;
        }
        let Some(listed) = canonical_by_path.get(path).copied() else {
            continue;
        };
        active_path_index.insert(path, index);
        if let Some(package_id) = listed.package_id() {
            active_package_index.insert(package_id.clone(), index);
        }
    }

    let active_ids: BTreeSet<PackageId> = active_package_index.keys().cloned().collect();
    let installed_ids: BTreeSet<PackageId> = canonical.keys().cloned().collect();
    let active_mods = active_package_index.len();
    let inactive_mods = by_path.len().saturating_sub(active_mods);
    let unknown_active_paths = active_paths
        .iter()
        .filter(|path| !by_path.contains_key(*path))
        .count();

    let mut missing_dependencies: Vec<DependencyIssue> = Vec::new();
    let mut incompatible_pairs: BTreeSet<(PackageId, PackageId)> = BTreeSet::new();
    let mut load_order_violations: Vec<LoadOrderIssue> = Vec::new();

    for listed in canonical.values().copied() {
        let Some(about) = listed.about.as_ref() else {
            continue;
        };
        let package_id = &about.package_id;
        let owner_active = active_path_index.contains_key(listed.path.as_path());
        let merged = merged_rules(
            &about.rules,
            community.get(package_id),
            user.get(package_id),
        );

        for dependency in merged.dependencies.values() {
            let declared = &dependency.package_id;
            let alternatives = &dependency.alternative_package_ids;
            if owner_active {
                if satisfied_in(&active_ids, declared, alternatives, options) {
                    continue;
                }
                if let Some(resolved) = installed_match(&canonical, declared, alternatives, options)
                {
                    missing_dependencies.push(DependencyIssue {
                        owner: package_id.clone(),
                        owner_path: listed.path.clone(),
                        declared: declared.clone(),
                        declared_name: display_name(dependency),
                        kind: DependencyIssueKind::NotActive,
                        resolved: resolved.package_id().cloned(),
                        resolved_path: Some(resolved.path.clone()),
                    });
                } else {
                    missing_dependencies.push(DependencyIssue {
                        owner: package_id.clone(),
                        owner_path: listed.path.clone(),
                        declared: declared.clone(),
                        declared_name: display_name(dependency),
                        kind: DependencyIssueKind::NotInstalled,
                        resolved: None,
                        resolved_path: None,
                    });
                }
            } else if !satisfied_in(&installed_ids, declared, alternatives, options) {
                missing_dependencies.push(DependencyIssue {
                    owner: package_id.clone(),
                    owner_path: listed.path.clone(),
                    declared: declared.clone(),
                    declared_name: display_name(dependency),
                    kind: DependencyIssueKind::NotInstalled,
                    resolved: None,
                    resolved_path: None,
                });
            }
        }

        for other in &merged.incompatible_with {
            if other == package_id || !canonical.contains_key(other) {
                continue;
            }
            let pair = if package_id < other {
                (package_id.clone(), other.clone())
            } else {
                (other.clone(), package_id.clone())
            };
            incompatible_pairs.insert(pair);
        }

        if let Some(&owner_index) = active_path_index.get(listed.path.as_path()) {
            for target in &merged.load_before {
                if target == package_id {
                    continue;
                }
                if let Some(&target_index) = active_package_index.get(target)
                    && owner_index >= target_index
                    && let Some(target_mod) = canonical.get(target).copied()
                {
                    load_order_violations.push(LoadOrderIssue {
                        owner: package_id.clone(),
                        owner_path: listed.path.clone(),
                        target: target.clone(),
                        target_path: target_mod.path.clone(),
                        kind: LoadOrderKind::LoadBefore,
                    });
                }
            }
            for target in &merged.load_after {
                if target == package_id {
                    continue;
                }
                if let Some(&target_index) = active_package_index.get(target)
                    && owner_index <= target_index
                    && let Some(target_mod) = canonical.get(target).copied()
                {
                    load_order_violations.push(LoadOrderIssue {
                        owner: package_id.clone(),
                        owner_path: listed.path.clone(),
                        target: target.clone(),
                        target_path: target_mod.path.clone(),
                        kind: LoadOrderKind::LoadAfter,
                    });
                }
            }
        }
    }

    missing_dependencies.sort_by(|left, right| {
        (&left.owner, &left.declared, left.kind)
            .cmp(&(&right.owner, &right.declared, right.kind))
            .then_with(|| left.owner_path.cmp(&right.owner_path))
    });

    let incompatibilities: Vec<IncompatibilityIssue> = incompatible_pairs
        .into_iter()
        .filter_map(|(left, right)| {
            let left_mod = canonical.get(&left).copied()?;
            let right_mod = canonical.get(&right).copied()?;
            let both_active = active_path_index.contains_key(left_mod.path.as_path())
                && active_path_index.contains_key(right_mod.path.as_path());
            Some(IncompatibilityIssue {
                left,
                left_path: left_mod.path.clone(),
                right,
                right_path: right_mod.path.clone(),
                both_active,
            })
        })
        .collect();

    load_order_violations.sort_by(|left, right| {
        (&left.owner, &left.target, left.kind).cmp(&(&right.owner, &right.target, right.kind))
    });

    let active_set: BTreeSet<PathBuf> = active_path_index
        .keys()
        .map(|path| path.to_path_buf())
        .collect();
    let cycles = match Sorter::new(mods, &active_set)
        .with_options(options)
        .with_community_rules(community)
        .with_user_rules(user)
        .sort()
    {
        Ok(_) => Vec::new(),
        Err(SortError::Cycle { cycles }) => cycles,
    };

    CheckReport {
        active_mods,
        inactive_mods,
        invalid_mods,
        duplicate_packages,
        missing_dependencies,
        incompatibilities,
        load_order_violations,
        cycles,
        unknown_active_paths,
    }
}

fn display_name(dependency: &ModDependency) -> Option<String> {
    dependency
        .display_name
        .clone()
        .filter(|name| !name.trim().is_empty())
}

fn satisfied_in(
    ids: &BTreeSet<PackageId>,
    declared: &PackageId,
    alternatives: &[PackageId],
    options: SortOptions,
) -> bool {
    ids.contains(declared)
        || (options.use_alternative_package_ids
            && alternatives
                .iter()
                .any(|alternative| ids.contains(alternative)))
}

fn installed_match<'a>(
    canonical: &BTreeMap<PackageId, &'a ListedMod>,
    declared: &PackageId,
    alternatives: &[PackageId],
    options: SortOptions,
) -> Option<&'a ListedMod> {
    if let Some(listed) = canonical.get(declared).copied() {
        return Some(listed);
    }
    if options.use_alternative_package_ids {
        for alternative in alternatives {
            if let Some(listed) = canonical.get(alternative).copied() {
                return Some(listed);
            }
        }
    }
    None
}
