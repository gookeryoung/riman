//! 依赖图的表示（ADR 0003 D2）。
//!
//! 正向边 `A → B` 表示 A 加载在 B 之后；同时维护反向边供 tier3 扩展使用。
//! 两个方向都用 `BTreeMap` / `BTreeSet`，保证任意平台迭代顺序一致（I1）。

use std::collections::{BTreeMap, BTreeSet};

use crate::mods::PackageId;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DependencyGraph {
    nodes: BTreeSet<PackageId>,
    forward: BTreeMap<PackageId, BTreeSet<PackageId>>,
    reverse: BTreeMap<PackageId, BTreeSet<PackageId>>,
}

impl DependencyGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_node(&mut self, package_id: &PackageId) {
        self.nodes.insert(package_id.clone());
    }

    /// 加一条 `from` 依赖 `to` 的边。
    pub fn add_edge(&mut self, from: &PackageId, to: &PackageId) {
        self.add_node(from);
        self.add_node(to);
        self.forward
            .entry(from.clone())
            .or_default()
            .insert(to.clone());
        self.reverse
            .entry(to.clone())
            .or_default()
            .insert(from.clone());
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn nodes(&self) -> impl Iterator<Item = &PackageId> {
        self.nodes.iter()
    }

    /// `package_id` 依赖的模组（必须更早加载）。
    pub fn dependencies(&self, package_id: &PackageId) -> impl Iterator<Item = &PackageId> {
        self.forward.get(package_id).into_iter().flatten()
    }

    /// 依赖 `package_id` 的模组（必须更晚加载）。
    pub fn dependents(&self, package_id: &PackageId) -> impl Iterator<Item = &PackageId> {
        self.reverse.get(package_id).into_iter().flatten()
    }

    /// 取子图：`members` 全部成为节点，只保留两端都在 `members` 里的边。
    ///
    /// 与 Python 版 `extract_tier_subgraph` 一致：没有边的成员也要留下，
    /// 否则 Alphabetical 会把它们漏掉（它只遍历图里的 key）。
    pub fn subgraph(&self, members: &BTreeSet<PackageId>) -> Self {
        let mut graph = Self::new();
        for member in members {
            graph.add_node(member);
        }
        for member in members {
            let Some(dependencies) = self.forward.get(member) else {
                continue;
            };
            for dependency in dependencies {
                if members.contains(dependency) {
                    graph.add_edge(member, dependency);
                }
            }
        }
        graph
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph() -> DependencyGraph {
        let mut graph = DependencyGraph::new();
        graph.add_edge(&PackageId::new("a"), &PackageId::new("b"));
        graph.add_edge(&PackageId::new("b"), &PackageId::new("c"));
        graph.add_node(&PackageId::new("d"));
        graph
    }

    #[test]
    fn keeps_both_directions() {
        let graph = graph();
        let a = PackageId::new("a");
        let b = PackageId::new("b");
        assert_eq!(graph.dependencies(&a).collect::<Vec<_>>(), vec![&b]);
        assert_eq!(graph.dependents(&b).collect::<Vec<_>>(), vec![&a]);
    }

    #[test]
    fn subgraph_drops_crossing_edges_but_keeps_members() {
        let graph = graph();
        let members = BTreeSet::from([PackageId::new("a"), PackageId::new("b")]);
        let subgraph = graph.subgraph(&members);
        assert_eq!(subgraph.node_count(), 2);
        let a = PackageId::new("a");
        assert_eq!(subgraph.dependencies(&a).count(), 1);

        let only_a = BTreeSet::from([PackageId::new("a")]);
        let subgraph = graph.subgraph(&only_a);
        assert_eq!(subgraph.node_count(), 1);
        assert_eq!(subgraph.dependencies(&a).count(), 0);
    }
}
