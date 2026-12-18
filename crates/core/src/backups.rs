//! 备份轮转：存档目录复制与 `ModsConfig.xml` 改前备份清理（ADR 0012 P1）。
//!
//! 只做领域层文件操作：目录命名、复制与按份数保留；不读取设置、不拼用户文案。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::error::{CoreError, CoreResult};

const MODS_CONFIG_BACKUP_PREFIX: &str = "ModsConfig-";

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
}
