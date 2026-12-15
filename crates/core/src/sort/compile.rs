//! 规则合并与依赖图构建（ADR 0003 D5 / D7 / D8）。
//!
//! 编译阶段只做三件事：把 About → Community → User 三层规则合成一份、
//! 按 packageId 建边、把负载均衡用的 tier 种子算出来。排序阶段不再碰规则。

use std::collections::{BTreeMap, BTreeSet};

use crate::mods::{ModDependency, PackageId, Rules};

use super::MissingDependency;
use super::graph::DependencyGraph;
use super::tiers::{KNOWN_TIER_ONE_MODS, KNOWN_TIER_ZERO_MODS};

/// 排序开关，字段名与 `settings.json` 一一对应（S0002 §3.3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortOptions {
    /// `use_moddependencies_as_loadTheseBefore`：把 `modDependencies` 当 `loadAfter`。
    pub use_moddependencies_as_load_these_before: bool,
    /// `use_alternative_package_ids_as_satisfying_dependencies`：备选 id 可满足依赖。
    pub use_alternative_package_ids: bool,
}

impl Default for SortOptions {
    fn default() -> Self {
        Self {
            use_moddependencies_as_load_these_before: false,
            use_alternative_package_ids: true,
        }
    }
}

/// 社区 / 用户规则里与排序相关的部分（`communityRules.json` / `userRules.json`）。
///
/// 只保留排序需要的字段：这两份库没有 `incompatibleWith` 的语义，
/// `dependencies` 目前也只在 About 里出现，留字段是为了合并口径与 S0003 §2 一致。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExternalRule {
    pub load_after: BTreeSet<PackageId>,
    pub load_before: BTreeSet<PackageId>,
    pub load_top: bool,
    pub load_bottom: bool,
    pub dependencies: Vec<ModDependency>,
}

/// 合并后的一份规则（S0003 §2）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct EffectiveRules {
    pub load_after: BTreeSet<PackageId>,
    pub load_before: BTreeSet<PackageId>,
    pub incompatible_with: BTreeSet<PackageId>,
    pub load_first: bool,
    pub load_last: bool,
    pub dependencies: BTreeMap<PackageId, ModDependency>,
}

/// 排序需要的模组视图：比 [`crate::mods::ListedMod`] 少一层 `Option`。
pub(crate) struct SortMod {
    pub package_id: PackageId,
    pub name: String,
    pub rules: EffectiveRules,
}

/// 合并三层规则：About（最低）→ Community → User（最高）。
///
/// `loadTop` / `loadBottom` 只来自社区与用户两层：About.xml 没有这两个字段，
/// Python 版同样只读后两层（`metadata_structure.py:539`）。
pub(crate) fn merge_rules(
    about: &Rules,
    community: Option<&ExternalRule>,
    user: Option<&ExternalRule>,
) -> EffectiveRules {
    let mut merged = EffectiveRules {
        load_after: about.load_after.iter().cloned().collect(),
        load_before: about.load_before.iter().cloned().collect(),
        incompatible_with: about.incompatible_with.iter().cloned().collect(),
        load_first: false,
        load_last: false,
        dependencies: about
            .dependencies
            .iter()
            .map(|dependency| (dependency.package_id.clone(), dependency.clone()))
            .collect(),
    };

    for source in [community, user].into_iter().flatten() {
        merged.load_after.extend(source.load_after.iter().cloned());
        merged
            .load_before
            .extend(source.load_before.iter().cloned());
        for dependency in &source.dependencies {
            merged
                .dependencies
                .insert(dependency.package_id.clone(), dependency.clone());
        }
    }

    merged.load_first =
        community.is_some_and(|rule| rule.load_top) || user.is_some_and(|rule| rule.load_top);
    merged.load_last =
        community.is_some_and(|rule| rule.load_bottom) || user.is_some_and(|rule| rule.load_bottom);
    merged
}

/// 规则编译结果。字段只在排序阶段使用。
pub(crate) struct Compiled {
    pub graph: DependencyGraph,
    pub tier_zero_seeds: BTreeSet<PackageId>,
    pub tier_one_seeds: BTreeSet<PackageId>,
    pub tier_three_seeds: BTreeSet<PackageId>,
    pub incompatibilities: BTreeMap<PackageId, BTreeSet<PackageId>>,
    pub ignored_inferred_edges: usize,
    pub missing_dependencies: Vec<MissingDependency>,
}

