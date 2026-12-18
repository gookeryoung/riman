//! 模组健康检查：同时扫描活动与未活动模组，汇总依赖、冲突、加载顺序与无效条目问题。
//!
//! 领域结果带 `PathBuf` 供服务端映射为 `path_hash`；HTTP 视图与脱敏在 `crates/server`（I4 / H5）。
//! 规则合并复用排序层的 About → Community → User 口径，环检测复用 [`Sorter`]，避免两套判定分叉。

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::db::{Replacement, Replacements};
use crate::mods::{ListedMod, ModDependency, ModsConfig, PackageId};
use crate::sort::{ExternalRule, SortError, SortOptions, Sorter, merged_rules};

/// 问题严重度（ADR 0017 D2）；`Info < Warning < Error`，排序时降序让错误在前。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// 版本兼容问题的类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VersionIssueKind {
    /// `supportedVersions` 非空且不含当前游戏版本 `主.次`。
    VersionMismatch,
    /// Steam 创意工坊条目命中 `UseThisInstead/replacements.json.gz`。
    UseThisInstead,
}

impl VersionIssueKind {
    pub fn code(self) -> &'static str {
        match self {
            Self::VersionMismatch => "version_mismatch",
            Self::UseThisInstead => "use_this_instead",
        }
    }
}

/// 一条版本兼容问题；`replacement` 仅在 `UseThisInstead` 时存在。
#[derive(Debug, Clone, PartialEq)]
pub struct VersionIssue {
    pub path: PathBuf,
    pub package_id: PackageId,
    pub name: String,
    pub code: VersionIssueKind,
    pub supported_versions: Vec<String>,
    pub replacement: Option<Replacement>,
}

/// 实例目录字段角色（`path_missing` 只回角色，不回真实路径）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InstanceDirectory {
    GameFolder,
    ConfigFolder,
    LocalFolder,
    WorkshopFolder,
}

impl InstanceDirectory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GameFolder => "game_folder",
            Self::ConfigFolder => "config_folder",
            Self::LocalFolder => "local_folder",
            Self::WorkshopFolder => "workshop_folder",
        }
    }
}

/// 配置与环境问题的类型（ADR 0017 D3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConfigIssueKind {
    ModsConfigUnreadable,
    UnknownActivePackage,
    DuplicateActiveEntry,
    GameVersionUnknown,
    PathMissing,
}

impl ConfigIssueKind {
    pub fn code(self) -> &'static str {
        match self {
            Self::ModsConfigUnreadable => "mods_config_unreadable",
            Self::UnknownActivePackage => "unknown_active_package",
            Self::DuplicateActiveEntry => "duplicate_active_entry",
            Self::GameVersionUnknown => "game_version_unknown",
            Self::PathMissing => "path_missing",
        }
    }

    pub fn severity(self) -> Severity {
        match self {
            Self::ModsConfigUnreadable => Severity::Error,
            Self::UnknownActivePackage | Self::DuplicateActiveEntry => Severity::Warning,
            Self::GameVersionUnknown | Self::PathMissing => Severity::Info,
        }
    }
}

/// 一条配置与环境问题；全部脱敏，不含真实路径或原始错误文本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigIssue {
    pub code: ConfigIssueKind,
    pub severity: Severity,
    pub package_id: Option<PackageId>,
    pub count: usize,
    pub field: Option<InstanceDirectory>,
}

/// 检查所需的环境输入（ADR 0017 D4）；默认值等价于「未知游戏版本、无辅助库、不做配置诊断」。
#[derive(Debug, Clone, Default)]
pub struct CheckContext {
    /// 当前游戏版本 `主.次`；`None` 表示未知（版本不匹配检查跳过）。
    pub game_version: Option<String>,
    /// `ModIdsToFix.xml` 的小写 packageId 集合（抑制 `version_mismatch`）。
    pub no_version_warning: BTreeSet<String>,
    /// `UseThisInstead/replacements.json.gz`；空表示来源禁用 / 缺失 / 损坏。
    pub replacements: Replacements,
    /// `aux.db` 中 `ignore_warnings = true` 的模组路径（只抑制该模组的警告 / 提示）。
    pub ignored_warning_paths: BTreeSet<PathBuf>,
    /// 已读取的 `ModsConfig.xml`；`None` 表示跳过配置层检查或读取失败。
    pub mods_config: Option<ModsConfig>,
    /// `ModsConfig.xml` 存在但读取 / 解析失败（配置目录不存在归 `PathMissing`，不设本项）。
    pub mods_config_unreadable: bool,
    /// 实例中存在但缺失的目录字段角色。
    pub missing_directories: Vec<InstanceDirectory>,
}

