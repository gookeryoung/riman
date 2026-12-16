//! 可选 Steamworks 通道（ADR 0005 P2 / D4）。
//!
//! 默认不编译（`feature = "steamworks"`），因为原生 SDK 会带来 ABI、打包与
//! “Steam 未运行”三类硬依赖。打开后封装：
//!
//! - 订阅 / 取消订阅 / 重订阅（`ISteamUGC::SubscribeItem` / `UnsubscribeItem` /
//!   `DownloadItem`）；
//! - 已安装 DLC 查询（`ISteamApps::BIsDlcInstalled`）；
//! - DLC 软依赖查询（`ISteamUGC::GetAppDependencies`）。`steamworks 0.13` 没有
//!   安全封装，本仓库用一个独立 FFI crate 补这一个调用，安全边界见
//!   `crates/steamworks-ffi/src/lib.rs` 与 ADR 0005。
//!
//! 所有方法都是阻塞的：内部要泵 Steam 回调。批量订阅 / 取消订阅先把整批请求按
//! 固定间隔发完，再共用同一个 30 秒等待窗口；异步调用方应放进 `spawn_blocking`
//! （[`super::client::SteamClient`] 的 `subscribe_mods` 等已封装）。

use std::collections::BTreeMap;
use std::time::Duration;

use crate::{Error, Result};
use serde::{Deserialize, Serialize};

/// 单次批量订阅 / 取消订阅的回调等待窗口；与 Python 版 `STEAMWORKS_TIMEOUT` 对齐。
///
/// 窗口从最后一条请求发出后开始算，整批共用——不是每条各等 30 秒。
pub const CALLBACK_TIMEOUT: Duration = Duration::from_secs(30);

/// 连续调用 Steamworks 之间的间隔；与 Python 版 `OPERATION_INTERVAL` 对齐。
pub const OPERATION_INTERVAL: Duration = Duration::from_millis(100);

/// 重订阅两个阶段之间的等待；与 Python 版 `RESUBSCRIBE_STAGE_WAIT` 对齐。
pub const RESUBSCRIBE_STAGE_WAIT: Duration = Duration::from_secs(1);

/// Steamworks 通道状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SteamworksStatus {
    /// 没有打开 `steamworks` feature，或配置里没有启用。
    Disabled,
    /// 已编译 / 已启用，但初始化失败（Steam 未运行、未登录、没有 RimWorld 许可等）。
    Unavailable(String),
    /// 初始化成功。
    Ready,
}

/// 单条订阅 / 取消订阅的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscriptionOutcome {
    /// Workshop id，保持调用方传入的字符串形式。
    pub published_file_id: String,
    /// Steamworks 是否接受并完成了这次操作。
    pub ok: bool,
    /// 失败原因；成功时为 `None`。
    pub error: Option<String>,
}

/// 重订阅报告：先全部取消，再全部订阅，最后请求高优先级下载。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResubscribeReport {
    /// 取消订阅阶段的结果。
    pub unsubscribed: Vec<SubscriptionOutcome>,
    /// 重新订阅阶段的结果。
    pub subscribed: Vec<SubscriptionOutcome>,
    /// 高优先级下载请求阶段的结果。
    pub downloads: Vec<DownloadOutcome>,
}

/// 重订阅第 5 阶段（`DownloadItem`）的单条结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadOutcome {
    /// Workshop id，保持调用方传入的字符串形式。
    pub published_file_id: String,
    /// Steamworks 是否接受了这次高优先级下载请求。
    pub queued: bool,
}

/// Steamworks 门面。
///
/// `Clone` 只复制句柄与锁，不会重复初始化 SDK。
#[derive(Clone, Default)]
pub struct Steamworks {
    #[cfg(feature = "steamworks")]
    inner: Option<Inner>,
    #[cfg(feature = "steamworks")]
    init_error: Option<String>,
    #[cfg(not(feature = "steamworks"))]
    _private: (),
}

impl std::fmt::Debug for Steamworks {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Steamworks")
            .field("status", &self.status())
            .finish()
    }
}

#[cfg(feature = "steamworks")]
#[derive(Clone)]
struct Inner {
    client: steamworks::Client,
    /// 串行化“发请求 + 泵回调”，避免同一时刻有多个操作抢回调。
    lock: std::sync::Arc<std::sync::Mutex<()>>,
}

impl Steamworks {
    /// 明确禁用（配置未开启）。
    pub fn disabled() -> Self {
        Self::default()
    }

