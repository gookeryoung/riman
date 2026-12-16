//! Topological 排序与环检测的验收用例（ADR 0003 P0）。

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use common::{
    active, bottom, dependency, external, incompatible_with, listed, load_after, paths, sort, top,
    with_rules,
};
use rimsort_core::mods::AboutXml;
use rimsort_core::sort::{
    InvalidModReason, SortAlgorithm, SortError, SortOptions, SortWarnings, Sorter,
};

fn five_mods() -> Vec<rimsort_core::mods::ListedMod> {
    vec![
        with_rules(listed("mods/a", "a.mod", "A"), |rules| {
            load_after(rules, &["d.mod", "e.mod"]);
        }),
        listed("mods/b", "b.mod", "B"),
        listed("mods/c", "c.mod", "C"),
        with_rules(listed("mods/d", "d.mod", "D"), |rules| {
            load_after(rules, &["e.mod"]);
        }),
        listed("mods/e", "e.mod", "E"),
    ]
}

#[test]
fn s0003_example_produces_layered_order() {
    let mods = five_mods();
    let active = active(&["mods/a", "mods/b", "mods/c", "mods/d", "mods/e"]);
    let result = sort(&mods, &active, SortAlgorithm::Topological);
    assert_eq!(
        paths(&result),
        vec!["mods/b", "mods/c", "mods/e", "mods/d", "mods/a"]
    );
}

#[test]
fn same_name_is_broken_by_package_id() {
    let mods = vec![
        listed("mods/x1", "b.mod", "Same Name"),
        listed("mods/x2", "a.mod", "Same Name"),
        listed("mods/x3", "c.mod", "Zulu"),
    ];
    let active = active(&["mods/x1", "mods/x2", "mods/x3"]);
    let result = sort(&mods, &active, SortAlgorithm::Topological);
    assert_eq!(paths(&result), vec!["mods/x2", "mods/x1", "mods/x3"]);
}

#[test]
fn tier_zero_is_first_and_expands_dependencies() {
    let mods = vec![
        listed("mods/prepatcher", "zetrith.prepatcher", "Prepatcher"),
        listed("mods/harmony", "brrainz.harmony", "Harmony"),
        listed("mods/rimworld", "ludeon.rimworld", "RimWorld"),
        with_rules(listed("mods/m1", "m1.mod", "M1"), |rules| {
            load_after(rules, &["brrainz.harmony"]);
        }),
        listed("mods/m2", "m2.mod", "M2"),
    ];
    let active = active(&[
        "mods/prepatcher",
        "mods/harmony",
        "mods/rimworld",
        "mods/m1",
        "mods/m2",
    ]);
    let result = sort(&mods, &active, SortAlgorithm::Topological);
    assert_eq!(
        paths(&result),
        vec![
            "mods/harmony",
            "mods/prepatcher",
            "mods/rimworld",
            "mods/m1",
            "mods/m2"
        ]
    );
}

#[test]
fn load_top_on_tier_zero_mod_does_not_duplicate_it() {
    let mods = vec![
        listed("mods/harmony", "brrainz.harmony", "Harmony"),
        listed("mods/other", "other.mod", "Other"),
    ];
    let active = active(&["mods/harmony", "mods/other"]);
    let community = external(&[("brrainz.harmony", top())]);
    let result = Sorter::new(&mods, &active)
        .with_community_rules(&community)
        .sort()
        .expect("排序成功");
    assert_eq!(paths(&result), vec!["mods/harmony", "mods/other"]);
}

#[test]
fn load_bottom_pulls_in_reverse_dependencies() {
    let mods = vec![
        listed("mods/x", "x.mod", "Alpha"),
        with_rules(listed("mods/y", "y.mod", "Bravo"), |rules| {
            load_after(rules, &["z.mod"]);
        }),
        listed("mods/z", "z.mod", "Charlie"),
    ];
    let active = active(&["mods/x", "mods/y", "mods/z"]);
    let community = external(&[("z.mod", bottom())]);
    let result = Sorter::new(&mods, &active)
        .with_community_rules(&community)
        .sort()
        .expect("排序成功");
    assert_eq!(paths(&result), vec!["mods/x", "mods/z", "mods/y"]);
}

