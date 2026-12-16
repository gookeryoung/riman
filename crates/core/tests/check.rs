//! 模组健康检查（活动 + 未活动）的领域验收用例。

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use common::{dependency, incompatible_with, listed, load_after, with_rules};
use rimsort_core::check::{
    CheckContext, ConfigIssueKind, DependencyIssueKind, InstanceDirectory, LoadOrderKind, Severity,
    VersionIssueKind, check, check_with_context, resolve_game_version_major_minor,
};
use rimsort_core::db::{Replacement, Replacements};
use rimsort_core::mods::{InvalidReason, ModsConfig, PackageId};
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

#[test]
fn game_major_minor_prefers_version_txt_and_falls_back() {
    assert_eq!(
        resolve_game_version_major_minor(Some("1.5.4104 rev1234"), None).as_deref(),
        Some("1.5")
    );
    assert_eq!(
        resolve_game_version_major_minor(Some("not-a-version"), Some("1.4.3721")).as_deref(),
        Some("1.4")
    );
    assert_eq!(
        resolve_game_version_major_minor(None, Some("1.5.1")).as_deref(),
        Some("1.5")
    );
    assert_eq!(resolve_game_version_major_minor(None, None), None);
}

fn replacement(package_id: &str) -> Replacement {
    Replacement {
        new_name: "New Mod".to_string(),
        new_author: "Author".to_string(),
        new_package_id: package_id.to_string(),
        new_workshop_id: "222".to_string(),
        new_versions: vec!["1.5".to_string()],
        extra: Default::default(),
    }
}

#[test]
fn version_issues_respect_version_sources_and_warning_suppression() {
    let mut a = listed("mods/a", "a.mod", "A");
    if let Some(about) = a.about.as_mut() {
        about.supported_versions = vec!["1.4".to_string()];
    }
    a.published_file_id = Some("111".to_string());

    let mut b = listed("mods/b", "b.mod", "B");
    if let Some(about) = b.about.as_mut() {
        about.supported_versions = vec!["1.4".to_string()];
    }

    let mut c = listed("mods/c", "c.mod", "C");
    c.published_file_id = Some("111".to_string());

    let mut d = listed("mods/d", "d.mod", "D");
    if let Some(about) = d.about.as_mut() {
        about.supported_versions = vec!["1.4".to_string()];
    }

    let mut e = with_rules(listed("mods/e", "e.mod", "E"), |rules| {
        dependency(rules, "ghost.mod", &[]);
    });
    if let Some(about) = e.about.as_mut() {
        about.supported_versions = vec!["1.4".to_string()];
    }
    e.published_file_id = Some("111".to_string());

    let mods = vec![a, b, c, d, e];
    let mut replacements = Replacements::new();
    replacements.insert("111".to_string(), replacement("new.mod"));
    let context = CheckContext {
        game_version: Some("1.5".to_string()),
        no_version_warning: BTreeSet::from(["d.mod".to_string()]),
        replacements,
        ignored_warning_paths: BTreeSet::from([PathBuf::from("mods/e")]),
        ..CheckContext::default()
    };
    let rules: BTreeMap<PackageId, ExternalRule> = BTreeMap::new();
    let report = check_with_context(
        &mods,
        &active(&["mods/a", "mods/c", "mods/d", "mods/e"]),
        options(true),
        &rules,
        &rules,
        &context,
    );

    assert_eq!(report.game_version.as_deref(), Some("1.5"));
    assert_eq!(report.version_issues.len(), 4);
    let a_mismatch = report
        .version_issues
        .iter()
        .find(|issue| {
            issue.package_id.as_str() == "a.mod" && issue.code == VersionIssueKind::VersionMismatch
        })
        .expect("a.mod 版本不匹配");
    assert!(a_mismatch.replacement.is_none());
    assert_eq!(a_mismatch.supported_versions, vec!["1.4".to_string()]);
    let a_replace = report
        .version_issues
        .iter()
        .find(|issue| {
            issue.package_id.as_str() == "a.mod" && issue.code == VersionIssueKind::UseThisInstead
        })
        .expect("a.mod 替换建议");
    assert_eq!(
        a_replace
            .replacement
            .as_ref()
            .map(|item| item.new_package_id.as_str()),
        Some("new.mod")
    );
    assert!(
        report
            .version_issues
            .iter()
            .any(|issue| issue.package_id.as_str() == "b.mod"
                && issue.code == VersionIssueKind::VersionMismatch),
        "未活动模组也应报告版本不匹配"
    );
    assert!(
        report
            .version_issues
            .iter()
            .any(|issue| issue.package_id.as_str() == "c.mod"
                && issue.code == VersionIssueKind::UseThisInstead),
        "supportedVersions 为空不报 version_mismatch，但仍报替换建议"
    );
    assert!(
        !report
            .version_issues
            .iter()
            .any(|issue| issue.package_id.as_str() == "d.mod"),
        "ModIdsToFix 抑制 version_mismatch"
    );
    assert!(
        !report
            .version_issues
            .iter()
            .any(|issue| issue.package_id.as_str() == "e.mod"),
        "ignore_warnings 抑制该模组的警告"
    );
    assert!(
        report
            .missing_dependencies
            .iter()
            .any(|issue| issue.owner.as_str() == "e.mod"),
        "ignore_warnings 不抑制错误级问题"
    );
    assert_eq!(report.error_count, 1);
    assert_eq!(report.warning_count, 4);
    assert_eq!(report.info_count, 0);
}

