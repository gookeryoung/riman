//! 备份轮转：存档目录复制与 `ModsConfig.xml` 改前备份清理（ADR 0012 P1）。
//!
//! 只做领域层文件操作：目录命名、复制与按份数保留；不读取设置、不拼用户文案。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::error::{CoreError, CoreResult};
use crate::mods::{ListedMod, ModEntry};

const MODS_CONFIG_BACKUP_PREFIX: &str = "ModsConfig-";
const MAX_DIFF_ITEMS: usize = 50;

/// `ModsConfig.xml` 改前备份的列表项（ADR 0036）。`id` 是纯文件名，不含目录与绝对路径。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModsConfigBackupInfo {
    pub id: String,
    pub created_at: i64,
    pub mod_count: usize,
}

/// 校验加载顺序历史 id：只接受无路径的 `.xml` 文件名，拒绝分隔符、`..` 与非常规字符。
pub fn is_valid_mods_config_backup_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && !id.starts_with('.')
        && id.len() > ".xml".len()
        && id.ends_with(".xml")
        && !id.contains("..")
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

/// 列出 `dir` 中可解析且 `activeMods` 非空的 `ModsConfig` 备份，按时间与文件名降序取前 `limit` 条。
///
/// 目录不存在返回空列表；无时间戳或无法解析的文件跳过，不报错。
pub fn list_mods_config_backups(dir: &Path, limit: usize) -> CoreResult<Vec<ModsConfigBackupInfo>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(CoreError::io(dir, error)),
    };
    let mut items = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let id = entry.file_name().to_string_lossy().into_owned();
        if !is_valid_mods_config_backup_id(&id) {
            continue;
        }
        let metadata = match entry.metadata() {
            Ok(metadata) if metadata.is_file() => metadata,
            _ => continue,
        };
        let modified = metadata.modified().unwrap_or(UNIX_EPOCH);
        let mtime = modified
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);
        let config = match crate::mods::ModsConfig::from_file(&entry.path()) {
            Ok(config) => config,
            Err(_) => continue,
        };
        let mod_count = config
            .active_mods()
            .iter()
            .filter(|entry| !entry.as_str().trim().is_empty())
            .count();
        if mod_count == 0 {
            continue;
        }
        let created_at = backup_timestamp(&id).unwrap_or(mtime);
        items.push(ModsConfigBackupInfo {
            id,
            created_at,
            mod_count,
        });
    }
    items.sort_by(|left, right| {
        right
            .created_at
            .cmp(&left.created_at)
            .then_with(|| right.id.cmp(&left.id))
    });
    items.truncate(limit);
    Ok(items)
}

fn backup_timestamp(id: &str) -> Option<i64> {
    let stem = id
        .strip_prefix(MODS_CONFIG_BACKUP_PREFIX)?
        .strip_suffix(".xml")?;
    let stamp = stem.split_once('-').map_or(stem, |(stamp, _)| stamp);
    if stamp.is_empty() || !stamp.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    stamp.parse::<i64>().ok()
}

/// 恢复前差异预览的单条差异（ADR 0036 P1）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModsConfigBackupDiffItem {
    /// 当前已安装模组的 `path_hash`；未安装时为 `None`。
    pub id: Option<String>,
    pub package_id: String,
    pub name: String,
    pub installed: bool,
}

/// 备份 `activeMods` 与当前激活列表的差异预览（只读、不含绝对路径）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModsConfigBackupDiff {
    pub id: String,
    pub added_count: usize,
    pub removed_count: usize,
    pub moved_count: usize,
    /// 备份有而当前未激活（恢复后将启用），最多 50 条。
    pub added: Vec<ModsConfigBackupDiffItem>,
    /// 当前激活而备份没有（恢复后将停用），最多 50 条。
    pub removed: Vec<ModsConfigBackupDiffItem>,
    /// 两边都有但共有序列位置变化，最多 50 条。
    pub moved: Vec<ModsConfigBackupDiffItem>,
}

