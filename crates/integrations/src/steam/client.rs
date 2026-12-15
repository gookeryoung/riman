//! Steam 门面：把三条通道装成一个对象，并按配置决定哪些能力可用（ADR 0005 D4 / I1）。
//!
//! 缺 key、缺缓存目录、缺 SteamCMD 都不是构造错误：对应方法返回
//! [`Error::Unavailable`]，调用方据此隐藏入口，而不是让整个应用起不来。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use super::acf::AcfWorkshop;
use super::cache::{self, SteamCache};
use super::cmd::{DownloadEvent, DownloadReport, SteamCmd, SteamCmdConfig};
use super::collection::{self, CollectionExpansion};
use super::launch;
use super::steamworks::{ResubscribeReport, Steamworks, SubscriptionOutcome};
use super::webapi::{PublishedFileDetails, SteamWebApi, WebApiConfig};
use super::{ApiKey, RIMWORLD_APP_ID, validate_published_file_id};
use crate::cancel::CancelToken;
use crate::{Error, Result};

/// 构造 Steam 门面的全部输入；字段与 S0002 的设置项一一对应。
#[derive(Clone)]
pub struct SteamClientConfig {
    /// `settings.json` 的 `steam_apikey`；空表示不启用在线元数据。
    pub api_key: String,
    /// 测试 / 代理用的根地址。
    pub base_url: Option<String>,
    /// `cache/steam/` 目录；`None` 表示不落盘。
    pub cache_dir: Option<PathBuf>,
    /// 缓存新鲜期；`None` 用默认值。
    pub cache_ttl: Option<Duration>,
    /// SteamCMD 可执行文件。
    pub steamcmd_executable: Option<PathBuf>,
    /// SteamCMD 内容目录。
    pub steamcmd_dir: Option<PathBuf>,
    /// `appworkshop_294100.acf` 路径。
    pub workshop_acf: Option<PathBuf>,
    /// 下载后是否校验。
    pub validate_downloads: bool,
    /// 更新前是否删除旧内容。
    pub delete_before_update: bool,
    /// 是否启用可选 Steamworks 通道（ADR 0005 D4，默认关闭）。
    pub enable_steamworks: bool,
    /// 游戏 AppID。
    pub app_id: u32,
}

impl Default for SteamClientConfig {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            base_url: None,
            cache_dir: None,
            cache_ttl: None,
            steamcmd_executable: None,
            steamcmd_dir: None,
            workshop_acf: None,
            validate_downloads: true,
            delete_before_update: false,
            enable_steamworks: false,
            app_id: RIMWORLD_APP_ID,
        }
    }
}

// key 是凭据，`{:?}` 只能给出掩码（H12）；其余字段照常展示，便于排障。
impl fmt::Debug for SteamClientConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SteamClientConfig")
            .field("api_key", &if self.api_key.is_empty() { "" } else { "***" })
            .field("base_url", &self.base_url)
            .field("cache_dir", &self.cache_dir)
            .field("cache_ttl", &self.cache_ttl)
            .field("steamcmd_executable", &self.steamcmd_executable)
            .field("steamcmd_dir", &self.steamcmd_dir)
            .field("workshop_acf", &self.workshop_acf)
            .field("validate_downloads", &self.validate_downloads)
            .field("delete_before_update", &self.delete_before_update)
            .field("enable_steamworks", &self.enable_steamworks)
            .field("app_id", &self.app_id)
            .finish()
    }
}

/// 当前配置下可用的能力，供 UI 决定显示哪些入口。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SteamCapabilities {
    /// 有 key，可请求 WebAPI。
    pub metadata: bool,
    /// 有缓存目录，可离线回读。
    pub cache: bool,
    /// 有可用的 SteamCMD。
    pub download: bool,
    /// ACF 文件存在。
    pub acf: bool,
    /// 可选 Steamworks 已编译并初始化成功。
    pub steamworks: bool,
}

/// 一批详情的来源统计。
#[derive(Debug, Clone, Default)]
pub struct DetailsBatch {
    /// 按输入顺序排列的详情。
    pub details: Vec<PublishedFileDetails>,
    /// 其中来自缓存的条数（含离线时回退的过期条目）。
    pub cached: usize,
    /// 其中已过期（`fetched_at` 超出 TTL）的条数。
    pub stale: usize,
}

/// Steam 集成门面。
#[derive(Debug, Clone)]
pub struct SteamClient {
    api: Option<SteamWebApi>,
    cache: Option<SteamCache>,
    cmd: Option<SteamCmd>,
    acf_path: Option<PathBuf>,
    steamworks: Steamworks,
    app_id: u32,
    cancel: CancelToken,
}

