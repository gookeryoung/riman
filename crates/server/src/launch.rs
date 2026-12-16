//! `POST /api/launch`：启动游戏任务（ADR 0012 P1）。
//!
//! 任务流程：可选存档备份（轮转）→ 可选启动前 TODDS（失败不阻断，原因写入
//! `Task.detail.todds`）→ 按当前实例的 `launch_via_steam_protocol` 走 Steam 协议
//! 或直启游戏目录。路径不写日志、不进任务文案（H12）。

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use rimsort_core::backups::backup_saves;
use rimsort_integrations::steam::launch::launch_game;
use serde_json::{Value, json};

use crate::api::TaskRef;
use crate::error::ApiError;
use crate::state::{AppState, InstanceRuntime, LaunchRequest};
use crate::task::TaskStatus;
use crate::todds::run_for_launch;

/// RimWorld 的 Steam AppID。
pub const RIMWORLD_APP_ID: u32 = 294_100;

/// `POST /api/launch`：创建 `kind = "launch"` 任务，返回 `202 + TaskRef`。
pub async fn start(State(state): State<AppState>) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.clone().unwrap_or_default();
        return Err(ApiError::conflict(format!(
            "设置处于只读模式，无法启动游戏：{reason}"
        )));
    }
    let Some(instance) = state.instance() else {
        return Err(ApiError::invalid_request(
            "当前没有活动实例，无法启动游戏（请先配置实例路径）",
        ));
    };
    let summary = state.settings_summary();
    if summary.launch_via_steam_protocol && !summary.steam_client_integration {
        return Err(ApiError::invalid_request(
            "Steam 协议启动需要先开启 Steam 客户端集成（设置项 steam_client_integration）",
        ));
    }
    let task = state
        .try_create_task("launch")
        .ok_or_else(|| ApiError::conflict("已有启动任务进行中"))?;
    let task_id = task.id.clone();
    let worker = state.clone();
    tokio::spawn(async move {
        run_launch(worker, task_id, instance).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

async fn run_launch(state: AppState, task_id: String, instance: InstanceRuntime) {
    if state
        .update_task(&task_id, TaskStatus::Running, Some(5), "准备启动游戏")
        .is_none()
    {
        return;
    }
    let summary = state.settings_summary();
    let mut detail = serde_json::Map::new();
    detail.insert(
        "via_protocol".to_string(),
        Value::Bool(summary.launch_via_steam_protocol),
    );

    // 1. 存档备份：失败只记入详情，不阻断启动。
    let backup_detail = if summary.backup_saves_on_launch {
        state.update_task(&task_id, TaskStatus::Running, Some(20), "备份存档目录");
        let saves_dir = instance
            .config_folder
            .parent()
            .map(|parent| parent.join("Saves"));
        let backup_root = state.paths().backups_dir().join("saves");
        let retention = summary.auto_backup_retention_count;
        let result = match saves_dir {
            Some(saves_dir) => {
                tokio::task::spawn_blocking(move || {
                    backup_saves(&saves_dir, &backup_root, retention)
                })
                .await
            }
            None => Ok(Ok(None)),
        };
        match result {
            Ok(Ok(Some(backup))) => json!({
                "status": "created",
                "files": backup.files,
                "removed": backup.removed,
            }),
            Ok(Ok(None)) => json!({
                "status": "skipped",
                "reason": "未找到存档目录",
            }),
            Ok(Err(_)) => json!({
                "status": "failed",
                "reason": "存档备份失败",
            }),
            Err(_) => json!({
                "status": "failed",
                "reason": "存档备份任务异常",
            }),
        }
    } else {
        json!({ "status": "disabled" })
    };
    detail.insert("backup".to_string(), backup_detail);

    if !state.task_is_active(&task_id) {
        return;
    }

    // 2. 启动前 TODDS：失败不阻断，原因记入详情。
    let todds_detail = if summary.auto_run_todds_before_launch {
        state.update_task(&task_id, TaskStatus::Running, Some(50), "运行启动前 TODDS");
        let outcome = run_for_launch(&state).await;
        outcome.to_json()
    } else {
        json!({ "status": "disabled" })
    };
    detail.insert("todds".to_string(), todds_detail);

    if !state.task_is_active(&task_id) {
        return;
    }

    // 3. 组装并发出启动请求。
    let request = if summary.launch_via_steam_protocol {
        LaunchRequest::SteamProtocol {
            app_id: RIMWORLD_APP_ID,
            args: summary.run_args.clone(),
        }
    } else {
        let Some(game_folder) = instance.game_folder.clone() else {
            let reason = "当前实例未配置可用的游戏目录".to_string();
            detail.insert("reason".to_string(), Value::String(reason.clone()));
            state.update_task_with_detail(
                &task_id,
                TaskStatus::Failed,
                None,
                format!("启动游戏失败：{reason}"),
                Some(Value::Object(detail)),
            );
            return;
        };
        // 直启前按 steam_client_integration 写入或移除 steam_appid.txt（失败不阻断，记入 detail）。
        let enabled = summary.steam_client_integration;
        let target_folder = game_folder.clone();
        let appid_detail = match tokio::task::spawn_blocking(move || {
            rimsort_integrations::steam::launch::sync_steam_appid_txt(&target_folder, enabled)
        })
        .await
        {
            Ok(Ok(Some(_))) if enabled => json!({ "status": "created" }),
            Ok(Ok(Some(_))) => json!({ "status": "removed" }),
            Ok(Ok(None)) => json!({ "status": "unchanged" }),
            Ok(Err(_)) => json!({
                "status": "failed",
                "reason": "写入或移除 steam_appid.txt 失败"
            }),
            Err(_) => json!({
                "status": "failed",
                "reason": "steam_appid.txt 任务异常"
            }),
        };
        detail.insert("steam_appid".to_string(), appid_detail);
        LaunchRequest::Direct {
            game_folder,
            args: summary.run_args.clone(),
        }
    };

    state.update_task(&task_id, TaskStatus::Running, Some(90), "正在启动游戏");
    let handler = state.launch_handler();
    let result = match handler {
        Some(handler) => handler(request.clone()).await,
        None => match &request {
            LaunchRequest::SteamProtocol { app_id, args } => launch_game(*app_id, args)
                .await
                .map_err(|error| error.to_string()),
            LaunchRequest::Direct { game_folder, args } => {
                rimsort_integrations::launch::launch_direct(game_folder, args)
                    .await
                    .map_err(|error| error.to_string())
            }
        },
    };

    match result {
        Ok(()) => {
            detail.insert(
                "via_protocol".to_string(),
                Value::Bool(request.via_protocol()),
            );
            state.update_task_with_detail(
                &task_id,
                TaskStatus::Succeeded,
                Some(100),
                "游戏启动指令已发送",
                Some(Value::Object(detail)),
            );
        }
        Err(reason) => {
            detail.insert("reason".to_string(), Value::String(reason.clone()));
            state.update_task_with_detail(
                &task_id,
                TaskStatus::Failed,
                None,
                format!("启动游戏失败：{reason}"),
                Some(Value::Object(detail)),
            );
        }
    }
}