/// 比较一份备份的 `activeMods` 与当前激活列表（ADR 0036 P1）。
///
/// 按规范化 packageId（小写）比较并去重保序：`added` 取备份顺序，`removed` 取当前激活顺序，
/// `moved` 取备份顺序中共有模组里位置发生变化者。每类列表最多 50 条，计数为总数。
pub fn diff_mods_config_backup(
    id: &str,
    backup_entries: &[ModEntry],
    mods: &[ListedMod],
    active_order: &[PathBuf],
) -> ModsConfigBackupDiff {
    let mut by_path: BTreeMap<&Path, &ListedMod> = BTreeMap::new();
    for listed in mods {
        by_path.entry(listed.path.as_path()).or_insert(listed);
    }
    // 名称与 path_hash 优先取有效模组，其次无效但带 About 的模组。
    let mut installed_by_package: BTreeMap<String, &ListedMod> = BTreeMap::new();
    for listed in mods.iter().filter(|listed| listed.valid) {
        if let Some(about) = listed.about.as_ref() {
            installed_by_package
                .entry(about.package_id.key().to_string())
                .or_insert(listed);
        }
    }
    for listed in mods {
        if let Some(about) = listed.about.as_ref() {
            installed_by_package
                .entry(about.package_id.key().to_string())
                .or_insert(listed);
        }
    }

    let mut backup_seq: Vec<(String, String)> = Vec::new();
    let mut backup_keys: BTreeSet<String> = BTreeSet::new();
    for entry in backup_entries {
        let raw = entry.as_str().trim();
        if raw.is_empty() {
            continue;
        }
        let key = entry.package_id().key().to_string();
        if key.is_empty() || !backup_keys.insert(key.clone()) {
            continue;
        }
        let display = installed_by_package
            .get(&key)
            .and_then(|listed| listed.about.as_ref())
            .map(|about| about.package_id.as_str().to_string())
            .unwrap_or_else(|| raw.to_string());
        backup_seq.push((key, display));
    }

    let mut current_seq: Vec<(String, &ListedMod)> = Vec::new();
    let mut current_keys: BTreeSet<String> = BTreeSet::new();
    for path in active_order {
        let Some(listed) = by_path.get(path.as_path()) else {
            continue;
        };
        let Some(about) = listed.about.as_ref() else {
            continue;
        };
        let key = about.package_id.key().to_string();
        if key.is_empty() || !current_keys.insert(key.clone()) {
            continue;
        }
        current_seq.push((key, *listed));
    }

    let by_backup_key = |key: &str, display: &str| -> ModsConfigBackupDiffItem {
        match installed_by_package.get(key) {
            Some(listed) => ModsConfigBackupDiffItem {
                id: Some(listed.path_hash.clone()),
                package_id: listed
                    .about
                    .as_ref()
                    .map(|about| about.package_id.as_str().to_string())
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| display.to_string()),
                name: listed.name().to_string(),
                installed: true,
            },
            None => ModsConfigBackupDiffItem {
                id: None,
                package_id: display.to_string(),
                name: display.to_string(),
                installed: false,
            },
        }
    };

    let added_all: Vec<ModsConfigBackupDiffItem> = backup_seq
        .iter()
        .filter(|(key, _)| !current_keys.contains(key))
        .map(|(key, display)| by_backup_key(key, display))
        .collect();
    let removed_all: Vec<ModsConfigBackupDiffItem> = current_seq
        .iter()
        .filter(|(key, _)| !backup_keys.contains(key))
        .map(|(_, listed)| ModsConfigBackupDiffItem {
            id: Some(listed.path_hash.clone()),
            package_id: listed
                .about
                .as_ref()
                .map(|about| about.package_id.as_str().to_string())
                .unwrap_or_default(),
            name: listed.name().to_string(),
            installed: true,
        })
        .collect();

    let common_backup: Vec<&(String, String)> = backup_seq
        .iter()
        .filter(|(key, _)| current_keys.contains(key))
        .collect();
    let backup_pos: BTreeMap<&str, usize> = common_backup
        .iter()
        .enumerate()
        .map(|(index, (key, _))| (key.as_str(), index))
        .collect();
    let current_pos: BTreeMap<&str, usize> = current_seq
        .iter()
        .filter(|(key, _)| backup_keys.contains(key))
        .enumerate()
        .map(|(index, (key, _))| (key.as_str(), index))
        .collect();
    let moved_all: Vec<ModsConfigBackupDiffItem> = common_backup
        .iter()
        .filter(|(key, _)| backup_pos.get(key.as_str()) != current_pos.get(key.as_str()))
        .map(|(key, display)| by_backup_key(key, display))
        .collect();

    let added_count = added_all.len();
    let removed_count = removed_all.len();
    let moved_count = moved_all.len();
    ModsConfigBackupDiff {
        id: id.to_string(),
        added_count,
        removed_count,
        moved_count,
        added: added_all.into_iter().take(MAX_DIFF_ITEMS).collect(),
        removed: removed_all.into_iter().take(MAX_DIFF_ITEMS).collect(),
        moved: moved_all.into_iter().take(MAX_DIFF_ITEMS).collect(),
    }
}

