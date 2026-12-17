//! ACF 写操作：把 Python 版 `acf_utils.py` / `workshop_utils.py` 中依赖
//! `steamfiles.acf.dumps` 写回的能力内置到 Rust（ADR 0018）。
//!
//! 覆盖的四个能力：
//! - [`purge_mods`]：从 SteamCMD ACF 两个节移除 Pfid，并删除对应 depotcache manifest；
//! - [`cleanup_orphaned_items`]：移除 ACF 有记录但磁盘没有目录的孤儿条目（先备份）；
//! - [`import_workshop_sections`]：把另一份 ACF 的两个 Workshop 节递归合并进当前 ACF；
//! - [`merge_workshop_items`]：合并 Steam 客户端与 SteamCMD 两个来源的条目（SteamCMD 优先）。
//!
//! 与 Python 版的刻意差异：
//! - 写盘统一走 [`rimsort_core::fs::atomic_write`]（H9）；写失败时旧文件保持原样；
//! - 写回时转义 `\\`、`\"`、换行、制表符（Python 版直接拼接字符串）；
//! - [`purge_mods`] 没匹配到任何条目时不重写文件（Python 版总是重写）；
//! - 读取到缺失或无法解析的 ACF 时返回空报告而不是抛异常（沿用 Python 的静默跳过口径）。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::acf::{AcfWorkshop, VdfMap, VdfValue, write_document};
use super::validate_published_file_id;
use crate::{Error, Result};
use serde::Serialize;

const ITEMS_INSTALLED: &str = "WorkshopItemsInstalled";
const ITEM_DETAILS: &str = "WorkshopItemDetails";
const RIMWORLD_WORKSHOP_ID: &str = "294100";

/// [`purge_mods`] 的结果报告。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PurgeReport {
    /// ACF 缺失或无法解析时为 `true`，此时未做任何修改。
    pub skipped: bool,
    /// 实际从 ACF 移除的 Workshop id（升序）。
    pub removed_pfids: Vec<String>,
    /// 从被移除条目里提取到的 manifest id（升序）。
    pub manifest_ids: Vec<String>,
    /// 实际删除的 depotcache manifest 文件名（不含目录）。
    pub removed_manifest_files: Vec<String>,
}

/// [`cleanup_orphaned_items`] 的结果报告。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CleanupReport {
    /// 被移除的孤儿 Workshop id（升序）。
    pub removed_pfids: Vec<String>,
    /// 修改前创建的备份文件路径；没有改动时为 `None`。
    pub backup_path: Option<PathBuf>,
}

/// [`import_workshop_sections`] 的结果报告。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ImportReport {
    /// 是否实际写回了文件（合并后内容有变化才写）。
    pub applied: bool,
    /// 合并前 `WorkshopItemsInstalled` 条目数。
    pub items_installed_before: usize,
    /// 合并后 `WorkshopItemsInstalled` 条目数。
    pub items_installed_after: usize,
    /// 合并前 `WorkshopItemDetails` 条目数。
    pub item_details_before: usize,
    /// 合并后 `WorkshopItemDetails` 条目数。
    pub item_details_after: usize,
}

/// 条目来源，与 Python 版的 `"SteamCMD"` / `"Steam"` 标签对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcfSource {
    /// SteamCMD 前缀的 `appworkshop_294100.acf`（同 Pfid 时优先）。
    SteamCmd,
    /// Steam 客户端的 `appworkshop_294100.acf`。
    Steam,
}

/// [`merge_workshop_items`] 的单条结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedWorkshopItem {
    /// Workshop id。
    pub published_file_id: String,
    /// 条目第一次出现的来源（SteamCMD 优先）。
    pub source: AcfSource,
    /// `timeupdated` 解析结果，缺失或非法为 `None`（Python `parse_timeupdated` 同义）。
    pub time_updated: Option<i64>,
}

