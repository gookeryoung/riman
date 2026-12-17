//! Workshop 可更新判定（ADR 0021 D2）。
//!
//! 对齐 Python 版 `filter_eligible_mods_for_update`：只考虑 Workshop / SteamCMD 且带合法
//! 数字 `published_file_id` 的有效模组。内部时间取目录 mtime 与 ACF 时间的较大值，外部时间
//! 优先 aux 的 `external_time_updated`、再回退 ACF 时间。

use serde::Serialize;

use super::model::ModType;

/// 可更新面板里的条目状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkshopUpdateState {
    /// 外部时间晚于内部时间。
    UpdateAvailable,
    /// 没有外部时间，需要先执行更新检查。
    NeedsCheck,
    /// 有外部时间但没有内部时间，需要首次下载。
    NeedsDownload,
}

/// 判定函数的输入：一个已扫描模组及三类时间。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkshopUpdateInput<'a> {
    pub id: &'a str,
    pub published_file_id: &'a str,
    pub name: &'a str,
    pub package_id: Option<&'a str>,
    pub mod_type: ModType,
    pub valid: bool,
    /// 模组目录 mtime（Unix 秒），不可读传 `None`。
    pub folder_modified_time: Option<i64>,
    /// aux / ACF 记录的 `acf_time_updated`。
    pub acf_time_updated: Option<i64>,
    /// aux 记录的 `external_time_updated`。
    pub external_time_updated: Option<i64>,
}

/// 单个可更新条目（响应字段与 S0006 / ADR 0021 D3 一致）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkshopUpdate {
    pub id: String,
    pub published_file_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package_id: Option<String>,
    pub source: &'static str,
    pub internal_time: i64,
    pub external_time: i64,
    pub state: WorkshopUpdateState,
}

fn positive_time(value: Option<i64>) -> i64 {
    value.unwrap_or(0).max(0)
}

fn is_numeric_pfid(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

/// 从输入集合筛出可更新条目，按 `external_time` 倒序、`id` 升序。
pub fn classify_workshop_updates(inputs: &[WorkshopUpdateInput<'_>]) -> Vec<WorkshopUpdate> {
    let mut items = Vec::new();
    for input in inputs {
        if !input.valid {
            continue;
        }
        let source = match input.mod_type {
            ModType::SteamWorkshop => "workshop",
            ModType::SteamCmd => "steamcmd",
            _ => continue,
        };
        let pfid = input.published_file_id.trim();
        if !is_numeric_pfid(pfid) {
            continue;
        }

        let acf_time = positive_time(input.acf_time_updated);
        let folder_time = positive_time(input.folder_modified_time);
        let internal_time = folder_time.max(acf_time);
        let external_time_updated = positive_time(input.external_time_updated);
        let external_time = if external_time_updated > 0 {
            external_time_updated
        } else {
            acf_time
        };

        let state = if external_time == 0 {
            WorkshopUpdateState::NeedsCheck
        } else if internal_time == 0 {
            WorkshopUpdateState::NeedsDownload
        } else if external_time > internal_time {
            WorkshopUpdateState::UpdateAvailable
        } else {
            continue;
        };

        items.push(WorkshopUpdate {
            id: input.id.to_string(),
            published_file_id: pfid.to_string(),
            name: input.name.to_string(),
            package_id: input
                .package_id
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string),
            source,
            internal_time,
            external_time,
            state,
        });
    }
    items.sort_by(|left, right| {
        right
            .external_time
            .cmp(&left.external_time)
            .then_with(|| left.id.cmp(&right.id))
    });
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input<'a>(
        id: &'a str,
        pfid: &'a str,
        mod_type: ModType,
        folder: Option<i64>,
        acf: Option<i64>,
        external: Option<i64>,
    ) -> WorkshopUpdateInput<'a> {
        WorkshopUpdateInput {
            id,
            published_file_id: pfid,
            name: "Mod",
            package_id: Some("author.mod"),
            mod_type,
            valid: true,
            folder_modified_time: folder,
            acf_time_updated: acf,
            external_time_updated: external,
        }
    }

    #[test]
    fn classifies_states_with_python_parity() {
        let items = classify_workshop_updates(
            &[
                // 外部新于内部 → update_available
                input(
                    "a",
                    "111",
                    ModType::SteamWorkshop,
                    Some(100),
                    Some(120),
                    Some(200),
                ),
                // 仅外部时间（缺内部）→ needs_download
                input("b", "222", ModType::SteamCmd, None, None, Some(150)),
                // 两侧都缺 → needs_check
                input("c", "333", ModType::SteamWorkshop, None, None, None),
                // 外部缺失但 ACF 提供外部时间 → 回退 ACF；内部取同一 ACF 时间，已最新被排除
                input(
                    "d",
                    "444",
                    ModType::SteamWorkshop,
                    Some(100),
                    Some(200),
                    None,
                ),
                // 已最新（外部 == 内部）被排除
                input(
                    "e",
                    "555",
                    ModType::SteamWorkshop,
                    Some(300),
                    Some(200),
                    Some(300),
                ),
                // 非 Workshop / 无效 / 非数字 pfid 被排除
                input("f", "666", ModType::Local, Some(100), None, Some(200)),
                input(
                    "g",
                    "abc",
                    ModType::SteamWorkshop,
                    Some(100),
                    None,
                    Some(200),
                ),
                input(
                    "h",
                    "777",
                    ModType::SteamWorkshop,
                    Some(100),
                    None,
                    Some(200),
                ),
            ]
            .into_iter()
            .map(|mut item| {
                if item.id == "h" {
                    item.valid = false;
                }
                item
            })
            .collect::<Vec<_>>(),
        );

        let states: Vec<(&str, WorkshopUpdateState)> = items
            .iter()
            .map(|item| (item.id.as_str(), item.state))
            .collect();
        assert_eq!(
            states,
            vec![
                ("a", WorkshopUpdateState::UpdateAvailable),
                ("b", WorkshopUpdateState::NeedsDownload),
                ("c", WorkshopUpdateState::NeedsCheck),
            ]
        );
        let first = &items[0];
        assert_eq!(first.internal_time, 120);
        assert_eq!(first.external_time, 200);
        assert_eq!(first.source, "workshop");
        assert_eq!(items[1].source, "steamcmd");
    }

    #[test]
    fn sorts_by_external_time_desc_then_id_asc() {
        let items = classify_workshop_updates(&[
            input("z", "1", ModType::SteamWorkshop, Some(10), None, Some(50)),
            input("a", "2", ModType::SteamWorkshop, Some(10), None, Some(50)),
            input("b", "3", ModType::SteamWorkshop, Some(10), None, Some(80)),
            input("c", "4", ModType::SteamWorkshop, None, None, None),
        ]);
        let ids: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids, vec!["b", "a", "z", "c"]);
        assert_eq!(items[3].internal_time, 0);
        assert_eq!(items[3].external_time, 0);
    }
}