impl SteamClient {
    /// 按配置装配；不可用的通道留空。
    pub fn new(config: SteamClientConfig, cancel: CancelToken) -> Result<Self> {
        let api = if config.api_key.trim().is_empty() {
            None
        } else {
            // 非法 key 只关闭在线元数据，不让整个客户端构造失败（I1 可降级）。
            match ApiKey::parse(&config.api_key) {
                Ok(key) => {
                    let mut web = WebApiConfig::new(key);
                    if let Some(base_url) = config.base_url.clone() {
                        web = web.with_base_url(base_url);
                    }
                    web.app_id = config.app_id;
                    Some(SteamWebApi::new(web, cancel.clone())?)
                }
                Err(error) => {
                    tracing::warn!(%error, "Steam API key 无效，在线元数据已禁用");
                    None
                }
            }
        };

        let cache = config.cache_dir.map(|dir| match config.cache_ttl {
            Some(ttl) => SteamCache::with_ttl(dir, ttl),
            None => SteamCache::new(dir),
        });

        let cmd = match (config.steamcmd_executable, config.steamcmd_dir) {
            (Some(executable), Some(install_dir)) => {
                let mut cmd_config = SteamCmdConfig::new(executable, install_dir);
                cmd_config.app_id = config.app_id;
                cmd_config.validate = config.validate_downloads;
                cmd_config.delete_before_update = config.delete_before_update;
                Some(SteamCmd::new(cmd_config))
            }
            _ => None,
        };

        let steamworks = if config.enable_steamworks {
            Steamworks::init(config.app_id)
        } else {
            Steamworks::disabled()
        };

        Ok(Self {
            api,
            cache,
            cmd,
            acf_path: config.workshop_acf,
            steamworks,
            app_id: config.app_id,
            cancel,
        })
    }

    /// 当前可用能力。
    pub fn capabilities(&self) -> SteamCapabilities {
        SteamCapabilities {
            metadata: self.api.is_some(),
            cache: self.cache.is_some(),
            download: self.cmd.as_ref().is_some_and(SteamCmd::is_available),
            acf: self.acf_path.as_ref().is_some_and(|path| path.is_file()),
            steamworks: self.steamworks.is_available(),
        }
    }

    /// WebAPI 客户端（未配置 key 时为 `None`）。
    pub fn api(&self) -> Option<&SteamWebApi> {
        self.api.as_ref()
    }

    /// 缓存（未配置目录时为 `None`）。
    pub fn cache(&self) -> Option<&SteamCache> {
        self.cache.as_ref()
    }

    /// SteamCMD（未配置时为 `None`）。
    pub fn cmd(&self) -> Option<&SteamCmd> {
        self.cmd.as_ref()
    }

    /// 可选 Steamworks 通道；未启用时所有方法明确返回不可用（D4）。
    pub fn steamworks(&self) -> &Steamworks {
        &self.steamworks
    }

    /// 批量订阅；阻塞操作放进 `spawn_blocking`，避免卡住异步执行器。
    pub async fn subscribe_mods(&self, pfids: &[String]) -> Result<Vec<SubscriptionOutcome>> {
        let steamworks = self.steamworks.clone();
        let pfids = pfids.to_vec();
        tokio::task::spawn_blocking(move || steamworks.subscribe_items(&pfids))
            .await
            .map_err(|error| Error::Steamworks {
                message: format!("订阅任务失败：{error}"),
            })?
    }

    /// 批量取消订阅。
    pub async fn unsubscribe_mods(&self, pfids: &[String]) -> Result<Vec<SubscriptionOutcome>> {
        let steamworks = self.steamworks.clone();
        let pfids = pfids.to_vec();
        tokio::task::spawn_blocking(move || steamworks.unsubscribe_items(&pfids))
            .await
            .map_err(|error| Error::Steamworks {
                message: format!("取消订阅任务失败：{error}"),
            })?
    }

    /// 重订阅（取消 → 等待 → 订阅 → 等待）。
    pub async fn resubscribe_mods(&self, pfids: &[String]) -> Result<ResubscribeReport> {
        let steamworks = self.steamworks.clone();
        let pfids = pfids.to_vec();
        tokio::task::spawn_blocking(move || steamworks.resubscribe_items(&pfids))
            .await
            .map_err(|error| Error::Steamworks {
                message: format!("重订阅任务失败：{error}"),
            })?
    }

    /// 批量查 DLC 软依赖；阻塞的 Steamworks 回调泵放进 `spawn_blocking`。
    ///
    /// 返回成功查到的条目；失败条目不会伪造空表，调用方按缺失回退 About.xml / WebAPI。
    pub async fn app_dependencies(&self, pfids: &[String]) -> Result<BTreeMap<String, Vec<u32>>> {
        let steamworks = self.steamworks.clone();
        let pfids = pfids.to_vec();
        tokio::task::spawn_blocking(move || steamworks.app_dependencies(&pfids))
            .await
            .map_err(|error| Error::Steamworks {
                message: format!("DLC 依赖任务失败：{error}"),
            })?
    }

    /// 取消令牌。
    pub fn cancel_token(&self) -> &CancelToken {
        &self.cancel
    }