/// 从 SteamCMD ACF 中移除给定 Pfid，并清理对应的 depotcache manifest 文件。
///
/// 对应 Python `steamcmd_purge_mods`：
/// - 从 `WorkshopItemsInstalled` 与 `WorkshopItemDetails` 两个节移除条目；
/// - 从被移除条目里提取 `manifest` / `manifestid`，删除
///   `<depotcache>/294100_<manifest>.manifest`；
/// - `depotcache_dir` 为 `None` 时只改 ACF、不碰 depotcache。
///
/// 是否调用本函数由调用方按实例设置 `steamcmd_auto_clear_depot_cache` 决定
/// （与 Python 版 `auto_clear_enabled` 参数同义）。
pub fn purge_mods(
    acf_path: &Path,
    pfids: &[String],
    depotcache_dir: Option<&Path>,
) -> Result<PurgeReport> {
    for pfid in pfids {
        validate_published_file_id(pfid)?;
    }
    if pfids.is_empty() {
        return Ok(PurgeReport::default());
    }

    let mut document = match AcfWorkshop::from_file(acf_path) {
        Ok(document) => document,
        Err(_) => {
            return Ok(PurgeReport {
                skipped: true,
                ..PurgeReport::default()
            });
        }
    };

    let wanted: BTreeSet<&str> = pfids.iter().map(String::as_str).collect();
    let mut removed: BTreeSet<String> = BTreeSet::new();
    let mut manifest_ids: BTreeSet<String> = BTreeSet::new();

    if let Some(workshop) = document.app_workshop_mut() {
        for section_name in [ITEMS_INSTALLED, ITEM_DETAILS] {
            let Some(section) = workshop
                .get_ci_mut(section_name)
                .and_then(VdfValue::as_map_mut)
            else {
                continue;
            };
            for (key, value) in section.entries() {
                if wanted.contains(key.as_str()) {
                    removed.insert(key.clone());
                    if let Some(manifest) = extract_manifest_id(value) {
                        manifest_ids.insert(manifest);
                    }
                }
            }
            section.retain(|key, _| !wanted.contains(key));
        }
    }

    if removed.is_empty() {
        return Ok(PurgeReport {
            manifest_ids: manifest_ids.into_iter().collect(),
            ..PurgeReport::default()
        });
    }

    write_document(acf_path, &document)?;

    let mut removed_manifest_files = Vec::new();
    if let Some(directory) = depotcache_dir {
        for manifest_id in &manifest_ids {
            let file_name = format!("{RIMWORLD_WORKSHOP_ID}_{manifest_id}.manifest");
            let manifest_path = directory.join(&file_name);
            if !manifest_path.is_file() {
                continue;
            }
            match fs::remove_file(&manifest_path) {
                Ok(()) => removed_manifest_files.push(file_name),
                Err(error) => {
                    tracing::warn!(file = %file_name, %error, "删除 depotcache manifest 失败");
                }
            }
        }
    }

    Ok(PurgeReport {
        skipped: false,
        removed_pfids: removed.into_iter().collect(),
        manifest_ids: manifest_ids.into_iter().collect(),
        removed_manifest_files,
    })
}

/// 清理 ACF 中「有记录但没有对应内容目录」的孤儿条目。
///
/// 对应 Python `cleanup_orphaned_workshop_items`：
/// - 目录里纯数字命名的子目录视为已安装条目；
/// - `WorkshopItemsInstalled` 与 `WorkshopItemDetails` 的键并集减去已安装目录即孤儿；
/// - 有孤儿时先把 ACF 复制为 `<acf>.backup`，写回失败则用备份覆盖恢复。
pub fn cleanup_orphaned_items(
    acf_path: &Path,
    workshop_content_dir: &Path,
) -> Result<CleanupReport> {
    if !acf_path.is_file() || !workshop_content_dir.is_dir() {
        return Ok(CleanupReport::default());
    }
    let mut document = match AcfWorkshop::from_file(acf_path) {
        Ok(document) => document,
        Err(_) => return Ok(CleanupReport::default()),
    };

    let mut installed_dirs: BTreeSet<String> = BTreeSet::new();
    for entry in fs::read_dir(workshop_content_dir)
        .map_err(|error| Error::io(workshop_content_dir, error))?
    {
        let entry = entry.map_err(|error| Error::io(workshop_content_dir, error))?;
        let file_type = entry
            .file_type()
            .map_err(|error| Error::io(entry.path(), error))?;
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit()) {
            installed_dirs.insert(name);
        }
    }

    let mut recorded: BTreeSet<String> = BTreeSet::new();
    for section_name in [ITEMS_INSTALLED, ITEM_DETAILS] {
        if let Some(section) = section(&document, section_name) {
            for (key, _) in section.entries() {
                recorded.insert(key.clone());
            }
        }
    }
    let orphaned: Vec<String> = recorded.difference(&installed_dirs).cloned().collect();
    if orphaned.is_empty() {
        return Ok(CleanupReport::default());
    }

    let backup_path = backup_path_for(acf_path);
    fs::copy(acf_path, &backup_path).map_err(|error| Error::io(&backup_path, error))?;

    let wanted: BTreeSet<&str> = orphaned.iter().map(String::as_str).collect();
    if let Some(workshop) = document.app_workshop_mut() {
        for section_name in [ITEMS_INSTALLED, ITEM_DETAILS] {
            if let Some(section) = workshop
                .get_ci_mut(section_name)
                .and_then(VdfValue::as_map_mut)
            {
                section.retain(|key, _| !wanted.contains(key));
            }
        }
    }

    if let Err(error) = write_document(acf_path, &document) {
        let _ = fs::copy(&backup_path, acf_path);
        return Err(error);
    }

    Ok(CleanupReport {
        removed_pfids: orphaned,
        backup_path: Some(backup_path),
    })
}

