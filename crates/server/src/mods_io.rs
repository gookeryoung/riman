//! `POST /api/mods/import`、`POST /api/mods/import/upload` 与 `GET /api/mods/export`（ADR 0012 P1 / ADR 0039 P0）。
//!
//! 导入支持 `ModsConfig.xml` 文本、`.rws` 存档与纯文本分享清单：按 packageId 匹配当前扫描结果，
//! `replace`（缺省）替换内存激活顺序，`append` 保留现有顺序只追加未激活的有效项；都不写
//! `ModsConfig.xml`。导出按当前激活顺序渲染 ModsConfig.xml 或分享清单，同样不改写实例文件。
//!
//! `.rws` 存档可能数百 MB：除 JSON 文本接口外提供原始字节上传接口，
//! 避免前端把整份存档读进页面 / JSON，也避开 64 MB 默认请求体上限。

use std::path::Path;

use axum::Json;
use axum::body::{Body, to_bytes};
use axum::extract::{Query, State};
use riman_core::{
    ImportMode, ModImportItem, ModsConfig, ShareListEntry, parse_save_mod_ids, parse_share_list,
    render_share_list, resolve_import_with_mode,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ApiError;
use crate::event::ServerEvent;
use crate::state::AppState;

/// `POST /api/mods/import` 合法 `format` 取值。
const FORMAT_MODSCONFIG: &str = "modsconfig";
const FORMAT_SAVE: &str = "save";
const FORMAT_SHARE: &str = "share";

/// 上传导入的字节上限（存档本轮在内存中暂存，不落临时文件）。
const IMPORT_UPLOAD_MAX_BYTES: usize = 1024 * 1024 * 1024;

/// 导入缺失项：名称与工坊编号来自分享清单，其余格式为 `null`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModListImportMissingItem {
    pub package_id: String,
    pub name: Option<String>,
    pub published_file_id: Option<String>,
}

/// `POST /api/mods/import` 响应（`active` / `inactive` 为 `path_hash`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModListImportResult {
    pub active: Vec<String>,
    pub inactive: Vec<String>,
    pub missing: Vec<String>,
    pub skipped: Vec<String>,
    /// 导入后的激活顺序与导入前不同；为 `false` 时前端不标未保存。
    pub changed: bool,
    /// `replace` 或 `append`。
    pub mode: String,
    /// `append` 新增的 `path_hash`（按导入顺序）；`replace` 为空数组。
    pub appended: Vec<String>,
    /// `append` 时已在激活列表里的 `path_hash`；`replace` 为空数组。
    pub already_active: Vec<String>,
    /// 与 `missing` 一一对应的缺失项元数据。
    pub missing_items: Vec<ModListImportMissingItem>,
}

/// `GET /api/mods/export` 响应：ModsConfig.xml 或分享清单文本内容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModListExportResult {
    pub content: String,
}

/// `POST /api/mods/import/upload` 查询参数。
#[derive(Debug, Deserialize)]
pub struct ImportUploadQuery {
    pub format: Option<String>,
    pub mode: Option<String>,
}

/// `GET /api/mods/export` 查询参数。
#[derive(Debug, Deserialize)]
pub struct ExportQuery {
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
    let mode = match map.get("mode") {
        None => ImportMode::Replace,
        Some(Value::String(raw)) => parse_mode(Some(raw))?,
        Some(_) => {
            return Err(ApiError::invalid_request(
                "mode 必须是字符串 replace 或 append",
            ));
        }
    };
    validate_format(format)?;
    run_import(&state, format.to_string(), mode, content.to_string()).await
}

/// `POST /api/mods/import/upload?format=save|modsconfig|share`：原始文件字节上传。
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
    let mode = parse_mode(query.mode.as_deref())?;
    let bytes = to_bytes(body, IMPORT_UPLOAD_MAX_BYTES).await.map_err(|_| {
        ApiError::invalid_request(format!(
            "导入文件过大或读取失败（上限 {} MiB）",
            IMPORT_UPLOAD_MAX_BYTES / 1024 / 1024
        ))
    })?;
    if bytes.is_empty() {
        return Err(ApiError::invalid_request("导入内容为空"));
    }
    run_import(&state, format.to_string(), mode, bytes).await
}

