//! `POST /api/mods/import`、`POST /api/mods/import/upload` 与 `GET /api/mods/export`（ADR 0012 P1）。
//!
//! 导入支持 `ModsConfig.xml` 文本与 `.rws` 存档：按 packageId 匹配当前扫描结果，
//! 只替换内存激活顺序，不写 `ModsConfig.xml`。导出按当前激活顺序渲染文件内容，
//! 同样不改写实例文件。
//!
//! `.rws` 存档可能数百 MB：除 JSON 文本接口外提供原始字节上传接口，
//! 避免前端把整份存档读进页面 / JSON，也避开 64 MB 默认请求体上限。

use std::path::Path;

use axum::Json;
use axum::body::{Body, to_bytes};
use axum::extract::{Query, State};
use rimsort_core::{CoreError, ModImportPlan, ModsConfig, parse_save_mod_ids, resolve_import};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ApiError;
use crate::event::ServerEvent;
use crate::state::AppState;

/// `POST /api/mods/import` 合法 `format` 取值。
const FORMAT_MODSCONFIG: &str = "modsconfig";
const FORMAT_SAVE: &str = "save";

/// 上传导入的字节上限（存档本轮在内存中暂存，不落临时文件）。
const IMPORT_UPLOAD_MAX_BYTES: usize = 1024 * 1024 * 1024;

/// `POST /api/mods/import` 响应（`active` / `inactive` 为 `path_hash`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModListImportResult {
    pub active: Vec<String>,
    pub inactive: Vec<String>,
    pub missing: Vec<String>,
    pub skipped: Vec<String>,
    /// 导入后的激活顺序与导入前不同；为 `false` 时前端不标未保存。
    pub changed: bool,
}

/// `GET /api/mods/export` 响应：`ModsConfig.xml` 文本内容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModListExportResult {
    pub content: String,
}

/// `POST /api/mods/import/upload` 查询参数。
#[derive(Debug, Deserialize)]
pub struct ImportUploadQuery {
    pub format: Option<String>,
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
    validate_format(format)?;
    run_import(&state, format.to_string(), content.to_string()).await
}

/// `POST /api/mods/import/upload?format=save|modsconfig`：原始文件字节上传。
///
/// 前端选择 `.rws` 存档时直接把文件作为请求体上传，不把整份文本读进页面；
/// 服务端流式解析 `savegame/meta/modIds`，大存档不再受 64 MB 默认请求体限制。
pub async fn import_mods_upload(
    State(state): State<AppState>,
    Query(query): Query<ImportUploadQuery>,
    body: Body,
) -> Result<Json<ModListImportResult>, ApiError> {
    let format = query
        .format
        .as_deref()
        .ok_or_else(|| ApiError::invalid_request("缺少查询参数 format"))?;
    validate_format(format)?;
    let bytes = to_bytes(body, IMPORT_UPLOAD_MAX_BYTES).await.map_err(|_| {
        ApiError::invalid_request(format!(
            "导入文件过大或读取失败（上限 {} MiB）",
            IMPORT_UPLOAD_MAX_BYTES / 1024 / 1024
        ))
    })?;
    if bytes.is_empty() {
        return Err(ApiError::invalid_request("导入内容为空"));
    }
    run_import(&state, format.to_string(), bytes).await
}

fn validate_format(format: &str) -> Result<(), ApiError> {
    if format != FORMAT_MODSCONFIG && format != FORMAT_SAVE {
        return Err(ApiError::invalid_request(format!(
            "format 只接受 modsconfig / save，收到 {format}"
        )));
    }
    Ok(())
}

fn parse_package_ids(format: &str, bytes: &[u8]) -> Result<Vec<String>, CoreError> {
    if format == FORMAT_SAVE {
        parse_save_mod_ids(bytes, Path::new("save.rws"))
    } else {
        ModsConfig::parse(bytes, Path::new("ModsConfig.xml")).map(|config| {
            config
                .active_mods()
                .iter()
                .map(|entry| entry.as_str().to_string())
                .collect()
        })
    }
}

async fn run_import<B>(
    state: &AppState,
    format: String,
    bytes: B,
) -> Result<Json<ModListImportResult>, ApiError>
where
    B: AsRef<[u8]> + Send + 'static,
{
    let mods = state.mods();
    let plan = tokio::task::spawn_blocking(move || {
        let package_ids = parse_package_ids(&format, bytes.as_ref()).map_err(|e| e.to_string())?;
        Ok::<ModImportPlan, String>(resolve_import(&mods, &package_ids))
    })
    .await
    .map_err(|error| ApiError::internal(format!("解析模组列表失败：{error}")))?
    .map_err(|error| ApiError::invalid_request(format!("无法解析导入内容：{error}")))?;

    let previous = state.active_order();
    let changed = previous != plan.active_paths;
    if changed {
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
        changed,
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