/// 把 `import_path` 的两个 Workshop 节递归合并进 `acf_path` 并写回。
///
/// 对应 Python `import_steamcmd_acf_data`（`recursively_update_dict` 口径）：
/// - 两边同名键都是表时递归合并；否则右值覆盖左值，新键追加到末尾；
/// - 合并后任意层级的空表会被剪掉（Python 的 `prune_exceptions` 未被调用方使用）；
/// - 当前 ACF 缺少某个目标节时，整节采用导入文件里的内容；
/// - 两个文件任一缺失或无法解析时不做修改，返回默认报告（`applied = false`）。
pub fn import_workshop_sections(acf_path: &Path, import_path: &Path) -> Result<ImportReport> {
    if !acf_path.is_file() || !import_path.is_file() {
        return Ok(ImportReport::default());
    }
    let Ok(mut document) = AcfWorkshop::from_file(acf_path) else {
        return Ok(ImportReport::default());
    };
    let Ok(imported) = AcfWorkshop::from_file(import_path) else {
        return Ok(ImportReport::default());
    };

    let items_installed_before = section_len(&document, ITEMS_INSTALLED);
    let item_details_before = section_len(&document, ITEM_DETAILS);

    let before = document.clone();
    let imported_sections: Vec<(&str, VdfMap)> = [ITEMS_INSTALLED, ITEM_DETAILS]
        .into_iter()
        .filter_map(|section_name| {
            section(&imported, section_name).map(|map| (section_name, map.clone()))
        })
        .collect();

    if let Some(workshop) = document.app_workshop_mut() {
        for (section_name, incoming) in imported_sections {
            match workshop
                .get_ci_mut(section_name)
                .and_then(VdfValue::as_map_mut)
            {
                Some(target) => merge_map(target, &incoming),
                None => {
                    workshop.insert(section_name.to_string(), VdfValue::Map(incoming));
                }
            }
        }
    }

    let applied = document != before;
    if applied {
        // 写前留一份 `<acf>.backup`：导入改的是用户 SteamCMD 目录里的文件，写坏时可直接恢复。
        let backup_path = backup_path_for(acf_path);
        fs::copy(acf_path, &backup_path).map_err(|error| Error::io(&backup_path, error))?;
        if let Err(error) = write_document(acf_path, &document) {
            let _ = fs::copy(&backup_path, acf_path);
            return Err(error);
        }
    }

    Ok(ImportReport {
        applied,
        items_installed_before,
        items_installed_after: section_len(&document, ITEMS_INSTALLED),
        item_details_before,
        item_details_after: section_len(&document, ITEM_DETAILS),
    })
}

