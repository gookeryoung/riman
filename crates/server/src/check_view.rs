//! `/api/check` 的脱敏协议视图（前端 `CheckReport`）。
//!
//! 领域结果 [`riman_core::check::CheckReport`] 带 `PathBuf`；HTTP 面只下发
//! `path_hash`、名称、packageId 与数量，不泄漏真实文件系统路径（I4 / ADR 0012）。

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use riman_core::ListedMod;
use riman_core::check::{CheckReport, DependencyIssueKind, LoadOrderKind};
use riman_core::fix_plan::{FixPlan, FixPlanAction};
use riman_core::hash::path_hash;
use riman_core::mods::PackageId;
use serde::Serialize;

/// `GET /api/check` 响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckReportView {
    pub active_mods: usize,
    pub inactive_mods: usize,
    pub total_issues: usize,
    pub error_count: usize,
    pub warning_count: usize,
    pub info_count: usize,
    pub game_version: Option<String>,
    pub missing_dependencies: Vec<CheckDependencyView>,
    pub incompatibilities: Vec<CheckIncompatibilityView>,
    pub load_order_violations: Vec<CheckLoadOrderView>,
    pub invalid_mods: Vec<CheckInvalidModView>,
    pub duplicate_packages: Vec<CheckDuplicatePackageView>,
    pub cycles: Vec<CheckCycleView>,
    pub unknown_active_paths: usize,
    pub version_issues: Vec<CheckVersionIssueView>,
    pub config_issues: Vec<CheckConfigIssueView>,
}

/// 版本兼容问题（`version_mismatch` / `use_this_instead`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckVersionIssueView {
    pub id: String,
    pub name: String,
    pub package_id: String,
    pub active: bool,
    pub code: &'static str,
    pub supported_versions: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replacement: Option<CheckReplacementView>,
}

/// 替换建议（形状同前端 `ReplacementHint`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckReplacementView {
    pub name: String,
    pub author: String,
    pub package_id: String,
    pub workshop_id: String,
    pub versions: Vec<String>,
}

/// 配置与环境问题；可选字段按问题码省略。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckConfigIssueView {
    pub code: &'static str,
    pub severity: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<&'static str>,
}

/// `POST /api/check/fix-plan` 响应（ADR 0037 D2）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FixPlanView {
    pub active: Vec<String>,
    pub actions: Vec<FixPlanActionView>,
    pub after: CheckReportView,
}

/// 一条修复动作；`kind` 为 `enable` / `disable` / `replace` / `reorder`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FixPlanActionView {
    Enable {
        id: String,
        package_id: String,
        name: String,
        reason: &'static str,
        owner_id: String,
        owner_package_id: String,
    },
    Disable {
        id: String,
        package_id: String,
        name: String,
        reason: &'static str,
    },
    Replace {
        from_id: String,
        to_id: String,
        package_id: String,
        name: String,
        reason: &'static str,
    },
    Reorder {
        moved: usize,
        reason: &'static str,
    },
}

