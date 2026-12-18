//! 选中模组的关系集合（ADR 0040 D4）。
//!
//! 纯函数：只依据传入的已安装模组条目计算依赖、被依赖、同联动集与参考性翻译线索，
//! 不访问文件系统 / 网络，不返回绝对路径。

use std::collections::BTreeSet;

use serde::Serialize;

/// 参与关系计算的轻量条目（由 server 从 `ListedMod` 与 aux 联动归属装配）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelationEntry {
    pub path_hash: String,
    pub name: String,
    pub package_id: Option<String>,
    /// 该模组声明的全部依赖主 packageId。
    pub dependency_ids: Vec<String>,
    /// 该模组声明的全部依赖备选 packageId（`alternativePackageIds`）。
    pub alternative_package_ids: Vec<String>,
    pub link_id: Option<i64>,
    pub official: bool,
    pub valid: bool,
}

/// `GET /api/mods/relations` 的领域结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ModRelations {
    pub id: String,
    pub dependencies: Vec<String>,
    pub dependents: Vec<String>,
    pub linked: Vec<String>,
    pub translations: Vec<String>,
}

/// 翻译模组线索词（名称或 packageId 中出现即视为候选）。
const TRANSLATION_CUES: &[&str] = &[
    "translation",
    "translate",
    "localization",
    "localisation",
    "language pack",
    "languagepack",
    "zh-cn",
    "zh_cn",
    "simplified chinese",
    "汉化",
    "翻译",
    "翻譯",
    "简中",
    "簡中",
    "简体中文",
    "簡體中文",
    "中文化",
];

fn normalize_id(value: &str) -> String {
    value.trim().to_lowercase()
}

