//! 检查结果的一键修复计划（ADR 0037）。
//!
//! 纯领域计算：基于当前检查上下文与排序契约给出「动作列表 + 结果顺序 + 复查结果」，
//! 不修改内存激活列表、不写文件、不改规则库（I1）。动作只覆盖四类有唯一答案的修复：
//! 启用已安装但未启用的依赖（递归闭包）、停用重复副本、以规范副本替换重复副本、按规则重排。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::check::{
    CheckContext, CheckReport, DependencyIssueKind, check_with_context, installed_match,
    satisfied_in,
};
use crate::db::dlc_by_package_id;
use crate::mods::{ListedMod, PackageId};
use crate::sort::{ExternalRule, SortError, SortOptions, Sorter, merged_rules};

/// 一条修复动作（领域形态带路径；HTTP 面映射为 `path_hash`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixPlanAction {
    /// 启用已安装但未启用的依赖；`owner_*` 是第一个需要它的活动模组（按 packageId 升序）。
    Enable {
        path: PathBuf,
        package_id: PackageId,
        name: String,
        owner_path: PathBuf,
        owner_package_id: PackageId,
    },
    /// 规范副本与重复副本都活动时停用重复副本。
    Disable {
        path: PathBuf,
        package_id: PackageId,
        name: String,
    },
    /// 重复副本活动而规范副本未活动时，在同一位置用规范副本替换。
    Replace {
        from_path: PathBuf,
        to_path: PathBuf,
        package_id: PackageId,
        name: String,
    },
    /// 结果顺序相比原顺序有移动；`moved` 是位置变化的原有模组数。
    Reorder { moved: usize },
}

/// 一次修复计划的完整领域结果。
#[derive(Debug, Clone, PartialEq)]
pub struct FixPlan {
    /// 应用全部动作后的完整激活顺序（`actions` 为空时等于输入顺序）。
    pub active: Vec<PathBuf>,
    pub actions: Vec<FixPlanAction>,
    /// 以 `active` 作为激活顺序重跑检查的结果。
    pub after: CheckReport,
}

/// 修复计划的范围筛选（ADR 0037 P1）：按检查类别开关与单条动作排除。
///
/// 默认全部类别开启、不排除任何动作，等价于 P0 的完整计划。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixPlanScope {
    /// 缺失依赖类别（enable 及递归闭包）。
    pub dependencies: bool,
    /// 重复副本类别（disable / replace）。
    pub duplicates: bool,
    /// 加载顺序类别（reorder）；关闭时结果顺序保持未排序的组合顺序。
    pub load_order: bool,
    /// 排除的 enable 动作（按 packageId 规范化键）。
    pub excluded_enables: BTreeSet<PackageId>,
    /// 排除的 disable 动作（按重复副本路径）。
    pub excluded_disables: BTreeSet<PathBuf>,
    /// 排除的 replace 动作（按重复副本 from 路径）。
    pub excluded_replaces: BTreeSet<PathBuf>,
}

impl Default for FixPlanScope {
    fn default() -> Self {
        Self {
            dependencies: true,
            duplicates: true,
            load_order: true,
            excluded_enables: BTreeSet::new(),
            excluded_disables: BTreeSet::new(),
            excluded_replaces: BTreeSet::new(),
        }
    }
}

/// 计算修复计划（I1 只读；I6 确定性）。
pub fn compute_fix_plan(
    mods: &[ListedMod],
    active_order: &[PathBuf],
    options: SortOptions,
    community: &BTreeMap<PackageId, ExternalRule>,
    user: &BTreeMap<PackageId, ExternalRule>,
    context: &CheckContext,
) -> FixPlan {
    compute_fix_plan_scoped(
        mods,
        active_order,
        options,
        community,
        user,
        context,
        &FixPlanScope::default(),
    )
}

