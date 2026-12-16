//! Steam Workshop 元数据库构建（ADR 0004 / ADR 0005、S0004 §1）。
//!
//! 这里只做**纯数据变换**：骨架条目、详情回填、缺失子项收集、DLC 软依赖合并。
//! 网络请求与进度在装配层（`rimsort-server::db_build`），落盘走
//! [`super::write::save_steam_db`] / [`super::stream::update_steam_db`]。
//!
//! 语义对齐 Python 版 `db_builder_core.init_empty_db_from_publishedfileids`
//! 与 `DynamicQuery._process_mod_details` / `_merge_app_deps`。

use std::collections::BTreeMap;

use super::model::{Dependency, OrderedMap, SteamDb, SteamDbEntry, Tag};

/// 官方本体 / DLC 的 Steam 元数据（Python `RIMWORLD_DLC_METADATA`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DlcMetadata {
    /// Steam AppID（建库键）。
    pub app_id: &'static str,
    /// 小写 `packageid`。
    pub package_id: &'static str,
    /// 商店页显示名。
    pub name: &'static str,
    /// 依赖详情里使用的商店链接。
    pub steam_url: &'static str,
    /// 官方 About.xml 缺 `<description>` 时的回落文案（与 Python 版一致）。
    pub description: &'static str,
}

/// RimWorld 本体与五个官方 DLC，顺序与 Python 字典一致。
pub const RIMWORLD_DLC_METADATA: &[DlcMetadata] = &[
    DlcMetadata {
        app_id: "294100",
        package_id: "ludeon.rimworld",
        name: "RimWorld",
        steam_url: "https://store.steampowered.com/app/294100/RimWorld",
        description: "Base game",
    },
    DlcMetadata {
        app_id: "1149640",
        package_id: "ludeon.rimworld.royalty",
        name: "RimWorld - Royalty",
        steam_url: "https://store.steampowered.com/app/1149640/RimWorld__Royalty",
        description: "DLC #1",
    },
    DlcMetadata {
        app_id: "1392840",
        package_id: "ludeon.rimworld.ideology",
        name: "RimWorld - Ideology",
        steam_url: "https://store.steampowered.com/app/1392840/RimWorld__Ideology",
        description: "DLC #2",
    },
    DlcMetadata {
        app_id: "1826140",
        package_id: "ludeon.rimworld.biotech",
        name: "RimWorld - Biotech",
        steam_url: "https://store.steampowered.com/app/1826140/RimWorld__Biotech",
        description: "DLC #3",
    },
    DlcMetadata {
        app_id: "2380740",
        package_id: "ludeon.rimworld.anomaly",
        name: "RimWorld - Anomaly",
        steam_url: "https://store.steampowered.com/app/2380740/RimWorld__Anomaly/",
        description: "DLC #4",
    },
    DlcMetadata {
        app_id: "3022790",
        package_id: "ludeon.rimworld.odyssey",
        name: "RimWorld - Odyssey",
        steam_url: "https://store.steampowered.com/app/3022790/RimWorld__Odyssey/",
        description: "DLC #5",
    },
];

/// 按 AppID 查官方本体 / DLC 元数据。
pub fn dlc_metadata(app_id: &str) -> Option<&'static DlcMetadata> {
    RIMWORLD_DLC_METADATA
        .iter()
        .find(|meta| meta.app_id == app_id)
}

/// 按 packageId（不区分大小写）查官方本体 / DLC 元数据。
pub fn dlc_by_package_id(package_id: &str) -> Option<&'static DlcMetadata> {
    let key = package_id.trim().to_lowercase();
    RIMWORLD_DLC_METADATA
        .iter()
        .find(|meta| meta.package_id == key)
}

/// Workshop 页面链接（与 integrations 的 `SteamWebApi::workshop_url` 同口径）。
pub fn workshop_url(pfid: &str) -> String {
    format!("https://steamcommunity.com/sharedfiles/filedetails/?id={pfid}")
}

