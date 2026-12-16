//! 模组健康检查（活动 + 未活动）的领域验收用例。

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;

use common::{dependency, incompatible_with, listed, load_after, with_rules};
use rimsort_core::check::{DependencyIssueKind, LoadOrderKind, check};
use rimsort_core::mods::{InvalidReason, PackageId};
use rimsort_core::sort::{ExternalRule, SortOptions};

fn options(use_alternative_package_ids: bool) -> SortOptions {
    SortOptions {
        use_moddependencies_as_load_these_before: false,
        use_alternative_package_ids,
    }
}

fn active(paths: &[&str]) -> Vec<PathBuf> {
    paths.iter().map(PathBuf::from).collect()
}

#[test]
fn check_classifies_active_and_inactive_dependency_problems() {
    let mods = vec![
        with_rules(listed("mods/a", "a.mod", "A"), |rules| {
            dependency(rules, "b.mod", &[]);
            dependency(rules, "absent.mod", &[]);
        }),
        listed("mods/b", "b.mod", "B"),
        with_rules(listed("mods/c", "c.mod", "C"), |rules| {
            dependency(rules, "a.mod", &[]);
            dependency(rules, "missing.mod", &[]);
        }),
    ];
    let rules: BTreeMap<PackageId, ExternalRule> = BTreeMap::new();
    let report = check(&mods, &active(&["mods/a"]), options(true), &rules, &rules);

    assert_eq!(report.active_mods, 1);
    assert_eq!(report.inactive_mods, 2);
    assert_eq!(report.missing_dependencies.len(), 3);

    let a_to_b = report
        .missing_dependencies
        .iter()
        .find(|issue| issue.owner.as_str() == "a.mod" && issue.declared.as_str() == "b.mod")
        .expect("活动模组依赖未活动模组应报告");
    assert_eq!(a_to_b.kind, DependencyIssueKind::NotActive);
    assert_eq!(
        a_to_b.resolved.as_ref().map(PackageId::as_str),
        Some("b.mod")
    );
    assert_eq!(
        a_to_b.resolved_path.as_deref(),
        Some(std::path::Path::new("mods/b"))
    );

    let a_to_absent = report
        .missing_dependencies
        .iter()
        .find(|issue| issue.owner.as_str() == "a.mod" && issue.declared.as_str() == "absent.mod")
        .expect("活动模组依赖未安装模组应报告");
    assert_eq!(a_to_absent.kind, DependencyIssueKind::NotInstalled);
    assert!(a_to_absent.resolved.is_none());

    let c_to_missing = report
        .missing_dependencies
        .iter()
        .find(|issue| issue.owner.as_str() == "c.mod" && issue.declared.as_str() == "missing.mod")
        .expect("未活动模组依赖未安装模组也应报告");
    assert_eq!(c_to_missing.kind, DependencyIssueKind::NotInstalled);

    assert!(
        !report
            .missing_dependencies
            .iter()
            .any(|issue| issue.owner.as_str() == "c.mod" && issue.declared.as_str() == "a.mod"),
        "未活动模组依赖已安装模组不应被当作缺失"
    );
}

#[test]
fn alternatives_resolve_to_inactive_dependency_only_when_enabled() {
    let mods = vec![
        with_rules(listed("mods/a", "a.mod", "A"), |rules| {
            dependency(rules, "missing.mod", &["alt.mod"]);
        }),
        listed("mods/alt", "alt.mod", "Alt"),
    ];
    let rules: BTreeMap<PackageId, ExternalRule> = BTreeMap::new();

    let enabled = check(&mods, &active(&["mods/a"]), options(true), &rules, &rules);
    assert_eq!(enabled.missing_dependencies.len(), 1);
    assert_eq!(
        enabled.missing_dependencies[0].kind,
        DependencyIssueKind::NotActive
    );
    assert_eq!(
        enabled.missing_dependencies[0]
            .resolved
            .as_ref()
            .map(PackageId::as_str),
        Some("alt.mod")
    );

    let disabled = check(&mods, &active(&["mods/a"]), options(false), &rules, &rules);
    assert_eq!(disabled.missing_dependencies.len(), 1);
    assert_eq!(
        disabled.missing_dependencies[0].kind,
        DependencyIssueKind::NotInstalled
    );
    assert!(disabled.missing_dependencies[0].resolved.is_none());
}

