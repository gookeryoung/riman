//! 数据目录迁移 / 初始化 HTTP 接口（ADR 0014 P1）。
//!
//! 迁移与初始化都在阻塞线程执行，持 core 的迁移锁；进度经 SSE `migration_progress` 推送。
//! 完成后就地重读设置、扫描实例并刷新内存状态，无需重启服务。

use std::path::PathBuf;

use axum::Json;
use axum::extract::State;
use rimsort_core::Paths;
use rimsort_core::migration::{self, MigrationMode, MigrationReport};
use serde::Serialize;
use serde_json::Value;

use crate::error::ApiError;
use crate::event::ServerEvent;
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct InitializeResult {
    pub initialized: bool,
}

struct DataJobGuard {
    state: AppState,
}

impl Drop for DataJobGuard {
    fn drop(&mut self) {
        self.state.end_data_job();
    }
}

fn parse_mode(body: &Value) -> Result<MigrationMode, ApiError> {
    let Some(object) = body.as_object() else {
        return Err(ApiError::invalid_request(
            "请求体必须是 JSON 对象，例如 {\"mode\":\"full\"}",
        ));
    };
    if object.len() != 1 || !object.contains_key("mode") {
        return Err(ApiError::invalid_request(
            "请求体只能是 {\"mode\":\"full\"} 或 {\"mode\":\"config\"}",
        ));
    }
    let Some(raw) = object.get("mode").and_then(Value::as_str) else {
        return Err(ApiError::invalid_request("mode 必须是字符串"));
    };
    MigrationMode::parse(raw).ok_or_else(|| ApiError::invalid_request("mode 只能是 full 或 config"))
}

/// `POST /api/data/migrate`：body 严格为 `{ "mode": "full" | "config" }`。
pub async fn migrate(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<MigrationReport>, ApiError> {
    let mode = parse_mode(&body)?;
    if !state.try_begin_data_job() {
        return Err(ApiError::conflict("迁移或初始化正在进行中"));
    }
    let _guard = DataJobGuard {
        state: state.clone(),
    };
    let health = state.settings_health();
    if !health.migration_required {
        return Err(ApiError::conflict("当前数据目录已就绪，无需迁移"));
    }
    let Some(legacy) = health.pending_legacy.clone().map(PathBuf::from) else {
        return Err(ApiError::conflict("没有待迁移的旧数据目录"));
    };

    let paths = state.paths().clone();
    let worker = state.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let result = migration::migrate(
            &paths,
            &legacy,
            mode,
            false,
            Some(&|progress| {
                worker.emit(ServerEvent::MigrationProgress {
                    phase: progress.phase,
                    copied_bytes: progress.copied_bytes,
                    total_bytes: progress.total_bytes,
                    files_done: progress.files_done,
                    files_total: progress.files_total,
                    error: None,
                });
            }),
        );
        match &result {
            Ok(report) => worker.emit(ServerEvent::MigrationProgress {
                phase: "done",
                copied_bytes: report.bytes,
                total_bytes: report.bytes,
                files_done: report.files,
                files_total: report.files,
                error: None,
            }),
            Err(error) => worker.emit(ServerEvent::MigrationProgress {
                phase: "failed",
                copied_bytes: 0,
                total_bytes: 0,
                files_done: 0,
                files_total: 0,
                error: Some(error.to_string()),
            }),
        }
        result
    })
    .await
    .map_err(|error| ApiError::internal(format!("迁移任务异常：{error}")))?;

    let report = outcome?;
    finish_transition(&state).await?;
    Ok(Json(report))
}

/// `POST /api/data/initialize`：迁移态下跳过旧数据，新建空根并写默认设置。
pub async fn initialize(State(state): State<AppState>) -> Result<Json<InitializeResult>, ApiError> {
    if !state.try_begin_data_job() {
        return Err(ApiError::conflict("迁移或初始化正在进行中"));
    }
    let _guard = DataJobGuard {
        state: state.clone(),
    };
    let health = state.settings_health();
    if !health.migration_required {
        return Err(ApiError::conflict("当前数据目录已就绪，无需初始化"));
    }

    let paths = state.paths().clone();
    tokio::task::spawn_blocking(move || migration::initialize_fresh(&paths))
        .await
        .map_err(|error| ApiError::internal(format!("初始化任务异常：{error}")))??;

    finish_transition(&state).await?;
    Ok(Json(InitializeResult { initialized: true }))
}

/// 数据根刚就绪：重读设置与摘要，按当前实例扫描，并广播列表 / 数据库变化。
async fn finish_transition(state: &AppState) -> Result<(), ApiError> {
    let worker = state.clone();
    let paths: Paths = state.paths().clone();
    tokio::task::spawn_blocking(move || {
        worker.refresh_settings();
        let probe = worker.autodetect_probe();
        let boot = crate::instance::bootstrap_with(&paths, move || probe());
        for warning in boot.warnings {
            tracing::warn!(%warning, "数据目录切换后装配实例");
        }
        let active = boot.active.len();
        worker.set_mods(boot.mods);
        if active > 0 {
            worker.set_active_order(boot.active);
        }
        if let Some(instance) = boot.instance {
            worker.set_instance(instance);
        }
    })
    .await
    .map_err(|error| ApiError::internal(format!("重新装配数据目录失败：{error}")))?;

    state.emit(ServerEvent::ModsChanged {
        lists: vec!["active".to_string(), "inactive".to_string()],
    });
    state.emit(ServerEvent::DbsChanged);
    Ok(())
}