#[test]
fn config_issues_report_saved_config_problems_and_instance_directories() {
    let mods = vec![listed("mods/a", "a.mod", "A")];
    let raw_config = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ModsConfigData>\n  <version>1.5.1</version>\n  <activeMods>\n    <li>a.mod</li>\n    <li>A.MOD</li>\n    <li>b.mod</li>\n    <li>b.mod</li>\n    <li>c.mod</li>\n  </activeMods>\n  <knownExpansions/>\n</ModsConfigData>\n";
    let config = ModsConfig::parse(
        raw_config.as_bytes(),
        std::path::Path::new("ModsConfig.xml"),
    )
    .expect("解析 ModsConfig");
    let context = CheckContext {
        game_version: Some("1.5".to_string()),
        mods_config: Some(config),
        mods_config_unreadable: true,
        missing_directories: vec![
            InstanceDirectory::WorkshopFolder,
            InstanceDirectory::GameFolder,
            InstanceDirectory::GameFolder,
        ],
        ..CheckContext::default()
    };
    let rules: BTreeMap<PackageId, ExternalRule> = BTreeMap::new();
    let report = check_with_context(&mods, &[], options(true), &rules, &rules, &context);

    let codes: Vec<&str> = report
        .config_issues
        .iter()
        .map(|issue| issue.code.code())
        .collect();
    assert_eq!(
        codes,
        vec![
            "mods_config_unreadable",
            "duplicate_active_entry",
            "duplicate_active_entry",
            "unknown_active_package",
            "unknown_active_package",
            "path_missing",
            "path_missing",
        ]
    );
    let first_duplicate = &report.config_issues[1];
    assert_eq!(first_duplicate.severity, Severity::Warning);
    assert_eq!(
        first_duplicate.package_id.as_ref().map(PackageId::as_str),
        Some("a.mod")
    );
    assert_eq!(first_duplicate.count, 2, "大小写不敏感汇总出现次数");
    let unknown = report
        .config_issues
        .iter()
        .find(|issue| {
            issue.code == ConfigIssueKind::UnknownActivePackage
                && issue
                    .package_id
                    .as_ref()
                    .is_some_and(|id| id.as_str() == "b.mod")
        })
        .expect("b.mod 启用但未安装");
    assert_eq!(unknown.count, 2);
    assert!(
        !report.config_issues.iter().any(|issue| issue.code
            == ConfigIssueKind::UnknownActivePackage
            && issue
                .package_id
                .as_ref()
                .is_some_and(|id| id.as_str() == "a.mod")),
        "已安装模组不算未知"
    );
    assert_eq!(
        report.config_issues[5].field,
        Some(InstanceDirectory::GameFolder)
    );
    assert_eq!(
        report.config_issues[6].field,
        Some(InstanceDirectory::WorkshopFolder)
    );
    assert_eq!(report.error_count, 1);
    assert_eq!(report.warning_count, 4);
    assert_eq!(report.info_count, 2);

    let default_report = check(&mods, &[], options(true), &rules, &rules);
    assert!(
        default_report
            .config_issues
            .iter()
            .any(|issue| issue.code == ConfigIssueKind::GameVersionUnknown
                && issue.severity == Severity::Info),
        "游戏版本未知应给出提示并跳过版本检查"
    );
    assert!(default_report.version_issues.is_empty());
}