#[test]
fn incompatibilities_cover_active_and_potential_pairs() {
    let mods = vec![
        with_rules(listed("mods/a", "a.mod", "A"), |rules| {
            incompatible_with(rules, &["b.mod", "c.mod", "absent.mod"]);
        }),
        listed("mods/b", "b.mod", "B"),
        listed("mods/c", "c.mod", "C"),
    ];
    let rules: BTreeMap<PackageId, ExternalRule> = BTreeMap::new();
    let report = check(
        &mods,
        &active(&["mods/a", "mods/b"]),
        options(true),
        &rules,
        &rules,
    );
    assert_eq!(report.incompatibilities.len(), 2);

    let active_pair = report
        .incompatibilities
        .iter()
        .find(|pair| pair.left.as_str() == "a.mod" && pair.right.as_str() == "b.mod")
        .expect("活动-活动冲突应报告");
    assert!(active_pair.both_active);

    let potential_pair = report
        .incompatibilities
        .iter()
        .find(|pair| pair.left.as_str() == "a.mod" && pair.right.as_str() == "c.mod")
        .expect("活动-未活动潜在冲突应报告");
    assert!(!potential_pair.both_active);
}

#[test]
fn invalid_duplicates_and_unknown_active_paths_are_reported() {
    let mut broken = listed("mods/broken", "broken.mod", "Broken");
    broken.about = None;
    broken.valid = false;
    broken.invalid_reason = Some(InvalidReason::BrokenXml {
        message: "bad xml".to_string(),
    });

    let mut missing_package = listed("mods/no-pkg", "missing.packageid", "NoPkg");
    missing_package.valid = false;
    missing_package.invalid_reason = Some(InvalidReason::MissingPackageId);

    let mods = vec![
        listed("mods/a", "a.mod", "A"),
        listed("mods/z-dup", "a.mod", "Duplicate A"),
        broken,
        missing_package,
    ];
    let rules: BTreeMap<PackageId, ExternalRule> = BTreeMap::new();
    let report = check(
        &mods,
        &active(&["mods/a", "mods/ghost"]),
        options(true),
        &rules,
        &rules,
    );

    assert_eq!(report.duplicate_packages.len(), 1);
    let duplicate = &report.duplicate_packages[0];
    assert_eq!(duplicate.package_id.as_str(), "a.mod");
    assert_eq!(duplicate.kept_name, "A");
    assert_eq!(duplicate.duplicate_name, "Duplicate A");
    assert_eq!(duplicate.duplicate_path, PathBuf::from("mods/z-dup"));

    assert_eq!(report.invalid_mods.len(), 2);
    assert!(
        report
            .invalid_mods
            .iter()
            .any(|item| item.reason == "broken.xml" && item.package_id.is_none())
    );
    let missing_pkg = report
        .invalid_mods
        .iter()
        .find(|item| item.reason == "missing.packageid")
        .expect("缺 packageId 应报告");
    assert!(missing_pkg.package_id.is_none());

    assert_eq!(report.active_mods, 1);
    assert_eq!(report.inactive_mods, 3);
    assert_eq!(report.unknown_active_paths, 1);
}

#[test]
fn load_order_violations_only_inspect_active_order() {
    let mods = vec![
        with_rules(listed("mods/a", "a.mod", "A"), |rules| {
            load_after(rules, &["b.mod"]);
        }),
        listed("mods/b", "b.mod", "B"),
        with_rules(listed("mods/c", "c.mod", "C"), |rules| {
            load_after(rules, &["d.mod"]);
        }),
        listed("mods/d", "d.mod", "D"),
    ];
    let rules: BTreeMap<PackageId, ExternalRule> = BTreeMap::new();
    let report = check(
        &mods,
        &active(&["mods/a", "mods/b"]),
        options(true),
        &rules,
        &rules,
    );

    assert_eq!(report.load_order_violations.len(), 1);
    let violation = &report.load_order_violations[0];
    assert_eq!(violation.owner.as_str(), "a.mod");
    assert_eq!(violation.target.as_str(), "b.mod");
    assert_eq!(violation.kind, LoadOrderKind::LoadAfter);
}

#[test]
fn active_cycles_are_reported_and_inactive_cycles_ignored() {
    let mods = vec![
        with_rules(listed("mods/a", "a.mod", "A"), |rules| {
            load_after(rules, &["b.mod"]);
        }),
        with_rules(listed("mods/b", "b.mod", "B"), |rules| {
            load_after(rules, &["a.mod"]);
        }),
        with_rules(listed("mods/c", "c.mod", "C"), |rules| {
            load_after(rules, &["d.mod"]);
        }),
        with_rules(listed("mods/d", "d.mod", "D"), |rules| {
            load_after(rules, &["c.mod"]);
        }),
    ];
    let rules: BTreeMap<PackageId, ExternalRule> = BTreeMap::new();
    let report = check(
        &mods,
        &active(&["mods/a", "mods/b"]),
        options(true),
        &rules,
        &rules,
    );
    assert_eq!(report.cycles.len(), 1);
    assert_eq!(report.cycles[0].first(), report.cycles[0].last());
    assert!(report.cycles[0].iter().any(|id| id.as_str() == "a.mod"));
    assert!(report.cycles[0].iter().any(|id| id.as_str() == "b.mod"));
    assert!(!report.cycles[0].iter().any(|id| id.as_str() == "c.mod"));
}