    /// 尝试初始化；失败不 panic，只把原因放进 [`SteamworksStatus::Unavailable`]。
    ///
    /// 只在 `enable_steamworks` 为真时调用；默认构建里它是空操作。
    pub fn init(app_id: u32) -> Self {
        #[cfg(feature = "steamworks")]
        {
            match steamworks::Client::init_app(app_id) {
                Ok(client) => Self {
                    inner: Some(Inner {
                        client,
                        lock: std::sync::Arc::new(std::sync::Mutex::new(())),
                    }),
                    init_error: None,
                },
                Err(error) => Self {
                    inner: None,
                    init_error: Some(error.to_string()),
                },
            }
        }
        #[cfg(not(feature = "steamworks"))]
        {
            let _ = app_id;
            Self::disabled()
        }
    }

    /// SDK 是否初始化成功。
    pub fn is_available(&self) -> bool {
        #[cfg(feature = "steamworks")]
        {
            self.inner.is_some()
        }
        #[cfg(not(feature = "steamworks"))]
        {
            false
        }
    }

    /// 当前状态。
    pub fn status(&self) -> SteamworksStatus {
        #[cfg(feature = "steamworks")]
        {
            if self.inner.is_some() {
                SteamworksStatus::Ready
            } else if let Some(error) = &self.init_error {
                SteamworksStatus::Unavailable(error.clone())
            } else {
                SteamworksStatus::Disabled
            }
        }
        #[cfg(not(feature = "steamworks"))]
        {
            SteamworksStatus::Disabled
        }
    }

    /// 批量订阅；返回逐条结果，单条失败不会中断后续条目。
    pub fn subscribe_items(&self, pfids: &[String]) -> Result<Vec<SubscriptionOutcome>> {
        if pfids.is_empty() {
            return Ok(Vec::new());
        }
        validate_all(pfids)?;
        self.change_items(pfids, Change::Subscribe)
    }

    /// 批量取消订阅；返回逐条结果。
    pub fn unsubscribe_items(&self, pfids: &[String]) -> Result<Vec<SubscriptionOutcome>> {
        if pfids.is_empty() {
            return Ok(Vec::new());
        }
        validate_all(pfids)?;
        self.change_items(pfids, Change::Unsubscribe)
    }

    /// 重订阅：先全部取消，等 1 秒，再全部订阅，等 1 秒，最后逐条请求高优先级下载。
    ///
    /// 这个顺序对应 Python 版修复“订阅了但没下载”的时序（issue #1460），
    /// 最后一步 `DownloadItem(high_priority=True)` 不能省。
    pub fn resubscribe_items(&self, pfids: &[String]) -> Result<ResubscribeReport> {
        let unsubscribed = self.unsubscribe_items(pfids)?;
        std::thread::sleep(RESUBSCRIBE_STAGE_WAIT);
        let subscribed = self.subscribe_items(pfids)?;
        std::thread::sleep(RESUBSCRIBE_STAGE_WAIT);
        let downloads = self.request_downloads(pfids)?;
        Ok(ResubscribeReport {
            unsubscribed,
            subscribed,
            downloads,
        })
    }

    /// 请求 Steam 以高优先级下载给定条目（`ISteamUGC::DownloadItem`）。
    ///
    /// 单条调用返回 `false` 只把该条 `queued` 置 `false`，不中断其余条目。
    pub fn request_downloads(&self, pfids: &[String]) -> Result<Vec<DownloadOutcome>> {
        if pfids.is_empty() {
            return Ok(Vec::new());
        }
        validate_all(pfids)?;

        #[cfg(feature = "steamworks")]
        {
            let inner = self.require_inner()?;
            let _guard = inner.lock.lock().map_err(|_| Error::Steamworks {
                message: "Steamworks 操作锁已损坏".to_string(),
            })?;
            let mut outcomes = Vec::with_capacity(pfids.len());
            for pfid in pfids {
                let id = pfid
                    .parse::<u64>()
                    .map_err(|_| Error::InvalidPublishedFileId(pfid.clone()))?;
                let queued = inner
                    .client
                    .ugc()
                    .download_item(steamworks::PublishedFileId(id), true);
                outcomes.push(DownloadOutcome {
                    published_file_id: pfid.clone(),
                    queued,
                });
            }
            Ok(outcomes)
        }
        #[cfg(not(feature = "steamworks"))]
        {
            Err(Error::Unavailable(
                "Steamworks 支持未编译（feature = \"steamworks\"）",
            ))
        }
    }