/// 从 `<game_folder>/Version.txt` 与 `ModsConfig.xml` 的 `<version>` 解析 `主.次`。
///
/// 优先 `Version.txt`；缺失或不是数字前缀时回退配置版本；两处都读不出返回 `None`。
pub fn resolve_game_version_major_minor(
    version_txt: Option<&str>,
    mods_config_version: Option<&str>,
) -> Option<String> {
    fn parse(raw: &str) -> Option<String> {
        let mut parts = raw.trim().split('.');
        let major = parts.next()?.trim().parse::<u32>().ok()?;
        let minor = parts.next()?.trim().parse::<u32>().ok()?;
        Some(format!("{major}.{minor}"))
    }
    version_txt
        .and_then(parse)
        .or_else(|| mods_config_version.and_then(parse))
}

/// 模组是否命中版本不匹配：`supportedVersions` 非空且不含当前 `主.次`，
/// 且 packageId 不在 `ModIdsToFix` 抑制集合中（ADR 0017 I4）。
pub fn is_version_mismatch(
    item: &ListedMod,
    game_major_minor: Option<&str>,
    no_version_warning: &BTreeSet<String>,
) -> bool {
    let Some(about) = item.about.as_ref() else {
        return false;
    };
    if about.supported_versions.is_empty() {
        return false;
    }
    let Some(game) = game_major_minor else {
        return false;
    };
    if no_version_warning.contains(about.package_id.key()) {
        return false;
    }
    !about
        .supported_versions
        .iter()
        .any(|version| version.trim() == game)
}

/// 模组命中的 UseThisInstead 替换建议（按 `published_file_id` 查表）。
pub fn replacement_for<'a>(
    item: &ListedMod,
    replacements: &'a Replacements,
) -> Option<&'a Replacement> {
    let pfid = item
        .published_file_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    replacements.get(pfid)
}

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
#[derive(Debug, Clone, Default, PartialEq)]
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
    pub version_issues: Vec<VersionIssue>,
    pub config_issues: Vec<ConfigIssue>,
    pub game_version: Option<String>,
    pub error_count: usize,
    pub warning_count: usize,
    pub info_count: usize,
}

/// 检查活动 + 未活动模组（无环境上下文；等价于 [`check_with_context`] + 默认 [`CheckContext`]）。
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
    check_with_context(
        mods,
        active_order,
        options,
        community,
        user,
        &CheckContext::default(),
    )
}