fn validate_format(format: &str) -> Result<(), ApiError> {
    if format != FORMAT_MODSCONFIG && format != FORMAT_SAVE && format != FORMAT_SHARE {
        return Err(ApiError::invalid_request(format!(
            "format 只接受 modsconfig / save / share，收到 {format}"
        )));
    }
    Ok(())
}

fn parse_mode(raw: Option<&str>) -> Result<ImportMode, ApiError> {
    match raw {
        None | Some("replace") => Ok(ImportMode::Replace),
        Some("append") => Ok(ImportMode::Append),
        Some(other) => Err(ApiError::invalid_request(format!(
            "mode 只接受 replace / append，收到 {other}"
        ))),
    }
}

fn mode_str(mode: ImportMode) -> &'static str {
    match mode {
        ImportMode::Replace => "replace",
        ImportMode::Append => "append",
    }
}

fn parse_import_items(format: &str, bytes: &[u8]) -> Result<Vec<ModImportItem>, String> {
    if format == FORMAT_SHARE {
        let text =
            std::str::from_utf8(bytes).map_err(|_| "分享清单不是有效的 UTF-8 文本".to_string())?;
        let entries = parse_share_list(text).map_err(|error| error.to_string())?;
        return Ok(entries
            .into_iter()
            .map(|entry| ModImportItem {
                package_id: entry.package_id,
                name: entry.name,
                published_file_id: entry.published_file_id,
            })
            .collect());
    }
    let ids = if format == FORMAT_SAVE {
        parse_save_mod_ids(bytes, Path::new("save.rws")).map_err(|error| error.to_string())?
    } else {
        let config = ModsConfig::parse(bytes, Path::new("ModsConfig.xml"))
            .map_err(|error| error.to_string())?;
        config
            .active_mods()
            .iter()
            .map(|entry| entry.as_str().to_string())
            .collect()
    };
    Ok(ids
        .into_iter()
        .map(ModImportItem::from_package_id)
        .collect())
}

async fn run_import<B>(
    state: &AppState,
    format: String,
    mode: ImportMode,
    bytes: B,
) -> Result<Json<ModListImportResult>, ApiError>
where
    B: AsRef<[u8]> + Send + 'static,
{
    crate::bisect::ensure_not_active(state)?;
    let mods = state.mods();
    let previous = state.active_order();
    let existing_active = previous.clone();
    let plan = tokio::task::spawn_blocking(move || {
        let items = parse_import_items(&format, bytes.as_ref())?;
        Ok::<_, String>(resolve_import_with_mode(
            &mods,
            &items,
            &existing_active,
            mode,
        ))
    })
    .await
    .map_err(|error| ApiError::internal(format!("解析模组列表失败：{error}")))?
    .map_err(|error| ApiError::invalid_request(format!("无法解析导入内容：{error}")))?;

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
        mode: mode_str(mode).to_string(),
        appended: plan.summary.appended,
        already_active: plan.summary.already_active,
        missing_items: plan
            .summary
            .missing_items
            .into_iter()
            .map(|item| ModListImportMissingItem {
                package_id: item.package_id,
                name: item.name,
                published_file_id: item.published_file_id,
            })
            .collect(),
    }))
}

pub async fn export_mods(
    State(state): State<AppState>,
    Query(query): Query<ExportQuery>,
) -> Result<Json<ModListExportResult>, ApiError> {
    let format = query.format.as_deref().unwrap_or(FORMAT_MODSCONFIG);
    if format != FORMAT_MODSCONFIG && format != FORMAT_SHARE {
        return Err(ApiError::invalid_request(format!(
            "format 只接受 modsconfig / share，收到 {format}"
        )));
    }
    if format == FORMAT_SHARE {
        let entries: Vec<ShareListEntry> = state
            .mods_in_active_order()
            .into_iter()
            .filter_map(|item| {
                let package_id = item.package_id()?.as_str().to_string();
                Some(ShareListEntry {
                    package_id,
                    name: Some(item.name().to_string()),
                    published_file_id: item.published_file_id.clone(),
                })
            })
            .collect();
        let content = tokio::task::spawn_blocking(move || render_share_list(&entries))
            .await
            .map_err(|error| ApiError::internal(format!("生成分享清单失败：{error}")))?;
        return Ok(Json(ModListExportResult { content }));
    }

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