    /// 取详情：先读缓存，未命中或过期的再走网络；网络失败时回退到过期缓存。
    pub async fn fetch_details(&self, pfids: &[String]) -> Result<DetailsBatch> {
        let mut unique: Vec<String> = Vec::new();
        for pfid in pfids {
            validate_published_file_id(pfid)?;
            if !unique.contains(pfid) {
                unique.push(pfid.clone());
            }
        }
        if unique.is_empty() {
            return Ok(DetailsBatch::default());
        }

        let now = cache::now_unix();
        let mut details: HashMap<String, PublishedFileDetails> = HashMap::new();
        let mut cached_ids: HashSet<String> = HashSet::new();
        let mut stale_ids: HashSet<String> = HashSet::new();
        let mut missing: Vec<String> = Vec::new();

        for pfid in &unique {
            let mut hit = false;
            if let Some(cache) = &self.cache
                && let Some(entry) = cache.load(pfid)
            {
                hit = true;
                cached_ids.insert(pfid.clone());
                if cache.is_fresh(&entry, now) {
                    details.insert(pfid.clone(), entry.details);
                } else {
                    // 过期条目先留着兜底；同时标记为待刷新，联网成功后再覆盖。
                    stale_ids.insert(pfid.clone());
                    missing.push(pfid.clone());
                    details.insert(pfid.clone(), entry.details);
                }
            }
            if !hit {
                missing.push(pfid.clone());
            }
        }

        let mut network_error = None;
        if !missing.is_empty() {
            match &self.api {
                Some(api) => match api.get_details(&missing).await {
                    Ok(fetched) => {
                        for detail in fetched {
                            let pfid = detail.publishedfileid.clone();
                            if let Some(cache) = &self.cache
                                && let Err(error) = cache.store(&detail, now)
                            {
                                // 缓存写失败不影响本次结果（H19）。
                                tracing::warn!(%error, "写入 Steam 缓存失败");
                            }
                            cached_ids.remove(&pfid);
                            stale_ids.remove(&pfid);
                            details.insert(pfid, detail);
                        }
                    }
                    Err(error) => network_error = Some(error),
                },
                None => network_error = Some(Error::MissingApiKey),
            }
        }

        let mut ordered = Vec::with_capacity(unique.len());
        for pfid in &unique {
            if let Some(detail) = details.remove(pfid) {
                ordered.push(detail);
            }
        }
        if ordered.len() < unique.len() {
            if let Some(error) = network_error {
                return Err(error);
            }
            return Err(Error::Unavailable("Steam 未返回部分条目的详情"));
        }

        Ok(DetailsBatch {
            details: ordered,
            cached: cached_ids.len(),
            stale: stale_ids.len(),
        })
    }

    /// 导入合集：从链接或裸 id 展开出普通条目列表。
    pub async fn import_collection(&self, input: &str) -> Result<CollectionExpansion> {
        let collection_id = collection::extract_collection_id(input)
            .ok_or_else(|| Error::InvalidPublishedFileId(input.trim().to_string()))?;
        let api = self
            .api
            .as_ref()
            .ok_or(Error::Unavailable("未配置 Steam API key，无法导入合集"))?;
        collection::expand_collection(api, &collection_id).await
    }

    /// 下载 / 更新 Workshop 内容。
    pub async fn download<F>(&self, pfids: &[String], progress: F) -> Result<DownloadReport>
    where
        F: FnMut(DownloadEvent),
    {
        let cmd = self.cmd.as_ref().ok_or(Error::Unavailable(
            "未配置 SteamCMD，无法下载 Workshop 内容",
        ))?;
        cmd.download(pfids, &self.cancel, progress).await
    }

    /// 通过 `steam://` 拉起游戏。
    pub async fn launch(&self, args: &str) -> Result<()> {
        launch::launch_game(self.app_id, args).await
    }

    /// 读取 ACF；文件不存在时返回 `Ok(None)`（UI 隐藏更新时间列）。
    pub fn acf_workshop(&self) -> Result<Option<AcfWorkshop>> {
        let Some(path) = &self.acf_path else {
            return Ok(None);
        };
        if !path.is_file() {
            return Ok(None);
        }
        AcfWorkshop::from_file(path).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_debug_masks_api_key() {
        let config = SteamClientConfig {
            api_key: "0123456789abcdef0123456789abcdef".to_string(),
            ..SteamClientConfig::default()
        };
        let debug = format!("{config:?}");
        assert!(
            !debug.contains("0123456789"),
            "配置调试输出不能含 key：{debug}"
        );
        assert!(debug.contains("***"));
    }

    #[test]
    fn invalid_api_key_only_disables_metadata() {
        let client = SteamClient::new(
            SteamClientConfig {
                api_key: "short".to_string(),
                ..SteamClientConfig::default()
            },
            CancelToken::new(),
        )
        .expect("非法 key 不应让客户端构造失败");
        assert!(!client.capabilities().metadata);
    }
}