    /// 查询给定 app id 中哪些 DLC 已安装。
    ///
    /// 这是安全 API（`BIsDlcInstalled`），不依赖 `GetAppDependencies`。
    pub fn installed_dlc(&self, app_ids: &[u32]) -> Result<Vec<u32>> {
        #[cfg(feature = "steamworks")]
        {
            let inner = self.require_inner()?;
            Ok(app_ids
                .iter()
                .copied()
                .filter(|app_id| {
                    inner
                        .client
                        .apps()
                        .is_dlc_installed(steamworks::AppId(*app_id))
                })
                .collect())
        }
        #[cfg(not(feature = "steamworks"))]
        {
            let _ = app_ids;
            Err(Error::Unavailable(
                "Steamworks 支持未编译（feature = \"steamworks\"）",
            ))
        }
    }

    /// DLC 软依赖查询。
    ///
    /// 逐条调用 `ISteamUGC::GetAppDependencies`；单条失败只记日志并跳过，让调用方
    /// 按“缺失”回退 About.xml / WebAPI，不会因为一个坏条目丢掉整批结果。
    pub fn app_dependencies(&self, pfids: &[String]) -> Result<BTreeMap<String, Vec<u32>>> {
        if pfids.is_empty() {
            return Ok(BTreeMap::new());
        }
        validate_all(pfids)?;

        #[cfg(feature = "steamworks")]
        {
            let inner = self.require_inner()?;
            let _guard = inner.lock.lock().map_err(|_| Error::Steamworks {
                message: "Steamworks 操作锁已损坏".to_string(),
            })?;

            let mut dependencies = BTreeMap::new();
            for (index, pfid) in pfids.iter().enumerate() {
                let id = pfid
                    .parse::<u64>()
                    .map_err(|_| Error::InvalidPublishedFileId(pfid.clone()))?;
                match rimsort_steamworks_ffi::get_app_dependencies(
                    &inner.client,
                    id,
                    CALLBACK_TIMEOUT,
                ) {
                    Ok(result) => {
                        if result.total as usize > result.app_ids.len() {
                            tracing::debug!(
                                pfid,
                                total = result.total,
                                returned = result.app_ids.len(),
                                "GetAppDependencies 结果被 SDK 截断"
                            );
                        }
                        dependencies.insert(pfid.clone(), result.app_ids);
                    }
                    Err(message) => {
                        tracing::warn!(pfid, error = %message, "GetAppDependencies 失败，回退 About.xml / WebAPI");
                    }
                }
                if index + 1 < pfids.len() {
                    std::thread::sleep(OPERATION_INTERVAL);
                }
            }
            Ok(dependencies)
        }
        #[cfg(not(feature = "steamworks"))]
        {
            Err(Error::Unavailable(
                "Steamworks 支持未编译（feature = \"steamworks\"）",
            ))
        }
    }

    #[cfg(feature = "steamworks")]
    fn require_inner(&self) -> Result<&Inner> {
        self.inner.as_ref().ok_or_else(|| Error::Steamworks {
            message: self
                .init_error
                .clone()
                .unwrap_or_else(|| "Steamworks 未初始化".to_string()),
        })
    }

    #[cfg(feature = "steamworks")]
    fn change_items(&self, pfids: &[String], change: Change) -> Result<Vec<SubscriptionOutcome>> {
        let inner = self.require_inner()?;
        let _guard = inner.lock.lock().map_err(|_| Error::Steamworks {
            message: "Steamworks 操作锁已损坏".to_string(),
        })?;

        // 先把整批请求按固定间隔发出去，再统一等待回调：
        // call result 按 SteamAPICall_t 分别登记，可以同时在途；Python 版也明确
        // 不逐条等回调（批量订阅的回调到达时间不可靠）。
        let mut pending = Vec::with_capacity(pfids.len());
        for (index, pfid) in pfids.iter().enumerate() {
            let id = pfid
                .parse::<u64>()
                .map_err(|_| Error::InvalidPublishedFileId(pfid.clone()))?;
            let (sender, receiver) = std::sync::mpsc::channel();
            let callback = move |result: std::result::Result<(), steamworks::SteamError>| {
                let _ = sender.send(result);
            };
            let file_id = steamworks::PublishedFileId(id);
            match change {
                Change::Subscribe => inner.client.ugc().subscribe_item(file_id, callback),
                Change::Unsubscribe => inner.client.ugc().unsubscribe_item(file_id, callback),
            }
            pending.push(receiver);
            if index + 1 < pfids.len() {
                std::thread::sleep(OPERATION_INTERVAL);
            }
        }

        let results = wait_for_batch(&inner.client, pending);
        Ok(pfids
            .iter()
            .zip(results)
            .map(|(pfid, result)| SubscriptionOutcome {
                published_file_id: pfid.clone(),
                ok: result.is_ok(),
                error: result.err(),
            })
            .collect())
    }

