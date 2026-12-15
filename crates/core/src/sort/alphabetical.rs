//! Alphabetical 排序：字母序 + 递归强制插入（ADR 0003 D4）。
//!
//! 复刻 `app/sort/alphabetical_sort.py`：按名称排序后逐个插入；插入某个模组时，
//! 把它在当前层级内的依赖按「回看已插入子段、找最后一个被依赖者之后」的规则插到它前面。
//! 递归用显式栈实现，避免长依赖链打爆调用栈。

use crate::mods::PackageId;

use super::NameIndex;
use super::graph::DependencyGraph;

pub(crate) fn sort(graph: &DependencyGraph, names: &NameIndex) -> Vec<PackageId> {
    let mut mods: Vec<PackageId> = graph.nodes().cloned().collect();
    mods.sort_by(|left, right| {
        names
            .folded(left)
            .cmp(names.folded(right))
            .then_with(|| left.cmp(right))
    });

    let mut order: Vec<PackageId> = Vec::with_capacity(mods.len());
    for package_id in mods {
        if order.contains(&package_id) {
            continue;
        }
        order.push(package_id.clone());
        let index = order.len() - 1;
        force_insert(&mut order, graph, names, package_id, index);
    }
    order
}

/// 一层递归帧，等价于 Python 的一次 `_recursively_force_insert` 调用。
struct Frame {
    package_id: PackageId,
    /// 该模组被插入时的下标；插入它的依赖时从这里开始找位置。
    index: usize,
    dependencies: Vec<PackageId>,
    next: usize,
}

fn force_insert(
    order: &mut Vec<PackageId>,
    graph: &DependencyGraph,
    names: &NameIndex,
    package_id: PackageId,
    index: usize,
) {
    let dependencies = sorted_dependencies(graph, names, &package_id);
    let mut stack = vec![Frame {
        package_id,
        index,
        dependencies,
        next: 0,
    }];

    while let Some(frame) = stack.last_mut() {
        if frame.next >= frame.dependencies.len() {
            stack.pop();
            continue;
        }
        let dependency = frame.dependencies[frame.next].clone();
        frame.next += 1;
        if order.contains(&dependency) {
            continue;
        }

        let parent_id = frame.package_id.clone();
        let parent_index = frame.index;
        let parent_position = order
            .iter()
            .position(|entry| entry == &parent_id)
            .unwrap_or(parent_index);

        // Python: 在 [刚插入位置, 当前模组位置) 这段里反向找「依赖指向的最后一个元素」，
        // 插到它后面；找不到就落在本段的起点。若父亲尚未移动，两处相同。
        let mut insert_at = parent_index;
        for candidate in order[parent_index..parent_position].iter().rev() {
            if graph
                .dependencies(&dependency)
                .any(|entry| entry == candidate)
            {
                insert_at = order
                    .iter()
                    .position(|entry| entry == candidate)
                    .unwrap_or(parent_index)
                    + 1;
                break;
            }
        }

        order.insert(insert_at, dependency.clone());
        let dependencies = sorted_dependencies(graph, names, &dependency);
        stack.push(Frame {
            package_id: dependency,
            index: insert_at,
            dependencies,
            next: 0,
        });
    }
}

fn sorted_dependencies(
    graph: &DependencyGraph,
    names: &NameIndex,
    package_id: &PackageId,
) -> Vec<PackageId> {
    let mut dependencies: Vec<PackageId> = graph.dependencies(package_id).cloned().collect();
    // Python 这一层用原始名称比较（`alphabetical_sort.py:85`），不折叠大小写；
    // 同名时的次序在 Python 里取决于集合顺序，这里用 packageId 兜底（S0003 §9）。
    dependencies.sort_by(|left, right| {
        names
            .display(left)
            .cmp(names.display(right))
            .then_with(|| left.cmp(right))
    });
    dependencies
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
