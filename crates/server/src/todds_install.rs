//! TODDS 下载安装 / 更新、更新检查与打开文件夹（ADR 0024）。
//!
//! 只写托管目录 `<root>/todds/`，不改 `settings.json` 的 `todds_path` 指向的自定义路径；
//! 下载与严格解压在 `riman_integrations::todds_install`，release 查询复用 GitHub 适配层
//! （基地址来自 `AppState::github_base()`，测试指向本地 stub）。

use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use riman_integrations::CancelToken;
use riman_integrations::Error as IntegrationError;
use riman_integrations::todds_install::{self, ToddsInstallOptions, install_error_message};
use serde::Serialize;
use serde_json::Value;

use crate::api::TaskRef;
use crate::error::ApiError;
use crate::state::AppState;
use crate::task::TaskStatus;

/// 托管目录里的 TODDS 可执行文件路径。
pub(crate) fn managed_executable(state: &AppState) -> PathBuf {
    state
        .paths()
        .todds_dir()
        .join(todds_install::executable_name())
}

/// 托管目录里是否已有 TODDS 可执行文件。
pub(crate) fn managed_installed(state: &AppState) -> bool {
    managed_executable(state).is_file()
}

/// 托管目录中记录的已安装版本；未安装或旧版本没有标记文件时为 `None`。
pub(crate) fn installed_version(state: &AppState) -> Option<String> {
    todds_install::installed_version(&state.paths().todds_dir())
}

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

/// `POST /api/todds/open-folder` 的响应。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ToddsOpenFolderResult {
    pub opened: bool,
}

/// `POST /api/todds/update/check` 的响应（只回版本号与布尔值，不含路径）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToddsUpdateCheck {
    /// 托管目录中是否存在 TODDS。
    pub managed: bool,
    /// 托管安装记录的版本号；无法确定时为 `null`。
    pub installed_version: Option<String>,
    /// 当前平台的最新官方版本 tag。
    pub latest_version: String,
    /// 仅在托管安装已存在且版本与最新版不一致时为 `true`。
    pub update_available: bool,
}

/// 解析「打开文件夹」的目标目录：优先已解析的 TODDS 可执行文件所在目录；
/// 否则按 `todds_path` 的目录 / 父目录；都为空的用户配置时回退托管目录（不存在则创建）。
fn todds_folder(state: &AppState) -> Result<PathBuf, ApiError> {
    if let Some(path) = state.todds() {
        if path.is_dir() {
            return Ok(path);
        }
        if path.is_file() {
            return path
                .parent()
                .map(Path::to_path_buf)
                .ok_or_else(|| ApiError::invalid_request("无法确定 TODDS 所在文件夹"));
        }
    }
    let configured = state.settings_summary().todds_path.trim().to_string();
    if !configured.is_empty() {
        let path = PathBuf::from(&configured);
        if path.is_dir() {
            return Ok(path);
        }
        if path.is_file()
            && let Some(parent) = path.parent()
            && parent.is_dir()
        {
            return Ok(parent.to_path_buf());
        }
        return Err(ApiError::invalid_request(
            "TODDS 路径不存在，请检查路径或先安装 TODDS",
        ));
    }
    let managed = state.paths().todds_dir();
    std::fs::create_dir_all(&managed).map_err(|_| ApiError::internal("无法创建 TODDS 托管目录"))?;
    Ok(managed)
}

/// `POST /api/todds/open-folder`：打开当前解析到的 TODDS 文件夹。
///
/// 只接受服务端解析出的 TODDS 目录，不接受任意路径参数；不返回本机路径（H12）。
pub async fn open_folder(
    State(state): State<AppState>,
) -> Result<Json<ToddsOpenFolderResult>, ApiError> {
    let folder = todds_folder(&state)?;
    tokio::task::spawn_blocking(move || state.open_path(&folder, false))
        .await
        .map_err(|error| ApiError::internal(format!("打开失败：{error}")))?
        .map_err(|error| {
            tracing::warn!(%error, "打开 TODDS 文件夹失败");
            ApiError::internal("无法打开 TODDS 文件夹，请检查系统默认文件管理器是否可用")
        })?;
    Ok(Json(ToddsOpenFolderResult { opened: true }))
}