/// 一次存档备份的结果；`path` 只供调用方内部使用，不应回显到前端（H12）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveBackup {
    pub path: PathBuf,
    pub files: usize,
    pub removed: usize,
}

/// 把 `saves_dir` 整目录复制到 `<backup_root>/<timestamp>/`，并按 `retention`
/// 清理旧备份目录。
///
/// `retention == -1` 表示保留全部；`0` 表示备份后全部清理；其他负数按 0 处理。
/// `saves_dir` 不存在时返回 `Ok(None)`（不视为错误，调用方决定是否记入任务详情）。
pub fn backup_saves(
    saves_dir: &Path,
    backup_root: &Path,
    retention: i64,
) -> CoreResult<Option<SaveBackup>> {
    if !saves_dir.is_dir() {
        return Ok(None);
    }
    fs::create_dir_all(backup_root).map_err(|e| CoreError::io(backup_root, e))?;
    let target = unique_backup_dir(backup_root, SystemTime::now());
    fs::create_dir_all(&target).map_err(|e| CoreError::io(&target, e))?;
    let files = copy_tree(saves_dir, &target)?;
    let removed = match prune_dirs(backup_root, retention) {
        Ok(count) => count,
        Err(_) => {
            tracing::warn!("清理旧存档备份失败");
            0
        }
    };
    Ok(Some(SaveBackup {
        path: target,
        files,
        removed,
    }))
}

/// 按修改时间从新到旧保留 `keep` 份普通文件；返回删除数量。
pub fn prune_files(dir: &Path, keep: i64) -> CoreResult<usize> {
    prune_entries(dir, keep, false)
}

/// 按修改时间从新到旧保留 `keep` 份子目录；返回删除数量。
pub fn prune_dirs(dir: &Path, keep: i64) -> CoreResult<usize> {
    prune_entries(dir, keep, true)
}

/// 生成 `YYYY-MM-DD_HH-MM-SS`（UTC）备份目录名。
pub fn timestamp_name(time: SystemTime) -> String {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;
    format!("{year:04}-{month:02}-{day:02}_{hour:02}-{minute:02}-{second:02}")
}

fn unique_backup_dir(root: &Path, now: SystemTime) -> PathBuf {
    let base = timestamp_name(now);
    let candidate = root.join(&base);
    if !candidate.exists() {
        return candidate;
    }
    for suffix in 2..1000 {
        let candidate = root.join(format!("{base}-{suffix}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    root.join(format!("{base}-overflow"))
}

fn copy_tree(source: &Path, target: &Path) -> CoreResult<usize> {
    let mut files = 0;
    let mut entries: Vec<_> = fs::read_dir(source)
        .map_err(|e| CoreError::io(source, e))?
        .filter_map(Result::ok)
        .collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        let destination = target.join(&name);
        let file_type = entry.file_type().map_err(|e| CoreError::io(&path, e))?;
        if file_type.is_dir() {
            fs::create_dir_all(&destination).map_err(|e| CoreError::io(&destination, e))?;
            files += copy_tree(&path, &destination)?;
        } else if file_type.is_file() {
            fs::copy(&path, &destination).map_err(|e| CoreError::io(&path, e))?;
            files += 1;
        }
        // 符号链接等其他类型跳过，避免复制之外或成环。
    }
    Ok(files)
}

fn prune_entries(dir: &Path, keep: i64, dirs: bool) -> CoreResult<usize> {
    if keep == -1 || !dir.is_dir() {
        return Ok(0);
    }
    let mut entries: Vec<(SystemTime, String, PathBuf)> = Vec::new();
    for entry in fs::read_dir(dir)
        .map_err(|e| CoreError::io(dir, e))?
        .filter_map(Result::ok)
    {
        let path = entry.path();
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        if dirs && !metadata.is_dir() {
            continue;
        }
        if !dirs && !metadata.is_file() {
            continue;
        }
        let modified = metadata.modified().unwrap_or(UNIX_EPOCH);
        entries.push((
            modified,
            entry.file_name().to_string_lossy().into_owned(),
            path,
        ));
    }
    entries.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| right.1.cmp(&left.1)));

    let keep_count = keep.max(0) as usize;
    let mut removed = 0;
    for (_, _, path) in entries.into_iter().skip(keep_count) {
        if dirs {
            fs::remove_dir_all(&path).map_err(|e| CoreError::io(&path, e))?;
        } else {
            fs::remove_file(&path).map_err(|e| CoreError::io(&path, e))?;
        }
        removed += 1;
    }
    Ok(removed)
}

