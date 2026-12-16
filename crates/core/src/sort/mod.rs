//! 排序引擎：规则编译、tier 划分、Topological / Alphabetical 两种算法与环检测。
//!
//! 口径见 ADR 0003 与 S0003。三条不变量决定了这里的写法：
//! 同输入同输出（I1）、纯函数（I2）、有环即整体失败（I3）。
//! 所有迭代顺序都落在 `BTreeMap` / `BTreeSet` 上，不依赖哈希顺序。

mod alphabetical;
mod compile;
mod cycle;
mod error;
mod graph;
mod tiers;
mod topological;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::mods::{ListedMod, PackageId};

pub use compile::{ExternalRule, SortOptions};
pub use error::SortError;

pub(crate) use compile::EffectiveRules;
use compile::{SortMod, compile as compile_rules, merge_rules};

/// 合并单个模组的三层排序规则；检查模块复用同一口径，避免规则合并分叉（S0003 §2）。
pub(crate) fn merged_rules(
    about: &crate::mods::Rules,
    community: Option<&ExternalRule>,
    user: Option<&ExternalRule>,
) -> EffectiveRules {
    merge_rules(about, community, user)
}

/// 排序算法，与 `settings.json` 的 `sorting_algorithm` 同名（S0002 §3.3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortAlgorithm {
    #[default]
    Topological,
    Alphabetical,
}

impl SortAlgorithm {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Topological => "Topological",
            Self::Alphabetical => "Alphabetical",
        }
    }
}

/// 排序警告：不阻断排序，但要回传给 UI / CLI（S0003 §6）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SortWarnings {
    /// 声明了但不在模组集合里的依赖（ADR 0003 D8）。
    pub missing_dependencies: Vec<MissingDependency>,
    /// 被跳过的条目：没有 About.xml，或同一 packageId 的重复副本。
    pub invalid_mods: Vec<InvalidMod>,
    /// `ModsConfig.xml` 里存在、但当前扫描结果里没有的路径。
    pub unknown_active_paths: Vec<PathBuf>,
    /// 声明的不兼容对，对称去重后按 `(小, 大)` 排列。
    pub incompatibilities: Vec<(PackageId, PackageId)>,
    /// 因与显式规则冲突而丢弃的推断边数量（ADR 0003 D7）。
    pub ignored_inferred_edges: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MissingDependency {
    pub owner: PackageId,
    pub declared: PackageId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidMod {
    pub path: PathBuf,
    pub reason: InvalidModReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidModReason {
    /// 没有可用的 About.xml，无法参与排序。
    NoAboutXml,
    /// 同一 packageId 的第二个副本；排序只用按路径排序后的第一个（ADR 0002 D1）。
    DuplicatePackageId,
}

/// 排序结果：顺序即加载顺序。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SortResult {
    pub order: Vec<PathBuf>,
    pub warnings: SortWarnings,
}

/// 排序入口。
///
/// ```no_run
/// # use std::collections::BTreeSet;
/// # use std::path::PathBuf;
/// # use rimsort_core::mods::ListedMod;
/// # use rimsort_core::sort::{SortAlgorithm, Sorter};
/// # fn demo(mods: &[ListedMod], active: &BTreeSet<PathBuf>) {
/// let result = Sorter::new(mods, active)
///     .with_algorithm(SortAlgorithm::Topological)
///     .sort()
///     .expect("有环时返回 SortError::Cycle");
/// # let _ = result;
/// # }
/// ```
pub struct Sorter<'a> {
    mods: &'a [ListedMod],
    active: &'a BTreeSet<PathBuf>,
    algorithm: SortAlgorithm,
    options: SortOptions,
    community: Option<&'a BTreeMap<PackageId, ExternalRule>>,
    user: Option<&'a BTreeMap<PackageId, ExternalRule>>,
}

impl<'a> Sorter<'a> {
    pub fn new(mods: &'a [ListedMod], active: &'a BTreeSet<PathBuf>) -> Self {
        Self {
            mods,
            active,
            algorithm: SortAlgorithm::default(),
            options: SortOptions::default(),
            community: None,
            user: None,
        }
    }

    pub fn with_algorithm(mut self, algorithm: SortAlgorithm) -> Self {
        self.algorithm = algorithm;
        self
    }

    pub fn with_options(mut self, options: SortOptions) -> Self {
        self.options = options;
        self
    }

    pub fn with_community_rules(mut self, rules: &'a BTreeMap<PackageId, ExternalRule>) -> Self {
        self.community = Some(rules);
        self
    }

    pub fn with_user_rules(mut self, rules: &'a BTreeMap<PackageId, ExternalRule>) -> Self {
        self.user = Some(rules);
        self
    }