#[test]
fn two_node_cycle_returns_readable_path() {
    let mods = vec![
        with_rules(listed("mods/a", "a.mod", "A"), |rules| {
            load_after(rules, &["b.mod"]);
        }),
        with_rules(listed("mods/b", "b.mod", "B"), |rules| {
            load_after(rules, &["a.mod"]);
        }),
    ];
    let active = active(&["mods/a", "mods/b"]);
    let error = Sorter::new(&mods, &active).sort().expect_err("应报环");
    match error {
        SortError::Cycle { cycles } => {
            assert_eq!(cycles.len(), 1);
            assert_eq!(cycles[0].first(), cycles[0].last(), "环必须闭合");
            assert_eq!(cycles[0].len(), 3, "两个节点 + 回到起点");
            assert_eq!(SortError::Cycle { cycles }.code(), "sort_cycle");
        }
    }
}

#[test]
fn self_loop_is_rejected_even_though_python_drops_it() {
    // Python 的 toposort 会丢弃自依赖（toposort.py: `e != item`），ADR 0003 D6 要求报环。
    let mods = vec![with_rules(listed("mods/a", "a.mod", "A"), |rules| {
        load_after(rules, &["a.mod"]);
    })];
    let active = active(&["mods/a"]);
    let error = Sorter::new(&mods, &active).sort().expect_err("自环应报错");
    match error {
        SortError::Cycle { cycles } => assert_eq!(
            cycles,
            vec![vec![
                rimsort_core::mods::PackageId::new("a.mod"),
                rimsort_core::mods::PackageId::new("a.mod")
            ]]
        ),
    }
}

#[test]
fn disjoint_cycles_are_all_reported() {
    let mut mods = Vec::new();
    for (left, right) in [("a", "b"), ("c", "d")] {
        mods.push(with_rules(
            listed(&format!("mods/{left}"), &format!("{left}.mod"), left),
            |rules| load_after(rules, &[&format!("{right}.mod")]),
        ));
        mods.push(with_rules(
            listed(&format!("mods/{right}"), &format!("{right}.mod"), right),
            |rules| load_after(rules, &[&format!("{left}.mod")]),
        ));
    }
    let active = active(&["mods/a", "mods/b", "mods/c", "mods/d"]);
    match Sorter::new(&mods, &active).sort() {
        Err(SortError::Cycle { cycles }) => assert_eq!(cycles.len(), 2),
        Ok(_) => panic!("应报环"),
    }
}

#[test]
fn missing_dependency_is_reported_without_breaking_order() {
    let mods = vec![
        with_rules(listed("mods/a", "a.mod", "A"), |rules| {
            dependency(rules, "absent.mod", &[]);
        }),
        listed("mods/b", "b.mod", "B"),
    ];
    let active = active(&["mods/a", "mods/b"]);
    let result = sort(&mods, &active, SortAlgorithm::Topological);
    assert_eq!(paths(&result), vec!["mods/a", "mods/b"]);
    let warnings = &result.warnings;
    assert_eq!(warnings.missing_dependencies.len(), 1);
    assert_eq!(warnings.missing_dependencies[0].owner.as_str(), "a.mod");
    assert_eq!(
        warnings.missing_dependencies[0].declared.as_str(),
        "absent.mod"
    );
}

#[test]
fn duplicate_package_id_keeps_first_path() {
    let mods = vec![
        listed("mods/first", "dup.mod", "First"),
        listed("mods/second", "dup.mod", "Second"),
    ];
    let active = active(&["mods/first", "mods/second"]);
    let result = sort(&mods, &active, SortAlgorithm::Topological);
    assert_eq!(paths(&result), vec!["mods/first"]);
    assert!(matches!(
        result.warnings.invalid_mods[0].reason,
        InvalidModReason::DuplicatePackageId
    ));
}

#[test]
fn active_entries_that_cannot_sort_are_reported() {
    let mut without_about = listed("mods/broken", "broken.mod", "Broken");
    without_about.about = None;
    let mods = vec![listed("mods/a", "a.mod", "A"), without_about];
    let active = active(&["mods/a", "mods/broken", "mods/ghost"]);
    let result = sort(&mods, &active, SortAlgorithm::Topological);
    assert_eq!(paths(&result), vec!["mods/a"]);

    let SortWarnings {
        invalid_mods,
        unknown_active_paths,
        ..
    } = result.warnings;
    assert!(invalid_mods.iter().any(|entry| {
        entry.path == std::path::Path::new("mods/broken")
            && entry.reason == InvalidModReason::NoAboutXml
    }));
    assert_eq!(unknown_active_paths, vec![PathBuf::from("mods/ghost")]);
}