/// Howard Hinnant 的 `civil_from_days`：把 Unix 天数换算成公历年月日。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = year + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "riman-backups-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    // 固定目录的修改时间；写入目录内容会刷新 mtime，测试旧备份前先设回过去。
    fn set_dir_mtime(dir: &Path, time: SystemTime) {
        #[cfg(windows)]
        let file = {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
            // Windows 打开目录句柄需要 FILE_FLAG_BACKUP_SEMANTICS。
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            fs::File::options()
                .access_mode(FILE_WRITE_ATTRIBUTES)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                .open(dir)
        };
        #[cfg(not(windows))]
        let file = fs::File::open(dir);
        file.expect("打开备份目录")
            .set_modified(time)
            .expect("设目录修改时间");
    }

    #[test]
    fn timestamp_is_utc_readable() {
        assert_eq!(timestamp_name(UNIX_EPOCH), "1970-01-01_00-00-00");
        assert_eq!(
            timestamp_name(UNIX_EPOCH + std::time::Duration::from_secs(1_704_067_200)),
            "2024-01-01_00-00-00"
        );
    }

    #[test]
    fn backup_copies_nested_files_and_prunes_by_retention() {
        let root = temp("copy");
        let saves = root.join("Saves");
        fs::create_dir_all(saves.join("nested")).expect("建存档目录");
        fs::write(saves.join("a.rws"), b"a").expect("写 a");
        fs::write(saves.join("nested").join("b.rws"), b"b").expect("写 b");

        let backup_root = root.join("backups");
        let old_a = backup_root.join("2020-01-01_00-00-00");
        let old_b = backup_root.join("2020-01-02_00-00-00");
        fs::create_dir_all(&old_a).expect("建旧备份 1");
        fs::create_dir_all(&old_b).expect("建旧备份 2");
        fs::write(old_a.join("stale.rws"), b"old").expect("写旧备份内容");
        // 写文件会把 old_a 的目录 mtime 刷成现在；按时间戳把两份旧备份固定到过去。
        set_dir_mtime(
            &old_a,
            UNIX_EPOCH + std::time::Duration::from_secs(1_577_836_800),
        );
        set_dir_mtime(
            &old_b,
            UNIX_EPOCH + std::time::Duration::from_secs(1_577_923_200),
        );

        let backup = backup_saves(&saves, &backup_root, 2)
            .expect("备份应成功")
            .expect("目录存在应产出备份");
        assert_eq!(backup.files, 2);
        assert_eq!(backup.removed, 1, "2 份旧 + 1 份新，保留最近 2 份");
        assert!(backup.path.join("a.rws").is_file());
        assert!(backup.path.join("nested").join("b.rws").is_file());
        assert!(!old_a.exists(), "最旧的一份应被清理");
        assert!(old_b.exists());
        assert_eq!(fs::read_dir(&backup_root).expect("列备份").count(), 2);

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn retention_minus_one_keeps_all_and_missing_saves_is_none() {
        let root = temp("keep-all");
        let saves = root.join("Saves");
        let backup_root = root.join("backups");
        assert!(
            backup_saves(&saves, &backup_root, 10)
                .expect("缺目录不报错")
                .is_none()
        );

        fs::create_dir_all(&saves).expect("建 Saves");
        fs::write(saves.join("a.rws"), b"a").expect("写存档");
        fs::create_dir_all(backup_root.join("old")).expect("建旧备份");
        let backup = backup_saves(&saves, &backup_root, -1)
            .expect("备份")
            .expect("产出备份");
        assert_eq!(backup.removed, 0);
        assert!(backup_root.join("old").exists());
        fs::remove_dir_all(&root).ok();
    }

    fn config_xml(active: &[&str]) -> String {
        let entries: Vec<String> = active
            .iter()
            .map(|id| format!("    <li>{id}</li>"))
            .collect();
        format!(
            "<ModsConfigData>\n  <version>1.5.4243 rev1261</version>\n  <activeMods>\n{}\n  </activeMods>\n  <knownExpansions />\n</ModsConfigData>\n",
            entries.join("\n")
        )
    }

    #[test]
    fn config_backup_id_rejects_paths_and_odd_characters() {
        assert!(is_valid_mods_config_backup_id("ModsConfig-1700000000.xml"));
        assert!(is_valid_mods_config_backup_id(
            "ModsConfig-1700000000-1.xml"
        ));
        for bad in [
            "",
            ".xml",
            "../ModsConfig-1.xml",
            "sub/ModsConfig-1.xml",
            "sub\\ModsConfig-1.xml",
            "ModsConfig-1.txt",
            "ModsConfig-1..xml",
            ".hidden.xml",
            "ModsConfig 1.xml",
        ] {
            assert!(!is_valid_mods_config_backup_id(bad), "应拒绝：{bad}");
        }
    }

    #[test]
    fn list_config_backups_sorts_filters_and_limits() {
        let dir = temp("config-list");
        fs::create_dir_all(&dir).expect("建目录");
        fs::write(dir.join("ModsConfig-100.xml"), config_xml(&["a", "b"])).expect("写备份");
        fs::write(
            dir.join("ModsConfig-200-1.xml"),
            config_xml(&["core", "a", "b", "c"]),
        )
        .expect("写备份");
        fs::write(dir.join("ModsConfig-150.xml"), config_xml(&["x"])).expect("写备份");
        // 空 activeMods、坏 XML、非 xml、无关字段都应被过滤或忽略。
        fs::write(dir.join("ModsConfig-300.xml"), config_xml(&[])).expect("写空备份");
        fs::write(dir.join("ModsConfig-400.xml"), "<bad").expect("写坏备份");
        fs::write(dir.join("ModsConfig-500.txt"), config_xml(&["a"])).expect("写非 xml");
        fs::write(dir.join("notes.json"), config_xml(&["a"])).expect("写无关文件");
        fs::create_dir_all(dir.join("ModsConfig-600.xml")).expect("建同名目录");

        let items = list_mods_config_backups(&dir, 2).expect("列备份");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, "ModsConfig-200-1.xml");
        assert_eq!(items[0].created_at, 200);
        assert_eq!(items[0].mod_count, 4);
        assert_eq!(items[1].id, "ModsConfig-150.xml");
        assert_eq!(items[1].mod_count, 1);

        let all = list_mods_config_backups(&dir, 200).expect("列全部");
        assert_eq!(all.len(), 3);
        assert_eq!(
            all.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
            [
                "ModsConfig-200-1.xml",
                "ModsConfig-150.xml",
                "ModsConfig-100.xml"
            ]
        );
        assert!(
            list_mods_config_backups(&dir.join("missing"), 10)
                .expect("缺目录")
                .is_empty()
        );
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn list_config_backups_falls_back_to_mtime_without_timestamp() {
        let dir = temp("config-mtime");
        fs::write(dir.join("custom.xml"), config_xml(&["a"])).expect("写自定义备份");
        fs::write(dir.join("ModsConfig-abc.xml"), config_xml(&["a", "b"])).expect("写无时间戳");
        let items = list_mods_config_backups(&dir, 10).expect("列备份");
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|item| item.created_at > 1_600_000_000));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn prune_files_keeps_most_recent_by_mtime_then_name() {
        let dir = temp("prune-files");
        let base = UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        // 2 最新；3 与 1 修改时间相同，按名字倒序应保留 3、清理 1。
        for (name, offset) in [
            ("ModsConfig-3.xml", 0),
            ("ModsConfig-1.xml", 0),
            ("ModsConfig-2.xml", 1),
        ] {
            let file = fs::File::options()
                .write(true)
                .create(true)
                .truncate(true)
                .open(dir.join(name))
                .expect("写备份文件");
            file.set_modified(base + std::time::Duration::from_secs(offset))
                .expect("设修改时间");
        }
        let removed = prune_files(&dir, 2).expect("清理");
        assert_eq!(removed, 1);
        let names: Vec<String> = fs::read_dir(&dir)
            .expect("列目录")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 2);
        assert!(!names.iter().any(|name| name == "ModsConfig-1.xml"));
        fs::remove_dir_all(&dir).ok();
    }

    fn listed_mod(path: &str, package_id: &str, name: &str) -> ListedMod {
        use crate::mods::{AboutXml, ModType, PackageId, Rules};

        ListedMod {
            path: PathBuf::from(path),
            path_hash: path.replace(['/', '\\', ':'], "-"),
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

    #[test]
    fn diff_reports_added_removed_and_moved_items() {
        let mods = vec![
            listed_mod("C:/mods/A", "author.a", "A"),
            listed_mod("C:/mods/B", "author.b", "B"),
            listed_mod("C:/mods/C", "author.c", "C"),
            listed_mod("C:/mods/D", "author.d", "D"),
            listed_mod("C:/mods/E", "author.e", "E"),
        ];
        let active_order: Vec<PathBuf> = ["C:/mods/A", "C:/mods/D", "C:/mods/B", "C:/mods/E"]
            .iter()
            .map(PathBuf::from)
            .collect();
        // 备份：B、A、C（大小写与重复、空条目都应按规范化 packageId 处理）+ 未安装的 ghost。
        let backup = [
            ModEntry::new(" Author.B "),
            ModEntry::new("author.a"),
            ModEntry::new("author.a"),
            ModEntry::new(""),
            ModEntry::new("author.c"),
            ModEntry::new("author.ghost"),
        ];

        let diff = diff_mods_config_backup("ModsConfig-100.xml", &backup, &mods, &active_order);
        assert_eq!(diff.id, "ModsConfig-100.xml");
        // added：C 已安装，GHOST 未安装。
        assert_eq!(diff.added_count, 2);
        assert_eq!(
            diff.added
                .iter()
                .map(|item| (item.package_id.as_str(), item.installed, item.id.is_some()))
                .collect::<Vec<_>>(),
            [("author.c", true, true), ("author.ghost", false, false)]
        );
        assert_eq!(diff.added[0].name, "C");
        assert_eq!(diff.added[1].name, "author.ghost");
        // removed：D、E 按当前激活顺序。
        assert_eq!(diff.removed_count, 2);
        assert_eq!(
            diff.removed
                .iter()
                .map(|item| item.package_id.as_str())
                .collect::<Vec<_>>(),
            ["author.d", "author.e"]
        );
        assert!(diff.removed.iter().all(|item| item.installed));
        // moved：共有的 A、B 在备份中为 B→A，当前为 A→B，两者位置都变化。
        assert_eq!(diff.moved_count, 2);
        assert_eq!(
            diff.moved
                .iter()
                .map(|item| item.package_id.as_str())
                .collect::<Vec<_>>(),
            ["author.b", "author.a"]
        );

        // 顺序一致时没有差异。
        let same_order: Vec<PathBuf> = ["C:/mods/A", "C:/mods/B", "C:/mods/C", "C:/mods/D"]
            .iter()
            .map(PathBuf::from)
            .collect();
        let same_backup = [
            ModEntry::new("author.a"),
            ModEntry::new("author.b"),
            ModEntry::new("author.c"),
            ModEntry::new("author.d"),
        ];
        let same = diff_mods_config_backup("ModsConfig-200.xml", &same_backup, &mods, &same_order);
        assert_eq!(
            (same.added_count, same.removed_count, same.moved_count),
            (0, 0, 0)
        );
    }

    #[test]
    fn diff_caps_lists_and_keeps_counts() {
        let mods: Vec<ListedMod> = (0..60)
            .map(|index| {
                listed_mod(
                    &format!("C:/mods/Old{index:02}"),
                    &format!("author.old{index:02}"),
                    &format!("Old {index:02}"),
                )
            })
            .collect();
        let active_order: Vec<PathBuf> = (0..60)
            .map(|index| PathBuf::from(format!("C:/mods/Old{index:02}")))
            .collect();
        let backup = [ModEntry::new("author.kept")];
        let diff = diff_mods_config_backup("ModsConfig-300.xml", &backup, &mods, &active_order);
        assert_eq!(diff.removed_count, 60);
        assert_eq!(diff.removed.len(), MAX_DIFF_ITEMS);
        assert_eq!(diff.added_count, 1);
        assert_eq!(diff.added[0].package_id, "author.kept");
        assert!(!diff.added[0].installed);
    }
}