/// 合并 Steam 客户端与 SteamCMD 两个来源的 `WorkshopItemsInstalled` 条目。
///
/// 对应 Python `load_and_merge_acf_data`：SteamCMD 在前且同 Pfid 时优先，
/// 非表条目跳过，`timeupdated` 解析失败记为 `None` 但条目仍保留。
pub fn merge_workshop_items(
    steamcmd: Option<&AcfWorkshop>,
    steam: Option<&AcfWorkshop>,
) -> Vec<MergedWorkshopItem> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut merged = Vec::new();
    for (source, document) in [(AcfSource::SteamCmd, steamcmd), (AcfSource::Steam, steam)] {
        let Some(document) = document else {
            continue;
        };
        let Some(items) = section(document, ITEMS_INSTALLED) else {
            continue;
        };
        for (pfid, value) in items.entries() {
            let Some(item) = value.as_map() else {
                continue;
            };
            if !seen.insert(pfid.clone()) {
                continue;
            }
            let time_updated = item
                .get_ci("timeupdated")
                .and_then(VdfValue::as_str)
                .map(str::trim)
                .and_then(|raw| raw.parse::<i64>().ok());
            merged.push(MergedWorkshopItem {
                published_file_id: pfid.clone(),
                source,
                time_updated,
            });
        }
    }
    merged
}

/// 清空 SteamCMD 的 `depotcache/` 目录（对应 Python `clear_depot_cache`）。
///
/// 目录不存在返回 `Ok(false)`；存在并成功删除返回 `Ok(true)`。
pub fn clear_depot_cache(depotcache_dir: &Path) -> Result<bool> {
    if !depotcache_dir.exists() {
        return Ok(false);
    }
    fs::remove_dir_all(depotcache_dir).map_err(|error| Error::io(depotcache_dir, error))?;
    Ok(true)
}

/// 路径是否指向 RimWorld 的 Workshop 内容目录（末级目录名为 `294100`）。
pub fn is_rimworld_workshop_folder(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == RIMWORLD_WORKSHOP_ID)
}

/// Workshop 内容目录对应的 `appworkshop_294100.acf` 是否存在
/// （`<content>/294100` 的上两级目录下，对应 Python `validate_acf_file_exists`）。
pub fn validate_acf_file_exists(workshop_folder: &Path) -> bool {
    if workshop_folder.as_os_str().is_empty() {
        return false;
    }
    let Some(parent) = workshop_folder.parent().and_then(Path::parent) else {
        return false;
    };
    parent.join("appworkshop_294100.acf").is_file()
}

fn section<'a>(document: &'a AcfWorkshop, section_name: &str) -> Option<&'a VdfMap> {
    document.app_workshop()?.get_ci(section_name)?.as_map()
}

fn section_len(document: &AcfWorkshop, section_name: &str) -> usize {
    section(document, section_name).map_or(0, VdfMap::len)
}

/// 取条目里的 manifest id：真实 ACF 用 `manifestid`，Python 版读的是 `manifest`，两者都认。
///
/// 只接受纯数字：manifest id 会拼进 depotcache 文件名，不能信任 ACF 文本里的任意字符。
fn extract_manifest_id(value: &VdfValue) -> Option<String> {
    let item = value.as_map()?;
    ["manifest", "manifestid"].iter().find_map(|key| {
        item.get_ci(key)
            .and_then(VdfValue::as_str)
            .map(str::trim)
            .filter(|manifest| {
                !manifest.is_empty() && manifest.bytes().all(|byte| byte.is_ascii_digit())
            })
            .map(str::to_string)
    })
}

fn backup_path_for(acf_path: &Path) -> PathBuf {
    let mut name = acf_path.as_os_str().to_os_string();
    name.push(".backup");
    PathBuf::from(name)
}