impl Compiled {
    /// 不兼容对去重成 `(小, 大)`，避免 UI 侧再处理对称性。
    pub fn incompatibility_pairs(&self) -> Vec<(PackageId, PackageId)> {
        let mut pairs = Vec::new();
        for (owner, others) in &self.incompatibilities {
            for other in others {
                if owner < other {
                    pairs.push((owner.clone(), other.clone()));
                }
            }
        }
        pairs
    }
}

/// 编译规则并建图。`mods` 必须已按 packageId 去重，且顺序确定。
pub(crate) fn compile(mods: &[SortMod], options: SortOptions) -> Compiled {
    let all_ids: BTreeSet<PackageId> = mods
        .iter()
        .map(|module| module.package_id.clone())
        .collect();

    let tier_zero_seeds = known(KNOWN_TIER_ZERO_MODS);
    let mut tier_one_seeds = known(KNOWN_TIER_ONE_MODS);
    let mut tier_three_seeds: BTreeSet<PackageId> = BTreeSet::new();

    let mut graph = DependencyGraph::new();
    let mut incompatibilities: BTreeMap<PackageId, BTreeSet<PackageId>> = BTreeMap::new();
    let mut missing_dependencies: Vec<MissingDependency> = Vec::new();

    // 第一遍：显式规则建边、tier 种子、未安装依赖。
    for module in mods {
        let package_id = &module.package_id;
        graph.add_node(package_id);

        if module.rules.load_first && !tier_zero_seeds.contains(package_id) {
            tier_one_seeds.insert(package_id.clone());
        }
        if module.rules.load_last {
            tier_three_seeds.insert(package_id.clone());
        }

        for dependency in &module.rules.load_after {
            if all_ids.contains(dependency) {
                graph.add_edge(package_id, dependency);
            }
        }
        for target in &module.rules.load_before {
            if all_ids.contains(target) {
                graph.add_edge(target, package_id);
            }
        }
        for incompatible in &module.rules.incompatible_with {
            if !all_ids.contains(incompatible) {
                continue;
            }
            incompatibilities
                .entry(package_id.clone())
                .or_default()
                .insert(incompatible.clone());
            incompatibilities
                .entry(incompatible.clone())
                .or_default()
                .insert(package_id.clone());
        }

        for (declared, dependency) in &module.rules.dependencies {
            if all_ids.contains(declared) {
                continue;
            }
            if options.use_alternative_package_ids
                && dependency
                    .alternative_package_ids
                    .iter()
                    .any(|alternative| all_ids.contains(alternative))
            {
                continue;
            }
            missing_dependencies.push(MissingDependency {
                owner: package_id.clone(),
                declared: declared.clone(),
            });
        }
    }
    missing_dependencies.sort();

    // 第二遍：把 modDependencies 推断成 loadAfter（D7）。只依赖第一遍的结果，
    // 因而与 Python 版「先显式后推断」的两段式一致。
    let mut ignored_inferred_edges = 0;
    if options.use_moddependencies_as_load_these_before {
        let excluded: BTreeSet<PackageId> =
            tier_one_seeds.union(&tier_three_seeds).cloned().collect();
        for module in mods {
            let package_id = &module.package_id;
            if excluded.contains(package_id) {
                continue;
            }
            for (declared, dependency) in &module.rules.dependencies {
                let resolved = if all_ids.contains(declared) {
                    Some(declared.clone())
                } else if options.use_alternative_package_ids {
                    dependency
                        .alternative_package_ids
                        .iter()
                        .find(|alternative| all_ids.contains(*alternative))
                        .cloned()
                } else {
                    None
                };
                let Some(resolved) = resolved else {
                    continue;
                };
                if excluded.contains(&resolved) {
                    continue;
                }
                // 显式规则里已经有 resolved → package_id，说明推断方向相反：丢弃推断边。
                if graph
                    .dependencies(&resolved)
                    .any(|dependency| dependency == package_id)
                {
                    ignored_inferred_edges += 1;
                    continue;
                }
                graph.add_edge(package_id, &resolved);
            }
        }
    }

    Compiled {
        graph,
        tier_zero_seeds,
        tier_one_seeds,
        tier_three_seeds,
        incompatibilities,
        ignored_inferred_edges,
        missing_dependencies,
    }
}

fn known(ids: &[&str]) -> BTreeSet<PackageId> {
    ids.iter().map(|id| PackageId::new(*id)).collect()
}