    #[cfg(not(feature = "steamworks"))]
    fn change_items(&self, _pfids: &[String], _change: Change) -> Result<Vec<SubscriptionOutcome>> {
        Err(Error::Unavailable(
            "Steamworks 支持未编译（feature = \"steamworks\"）",
        ))
    }
}

#[derive(Debug, Clone, Copy)]
enum Change {
    Subscribe,
    Unsubscribe,
}

fn validate_all(pfids: &[String]) -> Result<()> {
    for pfid in pfids {
        super::validate_published_file_id(pfid)?;
    }
    Ok(())
}

#[cfg(feature = "steamworks")]
fn wait_for_batch(
    client: &steamworks::Client,
    pending: Vec<std::sync::mpsc::Receiver<std::result::Result<(), steamworks::SteamError>>>,
) -> Vec<std::result::Result<(), String>> {
    use std::sync::mpsc::TryRecvError;
    use std::time::Instant;

    let mut results: Vec<Option<std::result::Result<(), String>>> = vec![None; pending.len()];
    let deadline = Instant::now() + CALLBACK_TIMEOUT;
    loop {
        client.run_callbacks();
        let mut remaining = 0;
        for (slot, receiver) in pending.iter().enumerate() {
            if results[slot].is_some() {
                continue;
            }
            match receiver.try_recv() {
                Ok(Ok(())) => results[slot] = Some(Ok(())),
                Ok(Err(error)) => results[slot] = Some(Err(error.to_string())),
                Err(TryRecvError::Disconnected) => {
                    results[slot] = Some(Err("Steamworks 回调通道已断开".to_string()));
                }
                Err(TryRecvError::Empty) => remaining += 1,
            }
        }
        if remaining == 0 {
            break;
        }
        if Instant::now() >= deadline {
            let timeout = format!(
                "等待 Steamworks 回调超时（{} 秒，未确认）",
                CALLBACK_TIMEOUT.as_secs()
            );
            for slot in &mut results {
                if slot.is_none() {
                    *slot = Some(Err(timeout.clone()));
                }
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    results
        .into_iter()
        .map(|slot| slot.unwrap_or_else(|| Err("Steamworks 回调未返回".to_string())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_reports_unavailable() {
        let steamworks = Steamworks::disabled();
        assert!(!steamworks.is_available());
        assert_eq!(steamworks.status(), SteamworksStatus::Disabled);
        assert!(steamworks.subscribe_items(&["123".to_string()]).is_err());
        assert!(steamworks.unsubscribe_items(&["123".to_string()]).is_err());
    }

    #[test]
    fn invalid_ids_are_rejected_before_native_calls() {
        let steamworks = Steamworks::disabled();
        let error = steamworks
            .subscribe_items(&["../escape".to_string()])
            .expect_err("非法 id 必须拒绝");
        assert!(matches!(error, Error::InvalidPublishedFileId(_)));
    }

    #[test]
    fn app_dependencies_requires_initialized_steamworks() {
        let steamworks = Steamworks::disabled();
        let error = steamworks
            .app_dependencies(&["123".to_string()])
            .expect_err("未初始化时不能查 DLC 依赖");
        #[cfg(feature = "steamworks")]
        assert!(matches!(error, Error::Steamworks { .. }));
        #[cfg(not(feature = "steamworks"))]
        assert!(matches!(error, Error::Unavailable(_)));
    }

    #[test]
    fn app_dependencies_rejects_invalid_ids_before_native_calls() {
        let steamworks = Steamworks::disabled();
        let error = steamworks
            .app_dependencies(&["not-a-number".to_string()])
            .expect_err("非法 id 必须拒绝");
        assert!(matches!(error, Error::InvalidPublishedFileId(_)));
    }

    #[test]
    fn request_downloads_validates_ids_and_requires_initialized_steamworks() {
        let steamworks = Steamworks::disabled();
        assert!(
            steamworks
                .request_downloads(&[])
                .expect("空列表")
                .is_empty()
        );

        let error = steamworks
            .request_downloads(&["../escape".to_string()])
            .expect_err("非法 id 必须拒绝");
        assert!(matches!(error, Error::InvalidPublishedFileId(_)));

        let error = steamworks
            .request_downloads(&["123".to_string()])
            .expect_err("未初始化不能请求下载");
        assert!(matches!(
            error,
            Error::Unavailable(_) | Error::Steamworks { .. }
        ));
    }
}