/// 按类别开关与单条排除计算部分修复计划（ADR 0037 P1；I1 只读；I6 确定性）。
///
/// 被排除的 enable 同时阻断其依赖闭包；被排除的 disable / replace 保留该副本继续激活；
/// 关闭 `load_order` 时不运行排序。`actions`、`active` 与 `after` 始终彼此一致。
pub fn compute_fix_plan_scoped(
    mods: &[ListedMod],
    active_order: &[PathBuf],
    options: SortOptions,
    community: &BTreeMap<PackageId, ExternalRule>,
    user: &BTreeMap<PackageId, ExternalRule>,
    context: &CheckContext,
    scope: &FixPlanScope,
) -> FixPlan {
    let report = check_with_context(mods, active_order, options, community, user, context);

    // 与 check.rs 相同的规范模组划分：路径排序后的第一份同 packageId 模组为规范副本。
    let mut by_path: BTreeMap<&Path, &ListedMod> = BTreeMap::new();
    for listed in mods {
        by_path.entry(listed.path.as_path()).or_insert(listed);
    }
    let mut canonical: BTreeMap<PackageId, &ListedMod> = BTreeMap::new();
    let mut canonical_by_path: BTreeMap<&Path, &ListedMod> = BTreeMap::new();
    let mut listed_by_path: BTreeMap<&Path, &ListedMod> = BTreeMap::new();
    for listed in by_path.values().copied() {
        listed_by_path.insert(listed.path.as_path(), listed);
        if !listed.valid {
            continue;
        }
        let Some(about) = listed.about.as_ref() else {
            continue;
        };
        if canonical.contains_key(&about.package_id) {
            continue;
        }
        canonical.insert(about.package_id.clone(), listed);
        canonical_by_path.insert(listed.path.as_path(), listed);
    }

    let active_raw: BTreeSet<&Path> = active_order.iter().map(PathBuf::as_path).collect();
    let mut active_pids: BTreeSet<PackageId> = BTreeSet::new();
    for path in active_order {
        if let Some(listed) = canonical_by_path.get(path.as_path())
            && let Some(about) = listed.about.as_ref()
        {
            active_pids.insert(about.package_id.clone());
        }
    }

    // 1) enable：缺失且已安装的依赖，逐层补齐到闭包；not_installed 不启用（I2）。
    // P1：类别关闭或被排除的 packageId 不启用，也不继续展开它的闭包。
    let mut enabled_paths: BTreeSet<PathBuf> = BTreeSet::new();
    let mut enabled_pids: BTreeSet<PackageId> = BTreeSet::new();
    let mut owners: BTreeMap<PackageId, BTreeSet<PackageId>> = BTreeMap::new();
    let mut queue: Vec<PackageId> = Vec::new();

    if scope.dependencies {
        for issue in &report.missing_dependencies {
            if issue.kind != DependencyIssueKind::NotActive || !active_pids.contains(&issue.owner) {
                continue;
            }
            let (Some(resolved_path), Some(resolved_pid)) =
                (issue.resolved_path.as_ref(), issue.resolved.as_ref())
            else {
                continue;
            };
            if !canonical.contains_key(resolved_pid)
                || scope.excluded_enables.contains(resolved_pid)
            {
                continue;
            }
            if enabled_pids.insert(resolved_pid.clone()) {
                enabled_paths.insert(resolved_path.clone());
                active_pids.insert(resolved_pid.clone());
                queue.push(resolved_pid.clone());
            }
            owners
                .entry(resolved_pid.clone())
                .or_default()
                .insert(issue.owner.clone());
        }

        while let Some(pid) = queue.pop() {
            let Some(owner_mod) = canonical.get(&pid).copied() else {
                continue;
            };
            let Some(about) = owner_mod.about.as_ref() else {
                continue;
            };
            let merged = merged_rules(&about.rules, community.get(&pid), user.get(&pid));
            for dependency in merged.dependencies.values() {
                let declared = &dependency.package_id;
                let alternatives = &dependency.alternative_package_ids;
                if satisfied_in(&active_pids, declared, alternatives, options) {
                    continue;
                }
                let Some(found) = installed_match(&canonical, declared, alternatives, options)
                else {
                    continue;
                };
                let Some(found_about) = found.about.as_ref() else {
                    continue;
                };
                let found_pid = found_about.package_id.clone();
                if scope.excluded_enables.contains(&found_pid) {
                    continue;
                }
                if enabled_pids.insert(found_pid.clone()) {
                    enabled_paths.insert(found.path.clone());
                    active_pids.insert(found_pid.clone());
                    queue.push(found_pid.clone());
                }
                owners.entry(found_pid).or_default().insert(pid.clone());
            }
        }
    }

    // 2) disable / replace：处理活动重复副本；跳过 Core 与官方 DLC（I2）。
    // P1：类别关闭时不处理；单条排除的副本保持激活（replace 被排除时不占用替换名额）。
    let mut disabled: BTreeMap<PathBuf, (PackageId, String)> = BTreeMap::new();
    let mut replaced: BTreeMap<PathBuf, (PathBuf, PackageId, String)> = BTreeMap::new();
    let mut replaced_targets: BTreeSet<PathBuf> = BTreeSet::new();
    if scope.duplicates {
        for issue in &report.duplicate_packages {
            if is_protected_package(&issue.package_id) {
                continue;
            }
            let kept_active = active_raw.contains(issue.kept_path.as_path());
            let duplicate_active = active_raw.contains(issue.duplicate_path.as_path());
            if !duplicate_active {
                continue;
            }
            let duplicate_name = listed_by_path
                .get(issue.duplicate_path.as_path())
                .map_or_else(
                    || issue.duplicate_name.clone(),
                    |item| item.name().to_string(),
                );
            if kept_active {
                if !scope.excluded_disables.contains(&issue.duplicate_path) {
                    disabled.insert(
                        issue.duplicate_path.clone(),
                        (issue.package_id.clone(), duplicate_name),
                    );
                }
            } else if !scope.excluded_replaces.contains(&issue.duplicate_path) {
                if replaced_targets.insert(issue.kept_path.clone()) {
                    replaced.insert(
                        issue.duplicate_path.clone(),
                        (
                            issue.kept_path.clone(),
                            issue.package_id.clone(),
                            duplicate_name,
                        ),
                    );
                } else if !scope.excluded_disables.contains(&issue.duplicate_path) {
                    // 同一 packageId 已有一份重复副本被替换成规范副本，其余活动副本直接停用。
                    disabled.insert(
                        issue.duplicate_path.clone(),
                        (issue.package_id.clone(), duplicate_name),
                    );
                }
            }
        }
    }

    // 3) 组合结果顺序：去掉 disable、原位换入 replace 目标，再追加 enable 路径。
    let mut result_order: Vec<PathBuf> = Vec::new();
    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    for path in active_order {
        if disabled.contains_key(path) {
            continue;
        }
        let target = replaced
            .get(path)
            .map_or_else(|| path.clone(), |(to, _, _)| to.clone());
        if seen.insert(target.clone()) {
            result_order.push(target);
        }
    }
    let mut enabled_list: Vec<(&PackageId, &ListedMod)> = enabled_pids
        .iter()
        .filter_map(|pid| canonical.get(pid).map(|listed| (pid, *listed)))
        .collect();
    enabled_list.sort_by(|left, right| {
        left.0
            .cmp(right.0)
            .then_with(|| left.1.path.cmp(&right.1.path))
    });
    for (_, listed) in enabled_list {
        if seen.insert(listed.path.clone()) {
            result_order.push(listed.path.clone());
        }
    }

    // 4) 排序：仅在加载顺序类别开启，且存在 enable 或原报告存在顺序违规时运行 Sorter（I3）。
    let needs_sort =
        scope.load_order && (!enabled_paths.is_empty() || !report.load_order_violations.is_empty());
    let mut reorder: Option<FixPlanAction> = None;
    let active: Vec<PathBuf> = if needs_sort {
        let result_set: BTreeSet<PathBuf> = result_order.iter().cloned().collect();
        let sorted = Sorter::new(mods, &result_set)
            .with_options(options)
            .with_community_rules(community)
            .with_user_rules(user)
            .sort();
        match sorted {
            Ok(result) => {
                // Sorter 会把同 packageId 的其余活动副本折叠掉；被用户保留的重复副本
                // 必须原样留在结果顺序里（紧跟同 packageId 的代表副本，保持原有相对顺序）。
                let order = reinsert_dropped_duplicates(result.order, &result_order, &by_path);
                // 结果集合成环：不输出任何动作，保持原顺序（D4 / I4）。
                let moved = moved_count(active_order, &order);
                if moved > 0 {
                    reorder = Some(FixPlanAction::Reorder { moved });
                }
                order
            }
            Err(SortError::Cycle { .. }) => {
                return FixPlan {
                    active: active_order.to_vec(),
                    actions: Vec::new(),
                    after: report,
                };
            }
        }
    } else {
        result_order
    };

    // 5) 动作列表：enable → disable → replace → reorder，同类按 packageId 升序（I6）。
    let mut actions: Vec<FixPlanAction> = Vec::new();
    let mut enable_actions: Vec<FixPlanAction> = Vec::new();
    for pid in &enabled_pids {
        let Some(listed) = canonical.get(pid).copied() else {
            continue;
        };
        let owner_pid = owners
            .get(pid)
            .and_then(|set| set.iter().next().cloned())
            .unwrap_or_else(|| pid.clone());
        let owner_path = canonical
            .get(&owner_pid)
            .map_or_else(|| listed.path.clone(), |owner| owner.path.clone());
        enable_actions.push(FixPlanAction::Enable {
            path: listed.path.clone(),
            package_id: pid.clone(),
            name: listed.name().to_string(),
            owner_path,
            owner_package_id: owner_pid,
        });
    }
    enable_actions.sort_by_key(action_sort_key);
    actions.extend(enable_actions);

    let mut disable_actions: Vec<FixPlanAction> = disabled
        .into_iter()
        .map(|(path, (package_id, name))| FixPlanAction::Disable {
            path,
            package_id,
            name,
        })
        .collect();
    disable_actions.sort_by_key(action_sort_key);
    actions.extend(disable_actions);

    let mut replace_actions: Vec<FixPlanAction> = replaced
        .into_iter()
        .map(
            |(from_path, (to_path, package_id, name))| FixPlanAction::Replace {
                from_path,
                to_path,
                package_id,
                name,
            },
        )
        .collect();
    replace_actions.sort_by_key(action_sort_key);
    actions.extend(replace_actions);

    if let Some(reorder) = reorder {
        actions.push(reorder);
    }

    // 6) 以结果顺序重跑检查，得到 after。
    let after = check_with_context(mods, &active, options, community, user, context);
    FixPlan {
        active,
        actions,
        after,
    }
}