/// 远端详情里建库需要的字段（核心层不依赖 integrations 的响应类型）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkshopDetail {
    /// Workshop id。
    pub published_file_id: String,
    /// `result == 1` 表示公开可访问。
    pub published: bool,
    /// Steam 标题。
    pub title: String,
    /// 标签名（保持远端顺序；写入库时排序）。
    pub tags: Vec<String>,
    /// 合集 / 依赖子项 pfid（保持远端顺序）。
    pub children: Vec<String>,
}

/// 建空骨架：先写官方本体 / DLC 条目，再按 pfid 顺序补 Workshop 条目。
pub fn skeleton_steam_db(pfids: &[String], version: i64) -> SteamDb {
    let mut database = OrderedMap::new();
    for meta in RIMWORLD_DLC_METADATA {
        database.insert(
            meta.app_id.to_string(),
            SteamDbEntry {
                appid: Some(true),
                appid_package_id: Some(meta.package_id.to_string()),
                name: meta.name.to_string(),
                url: format!("https://store.steampowered.com/app/{}", meta.app_id),
                ..SteamDbEntry::default()
            },
        );
    }
    for pfid in pfids {
        database.insert(
            pfid.clone(),
            SteamDbEntry {
                url: workshop_url(pfid),
                ..SteamDbEntry::default()
            },
        );
    }
    SteamDb {
        version,
        database,
        extra: Default::default(),
    }
}

/// 把一批详情写入库，返回这一轮仍找不到的子项 pfid（按出现顺序去重）。
///
/// 规则与 Python `_process_mod_details` 一致：
/// - `result != 1`：只打 `unpublished = true`，其余字段不动；
/// - 正常条目：写 `steamName` / `url` / 排序后的 `tags`，并把子项解析成
///   `dependencies[child] = [显示名, url]`（显示名取 `name` > `steamName` > `UNKNOWN`）；
/// - 子项不在库里则记入缺失列表；库里已有但已下架的跳过不写依赖；
/// - 缺失列表里后来被标成下架的子项会被剔除。
pub fn apply_workshop_details(db: &mut SteamDb, details: &[WorkshopDetail]) -> Vec<String> {
    let mut missing_children: Vec<String> = Vec::new();

    for detail in details {
        let pfid = detail.published_file_id.as_str();
        if pfid.is_empty() {
            continue;
        }
        if !detail.published {
            let entry = db.database.entry(pfid.to_string()).or_default();
            entry.unpublished = true;
            continue;
        }

        {
            let entry = db.database.entry(pfid.to_string()).or_default();
            entry.steam_name = detail.title.clone();
            entry.url = workshop_url(pfid);
            if !detail.tags.is_empty() {
                let mut tags: Vec<Tag> = detail
                    .tags
                    .iter()
                    .map(|tag| Tag {
                        tag: tag.clone(),
                        ..Tag::default()
                    })
                    .collect();
                tags.sort_by(|left, right| left.tag.cmp(&right.tag));
                entry.tags = tags;
            }
        }

        if detail.children.is_empty() {
            continue;
        }

        // 先只读查出子项解析结果，再写回当前条目的 dependencies，避免同时可变借用。
        let mut resolved: Vec<(String, Dependency)> = Vec::new();
        for child in &detail.children {
            match db.database.get(child.as_str()) {
                Some(child_entry) if !child_entry.unpublished => {
                    let name = if !child_entry.name.is_empty() {
                        child_entry.name.clone()
                    } else if !child_entry.steam_name.is_empty() {
                        child_entry.steam_name.clone()
                    } else {
                        "UNKNOWN".to_string()
                    };
                    resolved.push((
                        child.clone(),
                        Dependency::Ids(vec![name, child_entry.url.clone()]),
                    ));
                }
                Some(_) => {}
                None => {
                    if !missing_children.contains(child) {
                        missing_children.push(child.clone());
                    }
                }
            }
        }
        if !resolved.is_empty()
            && let Some(entry) = db.database.get_mut(pfid)
        {
            for (child, dependency) in resolved {
                entry.dependencies.insert(child, dependency);
            }
        }
    }

    missing_children.retain(|child| {
        !db.database
            .get(child.as_str())
            .is_some_and(|entry| entry.unpublished)
    });
    missing_children
}

