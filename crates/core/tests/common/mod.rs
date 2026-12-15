//! 排序集成测试的共用构造器与断言。

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use rimsort_core::mods::{AboutXml, ListedMod, ModDependency, ModType, PackageId, Rules};
use rimsort_core::sort::{
    ExternalRule, SortAlgorithm, SortOptions, SortResult, SortWarnings, Sorter,
};

/// 构造一个最小可排序条目（About 存在、规则为空）。
pub fn listed(path: &str, package_id: &str, name: &str) -> ListedMod {
    ListedMod {
        path: PathBuf::from(path),
        path_hash: format!("hash:{path}"),
        mod_type: ModType::Local,
        published_file_id: None,
        about: Some(AboutXml {
            package_id: PackageId::new(package_id),
            name: name.to_string(),
            authors: Vec::new(),
            mod_version: None,
            supported_versions: Vec::new(),
            url: None,
            description: None,
            mod_icon_path: None,
            rules: Rules::default(),
        }),
        valid: true,
        invalid_reason: None,
    }
}

/// 在 [`listed`] 的基础上改 About 规则。
pub fn with_rules(mut module: ListedMod, edit: impl FnOnce(&mut Rules)) -> ListedMod {
    if let Some(about) = module.about.as_mut() {
        edit(&mut about.rules);
    }
    module
}

pub fn load_after(rules: &mut Rules, package_ids: &[&str]) {
    rules
        .load_after
        .extend(package_ids.iter().map(|id| PackageId::new(*id)));
}

pub fn load_before(rules: &mut Rules, package_ids: &[&str]) {
    rules
        .load_before
        .extend(package_ids.iter().map(|id| PackageId::new(*id)));
}

pub fn incompatible_with(rules: &mut Rules, package_ids: &[&str]) {
    rules
        .incompatible_with
        .extend(package_ids.iter().map(|id| PackageId::new(*id)));
}

pub fn dependency(rules: &mut Rules, package_id: &str, alternatives: &[&str]) {
    rules.dependencies.push(ModDependency {
        package_id: PackageId::new(package_id),
        display_name: Some(package_id.to_string()),
        workshop_url: None,
        alternative_package_ids: alternatives.iter().map(|id| PackageId::new(*id)).collect(),
    });
}

pub fn active(paths: &[&str]) -> BTreeSet<PathBuf> {
    paths.iter().map(PathBuf::from).collect()
}

pub fn external(rules: &[(&str, ExternalRuleSetter)]) -> BTreeMap<PackageId, ExternalRule> {
    rules
        .iter()
        .map(|(package_id, setter)| {
            let mut rule = ExternalRule::default();
            (setter)(&mut rule);
            (PackageId::new(*package_id), rule)
        })
        .collect()
}

pub type ExternalRuleSetter = fn(&mut ExternalRule);

pub fn top() -> ExternalRuleSetter {
    |rule| rule.load_top = true
}

pub fn bottom() -> ExternalRuleSetter {
    |rule| rule.load_bottom = true
}

pub fn sort(
    mods: &[ListedMod],
    active_paths: &BTreeSet<PathBuf>,
    algorithm: SortAlgorithm,
) -> SortResult {
    Sorter::new(mods, active_paths)
        .with_algorithm(algorithm)
        .sort()
        .expect("预期排序成功")
}

pub fn sort_with_options(
    mods: &[ListedMod],
    active_paths: &BTreeSet<PathBuf>,
    algorithm: SortAlgorithm,
    options: SortOptions,
) -> SortResult {
    Sorter::new(mods, active_paths)
        .with_algorithm(algorithm)
        .with_options(options)
        .sort()
        .expect("预期排序成功")
}

/// 把路径统一成 `/` 分隔，便于与 JSON 语料比对。
pub fn normalize(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub fn paths(result: &SortResult) -> Vec<String> {
    result.order.iter().map(|path| normalize(path)).collect()
}

pub fn warnings(result: &SortResult) -> &SortWarnings {
    &result.warnings
}
