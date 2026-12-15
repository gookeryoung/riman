//! Topological 排序：Kahn 分层，层内按 `(名称小写, packageId)` 升序（ADR 0003 D3）。
//!
//! 与 Python 版 `toposort` 的分层定义一致：每轮取当前零入度集合作为一层，
//! 层内再排序。显式 tie-break 消除 Python 集合顺序带来的不确定性（S0003 §9）。

use std::collections::{BTreeMap, BTreeSet};

use crate::mods::PackageId;

use super::NameIndex;
use super::graph::DependencyGraph;

pub(crate) fn sort(graph: &DependencyGraph, names: &NameIndex) -> Vec<PackageId> {
    let mut remaining: BTreeMap<PackageId, usize> = graph
        .nodes()
        .map(|package_id| (package_id.clone(), graph.dependencies(package_id).count()))
        .collect();

    let mut current: BTreeSet<PackageId> = remaining
        .iter()
        .filter(|(_, degree)| **degree == 0)
        .map(|(package_id, _)| package_id.clone())
        .collect();

    let mut order: Vec<PackageId> = Vec::with_capacity(remaining.len());

    while !current.is_empty() {
        let mut layer: Vec<PackageId> = current.into_iter().collect();
        layer.sort_by(|left, right| {
            names
                .folded(left)
                .cmp(names.folded(right))
                .then_with(|| left.cmp(right))
        });

        let mut next: BTreeSet<PackageId> = BTreeSet::new();
        for package_id in &layer {
            for dependent in graph.dependents(package_id) {
                let Some(degree) = remaining.get_mut(dependent) else {
                    continue;
                };
                *degree -= 1;
                if *degree == 0 {
                    next.insert(dependent.clone());
                }
            }
        }

        order.extend(layer);
        current = next;
    }

    // 环由调用方在排序前拦下（I3）；这里只防御性地返回已排好的部分。
    debug_assert_eq!(
        order.len(),
        graph.node_count(),
        "cycle must be rejected before sorting"
    );
    order
}
