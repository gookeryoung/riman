//! 设置备份（ADR 0008 D4 / I2）。
//!
//! 迁移会改用户的 `settings.json`，所以每次改之前先把**原文件整份字节**复制到
//! `backups/settings/settings-<时间戳>.json`。备份名可排序、可人工辨认；只清理
//! 本模块生成的 `settings-*.json`，Python 版留下的 `settings.json.backup` 不碰。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::{CoreError, CoreResult};

const PREFIX: &str = "settings-";
const SUFFIX: &str = ".json";

/// 复制一份备份并清理超出保留份数的旧备份；返回新备份路径。
pub(crate) fn create(dir: &Path, source: &Path, keep: usize) -> CoreResult<PathBuf> {
    let bytes = fs::read(source).map_err(|err| CoreError::io(source, err))?;
    fs::create_dir_all(dir).map_err(|err| CoreError::io(dir, err))?;

    let stamp = unix_seconds();
    let mut target = dir.join(format!("{PREFIX}{stamp}{SUFFIX}"));
    let mut suffix = 1_u32;
    while target.exists() {
        target = dir.join(format!("{PREFIX}{stamp}-{suffix}{SUFFIX}"));
        suffix += 1;
    }

    crate::fs::atomic_write(&target, &bytes)?;
    prune(dir, keep);
    Ok(target)
}

/// 保留最近 `keep` 份；排序键是（时间戳，同一秒内的序号），不依赖文件系统时间。
fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut backups: Vec<(u64, u32, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some((stamp, suffix)) = backup_key(&name) {
            backups.push((stamp, suffix, entry.path()));
        }
    }
    backups.sort_by_key(|(stamp, suffix, _)| (*stamp, *suffix));

    let excess = backups.len().saturating_sub(keep);
    for (_, _, path) in backups.into_iter().take(excess) {
        if let Err(err) = fs::remove_file(&path) {
            tracing::warn!(path = %path.display(), %err, "清理旧设置备份失败");
        }
    }
}

fn backup_key(name: &str) -> Option<(u64, u32)> {
    let stem = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    match stem.split_once('-') {
        Some((stamp, suffix)) => Some((stamp.parse().ok()?, suffix.parse().ok()?)),
        None => Some((stem.parse().ok()?, 0)),
    }
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-backup-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("系统时间应晚于 UNIX_EPOCH")
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    #[test]
    fn keeps_only_the_newest_backups() {
        let dir = temp_dir("prune");
        let source = dir.join("settings.json");
        fs::write(&source, b"{\"a\":1}").expect("写源文件");

        let backups = dir.join("backups");
        for _ in 0..12 {
            create(&backups, &source, 3).expect("备份");
        }

        let mut names: Vec<String> = fs::read_dir(&backups)
            .expect("列目录")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), 3, "只保留 3 份：{names:?}");

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn leaves_foreign_backup_files_alone() {
        let dir = temp_dir("foreign");
        let source = dir.join("settings.json");
        fs::write(&source, b"{}").expect("写源文件");

        let backups = dir.join("backups");
        fs::create_dir_all(&backups).expect("建备份目录");
        fs::write(backups.join("settings.json.backup"), b"legacy").expect("写旧备份");

        for _ in 0..5 {
            create(&backups, &source, 2).expect("备份");
        }

        assert!(
            backups.join("settings.json.backup").is_file(),
            "不删旧版备份"
        );
        fs::remove_dir_all(&dir).ok();
    }
}
