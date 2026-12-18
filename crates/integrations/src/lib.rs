//! 外部适配层：Steam WebAPI、SteamCMD、ACF/VDF、GitHub、git、TODDS。
//!
//! 这层的职责是「把外部世界翻译成 core 能吃的形状」，不复制领域规则（H5）：
//! tier、排序、校验口径都留在 `riman-core`。网络与子进程只出现在这里（AGENTS.md §4）。
//!
//! 当前落地：
//! - ADR 0001 P0：不依赖网络的公共约定（UA、`Retry-After` 解析）；
//! - ADR 0005 P0 / P1 / P2：WebAPI 元数据、限流与退避、按 pfid 的文件缓存、ACF 解析与写回、
//!   SteamCMD 下载、合集展开与 `steam://` 启动，以及可选的 Steamworks 通道；
//! - ADR 0018 前置库层：ACF 写操作（purge / 孤儿清理 / 合并 / 双源合并）与重订阅下载阶段；
//! - ADR 0006：git2 本地操作、GitHub REST、token 迁移与应用更新；
//! - ADR 0034：应用更新源切换为 CNB 自有发布页；
//! - ADR 0001 P3：Rentry.co 导入 / 上传适配。

pub mod archive;
pub mod autodetect;
pub mod availability;
pub mod cancel;
pub mod cnb;
pub mod error;
pub mod git;
pub mod github;
pub mod http;
pub mod launch;
pub mod rentry;
pub mod secret;
pub mod shell;
pub mod steam;
pub mod texture_encode;
pub mod todds;
pub mod todds_install;
pub mod update;

pub use cancel::CancelToken;
pub use error::{Error, Result};

/// 本 crate 的定位，供启动日志确认装配（避免把集成层当成领域层误用）。
pub const ROLE: &str = "integrations";
