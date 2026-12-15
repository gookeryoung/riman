//! 合集展开（ADR 0005 D7）。
//!
//! Steam 的合集可以嵌套，且子项顺序由 `sortorder` 决定；这里把它展平成
//! 一份有序的 pfid 列表，供「追加到 active mods」使用。
//!
//! 展开是纯函数 + 一层薄薄的抓取：抓取只负责按层取 `GetCollectionDetails`，
//! 递归、去重、防环都在 [`expand`] 里，方便用构造数据单测。

use std::collections::{BTreeMap, HashSet};

use serde::Deserialize;

use super::validate_published_file_id;
use super::webapi::{SteamChild, SteamWebApi};
use crate::{Error, Result};

/// `SteamChild.filetype` 中代表「合集」的取值。
pub const FILE_TYPE_COLLECTION: u32 = 2;

/// `GetCollectionDetails` 返回的单个合集。
#[derive(Debug, Clone, Deserialize)]
pub struct CollectionDetails {
    /// 合集 id。
    pub publishedfileid: String,
    /// 1 = 可访问；9 = 不存在 / 非合集 / 无权限。
    #[serde(default)]
    pub result: u32,
    /// 子项；普通条目没有该字段。
    #[serde(default)]
    pub children: Vec<SteamChild>,
}

/// 展开结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectionExpansion {
    /// 访问到的合集 id（含根与嵌套），按展开顺序。
    pub collections: Vec<String>,
    /// 普通条目 id，按合集内顺序去重。
    pub members: Vec<String>,
    /// 不可访问 / 响应缺失的 id，供 UI 提示。
    pub missing: Vec<String>,
}

impl CollectionExpansion {
    /// 是否没有展开出任何模组。
    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }
}

/// 抓取合集（含嵌套）并展开。
///
/// 只对 `filetype == 2` 的子项继续下钻；普通条目直接进 `members`。
pub async fn expand_collection(api: &SteamWebApi, root: &str) -> Result<CollectionExpansion> {
    validate_published_file_id(root)?;

    let mut collections: BTreeMap<String, Vec<SteamChild>> = BTreeMap::new();
    let mut missing: Vec<String> = Vec::new();
    let mut requested: HashSet<String> = HashSet::new();
    let mut frontier = vec![root.to_string()];

    while !frontier.is_empty() {
        frontier.retain(|id| requested.insert(id.clone()));
        if frontier.is_empty() {
            break;
        }

        let details = api.get_collection_details(&frontier).await?;
        let mut next = Vec::new();
        for detail in details {
            if detail.result != 1 {
                missing.push(detail.publishedfileid);
                continue;
            }
            for child in &detail.children {
                if child.filetype == FILE_TYPE_COLLECTION {
                    next.push(child.publishedfileid.clone());
                }
            }
            collections.insert(detail.publishedfileid, detail.children);
        }
        frontier = next;
    }

    if !collections.contains_key(root) {
        return Err(Error::NotACollection(root.to_string()));
    }

    let mut expansion = expand(root, &collections);
    for id in missing {
        if !expansion.missing.contains(&id) {
            expansion.missing.push(id);
        }
    }
    Ok(expansion)
}

/// 纯展开：从根合集出发，按 `filetype` 区分「继续下钻」与「收集为模组」。
pub fn expand(root: &str, collections: &BTreeMap<String, Vec<SteamChild>>) -> CollectionExpansion {
    let mut expansion = CollectionExpansion::default();
    let mut visited = HashSet::new();
    let mut seen_members = HashSet::new();
    walk(
        root,
        collections,
        &mut visited,
        &mut seen_members,
        &mut expansion,
    );
    expansion
}

fn walk(
    id: &str,
    collections: &BTreeMap<String, Vec<SteamChild>>,
    visited: &mut HashSet<String>,
    seen_members: &mut HashSet<String>,
    expansion: &mut CollectionExpansion,
) {
    if !visited.insert(id.to_string()) {
        return;
    }
    let Some(children) = collections.get(id) else {
        expansion.missing.push(id.to_string());
        return;
    };

    expansion.collections.push(id.to_string());
    for child in children {
        if child.filetype == FILE_TYPE_COLLECTION {
            walk(
                &child.publishedfileid,
                collections,
                visited,
                seen_members,
                expansion,
            );
        } else if seen_members.insert(child.publishedfileid.clone()) {
            expansion.members.push(child.publishedfileid.clone());
        }
    }
}

/// 从用户粘贴的内容里取出合集 id：支持裸数字、创意工坊链接、`?id=` 片段。
pub fn extract_collection_id(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.bytes().all(|byte| byte.is_ascii_digit()) && trimmed.len() <= 20 {
        return Some(trimmed.to_string());
    }
    let (_, rest) = trimmed.split_once("id=")?;
    let digits: String = rest
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    (!digits.is_empty()).then_some(digits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn child(id: &str, file_type: u32) -> SteamChild {
        SteamChild {
            publishedfileid: id.to_string(),
            sortorder: 0,
            filetype: file_type,
        }
    }

    fn tree() -> BTreeMap<String, Vec<SteamChild>> {
        // 100 是根合集：101 普通、102 嵌套合集（内含 103、104）、105 普通。
        // 102 再嵌 100，形成环，展开必须停得下来。
        BTreeMap::from([
            (
                "100".to_string(),
                vec![child("101", 0), child("102", 2), child("105", 0)],
            ),
            (
                "102".to_string(),
                vec![child("103", 0), child("104", 0), child("100", 2)],
            ),
        ])
    }

    #[test]
    fn expands_nested_collections_and_stops_cycles() {
        let expansion = expand("100", &tree());
        assert_eq!(expansion.collections, vec!["100", "102"]);
        assert_eq!(expansion.members, vec!["101", "103", "104", "105"]);
        assert!(expansion.missing.is_empty());
    }

    #[test]
    fn missing_nested_collection_is_reported_not_fatal() {
        let collections =
            BTreeMap::from([("100".to_string(), vec![child("101", 0), child("999", 2)])]);
        let expansion = expand("100", &collections);
        assert_eq!(expansion.members, vec!["101"]);
        assert_eq!(expansion.missing, vec!["999"]);
    }

    #[test]
    fn duplicate_members_are_deduped() {
        let collections = BTreeMap::from([(
            "100".to_string(),
            vec![child("101", 0), child("102", 2), child("101", 0)],
        )]);
        let expansion = expand("100", &collections);
        assert_eq!(expansion.members, vec!["101"]);
    }

    #[test]
    fn extracts_id_from_links_and_raw_numbers() {
        assert_eq!(extract_collection_id("123456"), Some("123456".to_string()));
        assert_eq!(
            extract_collection_id(
                "https://steamcommunity.com/sharedfiles/filedetails/?id=987654&x=1"
            ),
            Some("987654".to_string())
        );
        assert_eq!(extract_collection_id("  no id here  "), None);
        assert_eq!(extract_collection_id(""), None);
    }
}