fn is_protected_package(package_id: &PackageId) -> bool {
    dlc_by_package_id(package_id.as_str()).is_some()
}

/// 把 Sorter 折叠掉、但仍留在组合顺序中的副本重新插回结果里（ADR 0037 P1）。
///
/// 跟随同 packageId 的代表副本插入，多个副本保持组合顺序中的相对顺序；
/// 找不到代表副本的条目（例如无 About 的不可排序路径）保持 P0 的既有行为不插回。
fn reinsert_dropped_duplicates(
    sorted: Vec<PathBuf>,
    combined: &[PathBuf],
    by_path: &BTreeMap<&Path, &ListedMod>,
) -> Vec<PathBuf> {
    let sorted_set: BTreeSet<&Path> = sorted.iter().map(PathBuf::as_path).collect();
    let package_of = |path: &Path| -> Option<PackageId> {
        by_path
            .get(path)
            .and_then(|listed| listed.about.as_ref())
            .map(|about| about.package_id.clone())
    };
    let mut dropped: BTreeMap<PackageId, Vec<PathBuf>> = BTreeMap::new();
    for path in combined {
        if sorted_set.contains(path.as_path()) {
            continue;
        }
        let Some(pid) = package_of(path.as_path()) else {
            continue;
        };
        dropped.entry(pid).or_default().push(path.clone());
    }
    if dropped.is_empty() {
        return sorted;
    }
    let mut remaining = dropped;
    let mut out = Vec::with_capacity(sorted.len());
    for path in sorted {
        let pid = package_of(path.as_path());
        out.push(path);
        if let Some(pid) = pid
            && let Some(duplicates) = remaining.remove(&pid)
        {
            out.extend(duplicates);
        }
    }
    for duplicates in remaining.into_values() {
        out.extend(duplicates);
    }
    out
}

