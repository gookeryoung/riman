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
    let proxy = state.download_proxy();
    let worker = state.clone();
    let task_id = task.id.clone();
    tokio::spawn(async move {
        run_install(worker, task_id, url, proxy, destination, reinstall).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

async fn run_install(
    state: AppState,
    task_id: String,
    url: String,
    proxy: Option<String>,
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
        proxy,
        cancel: cancel.clone(),
    };
    let download_label = start_message;
    let mut last_percent = 10u8;
    let mut last_bytes = 0u64;
    let mut on_progress = |downloaded: u64, total: Option<u64>| match total {
        Some(total) if total > 0 => {
            let ratio = downloaded.min(total) as f64 / total as f64;
            let percent = 10 + (ratio * 70.0).round() as u8;
            if percent > last_percent {
                last_percent = percent;
                state.update_task(
                    &task_id,
                    TaskStatus::Running,
                    Some(percent),
                    format!("{download_label}（{percent}%）"),
                );
            }
        }
        _ if downloaded >= last_bytes + 512 * 1024 => {
            last_bytes = downloaded;
            state.update_task(
                &task_id,
                TaskStatus::Running,
                Some(last_percent),
                format!("{download_label}（已下载 {} KiB）", downloaded / 1024),
            );
        }
        _ => {}
    };
    let result = install::install_steamcmd(options, Some(&mut on_progress)).await;
    watcher.abort();

    match result {
        Ok(executable) => {
            if state
                .update_task(
                    &task_id,
                    TaskStatus::Running,
                    Some(90),
                    "正在初始化 SteamCMD",
                )
                .is_none()
            {
                return;
            }
            // ADR 0024 P1：安装后执行一次 `steamcmd +quit` 自更新；失败不反向否定安装结果。
            match state
                .run_steamcmd_self_update(executable, cancel.clone())
                .await
            {
                Ok(()) => {
                    state.update_task(
                        &task_id,
                        TaskStatus::Succeeded,
                        Some(100),
                        "SteamCMD 安装完成",
                    );
                }
                Err(_) if cancel.is_cancelled() => {
                    state.update_task(&task_id, TaskStatus::Cancelled, None, "已取消");
                }
                Err(reason) => {
                    tracing::warn!(%reason, "SteamCMD 自更新失败，保留已安装版本");
                    state.update_task(
                        &task_id,
                        TaskStatus::Succeeded,
                        Some(100),
                        "SteamCMD 安装完成",
                    );
                }
            }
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
