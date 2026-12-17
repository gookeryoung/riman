//! `POST /api/steamcmd/install`：托管 SteamCMD 的安装 / 重装（ADR 0024）。
//!
//! 只写托管目录 `<root>/steamcmd/`，不动 `settings.json` 的 `steamcmd_path` 指向的自定义路径；
//! 下载与安全解压在 `rimsort_integrations::steam::install`，本模块只做协议校验、任务互斥与
//! 取消 watcher（与 `git.rs` 的安装任务同形）。

use std::path::PathBuf;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use rimsort_integrations::CancelToken;
use rimsort_integrations::Error as IntegrationError;
use rimsort_integrations::steam::install::{self, SteamCmdInstallOptions, install_error_message};
use serde_json::Value;

use crate::api::TaskRef;
use crate::error::ApiError;
use crate::state::AppState;
use crate::task::TaskStatus;

fn parse_body(body: &Value) -> Result<bool, String> {
    let Some(map) = body.as_object() else {
        return Err("请求体必须是 JSON 对象".to_string());
    };
    if let Some(key) = map.keys().find(|key| key.as_str() != "reinstall") {
        return Err(format!("未知字段：{key}"));
    }
    match map.get("reinstall") {
        None => Ok(false),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(_) => Err("reinstall 必须是布尔值".to_string()),
    }
}

/// `POST /api/steamcmd/install`：body `{ reinstall?: boolean }`。
///
/// 托管目录已存在可执行文件且未要求重装 `400`；已有未终态 `kind = steamcmd_install` 任务 `409`。
/// 成功返回 `202 + { task_id }`，任务成功后 `GET /api/tools/status` 的 `steamcmd.managed = true`。
pub async fn install(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let reinstall = parse_body(&body).map_err(ApiError::invalid_request)?;
    let destination = state.paths().steamcmd_dir();
    if destination.join(install::executable_name()).is_file() && !reinstall {
        return Err(ApiError::invalid_request(
            "SteamCMD 已安装在托管目录；如需替换请传 reinstall=true",
        ));
    }
    let task = state
        .try_create_exclusive_task("steamcmd_install", &["steamcmd_install"])
        .ok_or_else(|| ApiError::conflict("已有 SteamCMD 安装任务进行中"))?;
    let url = state.steamcmd_download_url();
    let worker = state.clone();
    let task_id = task.id.clone();
    tokio::spawn(async move {
        run_install(worker, task_id, url, destination, reinstall).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

async fn run_install(
    state: AppState,
    task_id: String,
    url: String,
    destination: PathBuf,
    reinstall: bool,
) {
    let start_message = if reinstall {
        "正在重新安装 SteamCMD"
    } else {
        "正在下载 SteamCMD"
    };
    if state
        .update_task(&task_id, TaskStatus::Running, Some(10), start_message)
        .is_none()
    {
        return;
    }

    let cancel = CancelToken::new();
    let watcher = {
        let state = state.clone();
        let task_id = task_id.clone();
        let cancel = cancel.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(150)).await;
                if !state.task_is_active(&task_id) {
                    cancel.cancel();
                    break;
                }
            }
        })
    };

    let options = SteamCmdInstallOptions {
        url,
        destination,
        reinstall,
        cancel,
    };
    let result = install::install_steamcmd(options).await;
    watcher.abort();

    match result {
        Ok(_) => {
            state.update_task(
                &task_id,
                TaskStatus::Succeeded,
                Some(100),
                "SteamCMD 安装完成",
            );
        }
        Err(IntegrationError::Cancelled) => {
            state.update_task(&task_id, TaskStatus::Cancelled, None, "已取消");
        }
        Err(error) => {
            let message = match &error {
                IntegrationError::SteamCmdInstall { .. } => error.to_string(),
                other => format!("SteamCMD 安装失败：{}", install_error_message(other)),
            };
            state.update_task(&task_id, TaskStatus::Failed, None, message);
        }
    }
}
