//! Alphabetical 排序：字母序 + 递归强制插入（ADR 0003 D4）。
//!
//! 复刻 `app/sort/alphabetical_sort.py`：按名称排序后逐个插入；插入某个模组时，
//! 把它在当前层级内的依赖按「回看已插入子段、找最后一个被依赖者之后」的规则插到它前面。
//! 递归用显式栈实现，避免长依赖链打爆调用栈。

use std::collections::HashMap;

use crate::mods::PackageId;

use super::NameIndex;
use super::graph::DependencyGraph;

pub(crate) fn sort(graph: &DependencyGraph, names: &NameIndex) -> Vec<PackageId> {
    let mut nodes: Vec<PackageId> = graph.nodes().cloned().collect();
    nodes.sort_by(|left, right| {
        names
            .folded(left)
            .cmp(names.folded(right))
            .then_with(|| left.cmp(right))
    });
    let node_id: HashMap<PackageId, usize> = nodes
        .iter()
        .enumerate()
        .map(|(index, package_id)| (package_id.clone(), index))
        .collect();
    let dependencies: Vec<Vec<usize>> = nodes
        .iter()
        .map(|package_id| {
            let mut deps: Vec<PackageId> = graph.dependencies(package_id).cloned().collect();
            // Python 这一层用原始名称比较（`alphabetical_sort.py:85`），不折叠大小写；
            // 同名时的次序在 Python 里取决于集合顺序，这里用 packageId 兜底（S0003 §9）。
            deps.sort_by(|left, right| {
                names
                    .display(left)
                    .cmp(names.display(right))
                    .then_with(|| left.cmp(right))
            });
            deps.iter()
                .filter_map(|dependency| node_id.get(dependency).copied())
                .collect()
        })
        .collect();

    // `order` 存节点 id；`positions[id]` 是它在 order 中的下标（未插入为 usize::MAX），
    // 用位置索引消除 `order.contains` / `position` / 反向 `position` 这类重复线性扫描。
    const UNPLACED: usize = usize::MAX;
    let mut order: Vec<usize> = Vec::with_capacity(nodes.len());
    let mut positions: Vec<usize> = vec![UNPLACED; nodes.len()];
    for id in 0..nodes.len() {
        if positions[id] != UNPLACED {
            continue;
        }
        let index = order.len();
        order.push(id);
        positions[id] = index;
        force_insert(&mut order, &mut positions, &dependencies, id, index);
    }
    order.into_iter().map(|id| nodes[id].clone()).collect()
}

/// 一层递归帧，等价于 Python 的一次 `_recursively_force_insert` 调用。
struct Frame {
    package_id: usize,
    /// 该模组被插入时的下标；插入它的依赖时从这里开始找位置。
    index: usize,
    dependencies: Vec<usize>,
    next: usize,
}

fn force_insert(
    order: &mut Vec<usize>,
    positions: &mut [usize],
    dependencies_by_id: &[Vec<usize>],
    package_id: usize,
    index: usize,
) {
    const UNPLACED: usize = usize::MAX;
    let mut stack = vec![Frame {
        package_id,
        index,
        dependencies: dependencies_by_id[package_id].clone(),
        next: 0,
    }];

    while let Some(frame) = stack.last_mut() {
        if frame.next >= frame.dependencies.len() {
            stack.pop();
            continue;
        }
        let dependency = frame.dependencies[frame.next];
        frame.next += 1;
        if positions[dependency] != UNPLACED {
            continue;
        }

        let parent_id = frame.package_id;
        let parent_index = frame.index;
        let parent_position = positions[parent_id];
        let parent_position = if parent_position == UNPLACED {
            parent_index
        } else {
            parent_position
        };

        // Python: 在 [刚插入位置, 当前模组位置) 这段里反向找「依赖指向的最后一个元素」，
        // 插到它后面；找不到就落在本段的起点。若父亲尚未移动，两处相同。
        let mut insert_at = parent_index;
        let mut lookup_index = parent_position;
        while lookup_index > parent_index {
            lookup_index -= 1;
            let candidate = order[lookup_index];
            if dependencies_by_id[dependency].contains(&candidate) {
                let candidate_position = positions[candidate];
                let candidate_position = if candidate_position == UNPLACED {
                    parent_index
                } else {
                    candidate_position
                };
                insert_at = candidate_position + 1;
                break;
            }
        }

        order.insert(insert_at, dependency);
        for (position, entry) in order.iter().enumerate().skip(insert_at) {
            positions[*entry] = position;
        }
        stack.push(Frame {
            package_id: dependency,
            index: insert_at,
            dependencies: dependencies_by_id[dependency].clone(),
            next: 0,
        });
    }
}

/// 供单元测试使用：断言某个序列满足所有边。
#[cfg(test)]
pub(crate) fn edges_satisfied(graph: &DependencyGraph, order: &[PackageId]) -> bool {
    let positions: std::collections::BTreeMap<&PackageId, usize> = order
        .iter()
        .enumerate()
        .map(|(index, package_id)| (package_id, index))
        .collect();
    for package_id in graph.nodes() {
        let Some(&position) = positions.get(package_id) else {
            continue;
        };
        for dependency in graph.dependencies(package_id) {
            let Some(&dependency_position) = positions.get(dependency) else {
                continue;
            };
            if dependency_position >= position {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_satisfied_detects_reversed_edge() {
        let mut graph = DependencyGraph::new();
        let a = PackageId::new("a");
        let b = PackageId::new("b");
        graph.add_edge(&a, &b);
        assert!(edges_satisfied(&graph, &[b.clone(), a.clone()]));
        assert!(!edges_satisfied(&graph, &[a, b]));
    }
}
