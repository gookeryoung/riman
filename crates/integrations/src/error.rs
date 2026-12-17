//! 集成层错误：所有面向用户 / 日志的文案都在这里成形。
//!
//! 两条硬口径：
//! - **不泄漏凭据**（H12）：不把 URL、请求头、响应体原样塞进错误，只在
//!   [`crate::http::HttpClient`] 里对片段做脱敏后再构造错误。
//! - **可降级**（H19）：缺 key、缺 SteamCMD、离线都是可分类的错误，而不是 panic。

use std::io;
use std::path::PathBuf;
use std::time::Duration;

/// 集成层统一结果类型。
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// 集成层错误。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// API key 不是 32 位字符串（沿用 Python 版的长度口径）。
    #[error("Steam API key 无效：应为 32 位十六进制字符串")]
    InvalidApiKey,

    /// 没有配置 key：在线元数据不可用，但本地功能不受影响（I1）。
    #[error("未配置 Steam API key，在线元数据不可用")]
    MissingApiKey,

    /// 连接失败、超时、DNS 等；message 已脱敏。
    #[error("网络请求失败：{message}")]
    Network { message: String },

    /// Steam 返回了非 2xx；message 是脱敏后的响应片段。
    #[error("Steam 返回 HTTP {status}：{message}")]
    Upstream { status: u16, message: String },

    /// 401 / 403：key 缺失、失效或被撤销，重试无意义。
    #[error("Steam 拒绝了请求：HTTP {status}（key 无效或已撤销）")]
    Unauthorized { status: u16 },

    /// 重试耗尽后仍是 429。
    #[error("Steam 限流：HTTP 429，请稍后再试")]
    RateLimited { retry_after: Option<Duration> },

    /// JSON 结构与预期不符。
    #[error("响应解析失败：{message}")]
    Decode { message: String },

    /// ZIP 归档无效（损坏、越界路径、符号链接或超过解压限制）。
    #[error("压缩包无效：{message}")]
    InvalidArchive { message: String },

    /// 下载内容超过调用方设定的大小上限。
    #[error("下载内容超过上限（{limit} 字节）")]
    DownloadTooLarge { limit: u64 },

    /// 用户取消（`CancelToken`）。
    #[error("操作已取消")]
    Cancelled,

    /// 单次任务超过总时限（ADR 0005：10 分钟）。
    #[error("任务超过总时限 {0:?}")]
    DeadlineExceeded(Duration),

    /// Workshop id 必须是纯数字，避免把任意字符串拼进路径 / URL。
    #[error("无效的 Workshop id：{0}")]
    InvalidPublishedFileId(String),

    /// 传入的 id 不是合集，或合集不可访问（`result != 1`）。
    #[error("不是可访问的 Steam 合集：{0}")]
    NotACollection(String),

    /// 没有配置 SteamCMD 或可执行文件不存在。
    #[error("SteamCMD 不可用：{path}")]
    SteamCmdUnavailable { path: PathBuf },

    /// SteamCMD 安装 / 重装失败（下载后的解压、校验或落盘）。
    #[error("SteamCMD 安装失败：{message}")]
    SteamCmdInstall { message: String },

    /// TODDS 下载安装 / 更新失败（查询版本、下载、解压、校验或落盘）。
    #[error("TODDS 安装失败：{message}")]
    ToddsInstall { message: String },

    /// SteamCMD 退出码非 0，或下载条目缺失。
    #[error("SteamCMD 执行失败（退出码 {code:?}）：{tail}")]
    SteamCmdFailed { code: Option<i32>, tail: String },

    /// 文件操作失败；path 是用户可见的定位信息。
    #[error("文件操作失败：{path}：{source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    /// ACF / VDF 语法错误，带行列便于用户定位。
    #[error("ACF 解析失败（第 {line} 行第 {column} 列）：{message}")]
    Acf {
        line: usize,
        column: usize,
        message: String,
    },

    /// 功能在当前配置下不可用（缺 key / 缺 SteamCMD / 缺缓存目录）。
    #[error("{0}")]
    Unavailable(&'static str),

    /// 可选 Steamworks 通道失败；message 不含凭据。
    #[error("Steamworks 失败：{message}")]
    Steamworks { message: String },

    /// `steam://` 协议拉起失败。
    #[error("启动游戏失败：{message}")]
    Launch { message: String },
}

impl Error {
    /// 包装一次带路径的 IO 失败。
    pub fn io(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
