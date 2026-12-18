//! 健康检查基准：2000 / 5000 个活动模组，测 `check` 的完整检查路径。
//!
//! 语料带链式与跨段 `loadAfter`、声明的 `modDependencies`、少量 `incompatibleWith`，
//! 让规则合并、依赖判定、不兼容对、加载顺序与环检测都实际运行；不读磁盘。

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;

use riman_core::check::check;
use riman_core::mods::{AboutXml, ListedMod, ModDependency, ModType, PackageId, Rules};
use riman_core::sort::SortOptions;

const MOD_COUNTS: [usize; 2] = [2000, 5000];

fn synthetic_mods(count: usize) -> Vec<ListedMod> {
    let mut mods = Vec::with_capacity(count);
    for index in 0..count {
        let mut rules = Rules::default();
        if index > 0 {
            let previous = PackageId::new(format!("bench.mod{:04}", index - 1));
            rules.load_after.push(previous.clone());
            if index.is_multiple_of(10) {
                rules.dependencies.push(ModDependency {
                    package_id: previous,
                    display_name: Some(format!("Bench Mod {:04}", index - 1)),
                    workshop_url: None,
                    alternative_package_ids: Vec::new(),
                });
            }
        }
        if index >= 10 && index % 5 == 0 {
            rules
                .load_after
                .push(PackageId::new(format!("bench.mod{:04}", index - 10)));
        }
        if index % 50 == 0 && index + 1 < count {
            rules
                .incompatible_with
                .push(PackageId::new(format!("bench.mod{:04}", index + 1)));
        }

        mods.push(ListedMod {
            path: PathBuf::from(format!("/bench/Mod{index:04}")),
            path_hash: format!("hash{index:04}"),
            mod_type: ModType::Local,
            published_file_id: None,
            about: Some(AboutXml {
                package_id: PackageId::new(format!("bench.mod{index:04}")),
                name: format!("Bench Mod {index:04}"),
                authors: vec!["riman Bench".to_string()],
                mod_version: Some("1.0".to_string()),
                supported_versions: vec!["1.5".to_string()],
                url: None,
                description: None,
                mod_icon_path: None,
                rules,
            }),
            valid: true,
            invalid_reason: None,
        });
    }
    mods
}

fn main() {
    let args = common::parse_args();
    let community = BTreeMap::new();
    let user = BTreeMap::new();
    let mut metrics = Vec::new();

    for count in MOD_COUNTS {
        let mods = synthetic_mods(count);
        let active_order: Vec<PathBuf> = mods.iter().map(|item| item.path.clone()).collect();
        let report = check(
            &mods,
            &active_order,
            SortOptions::default(),
            &community,
            &user,
        );
        assert_eq!(report.active_mods, count);
        assert!(report.incompatibilities.len() >= count / 50);

        let budget = if count == 2000 { 100.0 } else { 150.0 };
        metrics.push(common::measure(
            format!("check.report.{count}"),
            Some(budget),
            args.runs,
            || {
                let report = check(
                    &mods,
                    &active_order,
                    SortOptions::default(),
                    &community,
                    &user,
                );
                std::hint::black_box((
                    report.active_mods,
                    report.missing_dependencies.len(),
                    report.incompatibilities.len(),
                    report.cycles.len(),
                ));
            },
        ));
    }

    std::process::exit(common::finish("check", &metrics, &args));
}