#[test]
fn moddependencies_become_load_after_only_when_enabled() {
    let mods = vec![
        with_rules(listed("mods/a", "a.mod", "A"), |rules| {
            dependency(rules, "b.mod", &[]);
        }),
        listed("mods/b", "b.mod", "B"),
    ];
    let active = active(&["mods/a", "mods/b"]);

    let off = sort(&mods, &active, SortAlgorithm::Topological);
    assert_eq!(paths(&off), vec!["mods/a", "mods/b"]);

    let options = SortOptions {
        use_moddependencies_as_load_these_before: true,
        ..SortOptions::default()
    };
    let on = common::sort_with_options(&mods, &active, SortAlgorithm::Topological, options);
    assert_eq!(paths(&on), vec!["mods/b", "mods/a"]);
}

#[test]
fn inferred_edge_conflicting_with_explicit_rule_is_dropped() {
    let mods = vec![
        with_rules(listed("mods/c", "c.mod", "C"), |rules| {
            dependency(rules, "d.mod", &[]);
        }),
        with_rules(listed("mods/d", "d.mod", "D"), |rules| {
            load_after(rules, &["c.mod"]);
        }),
    ];
    let active = active(&["mods/c", "mods/d"]);
    let options = SortOptions {
        use_moddependencies_as_load_these_before: true,
        ..SortOptions::default()
    };
    let result = common::sort_with_options(&mods, &active, SortAlgorithm::Topological, options);
    assert_eq!(paths(&result), vec!["mods/c", "mods/d"]);
    assert_eq!(result.warnings.ignored_inferred_edges, 1);
}

#[test]
fn tier_one_mods_do_not_get_inferred_edges() {
    let mods = vec![
        with_rules(
            listed("mods/hugslib", "unlimitedhugs.hugslib", "Alpha"),
            |rules| {
                dependency(rules, "g.mod", &[]);
            },
        ),
        listed("mods/g", "g.mod", "Zeta"),
    ];
    let active = active(&["mods/hugslib", "mods/g"]);
    let options = SortOptions {
        use_moddependencies_as_load_these_before: true,
        ..SortOptions::default()
    };
    let result = common::sort_with_options(&mods, &active, SortAlgorithm::Topological, options);
    assert_eq!(paths(&result), vec!["mods/hugslib", "mods/g"]);
}

#[test]
fn alternative_package_ids_can_satisfy_dependencies() {
    let mods = vec![
        with_rules(listed("mods/a", "a.mod", "Alpha"), |rules| {
            dependency(rules, "missing.mod", &["alt.mod"]);
        }),
        listed("mods/alt", "alt.mod", "Zulu"),
    ];
    let active = active(&["mods/a", "mods/alt"]);

    let options = SortOptions {
        use_moddependencies_as_load_these_before: true,
        use_alternative_package_ids: true,
    };
    let satisfied = common::sort_with_options(&mods, &active, SortAlgorithm::Topological, options);
    assert_eq!(paths(&satisfied), vec!["mods/alt", "mods/a"]);
    assert!(satisfied.warnings.missing_dependencies.is_empty());

    let options = SortOptions {
        use_moddependencies_as_load_these_before: true,
        use_alternative_package_ids: false,
    };
    let unsatisfied =
        common::sort_with_options(&mods, &active, SortAlgorithm::Topological, options);
    assert_eq!(paths(&unsatisfied), vec!["mods/a", "mods/alt"]);
    assert_eq!(unsatisfied.warnings.missing_dependencies.len(), 1);
}

