//! `GET /api/tools/status`：底部状态栏的 Steam / SteamCMD / TODDS 工具可用性（ADR 0024）。
//!
//! 只读聚合：Steam 客户端进程与 Steamworks 三态、解析到的 SteamCMD 可执行文件是否存在、
//! TODDS 是否可用。只返回布尔值与状态枚举，不回显路径或 key（H12）。
//! Steam 在运行且启用集成但尚未探测时，会按 [`AppState::refresh_steam_status`] 的冷却
//! 触发一次性子进程探测（不拉起 Steam）。

use axum::Json;
use axum::extract::State;
use serde::Serialize;

use crate::state::AppState;

/// `GET /api/tools/status` 的响应（前端 `ToolsStatus`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ToolsStatus {
    pub steam: SteamToolStatus,
    pub steamcmd: SteamCmdToolStatus,
    pub todds: ToddsToolStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SteamToolStatus {
    /// Steam 客户端进程是否在运行。
    pub running: bool,
    /// 当前实例的 `steam_client_integration` 开关。
    pub integration_enabled: bool,
    /// `disabled` / `unavailable` / `ready`（与 `GET /api/steam/status` 同口径）。
    pub steamworks: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SteamCmdToolStatus {
    /// 解析到的 SteamCMD 可执行文件存在（CLI / 环境变量 / 设置路径 / 自动识别 / 托管目录）。
    pub available: bool,
    /// 托管目录 `<root>/steamcmd/` 中已安装可执行文件。
    pub managed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ToddsToolStatus {
    /// 注入、设置、自动识别或随包的 TODDS 可执行文件存在。
    pub available: bool,
}

/// `GET /api/tools/status`：状态栏轮询端点，只读（除后台一次性 Steamworks 探测缓存）。
pub async fn status(State(state): State<AppState>) -> Json<ToolsStatus> {
    let running = state.refresh_steam_status().await;
    let integration_enabled = state.settings_summary().steam_client_integration;
    let steamworks = state.steamworks_state();
    let managed = state.managed_steamcmd_executable().is_file();
    let steamcmd_available = state.steamcmd().is_some_and(|path| path.is_file());
    let todds_available = state.todds().is_some_and(|path| path.is_file());
    Json(ToolsStatus {
        steam: SteamToolStatus {
            running,
            integration_enabled,
            steamworks,
        },
        steamcmd: SteamCmdToolStatus {
            available: steamcmd_available,
            managed,
        },
        todds: ToddsToolStatus {
            available: todds_available,
        },
    })
}