/// `POST /api/todds/update/check`：查询最新 TODDS 官方版本并与托管安装比较。
///
/// GitHub 网络 / 限流 / 解析失败 `502 upstream_error`；错误文案不含本机路径或 token。
pub async fn check_update(
    State(state): State<AppState>,
) -> Result<Json<ToddsUpdateCheck>, ApiError> {
    let base = state.github_base();
    let proxy = state.download_proxy();
    let release = todds_install::latest_release(&base, proxy.as_deref())
        .await
        .map_err(|message| ApiError::upstream(format!("TODDS 更新检查失败：{message}")))?;
    let managed = managed_installed(&state);
    let installed = installed_version(&state);
    let update_available = managed && installed.as_deref() != Some(release.version.as_str());
    Ok(Json(ToddsUpdateCheck {
        managed,
        installed_version: installed,
        latest_version: release.version,
        update_available,
    }))
}

/// `POST /api/todds/install`：body `{ reinstall?: boolean }`。
///
/// 托管目录已存在可执行文件且未要求更新 / 重装 `400`；已有 `todds_install` / `todds` /
/// `texture_convert` 未终态任务 `409`。返回 `202 + { task_id }`。
pub async fn install(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let reinstall = parse_body(&body).map_err(ApiError::invalid_request)?;
    if managed_installed(&state) && !reinstall {
        return Err(ApiError::invalid_request(
            "TODDS 已安装在托管目录；如需更新或重装请传 reinstall=true",
        ));
    }
    let task = state
        .try_create_exclusive_task(
            "todds_install",
            &[
                "todds_install",
                "todds",
                "texture_convert",
                "texture_rollback",
            ],
        )
        .ok_or_else(|| ApiError::conflict("已有 TODDS 安装或运行任务进行中"))?;
    let worker = state.clone();
    let task_id = task.id.clone();
    tokio::spawn(async move {
        run_install(worker, task_id, reinstall).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

async fn run_install(state: AppState, task_id: String, reinstall: bool) {
    let start_message = if reinstall {
        "正在检查 TODDS 最新版本"
    } else {
        "正在查询 TODDS 最新版本"
    };
    if state
        .update_task(&task_id, TaskStatus::Running, Some(5), start_message)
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

    let base = state.github_base();
    let proxy = state.download_proxy();
    let result: Result<(), String> =
        match todds_install::latest_release(&base, proxy.as_deref()).await {
            Ok(release) => {
                let version = release.version.clone();
                if cancel.is_cancelled() || !state.task_is_active(&task_id) {
                    Ok(())
                } else {
                    state.update_task(
                        &task_id,
                        TaskStatus::Running,
                        Some(25),
                        format!("正在下载 TODDS {version}"),
                    );
                    let options = ToddsInstallOptions {
                        release,
                        destination: state.paths().todds_dir(),
                        reinstall,
                        proxy: proxy.clone(),
                        cancel: cancel.clone(),
                    };
                    let download_label = format!("正在下载 TODDS {version}");
                    let mut last_percent = 25u8;
                    let mut last_bytes = 0u64;
                    let mut on_progress = |downloaded: u64, total: Option<u64>| match total {
                        Some(total) if total > 0 => {
                            let ratio = downloaded.min(total) as f64 / total as f64;
                            let percent = 25 + (ratio * 55.0).round() as u8;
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
                    match todds_install::install_todds(options, Some(&mut on_progress)).await {
                        Ok(_) => {
                            state.update_task(
                                &task_id,
                                TaskStatus::Succeeded,
                                Some(100),
                                format!("TODDS 安装完成（{version}）"),
                            );
                            Ok(())
                        }
                        Err(IntegrationError::Cancelled) => {
                            state.update_task(&task_id, TaskStatus::Cancelled, None, "已取消");
                            Ok(())
                        }
                        Err(error) => Err(install_error_message(&error)),
                    }
                }
            }
            Err(message) => Err(format!("TODDS 安装失败：{message}")),
        };
    watcher.abort();

    if let Err(message) = result {
        state.update_task(&task_id, TaskStatus::Failed, None, message);
    }
}