impl FixPlanView {
    pub fn from_plan(plan: &FixPlan, mods: &[ListedMod]) -> Self {
        let by_path: HashMap<&Path, &ListedMod> = mods
            .iter()
            .map(|item| (item.path.as_path(), item))
            .collect();
        let id_of = |path: &Path| -> String {
            by_path
                .get(path)
                .map(|item| item.path_hash.clone())
                .unwrap_or_else(|| path_hash(path))
        };
        let actions = plan
            .actions
            .iter()
            .map(|action| match action {
                FixPlanAction::Enable {
                    path,
                    package_id,
                    name,
                    owner_path,
                    owner_package_id,
                } => FixPlanActionView::Enable {
                    id: id_of(path.as_path()),
                    package_id: package_id.as_str().to_string(),
                    name: name.clone(),
                    reason: "missing_dependency",
                    owner_id: id_of(owner_path.as_path()),
                    owner_package_id: owner_package_id.as_str().to_string(),
                },
                FixPlanAction::Disable {
                    path,
                    package_id,
                    name,
                } => FixPlanActionView::Disable {
                    id: id_of(path.as_path()),
                    package_id: package_id.as_str().to_string(),
                    name: name.clone(),
                    reason: "duplicate",
                },
                FixPlanAction::Replace {
                    from_path,
                    to_path,
                    package_id,
                    name,
                } => FixPlanActionView::Replace {
                    from_id: id_of(from_path.as_path()),
                    to_id: id_of(to_path.as_path()),
                    package_id: package_id.as_str().to_string(),
                    name: name.clone(),
                    reason: "duplicate_canonical",
                },
                FixPlanAction::Reorder { moved } => FixPlanActionView::Reorder {
                    moved: *moved,
                    reason: "load_order",
                },
            })
            .collect();
        Self {
            active: plan
                .active
                .iter()
                .map(|path| id_of(path.as_path()))
                .collect(),
            actions,
            after: CheckReportView::from_report(&plan.after, mods, &plan.active),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckDependencyView {
    pub owner_id: String,
    pub owner_name: String,
    pub owner_package_id: String,
    pub owner_active: bool,
    pub declared_package_id: String,
    pub declared_name: Option<String>,
    /// `not_installed` 或 `not_active`。
    pub kind: &'static str,
    /// `not_active` 时实际命中的本地模组（可能是备选 packageId）。
    pub resolved_id: Option<String>,
    pub resolved_name: Option<String>,
    pub resolved_package_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckIncompatibilityView {
    pub left_id: String,
    pub left_name: String,
    pub left_package_id: String,
    pub left_active: bool,
    pub right_id: String,
    pub right_name: String,
    pub right_package_id: String,
    pub right_active: bool,
    pub both_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckLoadOrderView {
    pub owner_id: String,
    pub owner_name: String,
    pub owner_package_id: String,
    pub target_id: String,
    pub target_name: String,
    pub target_package_id: String,
    /// `load_before` 或 `load_after`。
    pub kind: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckInvalidModView {
    pub id: String,
    pub name: String,
    pub package_id: Option<String>,
    pub active: bool,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckDuplicatePackageView {
    pub package_id: String,
    pub kept_id: String,
    pub kept_name: String,
    pub kept_active: bool,
    pub duplicate_id: String,
    pub duplicate_name: String,
    pub duplicate_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckCycleView {
    pub nodes: Vec<CheckCycleNodeView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckCycleNodeView {
    pub package_id: String,
    pub name: String,
    pub id: Option<String>,
}

impl CheckReportView {
    pub fn from_report(
        report: &CheckReport,
        mods: &[ListedMod],
        active_order: &[std::path::PathBuf],
    ) -> Self {
        let by_path: HashMap<&Path, &ListedMod> = mods
            .iter()
            .map(|item| (item.path.as_path(), item))
            .collect();
        let by_package: HashMap<&PackageId, &ListedMod> = mods
            .iter()
            .filter_map(|item| item.about.as_ref().map(|about| (&about.package_id, item)))
            .collect();
        let active_paths: BTreeSet<&Path> = active_order.iter().map(|p| p.as_path()).collect();
        let id_of = |path: &Path| -> String {
            by_path
                .get(path)
                .map(|item| item.path_hash.clone())
                .unwrap_or_else(|| path_hash(path))
        };
        let name_of = |path: &Path, fallback: &str| -> String {
            by_path
                .get(path)
                .map(|item| item.name().to_string())
                .unwrap_or_else(|| fallback.to_string())
        };
        let is_active = |path: &Path| -> bool { active_paths.contains(path) };

        let mut missing_dependencies: Vec<CheckDependencyView> = report
            .missing_dependencies
            .iter()
            .map(|issue| {
                let owner = by_path.get(issue.owner_path.as_path()).copied();
                let owner_id = id_of(issue.owner_path.as_path());
                let owner_name = name_of(issue.owner_path.as_path(), issue.owner.as_str());
                let owner_active = is_active(issue.owner_path.as_path())
                    || owner.is_some_and(|item| is_active(item.path.as_path()));
                let resolved = issue
                    .resolved_path
                    .as_deref()
                    .zip(issue.resolved.as_ref())
                    .map(|(path, package_id)| {
                        (
                            id_of(path),
                            name_of(path, package_id.as_str()),
                            package_id.as_str().to_string(),
                        )
                    });
                CheckDependencyView {
                    owner_id,
                    owner_name,
                    owner_package_id: issue.owner.as_str().to_string(),
                    owner_active,
                    declared_package_id: issue.declared.as_str().to_string(),
                    declared_name: issue.declared_name.clone(),
                    kind: match issue.kind {
                        DependencyIssueKind::NotInstalled => "not_installed",
                        DependencyIssueKind::NotActive => "not_active",
                    },
                    resolved_id: resolved.as_ref().map(|(id, _, _)| id.clone()),
                    resolved_name: resolved.as_ref().map(|(_, name, _)| name.clone()),
                    resolved_package_id: resolved
                        .as_ref()
                        .map(|(_, _, package_id)| package_id.clone()),
                }
            })
            .collect();
        missing_dependencies.sort_by(|left, right| {
            (
                !left.owner_active,
                &left.owner_package_id,
                &left.declared_package_id,
                left.kind,
            )
                .cmp(&(
                    !right.owner_active,
                    &right.owner_package_id,
                    &right.declared_package_id,
                    right.kind,
                ))
        });

        let mut incompatibilities: Vec<CheckIncompatibilityView> = report
            .incompatibilities
            .iter()
            .map(|issue| {
                let left_mod = by_path.get(issue.left_path.as_path()).copied();
                let right_mod = by_path.get(issue.right_path.as_path()).copied();
                CheckIncompatibilityView {
                    left_id: id_of(issue.left_path.as_path()),
                    left_name: name_of(issue.left_path.as_path(), issue.left.as_str()),
                    left_package_id: issue.left.as_str().to_string(),
                    left_active: is_active(issue.left_path.as_path()),
                    right_id: id_of(issue.right_path.as_path()),
                    right_name: name_of(issue.right_path.as_path(), issue.right.as_str()),
                    right_package_id: issue.right.as_str().to_string(),
                    right_active: is_active(issue.right_path.as_path()),
                    both_active: issue.both_active && left_mod.is_some() && right_mod.is_some(),
                }
            })
            .collect();
        incompatibilities.sort_by(|left, right| {
            (
                !left.both_active,
                &left.left_package_id,
                &left.right_package_id,
            )
                .cmp(&(
                    !right.both_active,
                    &right.left_package_id,
                    &right.right_package_id,
                ))
        });

        let load_order_violations: Vec<CheckLoadOrderView> = report
            .load_order_violations
            .iter()
            .map(|issue| CheckLoadOrderView {
                owner_id: id_of(issue.owner_path.as_path()),
                owner_name: name_of(issue.owner_path.as_path(), issue.owner.as_str()),
                owner_package_id: issue.owner.as_str().to_string(),
                target_id: id_of(issue.target_path.as_path()),
                target_name: name_of(issue.target_path.as_path(), issue.target.as_str()),
                target_package_id: issue.target.as_str().to_string(),
                kind: match issue.kind {
                    LoadOrderKind::LoadBefore => "load_before",
                    LoadOrderKind::LoadAfter => "load_after",
                },
            })
            .collect();

        let mut invalid_mods: Vec<CheckInvalidModView> = report
            .invalid_mods
            .iter()
            .map(|issue| CheckInvalidModView {
                id: id_of(issue.path.as_path()),
                name: issue.name.clone(),
                package_id: issue.package_id.as_ref().map(|id| id.as_str().to_string()),
                active: is_active(issue.path.as_path()),
                reason: issue.reason.clone(),
            })
            .collect();
        invalid_mods.sort_by(|left, right| {
            (!left.active, &left.name, &left.reason).cmp(&(
                !right.active,
                &right.name,
                &right.reason,
            ))
        });

        let mut duplicate_packages: Vec<CheckDuplicatePackageView> = report
            .duplicate_packages
            .iter()
            .map(|issue| CheckDuplicatePackageView {
                package_id: issue.package_id.as_str().to_string(),
                kept_id: id_of(issue.kept_path.as_path()),
                kept_name: issue.kept_name.clone(),
                kept_active: is_active(issue.kept_path.as_path()),
                duplicate_id: id_of(issue.duplicate_path.as_path()),
                duplicate_name: issue.duplicate_name.clone(),
                duplicate_active: is_active(issue.duplicate_path.as_path()),
            })
            .collect();
        duplicate_packages.sort_by(|left, right| {
            (
                !(left.duplicate_active || left.kept_active),
                &left.package_id,
                &left.duplicate_name,
            )
                .cmp(&(
                    !(right.duplicate_active || right.kept_active),
                    &right.package_id,
                    &right.duplicate_name,
                ))
        });

        let cycles: Vec<CheckCycleView> = report
            .cycles
            .iter()
            .map(|cycle| CheckCycleView {
                nodes: cycle
                    .iter()
                    .map(|package_id| {
                        let matched = by_package.get(package_id).copied();
                        CheckCycleNodeView {
                            package_id: package_id.as_str().to_string(),
                            name: matched
                                .map(|item| item.name().to_string())
                                .unwrap_or_else(|| package_id.as_str().to_string()),
                            id: matched.map(|item| item.path_hash.clone()),
                        }
                    })
                    .collect(),
            })
            .collect();

        let total_issues = report.error_count + report.warning_count + report.info_count;

        let mut version_issues: Vec<CheckVersionIssueView> = report
            .version_issues
            .iter()
            .map(|issue| CheckVersionIssueView {
                id: id_of(issue.path.as_path()),
                name: issue.name.clone(),
                package_id: issue.package_id.as_str().to_string(),
                active: is_active(issue.path.as_path()),
                code: issue.code.code(),
                supported_versions: issue.supported_versions.clone(),
                replacement: issue
                    .replacement
                    .as_ref()
                    .map(|replacement| CheckReplacementView {
                        name: replacement.new_name.clone(),
                        author: replacement.new_author.clone(),
                        package_id: replacement.new_package_id.clone(),
                        workshop_id: replacement.new_workshop_id.clone(),
                        versions: replacement.new_versions.clone(),
                    }),
            })
            .collect();
        version_issues.sort_by(|left, right| {
            (!left.active, left.code, &left.package_id, &left.id).cmp(&(
                !right.active,
                right.code,
                &right.package_id,
                &right.id,
            ))
        });

        let config_issues: Vec<CheckConfigIssueView> = report
            .config_issues
            .iter()
            .map(|issue| {
                let has_count = matches!(
                    issue.code,
                    riman_core::check::ConfigIssueKind::UnknownActivePackage
                        | riman_core::check::ConfigIssueKind::DuplicateActiveEntry
                );
                CheckConfigIssueView {
                    code: issue.code.code(),
                    severity: issue.severity.as_str(),
                    package_id: issue.package_id.as_ref().map(|id| id.as_str().to_string()),
                    count: has_count.then_some(issue.count),
                    field: issue.field.map(|field| field.as_str()),
                }
            })
            .collect();

        Self {
            active_mods: report.active_mods,
            inactive_mods: report.inactive_mods,
            total_issues,
            error_count: report.error_count,
            warning_count: report.warning_count,
            info_count: report.info_count,
            game_version: report.game_version.clone(),
            missing_dependencies,
            incompatibilities,
            load_order_violations,
            invalid_mods,
            duplicate_packages,
            cycles,
            unknown_active_paths: report.unknown_active_paths,
            version_issues,
            config_issues,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use riman_core::check::check;
    use riman_core::sort::SortOptions;
    use riman_core::{AboutXml, ModType, Rules};
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn listed(path: &str, package_id: &str, name: &str) -> ListedMod {
        let mut module = ListedMod {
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
        };
        if let Some(about) = module.about.as_mut() {
            about.rules.dependencies.push(riman_core::ModDependency {
                package_id: PackageId::new("missing.mod"),
                display_name: None,
                workshop_url: None,
                alternative_package_ids: Vec::new(),
            });
        }
        module
    }

    #[test]
    fn view_maps_ids_and_never_leaks_paths() {
        let mods = vec![
            listed("C:/Secret/Owner", "owner.mod", "Owner"),
            listed("C:/Secret/Broken", "broken.mod", "Broken"),
        ];
        let active_order = vec![PathBuf::from("C:/Secret/Owner")];
        let rules = BTreeMap::new();
        let report = check(
            &mods,
            &active_order,
            SortOptions {
                use_moddependencies_as_load_these_before: false,
                use_alternative_package_ids: true,
            },
            &rules,
            &rules,
        );
        let view = CheckReportView::from_report(&report, &mods, &active_order);
        assert_eq!(view.active_mods, 1);
        assert_eq!(view.inactive_mods, 1);
        assert_eq!(view.missing_dependencies.len(), 2);
        let owner_missing = view
            .missing_dependencies
            .iter()
            .find(|item| item.owner_package_id == "owner.mod")
            .expect("活动模组缺失依赖");
        assert!(owner_missing.owner_active);
        assert_eq!(
            owner_missing.owner_id,
            path_hash(Path::new("C:/Secret/Owner"))
        );
        let json = serde_json::to_string(&view).expect("序列化");
        assert!(!json.contains("C:/"), "不得泄露真实路径：{json}");
        assert!(!json.contains("Secret"), "不得泄露真实路径：{json}");
    }
}