/// 带环境上下文（游戏版本、辅助库、配置诊断）的活动 + 未活动模组检查（ADR 0017）。
pub fn check_with_context(
    mods: &[ListedMod],
    active_order: &[PathBuf],
    options: SortOptions,
    community: &BTreeMap<PackageId, ExternalRule>,
    user: &BTreeMap<PackageId, ExternalRule>,
    context: &CheckContext,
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

    // 版本兼容（ADR 0017 D3）：只看去重后的规范模组；`ignore_warnings` 只抑制该模组
    // 作为主体的警告 / 提示级条目。
    let mut version_issues: Vec<VersionIssue> = Vec::new();
    for listed in canonical.values().copied() {
        if context
            .ignored_warning_paths
            .contains(listed.path.as_path())
        {
            continue;
        }
        let Some(about) = listed.about.as_ref() else {
            continue;
        };
        if is_version_mismatch(
            listed,
            context.game_version.as_deref(),
            &context.no_version_warning,
        ) {
            version_issues.push(VersionIssue {
                path: listed.path.clone(),
                package_id: about.package_id.clone(),
                name: listed.name().to_string(),
                code: VersionIssueKind::VersionMismatch,
                supported_versions: about.supported_versions.clone(),
                replacement: None,
            });
        }
        if let Some(replacement) = replacement_for(listed, &context.replacements) {
            version_issues.push(VersionIssue {
                path: listed.path.clone(),
                package_id: about.package_id.clone(),
                name: listed.name().to_string(),
                code: VersionIssueKind::UseThisInstead,
                supported_versions: about.supported_versions.clone(),
                replacement: Some(replacement.clone()),
            });
        }
    }
    version_issues.sort_by(|left, right| {
        let left_active = active_path_index.contains_key(left.path.as_path());
        let right_active = active_path_index.contains_key(right.path.as_path());
        right_active
            .cmp(&left_active)
            .then_with(|| left.package_id.cmp(&right.package_id))
            .then_with(|| left.code.cmp(&right.code))
            .then_with(|| left.path.cmp(&right.path))
    });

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

    // 配置与环境诊断（ADR 0017 D3）：`unknown_active_package` 基于已保存的 ModsConfig，
    // 与内存激活路径的 `unknown_active_paths` 相互独立；大小写不敏感按 PackageId 汇总。
    let mut config_issues: Vec<ConfigIssue> = Vec::new();
    if context.mods_config_unreadable {
        config_issues.push(ConfigIssue {
            code: ConfigIssueKind::ModsConfigUnreadable,
            severity: ConfigIssueKind::ModsConfigUnreadable.severity(),
            package_id: None,
            count: 1,
            field: None,
        });
    }
    if let Some(config) = context.mods_config.as_ref() {
        let mut counts: BTreeMap<PackageId, (PackageId, usize)> = BTreeMap::new();
        for entry in config.active_mods() {
            let package_id = entry.package_id().clone();
            if package_id.as_str().trim().is_empty() {
                continue;
            }
            let slot = counts
                .entry(package_id.clone())
                .or_insert_with(|| (package_id, 0));
            slot.1 += 1;
        }
        for (key, (package_id, count)) in counts {
            if count > 1 {
                config_issues.push(ConfigIssue {
                    code: ConfigIssueKind::DuplicateActiveEntry,
                    severity: ConfigIssueKind::DuplicateActiveEntry.severity(),
                    package_id: Some(package_id.clone()),
                    count,
                    field: None,
                });
            }
            if !installed_ids.contains(&key) {
                config_issues.push(ConfigIssue {
                    code: ConfigIssueKind::UnknownActivePackage,
                    severity: ConfigIssueKind::UnknownActivePackage.severity(),
                    package_id: Some(package_id),
                    count,
                    field: None,
                });
            }
        }
    }
    if context.game_version.is_none() {
        config_issues.push(ConfigIssue {
            code: ConfigIssueKind::GameVersionUnknown,
            severity: ConfigIssueKind::GameVersionUnknown.severity(),
            package_id: None,
            count: 1,
            field: None,
        });
    }
    let mut missing_directories = context.missing_directories.clone();
    missing_directories.sort();
    missing_directories.dedup();
    for field in missing_directories {
        config_issues.push(ConfigIssue {
            code: ConfigIssueKind::PathMissing,
            severity: ConfigIssueKind::PathMissing.severity(),
            package_id: None,
            count: 1,
            field: Some(field),
        });
    }
    config_issues.sort_by(|left, right| {
        Reverse(left.severity)
            .cmp(&Reverse(right.severity))
            .then_with(|| left.code.code().cmp(right.code.code()))
            .then_with(|| left.package_id.cmp(&right.package_id))
            .then_with(|| left.field.cmp(&right.field))
    });

    let mut error_count = invalid_mods.len() + cycles.len();
    let mut warning_count = duplicate_packages.len()
        + load_order_violations.len()
        + version_issues.len()
        + unknown_active_paths;
    let mut info_count = 0;
    for issue in &missing_dependencies {
        let owner_active = active_path_index.contains_key(issue.owner_path.as_path());
        if issue.kind == DependencyIssueKind::NotActive || owner_active {
            error_count += 1;
        } else {
            warning_count += 1;
        }
    }
    for issue in &incompatibilities {
        if issue.both_active {
            error_count += 1;
        } else {
            warning_count += 1;
        }
    }
    for issue in &config_issues {
        match issue.severity {
            Severity::Error => error_count += 1,
            Severity::Warning => warning_count += 1,
            Severity::Info => info_count += 1,
        }
    }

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
        version_issues,
        config_issues,
        game_version: context.game_version.clone(),
        error_count,
        warning_count,
        info_count,
    }
}

fn display_name(dependency: &ModDependency) -> Option<String> {
    dependency
        .display_name
        .clone()
        .filter(|name| !name.trim().is_empty())
}

pub(crate) fn satisfied_in(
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

pub(crate) fn installed_match<'a>(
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
