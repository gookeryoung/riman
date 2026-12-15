//! 排序性能守护（ADR 0003 P2 / H3）。
//!
//! 预算来自 H3：2000 模组、平均约 3 条边，单次排序 ≤ 300 ms（release，SSD）。
//! debug 构建没有优化，阈值按经验放宽到 5 s——它只用来发现复杂度退化（比如误引入 O(n³)），
//! 真正的预算判定在 release 下跑。

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::listed;
use rimsort_core::mods::ListedMod;
use rimsort_core::sort::{SortAlgorithm, Sorter};

const MOD_COUNT: usize = 2000;
const EDGES: [usize; 3] = [1, 3, 7];

fn build_mods() -> Vec<ListedMod> {
    (0..MOD_COUNT)
        .map(|index| {
            let package_id = format!("perf.mod.{index:04}");
            let name = format!("Perf Mod {index:04}");
            let mut module = listed(&format!("mods/{package_id}"), &package_id, &name);
            if let Some(about) = module.about.as_mut() {
                for gap in EDGES {
                    if index >= gap {
                        about
                            .rules
                            .load_after
                            .push(rimsort_core::mods::PackageId::new(format!(
                                "perf.mod.{:04}",
                                index - gap
                            )));
                    }
                }
            }
            module
        })
        .collect()
}

#[test]
fn sorts_two_thousand_mods_within_budget() {
    let mods = build_mods();
    let active: BTreeSet<PathBuf> = mods.iter().map(|module| module.path.clone()).collect();

    for algorithm in [SortAlgorithm::Topological, SortAlgorithm::Alphabetical] {
        let started = Instant::now();
        let result = Sorter::new(&mods, &active)
            .with_algorithm(algorithm)
            .sort()
            .unwrap_or_else(|error| panic!("{algorithm:?} 排序失败：{error}"));
        let elapsed = started.elapsed();
        eprintln!("{algorithm:?}: {MOD_COUNT} 模组耗时 {elapsed:?}");

        assert_eq!(result.order.len(), MOD_COUNT, "{algorithm:?} 丢了模组");
        assert!(
            result.warnings.missing_dependencies.is_empty(),
            "{algorithm:?} 不该有缺失依赖"
        );

        let budget = if cfg!(debug_assertions) {
            Duration::from_secs(5)
        } else {
            Duration::from_millis(300)
        };
        assert!(
            elapsed < budget,
            "{algorithm:?} 排序耗时 {elapsed:?}，超过预算 {budget:?}"
        );
    }
}