/// 尚未补齐官方 DLC 依赖的 pfid（Python `ISteamUGC_GetAppDependencies` 的过滤口径）。
pub fn pfids_needing_dlc_deps(db: &SteamDb, pfids: &[String]) -> Vec<String> {
    pfids
        .iter()
        .filter(|pfid| match db.database.get(pfid.as_str()) {
            Some(entry) => RIMWORLD_DLC_METADATA
                .iter()
                .any(|meta| !entry.dependencies.contains_key(meta.app_id)),
            None => true,
        })
        .cloned()
        .collect()
}

/// 把 Steamworks `GetAppDependencies` 的结果并入库。
///
/// 只收已知官方本体 / DLC 的 AppID；已有依赖不覆盖（Python `_merge_app_deps`）。
pub fn merge_app_dependencies(db: &mut SteamDb, pfids_appid_deps: &BTreeMap<String, Vec<u32>>) {
    for (pfid, app_ids) in pfids_appid_deps {
        let Some(entry) = db.database.get_mut(pfid.as_str()) else {
            continue;
        };
        for app_id in app_ids {
            let app_id = app_id.to_string();
            let Some(meta) = dlc_metadata(&app_id) else {
                continue;
            };
            entry.dependencies.entry(app_id).or_insert_with(|| {
                Dependency::Ids(vec![meta.name.to_string(), meta.steam_url.to_string()])
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pfids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_string()).collect()
    }

    fn detail(id: &str, title: &str) -> WorkshopDetail {
        WorkshopDetail {
            published_file_id: id.to_string(),
            published: true,
            title: title.to_string(),
            tags: Vec::new(),
            children: Vec::new(),
        }
    }

    #[test]
    fn skeleton_contains_official_dlc_and_workshop_entries() {
        let db = skeleton_steam_db(&pfids(&["101", "102", "101"]), 1_797_000_000);
        assert_eq!(db.version, 1_797_000_000);
        assert_eq!(db.len(), RIMWORLD_DLC_METADATA.len() + 2);

        let base = db.get("294100").expect("本体条目");
        assert_eq!(base.appid, Some(true));
        assert_eq!(base.name, "RimWorld");
        assert_eq!(base.appid_package_id.as_deref(), Some("ludeon.rimworld"));
        assert_eq!(base.url, "https://store.steampowered.com/app/294100");
        assert!(base.is_appid_entry());

        let dlc = db.get("1149640").expect("Royalty 条目");
        assert_eq!(
            dlc.appid_package_id.as_deref(),
            Some("ludeon.rimworld.royalty")
        );
        assert_eq!(dlc.name, "RimWorld - Royalty");

        let workshop = db.get("101").expect("Workshop 条目");
        assert_eq!(
            workshop.url,
            "https://steamcommunity.com/sharedfiles/filedetails/?id=101"
        );
        assert!(workshop.package_id.is_empty());
    }

    #[test]
    fn details_fill_fields_sort_tags_and_resolve_children() {
        let mut db = skeleton_steam_db(&pfids(&["1", "2", "3"]), 7);
        let mut parent = detail("1", "Parent");
        parent.tags = vec!["1.5".into(), "1.4".into()];
        parent.children = vec!["2".into(), "999".into()];
        let mut removed = detail("3", "Removed");
        removed.published = false;

        let missing = apply_workshop_details(&mut db, &[detail("2", "Child"), parent, removed]);
        assert_eq!(missing, vec!["999".to_string()]);

        let entry = db.get("1").expect("父条目");
        assert_eq!(entry.steam_name, "Parent");
        assert_eq!(
            entry.url,
            "https://steamcommunity.com/sharedfiles/filedetails/?id=1"
        );
        let tags: Vec<&str> = entry.tags.iter().map(|tag| tag.tag.as_str()).collect();
        assert_eq!(tags, vec!["1.4", "1.5"]);
        assert_eq!(
            entry.dependencies.get("2"),
            Some(&Dependency::Ids(vec![
                "Child".to_string(),
                "https://steamcommunity.com/sharedfiles/filedetails/?id=2".to_string(),
            ]))
        );

        let removed = db.get("3").expect("下架条目");
        assert!(removed.unpublished);
        assert!(removed.steam_name.is_empty());
    }

    #[test]
    fn unpublished_child_is_not_written_and_is_dropped_from_missing() {
        let mut db = skeleton_steam_db(&pfids(&["1", "3"]), 0);
        db.database.get_mut("3").expect("条目").unpublished = true;
        let mut parent = detail("1", "Parent");
        parent.children = vec!["3".into()];

        let missing = apply_workshop_details(&mut db, &[parent]);
        assert!(missing.is_empty());
        assert!(db.get("1").expect("父条目").dependencies.is_empty());
    }

    #[test]
    fn replay_resolves_order_dependent_dependencies() {
        let mut db = skeleton_steam_db(&pfids(&["1", "2"]), 0);
        let mut parent = detail("1", "Parent");
        parent.children = vec!["2".into()];
        let details = vec![parent, detail("2", "Later Child")];

        // 第一遍：子条目已在骨架里（有 url 没标题），依赖名只能落成 UNKNOWN。
        let missing = apply_workshop_details(&mut db, &details);
        assert!(missing.is_empty());
        assert_eq!(
            db.get("1").expect("父条目").dependencies.get("2"),
            Some(&Dependency::Ids(vec![
                "UNKNOWN".to_string(),
                "https://steamcommunity.com/sharedfiles/filedetails/?id=2".to_string(),
            ]))
        );

        // 重放一次：子条目已有标题，依赖名解析为 Later Child。
        apply_workshop_details(&mut db, &details);
        assert_eq!(
            db.get("1").expect("父条目").dependencies.get("2"),
            Some(&Dependency::Ids(vec![
                "Later Child".to_string(),
                "https://steamcommunity.com/sharedfiles/filedetails/?id=2".to_string(),
            ]))
        );
    }

    #[test]
    fn dlc_dependencies_only_merge_known_ids_and_keep_existing() {
        let mut db = skeleton_steam_db(&pfids(&["1", "2"]), 0);
        db.database.get_mut("1").expect("条目").dependencies.insert(
            "1149640".to_string(),
            Dependency::Ids(vec!["Hand Made".to_string(), "https://x".to_string()]),
        );
        let mut deps = BTreeMap::new();
        deps.insert("1".to_string(), vec![1149640, 294100, 9999999]);
        deps.insert("2".to_string(), vec![294100]);
        deps.insert("404".to_string(), vec![294100]);

        merge_app_dependencies(&mut db, &deps);

        let first = db.get("1").expect("条目 1");
        assert_eq!(
            first.dependencies.get("1149640"),
            Some(&Dependency::Ids(vec![
                "Hand Made".to_string(),
                "https://x".to_string()
            ])),
            "已有依赖不覆盖"
        );
        assert_eq!(
            first.dependencies.get("294100"),
            Some(&Dependency::Ids(vec![
                "RimWorld".to_string(),
                "https://store.steampowered.com/app/294100/RimWorld".to_string()
            ]))
        );
        assert!(
            !first.dependencies.contains_key("9999999"),
            "未知 AppID 忽略"
        );

        let second = db.get("2").expect("条目 2");
        assert_eq!(
            second.dependencies.get("294100"),
            Some(&Dependency::Ids(vec![
                "RimWorld".to_string(),
                "https://store.steampowered.com/app/294100/RimWorld".to_string()
            ]))
        );
    }

    #[test]
    fn dlc_needs_filter_matches_missing_appids() {
        let mut db = skeleton_steam_db(&pfids(&["1", "2"]), 0);
        let entry = db.database.get_mut("1").expect("条目");
        for meta in RIMWORLD_DLC_METADATA {
            entry.dependencies.insert(
                meta.app_id.to_string(),
                Dependency::Ids(vec![meta.name.to_string(), meta.steam_url.to_string()]),
            );
        }
        let needing = pfids_needing_dlc_deps(&db, &pfids(&["1", "2", "404"]));
        assert_eq!(needing, vec!["2".to_string(), "404".to_string()]);
    }
}