#[test]
fn rules_from_three_sources_are_merged() {
    let mods = vec![
        with_rules(listed("mods/a", "a.mod", "A"), |rules| {
            load_after(rules, &["b.mod"]);
        }),
        listed("mods/b", "b.mod", "B"),
        listed("mods/c", "c.mod", "C"),
        listed("mods/d", "d.mod", "D"),
    ];
    let active = active(&["mods/a", "mods/b", "mods/c", "mods/d"]);
    let community_rule = rimsort_core::sort::ExternalRule {
        load_top: true,
        load_after: [rimsort_core::mods::PackageId::new("c.mod")]
            .into_iter()
            .collect(),
        ..Default::default()
    };
    let community: std::collections::BTreeMap<_, _> =
        [(rimsort_core::mods::PackageId::new("a.mod"), community_rule)]
            .into_iter()
            .collect();
    let mut user: std::collections::BTreeMap<_, _> = std::collections::BTreeMap::new();
    let mut rule = rimsort_core::sort::ExternalRule::default();
    rule.load_before
        .insert(rimsort_core::mods::PackageId::new("d.mod"));
    user.insert(rimsort_core::mods::PackageId::new("a.mod"), rule);

    let result = Sorter::new(&mods, &active)
        .with_community_rules(&community)
        .with_user_rules(&user)
        .sort()
        .expect("排序成功");
    assert_eq!(paths(&result), vec!["mods/b", "mods/c", "mods/a", "mods/d"]);
}

#[test]
fn incompatibilities_are_reported_symmetrically() {
    let mods = vec![
        with_rules(listed("mods/a", "a.mod", "A"), |rules| {
            incompatible_with(rules, &["b.mod"]);
        }),
        listed("mods/b", "b.mod", "B"),
    ];
    let active = active(&["mods/a", "mods/b"]);
    let result = sort(&mods, &active, SortAlgorithm::Topological);
    let pairs = &result.warnings.incompatibilities;
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].0.as_str(), "a.mod");
    assert_eq!(pairs[0].1.as_str(), "b.mod");
}

#[test]
fn empty_active_set_sorts_to_empty_vec() {
    let mods = five_mods();
    let active: BTreeSet<PathBuf> = BTreeSet::new();
    let result = sort(&mods, &active, SortAlgorithm::Topological);
    assert!(result.order.is_empty());
}

#[test]
fn mod_without_about_is_skipped_but_does_not_panic() {
    let mut broken = listed("mods/broken", "broken.mod", "Broken");
    broken.about = None;
    let mods = vec![broken, listed("mods/a", "a.mod", "A")];
    let active = active(&["mods/a"]);
    let result = sort(&mods, &active, SortAlgorithm::Topological);
    assert_eq!(paths(&result), vec!["mods/a"]);
}

#[test]
fn about_xml_type_is_reachable() {
    // 防止测试构造器与模型漂移：字段改名时这里先红。
    let module = listed("mods/a", "a.mod", "A");
    let about: &AboutXml = module.about.as_ref().expect("about 存在");
    assert_eq!(about.name, "A");
}

#[test]
fn inactive_mods_do_not_produce_sort_warnings() {
    let mut broken = listed("mods/broken", "broken.mod", "Broken");
    broken.about = None;
    let mods = vec![
        listed("mods/a", "a.mod", "A"),
        with_rules(listed("mods/b", "b.mod", "B"), |rules| {
            dependency(rules, "absent.mod", &[]);
        }),
        with_rules(listed("mods/c", "c.mod", "C"), |rules| {
            incompatible_with(rules, &["a.mod"]);
        }),
        listed("mods/z-dupe", "a.mod", "Duplicate A"),
        broken,
    ];
    let active = active(&["mods/a"]);
    let result = sort(&mods, &active, SortAlgorithm::Topological);
    assert_eq!(paths(&result), vec!["mods/a"]);
    assert_eq!(result.warnings, SortWarnings::default());
}

#[test]
fn active_mod_dependency_on_inactive_installed_mod_is_reported_missing() {
    let mods = vec![
        with_rules(listed("mods/a", "a.mod", "A"), |rules| {
            dependency(rules, "b.mod", &[]);
        }),
        listed("mods/b", "b.mod", "B"),
    ];
    let active = active(&["mods/a"]);
    let result = sort(&mods, &active, SortAlgorithm::Topological);
    assert_eq!(paths(&result), vec!["mods/a"]);
    assert_eq!(result.warnings.missing_dependencies.len(), 1);
    assert_eq!(
        result.warnings.missing_dependencies[0].owner.as_str(),
        "a.mod"
    );
    assert_eq!(
        result.warnings.missing_dependencies[0].declared.as_str(),
        "b.mod"
    );
}
