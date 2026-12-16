//! `POST /api/mods/import` 与 `GET /api/mods/export`（ADR 0012 P1）。
//!
//! 导入支持 `ModsConfig.xml` 文本与 `.rws` 存档：按 packageId 匹配当前扫描结果，
//! 只替换内存激活顺序，不写 `ModsConfig.xml`。导出按当前激活顺序渲染文件内容，
//! 同样不改写实例文件。

use std::path::Path;

use axum::Json;
use axum::extract::State;
use rimsort_core::{ModsConfig, parse_save_mod_ids, resolve_import};
use serde::Serialize;
use serde_json::Value;

use crate::error::ApiError;
use crate::event::ServerEvent;
use crate::state::AppState;

/// `POST /api/mods/import` 合法 `format` 取值。
const FORMAT_MODSCONFIG: &str = "modsconfig";
const FORMAT_SAVE: &str = "save";

/// `POST /api/mods/import` 响应（`active` / `inactive` 为 `path_hash`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModListImportResult {
    pub active: Vec<String>,
    pub inactive: Vec<String>,
    pub missing: Vec<String>,
    pub skipped: Vec<String>,
}

/// `GET /api/mods/export` 响应：`ModsConfig.xml` 文本内容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModListExportResult {
    pub content: String,
}

pub async fn import_mods(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<ModListImportResult>, ApiError> {
    let Some(map) = body.as_object() else {
        return Err(ApiError::invalid_request("请求体必须是 JSON 对象"));
    };
    let Some(format) = map.get("format").and_then(Value::as_str) else {
        return Err(ApiError::invalid_request("缺少字符串字段 format"));
    };
    let Some(content) = map.get("content").and_then(Value::as_str) else {
        return Err(ApiError::invalid_request("缺少字符串字段 content"));
    };
    if format != FORMAT_MODSCONFIG && format != FORMAT_SAVE {
        return Err(ApiError::invalid_request(format!(
            "format 只接受 modsconfig / save，收到 {format}"
        )));
    }
    let format = format.to_string();
    let content = content.to_string();
    let mods = state.mods();
    let plan = tokio::task::spawn_blocking(move || {
        let package_ids = if format == FORMAT_SAVE {
            parse_save_mod_ids(content.as_bytes(), Path::new("save.rws"))
        } else {
            ModsConfig::parse(content.as_bytes(), Path::new("ModsConfig.xml")).map(|config| {
                config
                    .active_mods()
                    .iter()
                    .map(|entry| entry.as_str().to_string())
                    .collect()
            })
        }
        .map_err(|error| error.to_string())?;
        Ok::<_, String>(resolve_import(&mods, &package_ids))
    })
    .await
    .map_err(|error| ApiError::internal(format!("解析模组列表失败：{error}")))?
    .map_err(|error| ApiError::invalid_request(format!("无法解析导入内容：{error}")))?;

    let previous = state.active_order();
    if previous != plan.active_paths {
        state.set_active_order(plan.active_paths);
        state.emit(ServerEvent::ModsChanged {
            lists: vec!["active".to_string(), "inactive".to_string()],
        });
    }
    Ok(Json(ModListImportResult {
        active: plan.summary.active,
        inactive: plan.summary.inactive,
        missing: plan.summary.missing,
        skipped: plan.summary.skipped,
    }))
}

pub async fn export_mods(
    State(state): State<AppState>,
) -> Result<Json<ModListExportResult>, ApiError> {
    let entries: Vec<String> = state
        .mods_in_active_order()
        .into_iter()
        .filter_map(|item| item.package_id().map(|id| id.as_str().to_string()))
        .collect();
    let instance = state.instance();
    let content = tokio::task::spawn_blocking(move || {
        let mut config = instance
            .as_ref()
            .and_then(|runtime| ModsConfig::from_file(&runtime.mods_config).ok())
            .unwrap_or_else(|| ModsConfig::new("1.5"));
        config.set_active_mods(&entries);
        config.render()
    })
    .await
    .map_err(|error| ApiError::internal(format!("生成 ModsConfig.xml 失败：{error}")))?;
    Ok(Json(ModListExportResult { content }))
}