    /// 执行排序。存在环时返回 [`SortError::Cycle`]，不返回部分结果（I3）。
    pub fn sort(&self) -> Result<SortResult, SortError> {
        let mut warnings = SortWarnings::default();

        // 按路径遍历：扫描可能来自 rayon，顺序不稳定；排序结果不能因此漂移（I1）。
        let mut by_path: BTreeMap<&Path, &ListedMod> = BTreeMap::new();
        for listed in self.mods {
            by_path.entry(listed.path.as_path()).or_insert(listed);
        }

        let mut sortable: Vec<SortMod> = Vec::with_capacity(by_path.len());
        let mut pid_to_path: BTreeMap<PackageId, PathBuf> = BTreeMap::new();
        let mut path_to_pid: BTreeMap<PathBuf, PackageId> = BTreeMap::new();
        let mut seen: BTreeSet<PackageId> = BTreeSet::new();
        let mut unsortable: BTreeSet<PathBuf> = BTreeSet::new();
        let mut duplicate_paths: BTreeSet<PathBuf> = BTreeSet::new();

        for listed in by_path.values() {
            let Some(about) = listed.about.as_ref() else {
                unsortable.insert(listed.path.clone());
                continue;
            };
            if !seen.insert(about.package_id.clone()) {
                duplicate_paths.insert(listed.path.clone());
                // 排序只针对激活列表：未活动副本即使 packageId 重复也不进排序警告。
                if self.active.contains(&listed.path) {
                    warnings.invalid_mods.push(InvalidMod {
                        path: listed.path.clone(),
                        reason: InvalidModReason::DuplicatePackageId,
                    });
                }
                continue;
            }
            let community = self
                .community
                .and_then(|rules| rules.get(&about.package_id));
            let user = self.user.and_then(|rules| rules.get(&about.package_id));
            sortable.push(SortMod {
                package_id: about.package_id.clone(),
                name: about.name.clone(),
                rules: merge_rules(&about.rules, community, user),
            });
            pid_to_path.insert(about.package_id.clone(), listed.path.clone());
            path_to_pid.insert(listed.path.clone(), about.package_id.clone());
        }

        let mut active_pids: BTreeSet<PackageId> = BTreeSet::new();
        for path in self.active {
            if let Some(package_id) = path_to_pid.get(path) {
                active_pids.insert(package_id.clone());
            } else if unsortable.contains(path) {
                warnings.invalid_mods.push(InvalidMod {
                    path: path.clone(),
                    reason: InvalidModReason::NoAboutXml,
                });
            } else if !duplicate_paths.contains(path) {
                warnings.unknown_active_paths.push(path.clone());
            }
        }

        // 排序与警告都只覆盖激活集合：未活动模组的规则 / 依赖 / 冲突不参与排序，
        // 也不出现在排序警告里（缺失依赖按激活集合判定，已安装但未启用同样算缺失）。
        let active_mods: Vec<SortMod> = sortable
            .into_iter()
            .filter(|module| active_pids.contains(&module.package_id))
            .collect();
        let compiled = compile_rules(&active_mods, self.options);
        warnings.missing_dependencies = compiled.missing_dependencies.clone();
        warnings.ignored_inferred_edges = compiled.ignored_inferred_edges;
        warnings.incompatibilities = compiled.incompatibility_pairs();

        let active_graph = compiled.graph.subgraph(&active_pids);
        let cycles = cycle::detect(&active_graph);
        if !cycles.is_empty() {
            return Err(SortError::Cycle { cycles });
        }

        let tiers = tiers::build(&compiled, &active_pids);
        let names = NameIndex::new(&active_mods);
        let mut order: Vec<PathBuf> = Vec::with_capacity(active_pids.len());
        for graph in &tiers.graphs {
            let sorted = match self.algorithm {
                SortAlgorithm::Topological => topological::sort(graph, &names),
                SortAlgorithm::Alphabetical => alphabetical::sort(graph, &names),
            };
            for package_id in sorted {
                if let Some(path) = pid_to_path.get(&package_id) {
                    order.push(path.clone());
                }
            }
        }

        // tier 之间允许重叠，按首次出现去重（S0003 §3）。
        let mut seen_paths: BTreeSet<PathBuf> = BTreeSet::new();
        order.retain(|path| seen_paths.insert(path.clone()));

        Ok(SortResult { order, warnings })
    }
}

/// 名称查找：整体排序用小写键，Alphabetical 的依赖插入用原文（与 Python 版一致）。
pub(crate) struct NameIndex {
    entries: BTreeMap<PackageId, NameEntry>,
}

struct NameEntry {
    folded: String,
    display: String,
}

/// Python 版在名称不可用时的占位串；正常情况下不会命中。
const MISSING_NAME: &str = "name error in mod about.xml";

impl NameIndex {
    fn new(mods: &[SortMod]) -> Self {
        let entries = mods
            .iter()
            .map(|module| {
                (
                    module.package_id.clone(),
                    NameEntry {
                        folded: module.name.to_lowercase(),
                        display: module.name.clone(),
                    },
                )
            })
            .collect();
        Self { entries }
    }

    /// 大小写折叠后的名称，用于层内与整体排序。
    pub(crate) fn folded(&self, package_id: &PackageId) -> &str {
        self.entries
            .get(package_id)
            .map_or(MISSING_NAME, |entry| entry.folded.as_str())
    }

    /// 原始名称，用于 Alphabetical 的依赖排序。
    pub(crate) fn display(&self, package_id: &PackageId) -> &str {
        self.entries
            .get(package_id)
            .map_or(MISSING_NAME, |entry| entry.display.as_str())
    }
}