fn normalize_name(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn has_translation_cue(entry: &RelationEntry) -> bool {
    let name = entry.name.to_lowercase();
    let package = entry
        .package_id
        .as_deref()
        .map(str::to_lowercase)
        .unwrap_or_default();
    TRANSLATION_CUES
        .iter()
        .any(|cue| name.contains(cue) || package.contains(cue))
}

fn declares_package(entry: &RelationEntry, package_id: &str) -> bool {
    entry
        .dependency_ids
        .iter()
        .chain(entry.alternative_package_ids.iter())
        .any(|declared| normalize_id(declared) == package_id)
}

fn sorted_unique(ids: impl IntoIterator<Item = String>) -> Vec<String> {
    ids.into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// 计算选中模组的四组关系；未知 `selected_id` 返回 `None`。
pub fn compute_relations(entries: &[RelationEntry], selected_id: &str) -> Option<ModRelations> {
    let selected = entries
        .iter()
        .find(|entry| entry.path_hash == selected_id)?;
    let selected_package = selected.package_id.as_deref().map(normalize_id);
    let selected_name = normalize_name(&selected.name);

    // ① 依赖：选中模组声明的主 packageId 按输入顺序在已安装模组中的首个命中。
    let mut dependencies = Vec::new();
    for declared in &selected.dependency_ids {
        let wanted = normalize_id(declared);
        if wanted.is_empty() {
            continue;
        }
        if let Some(found) = entries.iter().find(|entry| {
            entry.path_hash != selected.path_hash
                && entry
                    .package_id
                    .as_deref()
                    .is_some_and(|package| normalize_id(package) == wanted)
        }) {
            dependencies.push(found.path_hash.clone());
        }
    }

    // ② 被依赖：候选依赖主 / 备选 packageId 命中选中模组主 packageId。
    let mut dependents = Vec::new();
    if let Some(target) = selected_package.as_deref().filter(|id| !id.is_empty()) {
        for entry in entries {
            if entry.path_hash == selected.path_hash {
                continue;
            }
            if declares_package(entry, target) {
                dependents.push(entry.path_hash.clone());
            }
        }
    }

    // ③ 同联动集：共享同一个非空 link_id。
    let mut linked = Vec::new();
    if let Some(link_id) = selected.link_id {
        for entry in entries {
            if entry.path_hash != selected.path_hash && entry.link_id == Some(link_id) {
                linked.push(entry.path_hash.clone());
            }
        }
    }

    // ④ 翻译线索：保守启发式，只作高亮参考。
    let mut translations = Vec::new();
    for entry in entries {
        if entry.path_hash == selected.path_hash || entry.official || !entry.valid {
            continue;
        }
        if !has_translation_cue(entry) {
            continue;
        }
        let depends_on_selected = selected_package
            .as_deref()
            .filter(|id| !id.is_empty())
            .is_some_and(|target| declares_package(entry, target));
        let name_contains_selected = selected_name.chars().count() >= 2
            && normalize_name(&entry.name).contains(&selected_name);
        let package_prefix = selected_package
            .as_deref()
            .filter(|id| !id.is_empty())
            .is_some_and(|target| {
                entry
                    .package_id
                    .as_deref()
                    .map(normalize_id)
                    .is_some_and(|package| package.starts_with(&format!("{target}.")))
            });
        if depends_on_selected || name_contains_selected || package_prefix {
            translations.push(entry.path_hash.clone());
        }
    }

    Some(ModRelations {
        id: selected.path_hash.clone(),
        dependencies: sorted_unique(dependencies),
        dependents: sorted_unique(dependents),
        linked: sorted_unique(linked),
        translations: sorted_unique(translations),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(
        id: &str,
        name: &str,
        package: Option<&str>,
        dependencies: &[&str],
        alternatives: &[&str],
    ) -> RelationEntry {
        RelationEntry {
            path_hash: id.to_string(),
            name: name.to_string(),
            package_id: package.map(str::to_string),
            dependency_ids: dependencies
                .iter()
                .map(|value| (*value).to_string())
                .collect(),
            alternative_package_ids: alternatives
                .iter()
                .map(|value| (*value).to_string())
                .collect(),
            link_id: None,
            official: false,
            valid: true,
        }
    }

    #[test]
    fn dependencies_and_dependents_include_alternatives_and_case_insensitively() {
        let mut base = entry("b", "Base", Some("Author.Base"), &["pack.core"], &[]);
        base.link_id = Some(7);
        let mut core = entry("a", "Core", Some("Pack.Core"), &[], &[]);
        core.link_id = Some(7);
        let dependent = entry(
            "c",
            "Addon",
            Some("Other.Addon"),
            &["Some.Dep"],
            &["AUTHOR.BASE"],
        );
        let unrelated = entry("d", "Other", Some("Other.Other"), &["Missing.Dep"], &[]);
        let entries = vec![core, base, dependent, unrelated];

        let relations = compute_relations(&entries, "b").expect("selected exists");
        assert_eq!(relations.id, "b");
        assert_eq!(relations.dependencies, vec!["a".to_string()]);
        assert_eq!(relations.dependents, vec!["c".to_string()]);
        assert_eq!(relations.linked, vec!["a".to_string()]);
    }

    #[test]
    fn missing_dependencies_and_self_references_are_excluded() {
        let mut selected = entry(
            "b",
            "Self",
            Some("self.mod"),
            &["self.mod", "missing.mod"],
            &[],
        );
        selected.link_id = Some(3);
        let entries = vec![selected];

        let relations = compute_relations(&entries, "b").expect("selected exists");
        assert!(relations.dependencies.is_empty());
        assert!(relations.dependents.is_empty());
        assert!(relations.linked.is_empty());
    }

    #[test]
    fn translation_heuristic_requires_cue_and_relationship() {
        let selected = entry(
            "base",
            "Vanilla Expanded",
            Some("vanilla.expanded"),
            &[],
            &[],
        );
        let by_name = entry(
            "t1",
            "Vanilla Expanded 汉化",
            Some("community.mod"),
            &[],
            &[],
        );
        let by_package = entry(
            "t2",
            "Language Patch",
            Some("vanilla.expanded.translation"),
            &[],
            &[],
        );
        let by_dependency = entry(
            "t3",
            "Some Translation",
            Some("other.translation"),
            &["vanilla.expanded"],
            &[],
        );
        let no_cue = entry(
            "t4",
            "Vanilla Expanded Addon",
            Some("vanilla.expanded.addon"),
            &["vanilla.expanded"],
            &[],
        );
        let mut official = entry(
            "t5",
            "Vanilla Expanded 汉化",
            Some("vanilla.expanded.official"),
            &[],
            &[],
        );
        official.official = true;
        let mut invalid = entry(
            "t6",
            "Vanilla Expanded 汉化",
            Some("vanilla.expanded.invalid"),
            &[],
            &[],
        );
        invalid.valid = false;
        let short = entry("s", "A", Some("a.mod"), &[], &[]);
        let short_translation = entry("t7", "A 汉化", Some("other.translations"), &[], &[]);
        let entries = vec![
            selected.clone(),
            by_name,
            by_package,
            by_dependency,
            no_cue,
            official,
            invalid,
            short.clone(),
            short_translation,
        ];

        let relations = compute_relations(&entries, "base").expect("selected exists");
        assert_eq!(
            relations.translations,
            vec!["t1".to_string(), "t2".to_string(), "t3".to_string()]
        );
        let short_relations = compute_relations(&entries, "s").expect("selected exists");
        assert!(short_relations.translations.is_empty());
    }

    #[test]
    fn unknown_selected_returns_none() {
        let entries = vec![entry("a", "A", Some("a.mod"), &[], &[])];
        assert_eq!(compute_relations(&entries, "missing"), None);
    }
}
