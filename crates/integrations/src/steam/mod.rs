//! Steam 通道：WebAPI 元数据、内容缓存、ACF、SteamCMD、`steam://` 启动与可选 Steamworks。
//!
//! 三条通道互相独立，任何一条不可用都不应拖垮其余功能（ADR 0005 I1）：
//! 没有 key 仍可读 ACF；没有 SteamCMD 仍可浏览与排序；没有网络仍可读缓存。
//! Steamworks 额外受 `feature = "steamworks"` 与 `enable_steamworks` 双重开关控制（D4）。

pub mod acf;
pub mod acf_ops;
pub mod availability;
pub mod cache;
pub mod client;
pub mod cmd;
pub mod collection;
pub mod install;
pub mod launch;
pub mod public_api;
pub mod steamworks;
pub mod webapi;
pub mod worker;

pub use steamworks::{
    DownloadOutcome, ResubscribeReport, Steamworks, SteamworksStatus, SubscriptionOutcome,
};

use std::fmt;

use crate::{Error, Result};

/// RimWorld 的 Steam AppID。
pub const RIMWORLD_APP_ID: u32 = 294100;

/// Steam WebAPI key。
///
/// 只在请求参数里出现；`Debug` 永远输出掩码，避免 `{:?}` 把 key 带进日志（H12）。
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    /// 校验并包装 key：沿用 Python 版口径，只要求非空且长度为 32。
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(Error::MissingApiKey);
        }
        if trimmed.len() != 32 {
            return Err(Error::InvalidApiKey);
        }
        Ok(Self(trimmed.to_string()))
    }

    /// 取原文；只应传给 HTTP 请求参数，不要写日志。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ApiKey(***)")
    }
}

/// Workshop id 必须是纯数字：它会被拼进 URL 与目录名。
pub fn validate_published_file_id(id: &str) -> Result<()> {
    let valid = !id.is_empty() && id.len() <= 20 && id.bytes().all(|byte| byte.is_ascii_digit());
    if valid {
        Ok(())
    } else {
        Err(Error::InvalidPublishedFileId(id.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_requires_32_chars() {
        assert!(ApiKey::parse("0123456789abcdef0123456789abcdef").is_ok());
        assert!(matches!(ApiKey::parse(""), Err(Error::MissingApiKey)));
        assert!(matches!(ApiKey::parse("short"), Err(Error::InvalidApiKey)));
    }

    #[test]
    fn api_key_debug_is_masked() {
        let key = ApiKey::parse("0123456789abcdef0123456789abcdef").expect("key 合法");
        assert_eq!(format!("{key:?}"), "ApiKey(***)");
        assert!(!format!("{key:?}").contains("0123456789"));
    }

    #[test]
    fn pfid_must_be_numeric() {
        assert!(validate_published_file_id("2941001234").is_ok());
        assert!(validate_published_file_id("").is_err());
        assert!(validate_published_file_id("../escape").is_err());
        assert!(validate_published_file_id("12a").is_err());
    }
}
