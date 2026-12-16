//! WebAPI 响应的本地缓存（ADR 0005 D8）。
//!
//! 一个 pfid 一个文件：`<root>/<pfid>.json`，内容为 `{fetched_at, details}`。
//! 离线时仍能展示上次拿到的元数据，调用方根据 `fetched_at` 标注「可能过期」。
//!
//! 缓存不是事实来源：读失败、文件损坏、JSON 不兼容都只记一条 warn 并当作未命中，
//! 不允许让一次缓存故障打断建库（H19）。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::webapi::PublishedFileDetails;
use super::{Error, Result, validate_published_file_id};

/// 默认新鲜期：一天。创意工坊元数据变化慢，过长会让「最近更新」失真。
pub const DEFAULT_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// 一条缓存记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedDetails {
    /// 抓取时刻（Unix 秒）。
    pub fetched_at: i64,
    /// 原始 WebAPI 详情。
    pub details: PublishedFileDetails,
}

/// 按 pfid 存取的详情缓存。
#[derive(Debug, Clone)]
pub struct SteamCache {
    root: PathBuf,
    ttl: Duration,
}

impl SteamCache {
    /// 用默认新鲜期建缓存。
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_ttl(root, DEFAULT_TTL)
    }

    /// 指定新鲜期（测试与「强制刷新」用）。
    pub fn with_ttl(root: impl Into<PathBuf>, ttl: Duration) -> Self {
        Self {
            root: root.into(),
            ttl,
        }
    }

    /// 缓存根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 读取一条缓存；未命中、损坏、id 非法都返回 `None`。
    pub fn load(&self, pfid: &str) -> Option<CachedDetails> {
        let path = self.path_for(pfid).ok()?;
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "读取 Steam 缓存失败，按未命中处理");
                return None;
            }
        };
        match serde_json::from_slice::<CachedDetails>(&bytes) {
            Ok(cached) => Some(cached),
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "Steam 缓存损坏，按未命中处理");
                None
            }
        }
    }

    /// 写入一条缓存：先写临时文件再 rename，避免半写文件被下次读到。
    pub fn store(&self, details: &PublishedFileDetails, fetched_at: i64) -> Result<()> {
        fs::create_dir_all(&self.root).map_err(|error| Error::io(&self.root, error))?;
        let path = self.path_for(&details.publishedfileid)?;
        let payload = serde_json::to_vec(&CachedDetails {
            fetched_at,
            details: details.clone(),
        })
        .map_err(|error| Error::Decode {
            message: format!("缓存序列化失败：{error}"),
        })?;

        let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
        fs::write(&tmp, &payload).map_err(|error| Error::io(&tmp, error))?;

        match fs::rename(&tmp, &path) {
            Ok(()) => Ok(()),
            // Windows 的 rename 不覆盖已存在文件：删除旧文件后重试一次。
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                fs::remove_file(&path).map_err(|error| Error::io(&path, error))?;
                fs::rename(&tmp, &path).map_err(|error| Error::io(&path, error))
            }
            Err(error) => {
                let _ = fs::remove_file(&tmp);
                Err(Error::io(&path, error))
            }
        }
    }

    /// 缓存是否仍在新鲜期内；时钟回拨按「新鲜」处理，避免把可用数据判死。
    pub fn is_fresh(&self, cached: &CachedDetails, now: i64) -> bool {
        let ttl = i64::try_from(self.ttl.as_secs()).unwrap_or(i64::MAX);
        now.saturating_sub(cached.fetched_at) < ttl
    }

    /// 缓存条目的年龄（秒）；时钟回拨时返回 0。
    pub fn age_seconds(&self, cached: &CachedDetails, now: i64) -> i64 {
        now.saturating_sub(cached.fetched_at).max(0)
    }

    fn path_for(&self, pfid: &str) -> Result<PathBuf> {
        validate_published_file_id(pfid)?;
        Ok(self.root.join(format!("{pfid}.json")))
    }
}

/// 当前 Unix 秒。
pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steam::webapi::{SteamChild, SteamTag};

    fn sample(pfid: &str) -> PublishedFileDetails {
        PublishedFileDetails {
            publishedfileid: pfid.to_string(),
            result: 1,
            title: "Sample".to_string(),
            tags: vec![SteamTag {
                tag: "Framework".to_string(),
            }],
            children: vec![SteamChild {
                publishedfileid: "2".to_string(),
                sortorder: 0,
                filetype: 0,
            }],
            time_created: 1_600_000_000,
            time_updated: 1_700_000_000,
            file_size: 1024,
            creator: "76561198000000000".to_string(),
            preview_url: "https://img.example/preview.jpg".to_string(),
        }
    }

    #[test]
    fn store_then_load_roundtrip() {
        let dir = tempfile::tempdir().expect("临时目录");
        let cache = SteamCache::new(dir.path());
        cache.store(&sample("123"), 1_700_000_000).expect("写入");

        let cached = cache.load("123").expect("命中");
        assert_eq!(cached.fetched_at, 1_700_000_000);
        assert_eq!(cached.details.title, "Sample");
        assert_eq!(cached.details.tags[0].tag, "Framework");
    }

    #[test]
    fn store_replaces_existing_entry() {
        let dir = tempfile::tempdir().expect("临时目录");
        let cache = SteamCache::new(dir.path());
        cache
            .store(&sample("123"), 1_700_000_000)
            .expect("首次写入");
        cache
            .store(&sample("123"), 1_700_000_060)
            .expect("覆盖写入");

        let cached = cache.load("123").expect("命中");
        assert_eq!(cached.fetched_at, 1_700_000_060);
    }

    #[test]
    fn missing_and_corrupt_files_are_misses() {
        let dir = tempfile::tempdir().expect("临时目录");
        let cache = SteamCache::new(dir.path());
        assert!(cache.load("123").is_none());

        fs::write(dir.path().join("456.json"), b"{not json").expect("写坏缓存");
        assert!(cache.load("456").is_none(), "损坏缓存应按未命中处理");
    }

    #[test]
    fn invalid_pfid_never_touches_disk() {
        let dir = tempfile::tempdir().expect("临时目录");
        let cache = SteamCache::new(dir.path());
        assert!(cache.load("../settings.json").is_none());
        assert!(matches!(
            cache.store(&sample("../settings.json"), 0),
            Err(Error::InvalidPublishedFileId(_))
        ));
    }

    #[test]
    fn freshness_uses_ttl() {
        let dir = tempfile::tempdir().expect("临时目录");
        let cache = SteamCache::with_ttl(dir.path(), Duration::from_secs(60));
        let cached = CachedDetails {
            fetched_at: 1_000,
            details: sample("123"),
        };
        assert!(cache.is_fresh(&cached, 1_030));
        assert!(!cache.is_fresh(&cached, 1_061));
        assert_eq!(cache.age_seconds(&cached, 1_090), 90);
    }
}