/// `recursively_update_dict(a, b)` 的 Rust 版本：原地把 `incoming` 合并进 `target`。
fn merge_map(target: &mut VdfMap, incoming: &VdfMap) {
    for (key, value) in incoming.entries() {
        let both_maps =
            matches!(value, VdfValue::Map(_)) && matches!(target.get(key), Some(VdfValue::Map(_)));
        if both_maps {
            if let (Some(VdfValue::Map(existing)), VdfValue::Map(incoming_map)) =
                (target.get_mut(key), value)
            {
                merge_map(existing, incoming_map);
            }
        } else if target.get(key) != Some(value) {
            target.insert(key.clone(), value.clone());
        }
    }
    target.retain(|_, value| !matches!(value, VdfValue::Map(map) if map.is_empty()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-acf-ops-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("系统时间应晚于 UNIX_EPOCH")
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    const ACF: &str = r#""AppWorkshop"
{
	"appid"		"294100"
	"WorkshopItemsInstalled"
	{
		"1001"
		{
			"manifestid"		"111"
			"size"		"10"
			"timeupdated"		"1700000001"
		}
		"2002"
		{
			"manifestid"		"222"
			"size"		"20"
			"timeupdated"		"1700000002"
		}
	}
	"WorkshopItemDetails"
	{
		"1001"
		{
			"manifest"		"111"
			"timeupdated"		"1700000001"
		}
		"2002"
		{
			"manifest"		"222"
			"timeupdated"		"1700000002"
		}
	}
}
"#;

    #[test]
    fn purge_removes_entries_and_depotcache_manifest() {
        let dir = temp_dir("purge");
        let acf_path = dir.join("appworkshop_294100.acf");
        fs::write(&acf_path, ACF).expect("写 ACF");
        let depotcache = dir.join("depotcache");
        fs::create_dir_all(&depotcache).expect("建 depotcache");
        fs::write(depotcache.join("294100_111.manifest"), b"m1").expect("写 manifest");
        fs::write(depotcache.join("294100_999.manifest"), b"keep").expect("写无关 manifest");

        let report =
            purge_mods(&acf_path, &["1001".to_string()], Some(&depotcache)).expect("清理应成功");
        assert!(!report.skipped);
        assert_eq!(report.removed_pfids, vec!["1001".to_string()]);
        assert_eq!(report.manifest_ids, vec!["111".to_string()]);
        assert_eq!(
            report.removed_manifest_files,
            vec!["294100_111.manifest".to_string()]
        );
        assert!(!depotcache.join("294100_111.manifest").exists());
        assert!(depotcache.join("294100_999.manifest").exists());

        let document = AcfWorkshop::from_file(&acf_path).expect("读回 ACF");
        let items = document.workshop_items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].published_file_id, "2002");
        let details = section(&document, ITEM_DETAILS).expect("Details 节仍在");
        assert!(details.get("1001").is_none());
        assert!(details.get("2002").is_some());
        // 未识别的顶层字段保留。
        assert_eq!(
            document
                .app_workshop()
                .and_then(|map| map.get("appid"))
                .and_then(VdfValue::as_str),
            Some("294100")
        );

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn purge_skips_missing_acf_and_ignores_unknown_ids() {
        let dir = temp_dir("purge-skip");
        let missing = dir.join("missing.acf");
        let report = purge_mods(&missing, &["1001".to_string()], None).expect("缺失文件应跳过");
        assert!(report.skipped);
        assert!(report.removed_pfids.is_empty());

        let acf_path = dir.join("appworkshop_294100.acf");
        fs::write(&acf_path, ACF).expect("写 ACF");
        let before = fs::read(&acf_path).expect("读原文");
        let report = purge_mods(&acf_path, &["404".to_string()], None).expect("未知 id 应为空操作");
        assert!(!report.skipped);
        assert!(report.removed_pfids.is_empty());
        assert_eq!(
            fs::read(&acf_path).expect("读原文"),
            before,
            "无匹配时不应重写文件"
        );

        let error =
            purge_mods(&acf_path, &["../escape".to_string()], None).expect_err("非法 id 必须拒绝");
        assert!(matches!(error, Error::InvalidPublishedFileId(_)));

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn purge_ignores_non_numeric_manifest_ids() {
        let dir = temp_dir("purge-manifest");
        let acf_path = dir.join("appworkshop_294100.acf");
        fs::write(
            &acf_path,
            r#""AppWorkshop"
{
	"WorkshopItemsInstalled"
	{
		"1001"
		{
			"manifestid"		"..\\escape"
		}
	}
}
"#,
        )
        .expect("写 ACF");
        let depotcache = dir.join("depotcache");
        fs::create_dir_all(&depotcache).expect("建 depotcache");
        fs::write(depotcache.join("keep.manifest"), b"k").expect("写文件");

        let report =
            purge_mods(&acf_path, &["1001".to_string()], Some(&depotcache)).expect("清理应成功");
        assert_eq!(report.removed_pfids, vec!["1001".to_string()]);
        assert!(report.manifest_ids.is_empty(), "非数字 manifest 不应被采信");
        assert!(report.removed_manifest_files.is_empty());
        assert!(depotcache.join("keep.manifest").exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cleanup_removes_orphans_and_writes_backup() {
        let dir = temp_dir("cleanup");
        let acf_path = dir.join("appworkshop_294100.acf");
        fs::write(&acf_path, ACF).expect("写 ACF");
        let content = dir.join("content").join("294100");
        fs::create_dir_all(content.join("2002")).expect("建已安装目录");
        fs::create_dir_all(content.join("not-a-pfid")).expect("建非数字目录");
        fs::write(content.join("294100_111.manifest"), b"x").expect("写无关文件");

        let report = cleanup_orphaned_items(&acf_path, &content).expect("清理应成功");
        assert_eq!(report.removed_pfids, vec!["1001".to_string()]);
        let backup = report.backup_path.expect("应生成备份");
        assert_eq!(fs::read_to_string(&backup).expect("读备份"), ACF);

        let document = AcfWorkshop::from_file(&acf_path).expect("读回 ACF");
        assert_eq!(document.workshop_items().len(), 1);
        assert!(
            section(&document, ITEM_DETAILS)
                .expect("Details")
                .get("1001")
                .is_none()
        );

        // 再次清理：没有孤儿，不产生新备份改动。
        let second = cleanup_orphaned_items(&acf_path, &content).expect("再次清理");
        assert!(second.removed_pfids.is_empty());
        assert!(second.backup_path.is_none());

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cleanup_skips_missing_inputs() {
        let dir = temp_dir("cleanup-skip");
        let report =
            cleanup_orphaned_items(&dir.join("missing.acf"), &dir).expect("缺失 ACF 应跳过");
        assert_eq!(report, CleanupReport::default());

        let acf_path = dir.join("appworkshop_294100.acf");
        fs::write(&acf_path, ACF).expect("写 ACF");
        let report = cleanup_orphaned_items(&acf_path, &dir.join("missing-dir"))
            .expect("缺失内容目录应跳过");
        assert_eq!(report, CleanupReport::default());
        assert_eq!(fs::read_to_string(&acf_path).expect("原文未改"), ACF);

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn import_merges_sections_recursively_and_prunes_empty_maps() {
        let dir = temp_dir("import");
        let acf_path = dir.join("current.acf");
        let import_path = dir.join("other.acf");
        fs::write(
            &acf_path,
            r#""AppWorkshop"
{
	"appid"		"294100"
	"WorkshopItemsInstalled"
	{
		"1001"
		{
			"manifestid"		"111"
			"timeupdated"		"1"
		}
	}
	"WorkshopItemDetails"
	{
		"empty_section"		{ }
	}
}
"#,
        )
        .expect("写当前 ACF");
        fs::write(
            &import_path,
            r#""AppWorkshop"
{
	"WorkshopItemsInstalled"
	{
		"1001"
		{
			"manifestid"		"999"
			"extra"		"new"
		}
		"2002"
		{
			"manifestid"		"222"
			"timeupdated"		"2"
		}
	}
	"WorkshopItemDetails"
	{
		"1001"
		{
			"manifest"		"999"
		}
	}
}
"#,
        )
        .expect("写导入 ACF");

        let report = import_workshop_sections(&acf_path, &import_path).expect("导入应成功");
        assert!(report.applied);
        let backup = dir.join("current.acf.backup");
        assert!(backup.is_file(), "写前应生成 <acf>.backup");
        assert_eq!(report.items_installed_before, 1);
        assert_eq!(report.items_installed_after, 2);
        assert_eq!(report.item_details_before, 1);
        assert_eq!(report.item_details_after, 1);

        let document = AcfWorkshop::from_file(&acf_path).expect("读回 ACF");
        let items = section(&document, ITEMS_INSTALLED).expect("Installed 节");
        // 1001 原位合并：manifestid 被覆盖，原有 timeupdated 保留，新键追加。
        let merged_1001 = items
            .get("1001")
            .and_then(VdfValue::as_map)
            .expect("1001 仍在");
        assert_eq!(
            merged_1001.get("manifestid").and_then(VdfValue::as_str),
            Some("999")
        );
        assert_eq!(
            merged_1001.get("timeupdated").and_then(VdfValue::as_str),
            Some("1")
        );
        assert_eq!(
            merged_1001.get("extra").and_then(VdfValue::as_str),
            Some("new")
        );
        assert!(items.get("2002").is_some());
        // 1001 原位在前，新键 2002 追加在后。
        let keys: Vec<&str> = items
            .entries()
            .iter()
            .map(|(key, _)| key.as_str())
            .collect();
        assert_eq!(keys, vec!["1001", "2002"]);
        // 空表被剪掉。
        let details = section(&document, ITEM_DETAILS).expect("Details 节");
        assert!(details.get("empty_section").is_none());
        assert!(details.get("1001").is_some());

        // 再导入同一份：内容无变化，不再写文件。
        let second = import_workshop_sections(&acf_path, &import_path).expect("重复导入");
        assert!(!second.applied);

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn import_skips_missing_or_invalid_files() {
        let dir = temp_dir("import-skip");
        let acf_path = dir.join("current.acf");
        fs::write(&acf_path, ACF).expect("写 ACF");
        let report =
            import_workshop_sections(&acf_path, &dir.join("missing.acf")).expect("缺失导入文件");
        assert_eq!(report, ImportReport::default());
        assert_eq!(fs::read_to_string(&acf_path).expect("原文未改"), ACF);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn merge_workshop_items_prefers_steamcmd_and_keeps_first_seen_order() {
        let steamcmd = AcfWorkshop::parse(ACF).expect("解析 SteamCMD ACF");
        let steam = AcfWorkshop::parse(
            r#""AppWorkshop"
{
	"WorkshopItemsInstalled"
	{
		"2002"
		{
			"timeupdated"		"999"
		}
		"3003"
		{
			"timeupdated"		"bad"
		}
		"4004"
		{
			"timeupdated"		"-5"
		}
	}
}
"#,
        )
        .expect("解析 Steam ACF");

        let merged = merge_workshop_items(Some(&steamcmd), Some(&steam));
        let summary: Vec<(&str, AcfSource, Option<i64>)> = merged
            .iter()
            .map(|item| {
                (
                    item.published_file_id.as_str(),
                    item.source,
                    item.time_updated,
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                ("1001", AcfSource::SteamCmd, Some(1_700_000_001)),
                ("2002", AcfSource::SteamCmd, Some(1_700_000_002)),
                ("3003", AcfSource::Steam, None),
                ("4004", AcfSource::Steam, Some(-5)),
            ]
        );

        assert!(merge_workshop_items(None, None).is_empty());
    }

    #[test]
    fn clear_depot_cache_reports_whether_anything_was_removed() {
        let dir = temp_dir("depotcache");
        let depotcache = dir.join("depotcache");
        assert!(!clear_depot_cache(&depotcache).expect("不存在应返回 false"));
        fs::create_dir_all(&depotcache).expect("建目录");
        fs::write(depotcache.join("x.manifest"), b"x").expect("写文件");
        assert!(clear_depot_cache(&depotcache).expect("删除应成功"));
        assert!(!depotcache.exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn path_helpers_mirror_python() {
        // 用平台原生分隔符构造路径：Windows 字面量在 Unix 上会被 Path 当成单个文件名。
        let workshop_content = Path::new("steamapps").join("workshop").join("content");
        assert!(is_rimworld_workshop_folder(
            &workshop_content.join("294100")
        ));
        assert!(!is_rimworld_workshop_folder(&workshop_content.join("1234")));

        let dir = temp_dir("paths");
        let content = dir
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join("294100");
        fs::create_dir_all(&content).expect("建目录");
        assert!(!validate_acf_file_exists(&content));
        fs::write(
            dir.join("steamapps")
                .join("workshop")
                .join("appworkshop_294100.acf"),
            ACF,
        )
        .expect("写 ACF");
        assert!(validate_acf_file_exists(&content));
        assert!(!validate_acf_file_exists(Path::new("")));

        fs::remove_dir_all(&dir).ok();
    }
}
