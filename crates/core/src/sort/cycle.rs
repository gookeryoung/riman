//! 环检测（ADR 0003 D6）。
//!
//! 用 Kosaraju 求强连通分量（SCC）；每个非平凡分量输出一条能覆盖全部成员的闭合游走，
//! 形如 `A → B → C → A`。这样 UI 一次就能看到整个环，而不是只看到其中一条边。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::mods::PackageId;

use super::graph::DependencyGraph;

/// 返回每个环的闭合路径：首尾同一个 packageId。
///
/// 结果按路径起点的 packageId 排序，保证跨平台一致（I1）。
pub(crate) fn detect(graph: &DependencyGraph) -> Vec<Vec<PackageId>> {
    let mut cycles: Vec<Vec<PackageId>> = Vec::new();

    for component in components(graph) {
        if component.len() == 1 {
            let Some(only) = component.iter().next() else {
                continue;
            };
            if graph
                .dependencies(only)
                .any(|dependency| dependency == only)
            {
                cycles.push(vec![only.clone(), only.clone()]);
            }
            continue;
        }
        cycles.push(closed_walk(&component, graph));
    }

    cycles.sort_by(|left, right| left.first().cmp(&right.first()));
    cycles
}

struct Frame {
    node: PackageId,
    dependencies: Vec<PackageId>,
    next: usize,
}

/// Kosaraju：先在正向图上按完成时间压栈，再在反向图上按逆序收集分量。
fn components(graph: &DependencyGraph) -> Vec<BTreeSet<PackageId>> {
    let mut visited: BTreeSet<PackageId> = BTreeSet::new();
    let mut finish: Vec<PackageId> = Vec::new();

    for start in graph.nodes() {
        if !visited.insert(start.clone()) {
            continue;
        }
        let mut stack = vec![Frame {
            node: start.clone(),
            dependencies: graph.dependencies(start).cloned().collect(),
            next: 0,
        }];
        while let Some(frame) = stack.last_mut() {
            if frame.next < frame.dependencies.len() {
                let dependency = frame.dependencies[frame.next].clone();
                frame.next += 1;
                if visited.insert(dependency.clone()) {
                    let dependencies = graph.dependencies(&dependency).cloned().collect();
                    stack.push(Frame {
                        node: dependency,
                        dependencies,
                        next: 0,
                    });
                }
            } else {
                finish.push(frame.node.clone());
                stack.pop();
            }
        }
    }

    let mut assigned: BTreeSet<PackageId> = BTreeSet::new();
    let mut components: Vec<BTreeSet<PackageId>> = Vec::new();

    for start in finish.iter().rev() {
        if !assigned.insert(start.clone()) {
            continue;
        }
        let mut component = BTreeSet::from([start.clone()]);
        let mut stack = vec![start.clone()];
        while let Some(node) = stack.pop() {
            for dependent in graph.dependents(&node) {
                if assigned.insert(dependent.clone()) {
                    component.insert(dependent.clone());
                    stack.push(dependent.clone());
                }
            }
        }
        components.push(component);
    }

    components
}

/// 在强连通分量里构造一条覆盖全部成员、首尾相同的游走。
fn closed_walk(component: &BTreeSet<PackageId>, graph: &DependencyGraph) -> Vec<PackageId> {
    let Some(start) = component.iter().next().cloned() else {
        return Vec::new();
    };

    let mut walk = vec![start.clone()];
    let mut visited = BTreeSet::from([start.clone()]);

    for target in component {
        if visited.contains(target) {
            continue;
        }
        let forward = shortest_path(graph, &start, target, component);
        let backward = shortest_path(graph, target, &start, component);
        for package_id in forward.iter().skip(1) {
            walk.push(package_id.clone());
            visited.insert(package_id.clone());
        }
        for package_id in backward.iter().skip(1) {
            walk.push(package_id.clone());
            visited.insert(package_id.clone());
        }
    }

    walk
}

/// 分量内的最短有向路径；不可达时退化为起点（正常不会发生）。
fn shortest_path(
    graph: &DependencyGraph,
    from: &PackageId,
    to: &PackageId,
    component: &BTreeSet<PackageId>,
) -> Vec<PackageId> {
    if from == to {
        return vec![from.clone()];
    }

    let mut parents: BTreeMap<PackageId, PackageId> = BTreeMap::new();
    let mut seen: BTreeSet<PackageId> = BTreeSet::from([from.clone()]);
    let mut queue: VecDeque<PackageId> = VecDeque::from([from.clone()]);

    while let Some(node) = queue.pop_front() {
        for dependency in graph.dependencies(&node) {
            if !component.contains(dependency) || !seen.insert(dependency.clone()) {
                continue;
            }
            parents.insert(dependency.clone(), node.clone());
            if dependency == to {
                let mut path = vec![to.clone()];
                let mut cursor = to.clone();
                while let Some(parent) = parents.get(&cursor) {
                    path.push(parent.clone());
                    cursor = parent.clone();
                }
                path.reverse();
                return path;
            }
            queue.push_back(dependency.clone());
        }
    }

    vec![from.clone()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closed(path: &[PackageId]) -> bool {
        path.len() >= 3 && path.first() == path.last()
    }

    #[test]
    fn finds_two_node_cycle() {
        let a = PackageId::new("a");
        let b = PackageId::new("b");
        let mut graph = DependencyGraph::new();
        graph.add_edge(&a, &b);
        graph.add_edge(&b, &a);
        let cycles = detect(&graph);
        assert_eq!(cycles.len(), 1);
        assert!(closed(&cycles[0]));
        assert_eq!(cycles[0].len(), 3);
    }

    #[test]
    fn finds_self_loop() {
        let a = PackageId::new("a");
        let mut graph = DependencyGraph::new();
        graph.add_edge(&a, &a);
        assert_eq!(detect(&graph), vec![vec![a.clone(), a]]);
    }

    #[test]
    fn covers_every_member_of_component() {
        let a = PackageId::new("a");
        let b = PackageId::new("b");
        let c = PackageId::new("c");
        let mut graph = DependencyGraph::new();
        graph.add_edge(&a, &b);
        graph.add_edge(&b, &c);
        graph.add_edge(&c, &a);
        graph.add_edge(&b, &a);
        let cycles = detect(&graph);
        assert_eq!(cycles.len(), 1);
        assert!(closed(&cycles[0]));
        let members: BTreeSet<&PackageId> = cycles[0].iter().collect();
        assert_eq!(members.len(), 3);
    }

    #[test]
    fn acyclic_graph_has_no_cycles() {
        let mut graph = DependencyGraph::new();
        graph.add_edge(&PackageId::new("a"), &PackageId::new("b"));
        graph.add_edge(&PackageId::new("b"), &PackageId::new("c"));
        assert!(detect(&graph).is_empty());
    }

    #[test]
    fn reports_disjoint_cycles_separately() {
        let mut graph = DependencyGraph::new();
        for (left, right) in [("a", "b"), ("c", "d")] {
            graph.add_edge(&PackageId::new(left), &PackageId::new(right));
            graph.add_edge(&PackageId::new(right), &PackageId::new(left));
        }
        assert_eq!(detect(&graph).len(), 2);
    }
}
