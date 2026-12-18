//! 排序基准：2000 / 5000 个合成模组，测 Topological / Alphabetical 两条主路径。
//!
//! 语料是**确定性合成**的（固定 LCG 与链式 loadAfter），不读磁盘、不联网（H14），
//! 所以同一台机器上任意两次 `make bench` 的差异只来自代码，不来自数据。

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use riman_core::mods::{AboutXml, ListedMod, ModType, PackageId, Rules};
use riman_core::sort::{SortAlgorithm, Sorter};

/// H3：2000 模组单次排序 ≤ 300 ms；0.2 P2 工程护栏：5000 模组拓扑 ≤ 150 ms、字母 ≤ 300 ms。
const MOD_COUNTS: [usize; 2] = [2000, 5000];

fn synthetic_mods(count: usize) -> (Vec<ListedMod>, BTreeSet<PathBuf>) {
    let mut mods = Vec::with_capacity(count);
    let mut active = BTreeSet::new();

    for i in 0..count {
        let package_id = PackageId::new(format!("bench.mod{i:04}"));
        let path = PathBuf::from(format!("/bench/Mod{i:04}"));
        active.insert(path.clone());

        let mut rules = Rules::default();
        if i > 0 {
            rules
                .load_after
                .push(PackageId::new(format!("bench.mod{:04}", i - 1)));
        }
        // 每 5 个再跨 10 格连一条边：让图不是一条纯链，tier 划分与层内排序都要真跑。
        if i >= 10 && i % 5 == 0 {
            rules
                .load_after
                .push(PackageId::new(format!("bench.mod{:04}", i - 10)));
        }

        mods.push(ListedMod {
            path,
            path_hash: format!("hash{i:04}"),
            mod_type: ModType::Local,
            published_file_id: None,
            about: Some(AboutXml {
                package_id,
                name: format!("Bench Mod {i:04}"),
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

    (mods, active)
}

fn main() {
    let args = common::parse_args();
    let mut metrics = Vec::new();

    for count in MOD_COUNTS {
        let (mods, active) = synthetic_mods(count);
        let topological_budget = if count == 2000 { 300.0 } else { 150.0 };
        let alphabetical_budget = 300.0;
        metrics.push(common::measure(
            format!("sort.topological.{count}"),
            Some(topological_budget),
            args.runs,
            || {
                Sorter::new(&mods, &active)
                    .with_algorithm(SortAlgorithm::Topological)
                    .sort()
                    .expect("合成语料无环，排序不应失败");
            },
        ));
        metrics.push(common::measure(
            format!("sort.alphabetical.{count}"),
            Some(alphabetical_budget),
            args.runs,
            || {
                Sorter::new(&mods, &active)
                    .with_algorithm(SortAlgorithm::Alphabetical)
                    .sort()
                    .expect("合成语料无环，排序不应失败");
            },
        ));
    }

    std::process::exit(common::finish("sort", &metrics, &args));
}