/// 动作排序键：按类别（enable < disable < replace < reorder）、packageId，再按路径。
fn action_sort_key(action: &FixPlanAction) -> (u8, String, PathBuf) {
    match action {
        FixPlanAction::Enable {
            path, package_id, ..
        } => (0, package_id.as_str().to_string(), path.clone()),
        FixPlanAction::Disable {
            path, package_id, ..
        } => (1, package_id.as_str().to_string(), path.clone()),
        FixPlanAction::Replace {
            from_path,
            package_id,
            ..
        } => (2, package_id.as_str().to_string(), from_path.clone()),
        FixPlanAction::Reorder { .. } => (3, String::new(), PathBuf::new()),
    }
}

/// 与原顺序相比位置发生变化、且仍在结果顺序中的原有模组数（D5）。
fn moved_count(original: &[PathBuf], sorted: &[PathBuf]) -> usize {
    let sorted_index: BTreeMap<&Path, usize> = sorted
        .iter()
        .enumerate()
        .map(|(index, path)| (path.as_path(), index))
        .collect();
    original
        .iter()
        .enumerate()
        .filter(|(index, path)| {
            sorted_index
                .get(path.as_path())
                .is_some_and(|new_index| new_index != index)
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::{AboutXml, ModDependency, ModType, Rules};
    use crate::sort::SortOptions;

    fn listed(path: &str, package_id: &str, name: &str) -> ListedMod {
        ListedMod {
            path: PathBuf::from(path),
            path_hash: path.replace(['/', '\\'], "-"),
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

    fn dep(package_id: &str) -> ModDependency {
        ModDependency {
            package_id: PackageId::new(package_id),
            display_name: None,
            workshop_url: None,
            alternative_package_ids: Vec::new(),
        }
    }

    fn add_dep(module: &mut ListedMod, package_id: &str) {
        module
            .about
            .as_mut()
            .expect("带 About")
            .rules
            .dependencies
            .push(dep(package_id));
    }

    fn plan(mods: &[ListedMod], active: &[&str], options: SortOptions) -> FixPlan {
        let active_order: Vec<PathBuf> = active.iter().map(PathBuf::from).collect();
        let empty = BTreeMap::new();
        compute_fix_plan(
            mods,
            &active_order,
            options,
            &empty,
            &empty,
            &CheckContext::default(),
        )
    }

    fn default_options() -> SortOptions {
        SortOptions {
            use_moddependencies_as_load_these_before: false,
            use_alternative_package_ids: true,
        }
    }

    #[test]
    fn enables_missing_dependency_closure_transitively() {
        let mut a = listed("C:/mods/A", "author.a", "A");
        add_dep(&mut a, "author.b");
        let mut b = listed("C:/mods/B", "author.b", "B");
        add_dep(&mut b, "author.c");
        let c = listed("C:/mods/C", "author.c", "C");
        let mods = [a, b, c];
        let result = plan(&mods, &["C:/mods/A"], default_options());

        let enables: Vec<_> = result
            .actions
            .iter()
            .filter_map(|action| match action {
                FixPlanAction::Enable {
                    package_id,
                    owner_package_id,
                    ..
                } => Some((
                    package_id.as_str().to_string(),
                    owner_package_id.as_str().to_string(),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            enables,
            vec![
                ("author.b".to_string(), "author.a".to_string()),
                ("author.c".to_string(), "author.b".to_string()),
            ]
        );
        assert!(result.active.contains(&PathBuf::from("C:/mods/B")));
        assert!(result.active.contains(&PathBuf::from("C:/mods/C")));
        assert!(result.after.cycles.is_empty());
    }

    #[test]
    fn respects_alternative_ids_and_skips_not_installed() {
        let mut a = listed("C:/mods/A", "author.a", "A");
        let mut dependency = dep("author.missing");
        dependency
            .alternative_package_ids
            .push(PackageId::new("author.alt"));
        a.about
            .as_mut()
            .expect("带 About")
            .rules
            .dependencies
            .push(dependency);
        add_dep(&mut a, "author.absent");
        let alt = listed("C:/mods/Alt", "author.alt", "Alt");
        let mods = [a, alt];

        let with_alt = plan(&mods, &["C:/mods/A"], default_options());
        assert!(with_alt.actions.iter().any(|action| matches!(
            action,
            FixPlanAction::Enable { package_id, .. } if package_id.as_str() == "author.alt"
        )));
        assert!(
            with_alt
                .after
                .missing_dependencies
                .iter()
                .all(|issue| { !(issue.kind == DependencyIssueKind::NotActive) })
        );

        let without_alt = plan(
            &mods,
            &["C:/mods/A"],
            SortOptions {
                use_moddependencies_as_load_these_before: false,
                use_alternative_package_ids: false,
            },
        );
        assert!(
            without_alt
                .actions
                .iter()
                .all(|action| !matches!(action, FixPlanAction::Enable { .. }))
        );
    }

    #[test]
    fn disables_active_duplicate_and_replaces_when_canonical_inactive() {
        let canonical = listed("C:/mods/A", "author.dup", "Dup");
        let duplicate = listed("C:/mods/Zdup", "author.dup", "Dup copy");
        let mods = [canonical, duplicate];

        let both = plan(&mods, &["C:/mods/A", "C:/mods/Zdup"], default_options());
        assert_eq!(
            both.actions,
            vec![FixPlanAction::Disable {
                path: PathBuf::from("C:/mods/Zdup"),
                package_id: PackageId::new("author.dup"),
                name: "Dup copy".to_string(),
            }]
        );
        assert_eq!(both.active, vec![PathBuf::from("C:/mods/A")]);

        let only_duplicate = plan(&mods, &["C:/mods/Zdup"], default_options());
        assert_eq!(
            only_duplicate.actions,
            vec![FixPlanAction::Replace {
                from_path: PathBuf::from("C:/mods/Zdup"),
                to_path: PathBuf::from("C:/mods/A"),
                package_id: PackageId::new("author.dup"),
                name: "Dup copy".to_string(),
            }]
        );
        assert_eq!(only_duplicate.active, vec![PathBuf::from("C:/mods/A")]);
    }

    #[test]
    fn reorder_only_when_violation_or_enable_present() {
        let mut b = listed("C:/mods/B", "author.b", "B");
        b.about
            .as_mut()
            .expect("带 About")
            .rules
            .load_after
            .push(PackageId::new("author.a"));
        let a = listed("C:/mods/A", "author.a", "A");
        let mods = [b, a];

        // 无违规、无启用：不排序，保持原顺序。
        let clean = plan(&mods, &["C:/mods/A", "C:/mods/B"], default_options());
        assert!(clean.actions.is_empty());
        assert_eq!(
            clean.active,
            vec![PathBuf::from("C:/mods/A"), PathBuf::from("C:/mods/B")]
        );

        // load_after 违规：应生成 reorder，结果满足 A 在 B 前。
        let violation = plan(&mods, &["C:/mods/B", "C:/mods/A"], default_options());
        assert!(matches!(
            violation.actions.last(),
            Some(FixPlanAction::Reorder { moved }) if *moved > 0
        ));
        assert_eq!(
            violation.active,
            vec![PathBuf::from("C:/mods/A"), PathBuf::from("C:/mods/B")]
        );
        assert!(violation.after.load_order_violations.is_empty());
    }

    #[test]
    fn cycle_returns_no_actions_and_keeps_original_order() {
        let mut a = listed("C:/mods/A", "author.a", "A");
        a.about
            .as_mut()
            .expect("带 About")
            .rules
            .load_after
            .push(PackageId::new("author.b"));
        let mut b = listed("C:/mods/B", "author.b", "B");
        b.about
            .as_mut()
            .expect("带 About")
            .rules
            .load_after
            .push(PackageId::new("author.a"));
        let mods = [a, b];
        let result = plan(&mods, &["C:/mods/A", "C:/mods/B"], default_options());
        assert!(result.actions.is_empty());
        assert_eq!(
            result.active,
            vec![PathBuf::from("C:/mods/A"), PathBuf::from("C:/mods/B")]
        );
        assert!(!result.after.cycles.is_empty());
    }

    #[test]
    fn protects_core_and_official_dlc_from_disable_and_replace() {
        let canonical = listed("C:/mods/Core", "ludeon.rimworld", "Core");
        let duplicate = listed("C:/mods/CoreCopy", "ludeon.rimworld", "Core copy");
        let mods = [canonical, duplicate];

        let both = plan(
            &mods,
            &["C:/mods/Core", "C:/mods/CoreCopy"],
            default_options(),
        );
        assert!(both.actions.is_empty());

        let only_duplicate = plan(&mods, &["C:/mods/CoreCopy"], default_options());
        assert!(only_duplicate.actions.is_empty());
    }

    #[test]
    fn scope_excluding_enable_blocks_closure() {
        let mut a = listed("C:/mods/A", "author.a", "A");
        add_dep(&mut a, "author.b");
        let mut b = listed("C:/mods/B", "author.b", "B");
        add_dep(&mut b, "author.c");
        let c = listed("C:/mods/C", "author.c", "C");
        let mods = [a, b, c];
        let active = [PathBuf::from("C:/mods/A")];
        let empty = BTreeMap::new();
        let run = |scope: FixPlanScope| {
            compute_fix_plan_scoped(
                &mods,
                &active,
                default_options(),
                &empty,
                &empty,
                &CheckContext::default(),
                &scope,
            )
        };

        // 排除中间依赖 B：B 与它需要的 C 都不启用，只保留原激活列表。
        let mut exclude_b = FixPlanScope::default();
        exclude_b
            .excluded_enables
            .insert(PackageId::new("author.b"));
        let blocked = run(exclude_b);
        assert!(blocked.actions.is_empty(), "{:?}", blocked.actions);
        assert_eq!(blocked.active, active);
        assert!(
            blocked
                .after
                .missing_dependencies
                .iter()
                .any(|issue| issue.kind == DependencyIssueKind::NotActive
                    && issue.owner == PackageId::new("author.a")),
            "被排除的依赖仍应在复查中报告"
        );

        // 只排除末级依赖 C：仍启用 B，但 C 不启用。
        let mut exclude_c = FixPlanScope::default();
        exclude_c
            .excluded_enables
            .insert(PackageId::new("author.c"));
        let partial = run(exclude_c);
        let enabled: Vec<_> = partial
            .actions
            .iter()
            .filter_map(|action| match action {
                FixPlanAction::Enable { package_id, .. } => Some(package_id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(enabled, vec!["author.b"]);
        assert!(partial.active.contains(&PathBuf::from("C:/mods/B")));
        assert!(!partial.active.contains(&PathBuf::from("C:/mods/C")));
    }

    #[test]
    fn scope_can_disable_categories_without_breaking_consistency() {
        // A 依赖 B（需要 enable），A 同时有重复副本 Z（需要 disable），且 A 在 Z 后面触发排序需要。
        let mut a = listed("C:/mods/A", "author.a", "A");
        add_dep(&mut a, "author.b");
        let b = listed("C:/mods/B", "author.b", "B");
        let duplicate = listed("C:/mods/Zdup", "author.a", "A copy");
        let mods = [a, b, duplicate];
        let active: Vec<PathBuf> = ["C:/mods/A", "C:/mods/Zdup"]
            .iter()
            .map(PathBuf::from)
            .collect();
        let empty = BTreeMap::new();
        let run = |scope: FixPlanScope| {
            compute_fix_plan_scoped(
                &mods,
                &active,
                default_options(),
                &empty,
                &empty,
                &CheckContext::default(),
                &scope,
            )
        };

        let full = run(FixPlanScope::default());
        assert_eq!(full.actions.len(), 2, "{:?}", full.actions);
        assert!(matches!(full.actions[0], FixPlanAction::Enable { .. }));
        assert!(matches!(full.actions[1], FixPlanAction::Disable { .. }));

        // 关闭缺失依赖类别：不启用 B，但仍停用重复副本。
        let no_deps = FixPlanScope {
            dependencies: false,
            ..Default::default()
        };
        let without_deps = run(no_deps);
        assert!(
            without_deps
                .actions
                .iter()
                .all(|action| !matches!(action, FixPlanAction::Enable { .. }))
        );
        assert!(without_deps.actions.iter().any(|action| matches!(
            action,
            FixPlanAction::Disable { path, .. } if path == &PathBuf::from("C:/mods/Zdup")
        )));
        assert_eq!(without_deps.active, vec![PathBuf::from("C:/mods/A")]);

        // 关闭重复副本类别：仍启用 B，Z 保持激活。
        let no_dups = FixPlanScope {
            duplicates: false,
            ..Default::default()
        };
        let without_dups = run(no_dups);
        assert!(
            without_dups
                .actions
                .iter()
                .all(|action| !matches!(action, FixPlanAction::Disable { .. }))
        );
        assert!(without_dups.actions.iter().any(|action| matches!(
            action,
            FixPlanAction::Enable { path, .. } if path == &PathBuf::from("C:/mods/B")
        )));
        assert!(without_dups.active.contains(&PathBuf::from("C:/mods/A")));
        assert!(without_dups.active.contains(&PathBuf::from("C:/mods/Zdup")));
        assert!(
            !without_dups.after.duplicate_packages.is_empty(),
            "关闭重复副本类别后复查仍应报告重复副本"
        );
    }

    #[test]
    fn scope_excluding_disable_and_replace_keeps_duplicate_active() {
        let canonical = listed("C:/mods/A", "author.dup", "Dup");
        let duplicate = listed("C:/mods/Zdup", "author.dup", "Dup copy");
        let mods = [canonical, duplicate];
        let empty = BTreeMap::new();

        // 都活动：排除 disable → 无动作、顺序不变。
        let both_active = [PathBuf::from("C:/mods/A"), PathBuf::from("C:/mods/Zdup")];
        let mut exclude_disable = FixPlanScope::default();
        exclude_disable
            .excluded_disables
            .insert(PathBuf::from("C:/mods/Zdup"));
        let kept = compute_fix_plan_scoped(
            &mods,
            &both_active,
            default_options(),
            &empty,
            &empty,
            &CheckContext::default(),
            &exclude_disable,
        );
        assert!(kept.actions.is_empty(), "{:?}", kept.actions);
        assert_eq!(kept.active, both_active);
        assert!(!kept.after.duplicate_packages.is_empty());

        // 仅重复副本活动：排除 replace → 无动作、保持重复副本。
        let only_dup = [PathBuf::from("C:/mods/Zdup")];
        let mut exclude_replace = FixPlanScope::default();
        exclude_replace
            .excluded_replaces
            .insert(PathBuf::from("C:/mods/Zdup"));
        let kept = compute_fix_plan_scoped(
            &mods,
            &only_dup,
            default_options(),
            &empty,
            &empty,
            &CheckContext::default(),
            &exclude_replace,
        );
        assert!(kept.actions.is_empty(), "{:?}", kept.actions);
        assert_eq!(kept.active, only_dup);
    }

    #[test]
    fn scope_turning_off_load_order_keeps_combined_order() {
        let mut b = listed("C:/mods/B", "author.b", "B");
        b.about
            .as_mut()
            .expect("带 About")
            .rules
            .load_after
            .push(PackageId::new("author.a"));
        let a = listed("C:/mods/A", "author.a", "A");
        let mut dep_owner = listed("C:/mods/Owner", "author.owner", "Owner");
        add_dep(&mut dep_owner, "author.b");
        let mods = [b, a, dep_owner];
        let active = [PathBuf::from("C:/mods/B"), PathBuf::from("C:/mods/A")];
        let empty = BTreeMap::new();

        let no_sort = FixPlanScope {
            load_order: false,
            ..Default::default()
        };
        let result = compute_fix_plan_scoped(
            &mods,
            &active,
            default_options(),
            &empty,
            &empty,
            &CheckContext::default(),
            &no_sort,
        );
        assert!(
            result
                .actions
                .iter()
                .all(|action| !matches!(action, FixPlanAction::Reorder { .. })),
            "关闭加载顺序类别不应生成 reorder：{:?}",
            result.actions
        );
        // 原顺序中 B 在 A 前仍然保留，违背 load_after 的违规留在 after 中。
        assert_eq!(result.active, active);
        assert!(!result.after.load_order_violations.is_empty());
    }

    #[test]
    fn output_is_deterministic_and_actions_are_sorted() {
        let mut a = listed("C:/mods/A", "author.a", "A");
        add_dep(&mut a, "author.z");
        add_dep(&mut a, "author.b");
        let b = listed("C:/mods/B", "author.b", "B");
        let z = listed("C:/mods/Z", "author.z", "Z");
        let c1 = listed("C:/mods/C1", "author.c", "C1");
        let c2 = listed("C:/mods/C2", "author.c", "C2");
        let mods = [z, c2, a, b, c1];
        let first = plan(
            &mods,
            &["C:/mods/A", "C:/mods/C1", "C:/mods/C2"],
            default_options(),
        );
        let second = plan(
            &mods,
            &["C:/mods/A", "C:/mods/C1", "C:/mods/C2"],
            default_options(),
        );
        assert_eq!(first, second);
        let enable_pids: Vec<_> = first
            .actions
            .iter()
            .filter_map(|action| match action {
                FixPlanAction::Enable { package_id, .. } => Some(package_id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(enable_pids, vec!["author.b", "author.z"]);
    }
}
