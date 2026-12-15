//! tier 划分与扩展（ADR 0003 D5）。
//!
//! tier0 / tier1 向「依赖」方向扩展，tier3 向「被依赖」方向扩展；tier 之间允许重叠，
//! 由 `Sorter` 按 tier0 → tier3 拼接后去重。语义与 `sort_controller.py:113-143` 一致。

use std::collections::BTreeSet;

use crate::mods::PackageId;

use super::compile::Compiled;
use super::graph::DependencyGraph;

/// 内置 tier0 名单，与 `app/utils/constants.py:KNOWN_TIER_ZERO_MODS` 一致。
pub const KNOWN_TIER_ZERO_MODS: &[&str] = &[
    "zetrith.prepatcher",
    "brrainz.harmony",
    "brrainz.visualexceptions",
    "ludeon.rimworld",
    "ludeon.rimworld.royalty",
    "ludeon.rimworld.ideology",
    "ludeon.rimworld.biotech",
    "ludeon.rimworld.anomaly",
    "ludeon.rimworld.odyssey",
];

/// 内置 tier1 名单，与 `app/utils/constants.py:KNOWN_TIER_ONE_MODS` 一致。
pub const KNOWN_TIER_ONE_MODS: &[&str] = &[
    "adaptive.storage.framework",
    "aoba.framework",
    "aoba.exosuit.framework",
    "ebsg.framework",
    "imranfish.xmlextensions",
    "thesepeople.ritualattachableoutcomes",
    "ohno.asf.ab.local",
    "oskarpotocki.vanillafactionsexpanded.core",
    "owlchemist.cherrypicker",
    "redmattis.betterprerequisites",
    "smashphil.vehicleframework",
    "unlimitedhugs.hugslib",
    "vanillaexpanded.backgrounds",
];

/// 四个 tier 的子图。索引即 tier 编号。
pub(crate) struct TierGraphs {
    pub graphs: [DependencyGraph; 4],
}

pub(crate) fn build(compiled: &Compiled, active: &BTreeSet<PackageId>) -> TierGraphs {
    let active_graph = compiled.graph.subgraph(active);

    let tier_zero = expand(
        &compiled.tier_zero_seeds,
        active,
        &active_graph,
        Direction::Forward,
    );
    let tier_one = expand(
        &compiled.tier_one_seeds,
        active,
        &active_graph,
        Direction::Forward,
    );
    let tier_three = expand(
        &compiled.tier_three_seeds,
        active,
        &active_graph,
        Direction::Reverse,
    );

    let mut tier_two = active.clone();
    for member in tier_zero.iter().chain(&tier_one).chain(&tier_three) {
        tier_two.remove(member);
    }

    let members = [tier_zero, tier_one, tier_two, tier_three];
    let graphs = std::array::from_fn(|index| active_graph.subgraph(&members[index]));
    TierGraphs { graphs }
}

enum Direction {
    Forward,
    Reverse,
}

/// 从种子出发做闭包，只保留激活集合内的模组。
///
/// 种子本身不在激活集合时整支跳过（Python 版同样不把它的依赖带进来）。
fn expand(
    seeds: &BTreeSet<PackageId>,
    active: &BTreeSet<PackageId>,
    graph: &DependencyGraph,
    direction: Direction,
) -> BTreeSet<PackageId> {
    let mut members: BTreeSet<PackageId> = BTreeSet::new();
    let mut stack: Vec<PackageId> = Vec::new();

    for seed in seeds {
        if active.contains(seed) {
            members.insert(seed.clone());
            stack.push(seed.clone());
        }
    }

    while let Some(package_id) = stack.pop() {
        let neighbors: Vec<PackageId> = match direction {
            Direction::Forward => graph.dependencies(&package_id).cloned().collect(),
            Direction::Reverse => graph.dependents(&package_id).cloned().collect(),
        };
        for neighbor in neighbors {
            if members.insert(neighbor.clone()) {
                stack.push(neighbor);
            }
        }
    }

    members
}
