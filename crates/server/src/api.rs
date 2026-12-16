//! HTTP 处理器：只做协议与装配，不写领域规则（H5）。

use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::stream::{self, Stream};
use rimsort_core::db::{
    DbKind, ExternalRules, MergeOptions, SteamDb, WorkshopDetail, apply_workshop_details, db_path,
    load_external_rules, load_steam_db, save_external_rules, update_steam_db,
};
use rimsort_core::sort::{ExternalRule as SortExternalRule, SortAlgorithm, SortOptions, Sorter};
use rimsort_core::{AuxStore, ListedMod, ModsConfig, PackageId, Paths, SettingsStore};
use rimsort_integrations::CancelToken;
use rimsort_integrations::steam::ApiKey;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;

use crate::db_build::{SteamBuildConfig, build_steam_db_with_cancel, workshop_detail};
use crate::error::ApiError;
use crate::event::ServerEvent;
use crate::instance_paths::{DetectedSuggestions, InstancePaths, InstancePathsPatch};
use crate::mods_view::{
    self, KindFilter, ListQuery, ModDetail, ModListResponse, SearchField, SortKey, TagMatchMode,
};
use crate::settings::{SettingsPatch, SettingsSummary};
use crate::sort_detail::SortWarningsDetail;
use crate::state::{AppState, SettingsHealth};
use crate::task::{Task, TaskStatus};

/// `/api/health`：存活与版本，唯一免鉴权端点（S0001 §4）。
#[derive(Debug, Serialize)]
pub struct Health {
    pub status: &'static str,
    pub version: &'static str,
}

pub async fn health() -> Json<Health> {
    Json(Health {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

/// `/api/settings/health`：设置迁移结果与只读降级原因（ADR 0008 D5 / P2）。
///
/// 载荷在启动时定下，不实时读盘：设置改了要重启才反映，符合「文件是真值、
/// 内存是快照」的口径；也避免健康检查本身触发迁移写盘。
pub async fn settings_health(State(state): State<AppState>) -> Json<SettingsHealth> {
    Json(state.settings_health().clone())
}

/// `/api/bootstrap`：首屏一次拿齐的摘要（前端 `Bootstrap`，`apps/desktop/src/lib/types.ts`）。
#[derive(Debug, Serialize)]
pub struct Bootstrap {
    pub version: &'static str,
    pub instance: InstanceInfo,
    pub counts: BootstrapCounts,
    pub dbs: Vec<DbStatus>,
    pub read_only: bool,
    pub read_only_reason: Option<String>,
    pub settings: SettingsSummary,
}

/// 当前实例：没有解析到实例时 `name` / `path_hash` 都是空串。
#[derive(Debug, Serialize)]
pub struct InstanceInfo {
    pub name: String,
    pub path_hash: String,
}

/// 侧栏与状态栏的计数。`warnings` 目前恒为 0（服务端还没有警告来源）；
/// `errors` 是无效模组数（缺 About / 坏 XML / 缺 packageId）。
#[derive(Debug, Serialize)]
pub struct BootstrapCounts {
    pub active: usize,
    pub inactive: usize,
    pub total: usize,
    pub warnings: usize,
    pub errors: usize,
}

pub async fn bootstrap(State(state): State<AppState>) -> Result<Json<Bootstrap>, ApiError> {
    let instance = match state.instance() {
        Some(instance) => InstanceInfo {
            name: instance.name,
            path_hash: rimsort_core::hash::path_hash(&instance.config_folder),
        },
        None => InstanceInfo {
            name: String::new(),
            path_hash: String::new(),
        },
    };
    let mods = state.mods();
    let total = mods.len();
    let errors = mods.iter().filter(|item| !item.valid).count();
    let active = state.mods_in_active_order().len();
    let dbs_dir = state.paths().dbs_dir().to_path_buf();
    let dbs = tokio::task::spawn_blocking(move || collect_db_statuses(&dbs_dir))
        .await
        .map_err(|error| ApiError::internal(format!("读取元数据库状态失败：{error}")))?;
    let health = state.settings_health();
    Ok(Json(Bootstrap {
        version: env!("CARGO_PKG_VERSION"),
        instance,
        counts: BootstrapCounts {
            active,
            inactive: total.saturating_sub(active),
            total,
            warnings: 0,
            errors,
        },
        dbs,
        read_only: health.read_only,
        read_only_reason: health.reason.clone(),
        settings: state.settings_summary(),
    }))
}

/// `/api/settings`：当前设置摘要（不返回凭据类字段，H12）。
pub async fn get_settings(State(state): State<AppState>) -> Json<SettingsSummary> {
    Json(state.settings_summary())
}

/// `PATCH /api/settings`：只改白名单字段（前端 `SettingsPatch`）。
///
/// 未知字段 / 类型不符 / 枚举越界 `400 invalid_request`；设置处于只读模式 `409 conflict`。
/// `theme` / `show_tags` 写 `ui-prefs.json`，其余读改写 `settings.json`（写前备份）。
/// 成功返回落盘后的完整摘要。
pub async fn patch_settings(
    State(state): State<AppState>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<SettingsSummary>, ApiError> {
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.clone().unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }
    let patch = SettingsPatch::parse(&body).map_err(ApiError::invalid_request)?;
    let current = state.settings_summary();
    let next_preview = patch.apply_to(&current);
    let scan_changed = next_preview.prefer_versioned_about_tags
        != current.prefer_versioned_about_tags
        || next_preview.case_insensitive_about_xml_lookup
            != current.case_insensitive_about_xml_lookup;
    let paths = state.paths().clone();
    let rescan_paths = paths.clone();
    let (next, rescanned) = tokio::task::spawn_blocking(move || {
        let next = crate::settings::persist(&paths, &current, &patch)?;
        let rescanned = if scan_changed {
            match crate::instance::rescan_current(&rescan_paths) {
                Ok(boot) => boot,
                Err(error) => {
                    tracing::warn!(%error, "扫描开关变更后重扫失败，保留现有列表");
                    None
                }
            }
        } else {
            None
        };
        Ok::<_, ApiError>((next, rescanned))
    })
    .await
    .map_err(|error| ApiError::internal(format!("保存设置失败：{error}")))??;
    state.set_settings_summary(next.clone());
    if let Some(boot) = rescanned {
        if let Some(instance) = boot.instance {
            state.set_instance(instance);
        }
        state.replace_mods_keep_active(boot.mods);
        state.emit(ServerEvent::ModsChanged {
            lists: vec!["active".to_string(), "inactive".to_string()],
        });
    }
    Ok(Json(next))
}

/// `GET /api/instance`：当前实例的 4 个路径字段（前端 `InstancePaths`）。
pub async fn get_instance(State(state): State<AppState>) -> Result<Json<InstancePaths>, ApiError> {
    let paths = state.paths().clone();
    let body = tokio::task::spawn_blocking(move || crate::instance_paths::read(&paths))
        .await
        .map_err(|error| ApiError::internal(format!("读取实例路径失败：{error}")))??;
    Ok(Json(body))
}

/// `POST /api/instance/autodetect`：按平台探测候选路径，只返回真实存在的目录，不落盘。
pub async fn autodetect_instance_paths() -> Json<DetectedSuggestions> {
    let suggestions = tokio::task::spawn_blocking(crate::instance_paths::detect_suggestions)
        .await
        .unwrap_or_default();
    Json(suggestions)
}

/// `PATCH /api/instance`：只改当前实例的 4 个路径字段（`game_folder` / `config_folder` /
/// `local_folder` / `workshop_folder`）。
///
/// 校验失败 `400 invalid_request`、只读模式 `409 conflict`；成功后按新路径重新扫描模组与
/// `ModsConfig.xml`，内存列表与 `instance` 一并替换，并广播 `mods_changed`。
pub async fn patch_instance(
    State(state): State<AppState>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<InstancePaths>, ApiError> {
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.clone().unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }
    let patch = InstancePathsPatch::parse(&body).map_err(ApiError::invalid_request)?;
    let paths = state.paths().clone();
    let (next, boot) = tokio::task::spawn_blocking(move || {
        let next = crate::instance_paths::persist(&paths, &patch)?;
        // 路径变了：按新的实例目录重新扫描，界面无需重启即可看到新列表。
        let boot = crate::instance::bootstrap(&paths);
        Ok::<_, ApiError>((next, boot))
    })
    .await
    .map_err(|error| ApiError::internal(format!("保存实例路径失败：{error}")))??;

    let active = boot.active.len();
    state.set_mods(boot.mods);
    if active > 0 {
        state.set_active_order(boot.active);
    }
    if let Some(instance) = boot.instance {
        state.set_instance(instance);
    }
    state.emit(ServerEvent::ModsChanged {
        lists: vec!["active".to_string(), "inactive".to_string()],
    });
    Ok(Json(next))
}

/// `GET /api/instances`：列出 `settings.json` 里的全部实例（前端 `InstanceList`）。
pub async fn list_instances(
    State(state): State<AppState>,
) -> Result<Json<crate::instance::InstanceList>, ApiError> {
    let paths = state.paths().clone();
    let list = tokio::task::spawn_blocking(move || crate::instance::list(&paths))
        .await
        .map_err(|error| ApiError::internal(format!("读取实例列表失败：{error}")))??;
    Ok(Json(list))
}

fn parse_switch_name(value: &serde_json::Value) -> Result<String, String> {
    let Some(map) = value.as_object() else {
        return Err("请求体必须是 JSON 对象".to_string());
    };
    if map.len() != 1 || !map.contains_key("name") {
        return Err("只接受 name 字段".to_string());
    }
    let Some(raw) = map.get("name").and_then(serde_json::Value::as_str) else {
        return Err("name 必须是字符串".to_string());
    };
    let name = raw.trim();
    if name.is_empty() {
        return Err("实例名不能为空".to_string());
    }
    Ok(name.to_string())
}

/// `POST /api/instances/switch`：切换当前实例并重新扫描模组（ADR 0009 P1 / ADR 0011）。
///
/// 写回 `settings.json`（写前备份），按目标实例的目录与 `ModsConfig.xml` 替换内存列表，
/// 并广播 `mods_changed`。参数非法 / 实例不存在 `400 / 404`，只读模式或排序 / 写回任务
/// 进行中 `409`。
pub async fn switch_instance(
    State(state): State<AppState>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<crate::instance::InstanceList>, ApiError> {
    let name = parse_switch_name(&body).map_err(ApiError::invalid_request)?;
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.clone().unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }
    let busy = state
        .tasks()
        .iter()
        .any(|task| matches!(task.kind.as_str(), "sort" | "apply") && !task.status.is_terminal());
    if busy {
        return Err(ApiError::conflict("排序或写回任务进行中，稍后再切换实例"));
    }
    let paths = state.paths().clone();
    let (list, boot) = tokio::task::spawn_blocking(move || crate::instance::switch(&paths, &name))
        .await
        .map_err(|error| ApiError::internal(format!("切换实例失败：{error}")))??;

    let active = boot.active.len();
    state.set_mods(boot.mods);
    if active > 0 {
        state.set_active_order(boot.active);
    }
    if let Some(instance) = boot.instance {
        state.set_instance(instance);
    }
    // 实例切换会换 `run_args` / `launch_via_steam_protocol`：同步设置快照。
    let summary_paths = state.paths().clone();
    if let Ok(summary) =
        tokio::task::spawn_blocking(move || crate::settings::load_summary(&summary_paths)).await
    {
        state.set_settings_summary(summary);
    }
    state.emit(ServerEvent::ModsChanged {
        lists: vec!["active".to_string(), "inactive".to_string()],
    });
    Ok(Json(list))
}

#[derive(Debug, Deserialize)]
pub struct SetActiveBody {
    /// 完整的启用顺序，元素是 `path_hash`（界面拖拽 / 勾选后的结果）。
    pub active: Vec<String>,
}

/// `POST /api/mods/active`：用完整顺序替换「激活列表」（只改内存，写盘走 `/api/sort/apply`）。
///
/// 未知 `path_hash` 一律拒绝：静默丢弃会让界面以为改动生效，实际顺序已经和显示不一致。
pub async fn set_active_mods(
    State(state): State<AppState>,
    Json(body): Json<SetActiveBody>,
) -> Result<Json<ActiveList>, ApiError> {
    let mut order = Vec::with_capacity(body.active.len());
    let mut unknown = Vec::new();
    for path_hash in &body.active {
        match state.find_mod(path_hash) {
            Some(item) => order.push(item.path),
            None => unknown.push(path_hash.clone()),
        }
    }
    if !unknown.is_empty() {
        return Err(ApiError::invalid_request(format!(
            "未知的 path_hash：{}",
            unknown.join(", ")
        )));
    }

    state.set_active_order(order);
    state.emit(ServerEvent::ModsChanged {
        lists: vec!["active".to_string()],
    });
    Ok(Json(ActiveList {
        active: state
            .mods_in_active_order()
            .iter()
            .map(|item| item.path_hash.clone())
            .collect(),
    }))
}

#[derive(Debug, Serialize)]
pub struct ActiveList {
    pub active: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct ModListQuery {
    /// `active` / `inactive`：前者按加载顺序返回（忽略 `sort`），后者默认扫描顺序、可被 `sort` 覆盖。
    pub list: Option<String>,
    /// 搜索文本；`query` 是前端契约名，`filter` 是旧参数（都按 `field` 解释，`field` 缺省 `name`）。
    pub query: Option<String>,
    pub filter: Option<String>,
    pub field: Option<String>,
    /// 逗号分隔的来源列表；不传 = 不限来源，传空串 = 一个都不选。
    pub sources: Option<String>,
    #[serde(rename = "type")]
    pub mod_kind: Option<String>,
    /// 逗号分隔的标签；`tag_mode` 为 `any` / `all`，`include_no_tags` 把无标签项也算进来。
    pub tags: Option<String>,
    pub tag_mode: Option<String>,
    pub include_no_tags: Option<bool>,
    pub sort: Option<String>,
    pub desc: Option<bool>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

/// `GET /api/mods`：前端 `ModListResponse`（`{ total, offset, limit, items }`）。
///
/// 过滤 / 排序 / 分页全是 sync 的 fs 与 SQLite 读，整段扔进 blocking 池（AGENTS §5.2）。
pub async fn list_mods(
    State(state): State<AppState>,
    Query(query): Query<ModListQuery>,
) -> Result<Json<ModListResponse>, ApiError> {
    let limit = query.limit.unwrap_or(200).clamp(1, 2000);
    let offset = query.offset.unwrap_or(0);

    let list = query
        .list
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let (mods, active_paths) = match list {
        None => (state.mods(), state.active_set()),
        Some("active") => (state.mods_in_active_order(), state.active_set()),
        Some("inactive") => (state.mods_not_active(), state.active_set()),
        Some(other) => {
            return Err(ApiError::invalid_request(format!(
                "list 只接受 active / inactive，收到 {other}"
            )));
        }
    };

    let needle = query
        .query
        .as_deref()
        .or(query.filter.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let field = match query.field.as_deref() {
        Some(value) => SearchField::parse(value)?,
        None => SearchField::Name,
    };
    let sources = query.sources.as_deref().map(split_csv);
    let kind = match query.mod_kind.as_deref() {
        Some(value) => KindFilter::parse(value)?,
        None => KindFilter::All,
    };
    let tags = query.tags.as_deref().map(split_csv).unwrap_or_default();
    let tag_mode = match query.tag_mode.as_deref() {
        Some(value) => TagMatchMode::parse(value)?,
        None => TagMatchMode::Any,
    };
    let sort = match query.sort.as_deref() {
        Some(value) => Some(SortKey::parse(value)?),
        None => None,
    };
    // 活动列表按激活顺序展示，忽略 sort / desc（S0006）。
    let active_only = list == Some("active");

    let params = ListQuery {
        needle,
        field,
        sources,
        kind,
        tags,
        tag_mode,
        include_no_tags: query.include_no_tags.unwrap_or(false),
        sort: if active_only { None } else { sort },
        desc: !active_only && query.desc.unwrap_or(false),
    };
    let dbs_dir = state.paths().dbs_dir().to_path_buf();
    let result = tokio::task::spawn_blocking(move || {
        mods_view::list(mods, &active_paths, &dbs_dir, &params, offset, limit)
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取模组列表失败：{error}")))?;
    Ok(Json(result))
}

fn split_csv(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// `GET /api/mods/{path_hash}`：前端 `ModDetail`。
pub async fn get_mod(
    State(state): State<AppState>,
    Path(path_hash): Path<String>,
) -> Result<Json<ModDetail>, ApiError> {
    let item = state
        .find_mod(&path_hash)
        .ok_or_else(|| ApiError::not_found(format!("没有 path_hash = {path_hash} 的模组")))?;
    let all = state.mods();
    let active = state.is_active(&item.path);
    let dbs_dir = state.paths().dbs_dir().to_path_buf();
    let detail =
        tokio::task::spawn_blocking(move || mods_view::detail(&item, &all, active, &dbs_dir))
            .await
            .map_err(|error| ApiError::internal(format!("读取模组详情失败：{error}")))?;
    Ok(Json(detail))
}

/// `PATCH /api/mods/{id}/aux` 请求体（白名单字段，均可选，ADR 0012 D6 / P0）。
#[derive(Debug, Default)]
struct AuxPatch {
    /// `None` = 未提供；`Some(None)` = 显式清空为 `null`；`Some(Some(hex))`。
    color: Option<Option<String>>,
    tags: Option<Vec<String>>,
    notes: Option<String>,
    ignore_warnings: Option<bool>,
}

impl AuxPatch {
    fn parse(value: &serde_json::Value) -> Result<Self, String> {
        let Some(map) = value.as_object() else {
            return Err("请求体必须是 JSON 对象".to_string());
        };
        let mut patch = Self::default();
        for (key, value) in map {
            match key.as_str() {
                "color" => {
                    if value.is_null() {
                        patch.color = Some(None);
                    } else {
                        let raw = value
                            .as_str()
                            .ok_or_else(|| "color 必须是 #rrggbb 字符串或 null".to_string())?;
                        if !valid_hex_color(raw) {
                            return Err(format!("color 只接受 #rrggbb 或 null，收到 {raw}"));
                        }
                        patch.color = Some(Some(raw.to_string()));
                    }
                }
                "tags" => {
                    let raw = value
                        .as_array()
                        .ok_or_else(|| "tags 必须是字符串数组".to_string())?;
                    let mut tags = Vec::with_capacity(raw.len());
                    for item in raw {
                        let text = item
                            .as_str()
                            .ok_or_else(|| "tags 必须是字符串数组".to_string())?;
                        let trimmed = text.trim();
                        if !trimmed.is_empty() && !tags.iter().any(|tag| tag == trimmed) {
                            tags.push(trimmed.to_string());
                        }
                    }
                    patch.tags = Some(tags);
                }
                "notes" => {
                    let raw = value
                        .as_str()
                        .ok_or_else(|| "notes 必须是字符串".to_string())?;
                    patch.notes = Some(raw.to_string());
                }
                "ignore_warnings" => {
                    let raw = value
                        .as_bool()
                        .ok_or_else(|| "ignore_warnings 必须是布尔值".to_string())?;
                    patch.ignore_warnings = Some(raw);
                }
                other => return Err(format!("未知的 aux 字段：{other}")),
            }
        }
        Ok(patch)
    }
}

fn valid_hex_color(raw: &str) -> bool {
    raw.len() == 7 && raw.starts_with('#') && raw[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// `PATCH /api/mods/{id}/aux`：编辑颜色 / 标签 / 备注 / 忽略警告（写入 `dbs/aux.db`）。
///
/// 未知 id `404`、非法值 / 未知字段 `400`、设置只读 `409`；成功返回更新后的 `ModDetail`。
pub async fn patch_mod_aux(
    State(state): State<AppState>,
    Path(path_hash): Path<String>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<ModDetail>, ApiError> {
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.clone().unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }
    let patch = AuxPatch::parse(&body).map_err(ApiError::invalid_request)?;
    let item = state
        .find_mod(&path_hash)
        .ok_or_else(|| ApiError::not_found(format!("没有 path_hash = {path_hash} 的模组")))?;
    let all = state.mods();
    let active = state.is_active(&item.path);
    let dbs_dir = state.paths().dbs_dir().to_path_buf();
    let detail = tokio::task::spawn_blocking(move || {
        let write_error = |error: rimsort_core::DbError| {
            tracing::warn!(%error, "写入 aux 元数据失败");
            ApiError::internal("写入 aux 元数据失败")
        };
        let store = AuxStore::open(dbs_dir.join("aux.db")).map_err(write_error)?;
        let mod_path = item.path.to_string_lossy().into_owned();
        if let Some(color) = &patch.color {
            store
                .set_color(&mod_path, color.as_deref())
                .map_err(write_error)?;
        }
        if let Some(tags) = &patch.tags {
            store.replace_tags(&mod_path, tags).map_err(write_error)?;
        }
        if let Some(notes) = &patch.notes {
            store.set_notes(&mod_path, notes).map_err(write_error)?;
        }
        if let Some(ignore) = patch.ignore_warnings {
            store
                .set_ignore_warnings(&mod_path, ignore)
                .map_err(write_error)?;
        }
        drop(store);
        Ok::<_, ApiError>(mods_view::detail(&item, &all, active, &dbs_dir))
    })
    .await
    .map_err(|error| ApiError::internal(format!("保存 aux 元数据失败：{error}")))??;
    Ok(Json(detail))
}

#[derive(Debug, Serialize)]
pub struct TaskRef {
    pub task_id: String,
}

/// `GET /api/check`：检查活动 + 未活动模组的依赖、不兼容、加载顺序、无效条目与重复 packageId。
///
/// 显式检查动作，不受 `check_dependencies_on_sort` 开关影响；只读、不修改任何状态。
/// 规则合并与环检测复用 `rimsort_core::check`，对外只回脱敏视图（不含真实路径）。
pub async fn check_mods(
    State(state): State<AppState>,
) -> Result<Json<crate::check_view::CheckReportView>, ApiError> {
    let mods = state.mods();
    let active_order = state.active_order();
    let summary = state.settings_summary();
    let sort_options = SortOptions {
        use_moddependencies_as_load_these_before: summary.use_moddependencies_as_loadTheseBefore,
        use_alternative_package_ids: summary.use_alternative_package_ids_as_satisfying_dependencies,
    };
    let dbs_dir = state.paths().dbs_dir().to_path_buf();
    let view = tokio::task::spawn_blocking(move || {
        let (community, user) = load_sort_rules(&dbs_dir).map_err(ApiError::internal)?;
        let report =
            rimsort_core::check::check(&mods, &active_order, sort_options, &community, &user);
        Ok::<_, ApiError>(crate::check_view::CheckReportView::from_report(
            &report,
            &mods,
            &active_order,
        ))
    })
    .await
    .map_err(|error| ApiError::internal(format!("检查模组失败：{error}")))??;
    Ok(Json(view))
}

/// `/api/sort`：起一个排序任务，立刻返回 `202 + task_id`（S0001 §4）。
///
/// 请求体忽略：排序算法取设置快照的 `sorting_algorithm`（`PATCH /api/settings` 可改）。
/// 排序是 CPU 活，扔进 blocking 池，不占 async worker（AGENTS.md §5.2）。
pub async fn start_sort(State(state): State<AppState>) -> (StatusCode, Json<TaskRef>) {
    let task = state.create_task("sort");
    let worker = state.clone();
    let task_id = task.id.clone();
    tokio::task::spawn_blocking(move || run_sort(worker, task_id));
    (StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id }))
}

fn run_sort(state: AppState, task_id: String) {
    // 任务在排队时就被取消：直接退出，不动状态。
    if state
        .update_task(&task_id, TaskStatus::Running, Some(0), "读取扫描结果")
        .is_none()
    {
        return;
    }

    let mods = state.mods();
    // 激活列表可以为空：用户「清除」或导入空列表后语义就是没有启用模组，
    // 不再回落为全部有效模组（否则清空后排序 / 保存会把全部模组写回）。
    let active = state.active_set();

    // 排序相关设置读快照（`PATCH /api/settings` 可改）：算法越界值回落 Topological。
    let summary = state.settings_summary();
    let algorithm = match summary.sorting_algorithm.as_str() {
        "Alphabetical" => SortAlgorithm::Alphabetical,
        _ => SortAlgorithm::Topological,
    };
    let sort_options = SortOptions {
        use_moddependencies_as_load_these_before: summary.use_moddependencies_as_loadTheseBefore,
        use_alternative_package_ids: summary.use_alternative_package_ids_as_satisfying_dependencies,
    };
    let check_dependencies = summary.check_dependencies_on_sort;
    // 外置规则每次排序现读：规则编辑器保存后下一次排序即生效（S0003 §2：About → Community → User）。
    let dbs_dir = state.paths().dbs_dir();
    let (community, user) = match load_sort_rules(&dbs_dir) {
        Ok(rules) => rules,
        Err(message) => {
            state.update_task(&task_id, TaskStatus::Failed, None, message);
            return;
        }
    };
    match Sorter::new(&mods, &active)
        .with_algorithm(algorithm)
        .with_options(sort_options)
        .with_community_rules(&community)
        .with_user_rules(&user)
        .sort()
    {
        Ok(result) => {
            // 取消是协作式的：落状态前再确认一次，取消之后迟到的结果直接丢弃。
            if !state.task_is_active(&task_id) {
                return;
            }
            let count = result.order.len();
            let detail =
                SortWarningsDetail::from_warnings(&result.warnings, &mods, check_dependencies);
            let warnings = detail.total;
            let detail_json = match serde_json::to_value(&detail) {
                Ok(value) => Some(value),
                Err(error) => {
                    tracing::warn!(%error, "排序警告视图序列化失败");
                    None
                }
            };
            state.set_active_order(result.order);
            state.update_task_with_detail(
                &task_id,
                TaskStatus::Succeeded,
                Some(100),
                format!("已排序 {count} 个模组（{warnings} 条警告）"),
                detail_json,
            );
            state.emit(ServerEvent::ModsChanged {
                lists: vec!["active".to_string()],
            });
        }
        Err(error) => {
            let message = error.to_string();
            state.emit(ServerEvent::Error {
                code: "sort_cycle",
                message: message.clone(),
            });
            state.update_task(&task_id, TaskStatus::Failed, None, message);
        }
    }
}

/// 排序层按 packageId 查的外置规则表。
type SortRuleMap = BTreeMap<PackageId, SortExternalRule>;

/// 读 `dbs/communityRules.json` 与 `dbs/userRules.json`，转成排序层的规则表。
///
/// 文件不存在视为空库（未配置规则是常态）；文件存在但读不出 / JSON 坏了返回错误，
/// 让排序任务失败并报出原因——静默忽略会让「规则编辑器改完没生效」无从排查。
fn load_sort_rules(dbs_dir: &std::path::Path) -> Result<(SortRuleMap, SortRuleMap), String> {
    fn load_one(path: &std::path::Path, label: &str) -> Result<SortRuleMap, String> {
        if !path.is_file() {
            return Ok(BTreeMap::new());
        }
        let document =
            load_external_rules(path).map_err(|error| format!("读取{label}失败：{error}"))?;
        let rules = document
            .rules
            .iter()
            .map(|(package_id, rule)| {
                let converted = SortExternalRule {
                    load_after: rule
                        .load_after
                        .keys()
                        .map(|id| PackageId::new(id.as_str()))
                        .collect(),
                    load_before: rule
                        .load_before
                        .keys()
                        .map(|id| PackageId::new(id.as_str()))
                        .collect(),
                    load_top: rule.load_top.value,
                    load_bottom: rule.load_bottom.value,
                    dependencies: Vec::new(),
                };
                (PackageId::new(package_id.as_str()), converted)
            })
            .collect();
        Ok(rules)
    }
    let community = load_one(&db_path(dbs_dir, DbKind::CommunityRules), "社区规则库")?;
    let user = load_one(&db_path(dbs_dir, DbKind::UserRules), "用户规则库")?;
    Ok((community, user))
}

/// `/api/sort/apply`：把当前激活顺序写回实例的 `ModsConfig.xml`（先备份、再原子写）。
///
/// 没有实例上下文时直接 `400`：写回目标不明，起任务只会让用户在任务列表里看一条失败。
pub async fn apply_sort(
    State(state): State<AppState>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    if state.instance().is_none() {
        return Err(ApiError::invalid_request(
            "没有激活实例：配置实例后排序结果才能写回 ModsConfig.xml",
        ));
    }
    let task = state.create_task("apply");
    let worker = state.clone();
    let task_id = task.id.clone();
    tokio::task::spawn_blocking(move || run_apply(worker, task_id));
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

fn run_apply(state: AppState, task_id: String) {
    if state
        .update_task(&task_id, TaskStatus::Running, Some(0), "读取激活列表")
        .is_none()
    {
        return;
    }

    let Some(instance) = state.instance() else {
        state.update_task(&task_id, TaskStatus::Failed, None, "没有激活实例");
        return;
    };

    let mods = state.mods();
    // 激活列表为空就是「没有启用模组」，不回落为全部有效模组。
    let order = state.active_order();

    let by_path: HashMap<&std::path::Path, &str> = mods
        .iter()
        .filter_map(|item| {
            item.package_id()
                .map(|id| (item.path.as_path(), id.as_str()))
        })
        .collect();
    let entries: Vec<&str> = order
        .iter()
        .filter_map(|path| by_path.get(path.as_path()).copied())
        .collect();
    let skipped = order.len().saturating_sub(entries.len());

    if entries.is_empty() {
        state.update_task(
            &task_id,
            TaskStatus::Failed,
            None,
            "激活列表里没有可写回的 packageId",
        );
        return;
    }

    let mut config = match ModsConfig::from_file(&instance.mods_config) {
        Ok(config) => config,
        Err(error) => {
            state.update_task(
                &task_id,
                TaskStatus::Failed,
                None,
                format!("读取 {} 失败：{error}", instance.mods_config.display()),
            );
            return;
        }
    };
    config.set_active_mods(&entries);

    if !state.task_is_active(&task_id) {
        return;
    }

    let backup_dir = state.paths().backups_dir().join("mods_config");
    if let Err(error) = std::fs::create_dir_all(&backup_dir) {
        state.update_task(
            &task_id,
            TaskStatus::Failed,
            None,
            format!("创建备份目录 {} 失败：{error}", backup_dir.display()),
        );
        return;
    }

    match config.write_to_with_backup(&instance.mods_config, &backup_dir) {
        Ok(()) => {
            if !state.task_is_active(&task_id) {
                return;
            }
            let max_backups = state.settings_summary().max_backups;
            if let Err(error) = rimsort_core::backups::prune_files(&backup_dir, max_backups) {
                tracing::warn!(%error, "清理旧 ModsConfig 备份失败");
            }
            let written = entries.len();
            state.update_task(
                &task_id,
                TaskStatus::Succeeded,
                Some(100),
                format!("已写回 {written} 个模组（跳过 {skipped} 个无 packageId）"),
            );
            state.emit(ServerEvent::ModsChanged {
                lists: vec!["active".to_string()],
            });
        }
        Err(error) => {
            state.update_task(
                &task_id,
                TaskStatus::Failed,
                None,
                format!("写回 {} 失败：{error}", instance.mods_config.display()),
            );
        }
    }
}

/// `/api/tasks`：任务列表，最新在前。
#[derive(Debug, Serialize)]
pub struct TaskList {
    pub items: Vec<Task>,
}

pub async fn list_tasks(State(state): State<AppState>) -> Json<TaskList> {
    Json(TaskList {
        items: state.tasks(),
    })
}

/// `/api/tasks/{id}/cancel`：取消任务；未知 id 是 404，已结束的任务原样返回（幂等）。
pub async fn cancel_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Task>, ApiError> {
    state
        .cancel_task(&id)
        .map(Json)
        .ok_or_else(|| ApiError::not_found(format!("没有 task_id = {id} 的任务")))
}

/// `/api/events`：SSE 事件流（任务进度、列表变化、领域错误）。
///
/// 订阅落后时跳过事件并告警，不中断连接：客户端重连后以 `GET /api/tasks` 对齐真值。
pub async fn events(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let receiver = state.subscribe();
    let shutdown = state.subscribe_shutdown();
    let stream = stream::unfold(
        (receiver, shutdown),
        |(mut receiver, mut shutdown)| async move {
            loop {
                let result = tokio::select! {
                    // 关停时结束 SSE：hyper 的优雅关闭会等活跃响应体写完，无限流会让关窗一直卡住。
                    _ = shutdown.wait_for(|stopping| *stopping) => return None,
                    result = receiver.recv() => result,
                };
                match result {
                    Ok(event) => match Event::default().event(event.name()).json_data(&event) {
                        Ok(payload) => return Some((Ok(payload), (receiver, shutdown))),
                        Err(error) => {
                            tracing::warn!(%error, "SSE 事件序列化失败，跳过");
                            continue;
                        }
                    },
                    Err(RecvError::Lagged(skipped)) => {
                        tracing::warn!(skipped, "SSE 订阅落后，跳过事件");
                        continue;
                    }
                    Err(RecvError::Closed) => return None,
                }
            }
        },
    );
    Sse::new(stream).keep_alive(KeepAlive::default())
}

// ---- 元数据库（ADR 0004 的数据、ADR 0001 P3 的 server 接线）----

/// 一个库的状态。`exists = false` 时其余字段是零值；解析失败时 `error` 带原因，
/// 不影响其他库——坏一份不该让设置页整页报错。
#[derive(Debug, Serialize)]
pub struct DbStatus {
    pub key: &'static str,
    pub label: &'static str,
    pub version: i64,
    pub entries: usize,
    /// unix 秒；文件不存在或取不到修改时间为 `null`。
    pub updated_at: Option<u64>,
    pub exists: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DbList {
    pub items: Vec<DbStatus>,
}

/// `/api/dbs`：`dbs/` 下五个元数据库的状态（只读，不联网）。
///
/// 读取整份文件才能拿到条目数与版本号，所以扔进 blocking 池；
/// steam / community / user 报版本号，`use_this_instead` 与 `rimworld_versions` 只报条目数。
pub async fn list_dbs(State(state): State<AppState>) -> Result<Json<DbList>, ApiError> {
    let dbs_dir = state.paths().dbs_dir().to_path_buf();
    let items = tokio::task::spawn_blocking(move || collect_db_statuses(&dbs_dir))
        .await
        .map_err(|error| ApiError::internal(format!("读取元数据库状态失败：{error}")))?;
    Ok(Json(DbList { items }))
}

fn collect_db_statuses(dbs_dir: &std::path::Path) -> Vec<DbStatus> {
    vec![
        steam_db_status(dbs_dir),
        rules_db_status(
            dbs_dir,
            rimsort_core::db::DbKind::CommunityRules,
            "community_rules",
            "社区规则",
        ),
        rules_db_status(
            dbs_dir,
            rimsort_core::db::DbKind::UserRules,
            "user_rules",
            "用户规则",
        ),
        replacements_db_status(dbs_dir),
        rimworld_versions_db_status(dbs_dir),
    ]
}

/// `UseThisInstead/replacements.json.gz`：没有版本号，只报条目数与修改时间。
fn replacements_db_status(dbs_dir: &std::path::Path) -> DbStatus {
    let path = rimsort_core::db::replacements_path(dbs_dir);
    let mut status = base_db_status("use_this_instead", "Use This Instead", &path);
    if status.exists {
        match rimsort_core::db::load_replacements(&path) {
            Ok(replacements) => status.entries = replacements.len(),
            Err(error) => status.error = Some(error.to_string()),
        }
    }
    status
}

/// `rimworld-versions/rimworld_versions.json`：结构由上游维护，只按顶层对象 / 数组计条目。
fn rimworld_versions_db_status(dbs_dir: &std::path::Path) -> DbStatus {
    let path = dbs_dir
        .join("rimworld-versions")
        .join("rimworld_versions.json");
    let mut status = base_db_status("rimworld_versions", "版本兼容库", &path);
    if status.exists {
        match rimsort_core::db::read_json_value(&path) {
            Ok(value) => {
                status.entries = match value {
                    serde_json::Value::Object(map) => map.len(),
                    serde_json::Value::Array(items) => items.len(),
                    _ => 0,
                };
            }
            Err(error) => status.error = Some(error.to_string()),
        }
    }
    status
}

fn steam_db_status(dbs_dir: &std::path::Path) -> DbStatus {
    let path = rimsort_core::db::db_path(dbs_dir, rimsort_core::db::DbKind::Steam);
    let mut status = base_db_status("steam", "Steam 元数据", &path);
    if status.exists {
        match rimsort_core::db::load_steam_db(&path) {
            Ok(db) => {
                status.version = db.version;
                status.entries = db.database.len();
            }
            Err(error) => status.error = Some(error.to_string()),
        }
    }
    status
}

fn rules_db_status(
    dbs_dir: &std::path::Path,
    kind: rimsort_core::db::DbKind,
    key: &'static str,
    label: &'static str,
) -> DbStatus {
    let path = rimsort_core::db::db_path(dbs_dir, kind);
    let mut status = base_db_status(key, label, &path);
    if status.exists {
        match rimsort_core::db::load_external_rules(&path) {
            Ok(rules) => {
                status.version = rules.timestamp;
                status.entries = rules.rules.len();
            }
            Err(error) => status.error = Some(error.to_string()),
        }
    }
    status
}

fn base_db_status(key: &'static str, label: &'static str, path: &std::path::Path) -> DbStatus {
    DbStatus {
        key,
        label,
        version: 0,
        entries: 0,
        updated_at: modified_secs(path),
        exists: path.exists(),
        error: None,
    }
}

fn modified_secs(path: &std::path::Path) -> Option<u64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    modified
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_secs())
}

/// 只读体检结果，字段与 `rimsort db verify` 的打印同源（ADR 0004 D9）。
#[derive(Debug, Serialize)]
pub struct DbVerifyView {
    pub entries: usize,
    pub duplicate_keys: Vec<String>,
    pub unknown_fields: Vec<String>,
    pub empty_package_id: usize,
    pub invalid_url: usize,
    pub has_issues: bool,
}

#[derive(Debug, Serialize)]
pub struct DbVerifyResult {
    pub key: &'static str,
    pub label: &'static str,
    pub exists: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<DbVerifyView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `/api/dbs/{key}/verify`：只读体检，发现问题不修（修不修是用户的事）。
///
/// `key` 同时收领域口径（`steam` / `community` / `user`）与界面口径
/// （`steam` / `community_rules` / `user_rules`），省掉前端再做一次映射。
pub async fn verify_db(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<DbVerifyResult>, ApiError> {
    let kind = parse_db_key(&key).ok_or_else(|| {
        ApiError::invalid_request(format!(
            "未知的库：{key}，可用 steam / community / user（或 community_rules / user_rules）"
        ))
    })?;
    let (db_key, label) = db_key_label(kind);
    let dbs_dir = state.paths().dbs_dir().to_path_buf();
    let result = tokio::task::spawn_blocking(move || verify_one_db(&dbs_dir, kind, db_key, label))
        .await
        .map_err(|error| ApiError::internal(format!("校验元数据库失败：{error}")))?;
    Ok(Json(result))
}

fn parse_db_key(value: &str) -> Option<rimsort_core::db::DbKind> {
    match value {
        "community_rules" => Some(rimsort_core::db::DbKind::CommunityRules),
        "user_rules" => Some(rimsort_core::db::DbKind::UserRules),
        other => rimsort_core::db::DbKind::parse(other),
    }
}

fn db_key_label(kind: rimsort_core::db::DbKind) -> (&'static str, &'static str) {
    match kind {
        rimsort_core::db::DbKind::Steam => ("steam", "Steam 元数据"),
        rimsort_core::db::DbKind::CommunityRules => ("community_rules", "社区规则"),
        rimsort_core::db::DbKind::UserRules => ("user_rules", "用户规则"),
    }
}

fn verify_one_db(
    dbs_dir: &std::path::Path,
    kind: rimsort_core::db::DbKind,
    key: &'static str,
    label: &'static str,
) -> DbVerifyResult {
    let path = rimsort_core::db::db_path(dbs_dir, kind);
    if !path.exists() {
        return DbVerifyResult {
            key,
            label,
            exists: false,
            report: None,
            error: None,
        };
    }
    match rimsort_core::db::verify(kind, &path) {
        Ok(report) => {
            let has_issues = report.has_issues();
            DbVerifyResult {
                key,
                label,
                exists: true,
                report: Some(DbVerifyView {
                    entries: report.entries,
                    duplicate_keys: report.duplicate_keys,
                    unknown_fields: report.unknown_fields,
                    empty_package_id: report.empty_package_id,
                    invalid_url: report.invalid_url,
                    has_issues,
                }),
                error: None,
            }
        }
        Err(error) => DbVerifyResult {
            key,
            label,
            exists: true,
            report: None,
            error: Some(error.to_string()),
        },
    }
}

// ---- 社区 / 用户规则库（ADR 0004 的数据、ADR 0001 P3 的 server 接线）----

/// `source` 只接受 `community` / `user`（与前端 `RulesSource` 一致）。
fn rules_kind(source: &str) -> Option<DbKind> {
    match source {
        "community" => Some(DbKind::CommunityRules),
        "user" => Some(DbKind::UserRules),
        _ => None,
    }
}

fn unknown_rules_source(source: &str) -> ApiError {
    ApiError::invalid_request(format!("未知的规则库：{source}，可用 community / user"))
}

/// `GET /api/rules/{source}` → `RulesDocument`（`{ timestamp, rules }`）。
///
/// 文件不存在时返回空文档（`timestamp = 0`）：用户还没建自己的规则库是常态，
/// 404 只会逼界面多写一条分支。
pub async fn get_rules(
    State(state): State<AppState>,
    Path(source): Path<String>,
) -> Result<Json<ExternalRules>, ApiError> {
    let kind = rules_kind(&source).ok_or_else(|| unknown_rules_source(&source))?;
    let path = db_path(&state.paths().dbs_dir(), kind);
    if !path.exists() {
        return Ok(Json(ExternalRules::default()));
    }
    let rules = tokio::task::spawn_blocking(move || load_external_rules(&path))
        .await
        .map_err(|error| ApiError::internal(format!("读取规则库失败：{error}")))?
        .map_err(|error| ApiError::internal(format!("解析规则库失败：{error}")))?;
    Ok(Json(rules))
}

/// `PUT /api/rules/{source}`：整份写回，server 负责备份、`timestamp` 与原子写（H9）。
pub async fn put_rules(
    State(state): State<AppState>,
    Path(source): Path<String>,
    Json(mut rules): Json<ExternalRules>,
) -> Result<Json<ExternalRules>, ApiError> {
    let kind = rules_kind(&source).ok_or_else(|| unknown_rules_source(&source))?;
    let path = db_path(&state.paths().dbs_dir(), kind);
    let backup_dir = state.paths().backups_dir().join("rules");
    // 写回一律以服务端时间为准：客户端时钟不可信，也不该由它决定库的版本号。
    rules.timestamp = crate::task::now_secs() as i64;
    let saved = rules.clone();

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        std::fs::create_dir_all(&backup_dir)
            .map_err(|error| format!("创建备份目录失败：{error}"))?;
        if path.is_file() {
            let original =
                std::fs::read(&path).map_err(|error| format!("读取原规则库失败：{error}"))?;
            let backup = backup_dir.join(rules_backup_name(&path));
            std::fs::write(&backup, original).map_err(|error| format!("写备份失败：{error}"))?;
        }
        save_external_rules(&path, &saved).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| ApiError::internal(format!("保存规则库失败：{error}")))?
    .map_err(|error| ApiError::internal(format!("保存规则库失败：{error}")))?;

    state.emit(ServerEvent::DbsChanged);
    Ok(Json(rules))
}

/// 备份名带纳秒后缀：同一秒内连按两次保存也不会互相覆盖。
fn rules_backup_name(path: &std::path::Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("rules");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    format!("{stem}-{nanos}.json")
}

// ---- 数据库更新（ADR 0001 P3 / ADR 0004 的数据面）----

#[derive(Debug, Deserialize)]
pub struct DbUpdateBody {
    /// `steam` / `community_rules`。
    pub key: String,
}

/// 数据库更新的取数方式。
enum DbSource {
    /// 设置里的本地 JSON。
    Local(std::path::PathBuf),
    /// Steam 公开详情端点：只刷新已知 pfid（现有库 + 已装模组），不做全量发现。
    SteamOnline,
    /// Steam 全量发现（`QueryFiles` + `GetDetails`）：配置了 `steam_apikey` 时走这里。
    SteamFull(SteamFullOptions),
}

/// 全量发现的参数（来自 `settings.json`；不实现 `Debug`，避免 key 进日志，H12）。
struct SteamFullOptions {
    api_key: String,
    expiry_secs: i64,
    include_dlc_deps: bool,
}

/// 决定这次更新从哪取数。
///
/// `steam` 看 `external_steam_metadata_source`：`Configured Path` 读本地文件；
/// 其余值配置了 `steam_apikey` 走全量发现（`QueryFiles`），没有 key 时降级为公开端点
/// 刷新已知 pfid。`community_rules` 目前只支持本地文件。
fn resolve_db_source(paths: &Paths, key: &str) -> Result<DbSource, String> {
    let loaded = SettingsStore::new(paths.clone())
        .load()
        .map_err(|error| format!("读取设置失败：{error}"))?;
    let settings = loaded.settings;
    match key {
        "community_rules" => Ok(DbSource::Local(local_metadata_file(
            &settings.external_community_rules_file_path,
            "社区规则",
        )?)),
        "steam" => {
            if settings.external_steam_metadata_source.trim() == "Configured Path" {
                return Ok(DbSource::Local(local_metadata_file(
                    &settings.external_steam_metadata_file_path,
                    "Steam 元数据",
                )?));
            }
            let api_key = settings.steam_apikey.trim();
            if api_key.is_empty() {
                Ok(DbSource::SteamOnline)
            } else {
                ApiKey::parse(api_key)
                    .map_err(|error| format!("{error}（设置项 steam_apikey）"))?;
                Ok(DbSource::SteamFull(SteamFullOptions {
                    api_key: api_key.to_string(),
                    expiry_secs: settings.database_expiry,
                    include_dlc_deps: settings.build_steam_database_dlc_data,
                }))
            }
        }
        _ => Err(format!("未知的数据库：{key}")),
    }
}

fn local_metadata_file(raw: &str, label: &str) -> Result<std::path::PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "设置里没有配置{label}文件（external_*_file_path 为空）"
        ));
    }
    let path = std::path::PathBuf::from(trimmed);
    if !path.is_file() {
        return Err(format!("{label}文件不存在：{}", path.display()));
    }
    Ok(path)
}

/// `POST /api/dbs/update`：按设置里的来源更新 `steam` / `community_rules`。
///
/// 配置问题在起任务前就 `400`；真正读写库放进任务，进度和结果走 `/api/tasks` 与 SSE。
/// `steam` 且配置了 `steam_apikey` 时走 `QueryFiles` 全量发现；没有 key 时降级为公开端点
/// 刷新已知 pfid。
pub async fn update_db(
    State(state): State<AppState>,
    Json(body): Json<DbUpdateBody>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let key = body.key.trim().to_string();
    if !matches!(key.as_str(), "steam" | "community_rules") {
        return Err(ApiError::invalid_request(format!(
            "暂不支持更新 {key}：当前只接 steam / community_rules"
        )));
    }

    let paths = state.paths().clone();
    let source_key = key.clone();
    let source = tokio::task::spawn_blocking(move || resolve_db_source(&paths, &source_key))
        .await
        .map_err(|error| ApiError::internal(format!("读取设置失败：{error}")))?
        .map_err(ApiError::invalid_request)?;

    match source {
        DbSource::Local(path) => {
            let task = state.create_task("db");
            let worker = state.clone();
            let task_id = task.id.clone();
            tokio::task::spawn_blocking(move || run_db_update(worker, task_id, key, path));
            Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
        }
        DbSource::SteamOnline => {
            let mods = state.mods();
            let paths = state.paths().clone();
            let pfids = tokio::task::spawn_blocking(move || known_steam_pfids(&paths, &mods))
                .await
                .map_err(|error| ApiError::internal(format!("读取 Steam 库失败：{error}")))?
                .map_err(ApiError::internal)?;
            if pfids.is_empty() {
                return Err(ApiError::invalid_request(
                    "没有可更新的 Workshop 条目：先装模组或导入 steamDB.json，或把来源改成 Configured Path",
                ));
            }

            let task = state.create_task("db");
            let worker = state.clone();
            let task_id = task.id.clone();
            tokio::spawn(async move {
                run_steam_online_update(worker, task_id, pfids).await;
            });
            Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
        }
        DbSource::SteamFull(options) => {
            let task = state.create_task("db");
            let worker = state.clone();
            let task_id = task.id.clone();
            tokio::spawn(async move {
                run_steam_full_update(worker, task_id, options).await;
            });
            Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
        }
    }
}

/// 现有 steamDB 的 key + 已扫描模组的 `published_file_id`，去重排序。
fn known_steam_pfids(paths: &Paths, mods: &[ListedMod]) -> Result<Vec<String>, String> {
    let mut ids = std::collections::BTreeSet::new();
    for item in mods {
        if let Some(pfid) = item.published_file_id.as_deref()
            && !pfid.is_empty()
            && pfid.bytes().all(|byte| byte.is_ascii_digit())
        {
            ids.insert(pfid.to_string());
        }
    }

    let target = db_path(&paths.dbs_dir(), DbKind::Steam);
    if target.is_file() {
        rimsort_core::db::for_each_steam_entry(&target, |pfid, _| {
            ids.insert(pfid.to_string());
            Ok(())
        })
        .map_err(|error| format!("读取 Steam 库失败：{error}"))?;
    }
    Ok(ids.into_iter().collect())
}

fn run_db_update(state: AppState, task_id: String, key: String, source: std::path::PathBuf) {
    if state
        .update_task(&task_id, TaskStatus::Running, Some(0), "读取本地元数据")
        .is_none()
    {
        return;
    }

    let dbs_dir = state.paths().dbs_dir();
    let backup_dir = state.paths().backups_dir().join("db");
    let outcome = match key.as_str() {
        "steam" => {
            let target = db_path(&dbs_dir, DbKind::Steam);
            load_steam_db(&source)
                .map_err(|error| format!("解析 Steam 元数据失败：{error}"))
                .and_then(|patch| {
                    backup_db(&target, &backup_dir)?;
                    let merged = update_steam_db(&target, &patch, &MergeOptions::default())
                        .map_err(|error| format!("写入 Steam 库失败：{error}"))?;
                    Ok(format!(
                        "Steam 库已更新：{} 条（新增 {}，更新 {}）",
                        merged.entries, merged.added, merged.updated
                    ))
                })
        }
        "community_rules" => {
            let target = db_path(&dbs_dir, DbKind::CommunityRules);
            load_external_rules(&source)
                .map_err(|error| format!("解析社区规则失败：{error}"))
                .and_then(|mut rules| {
                    // 与 PUT /api/rules 同口径：版本号由服务端盖。
                    rules.timestamp = crate::task::now_secs() as i64;
                    backup_db(&target, &backup_dir)?;
                    save_external_rules(&target, &rules)
                        .map_err(|error| format!("写入社区规则失败：{error}"))?;
                    Ok(format!("社区规则已更新：{} 条", rules.len()))
                })
        }
        _ => Err(format!("未知的数据库：{key}")),
    };

    finish_db_update(&state, &task_id, outcome);
}

/// 公开端点刷新：拉详情 → 转成只含 `steamName / url / tags / dependencies / unpublished`
/// 的补丁 → 与本地库流式合并（Python `_process_mod_details` 的同口径）。
async fn run_steam_online_update(state: AppState, task_id: String, pfids: Vec<String>) {
    if state
        .update_task(
            &task_id,
            TaskStatus::Running,
            Some(5),
            format!("从 Steam 拉取 {} 个条目", pfids.len()),
        )
        .is_none()
    {
        return;
    }

    let api = match rimsort_integrations::steam::public_api::SteamPublicApi::new(
        state.steam_base(),
        rimsort_integrations::http::HttpClientConfig::default(),
        rimsort_integrations::CancelToken::new(),
    ) {
        Ok(api) => api,
        Err(error) => {
            finish_db_update(
                &state,
                &task_id,
                Err(format!("初始化 Steam 客户端失败：{error}")),
            );
            return;
        }
    };

    let details = match api.get_details(&pfids).await {
        Ok(details) => details,
        Err(error) => {
            finish_db_update(
                &state,
                &task_id,
                Err(format!("拉取 Steam 详情失败：{error}")),
            );
            return;
        }
    };

    state.update_task(&task_id, TaskStatus::Running, Some(60), "合并 Steam 库");
    let patch = steam_db_patch(&details, crate::task::now_secs() as i64 + 86_400);
    let fetched = details.len();
    let dbs_dir = state.paths().dbs_dir();
    let backup_dir = state.paths().backups_dir().join("db");

    let outcome = tokio::task::spawn_blocking(move || {
        let target = db_path(&dbs_dir, DbKind::Steam);
        backup_db(&target, &backup_dir)?;
        let merged = update_steam_db(&target, &patch, &MergeOptions::default())
            .map_err(|error| format!("写入 Steam 库失败：{error}"))?;
        Ok(format!(
            "Steam 库已刷新 {fetched} 条（新增 {}，更新 {}）",
            merged.added, merged.updated
        ))
    })
    .await;

    let result = match outcome {
        Ok(result) => result,
        Err(error) => Err(format!("写入 Steam 库失败：{error}")),
    };
    finish_db_update(&state, &task_id, result);
}

/// 全量发现更新：`QueryFiles` 分页发现 → `GetDetails` 分批 → 缺失子项补拉 →
/// 可选 DLC 依赖 → 与本地库流式合并（保留 `packageId` 等本地字段）。
///
/// 失败时不动磁盘上的旧库（ADR 0005：全量库构建中止并保留已有库）；任务被取消时
/// 进度回调会置取消令牌，网络请求协作式退出，终态不会再被覆盖。
async fn run_steam_full_update(state: AppState, task_id: String, options: SteamFullOptions) {
    if state
        .update_task(&task_id, TaskStatus::Running, Some(1), "连接 Steam WebAPI")
        .is_none()
    {
        return;
    }

    let cancel = CancelToken::new();
    let mut config = SteamBuildConfig::new(options.api_key);
    config.base_url = state.steam_base();
    config.expiry_secs = options.expiry_secs;
    config.include_dlc_deps = options.include_dlc_deps;

    let progress_state = state.clone();
    let progress_task = task_id.clone();
    let progress_cancel = cancel.clone();
    let built = build_steam_db_with_cancel(config, cancel, move |progress| {
        if !progress_state.task_is_active(&progress_task) {
            progress_cancel.cancel();
            return;
        }
        progress_state.update_task(
            &progress_task,
            TaskStatus::Running,
            Some(progress.percent),
            progress.message,
        );
    })
    .await;

    let report = match built {
        Ok(report) => report,
        Err(message) => {
            finish_db_update(
                &state,
                &task_id,
                Err(format!("构建 Steam 库失败：{message}")),
            );
            return;
        }
    };
    if !state.task_is_active(&task_id) {
        return;
    }
    if state
        .update_task(&task_id, TaskStatus::Running, Some(95), "合并写入 Steam 库")
        .is_none()
    {
        return;
    }

    let dbs_dir = state.paths().dbs_dir();
    let backup_dir = state.paths().backups_dir().join("db");
    let outcome = tokio::task::spawn_blocking(move || {
        let target = db_path(&dbs_dir, DbKind::Steam);
        backup_db(&target, &backup_dir)?;
        let merged = update_steam_db(&target, &report.db, &MergeOptions::default())
            .map_err(|error| format!("写入 Steam 库失败：{error}"))?;
        let mut message = format!(
            "Steam 库已全量更新：发现 {} 条，选取 {} 条，详情 {} 条，写入 {} 条（新增 {}，更新 {}）",
            report.discovered,
            report.selected,
            report.detail_count,
            merged.entries,
            merged.added,
            merged.updated
        );
        for warning in &report.warnings {
            message.push('；');
            message.push_str(warning);
        }
        Ok(message)
    })
    .await;

    let result = match outcome {
        Ok(result) => result,
        Err(error) => Err(format!("写入 Steam 库失败：{error}")),
    };
    finish_db_update(&state, &task_id, result);
}

/// 把公开详情转成 `steamDB.json` 的补丁。
///
/// 只写远端能提供的字段：`packageId` 来自本地 About.xml，已有条目在合并时保留；
/// 新增条目暂时没有 `packageId`（与 Python 的更新流程一致，等扫描回填）。
fn steam_db_patch(
    details: &[rimsort_integrations::steam::webapi::PublishedFileDetails],
    version: i64,
) -> SteamDb {
    let workshop: Vec<WorkshopDetail> = details.iter().map(workshop_detail).collect();
    let mut db = SteamDb {
        version,
        ..SteamDb::default()
    };
    apply_workshop_details(&mut db, &workshop);
    // 同一批里父条目可能排在子条目之前：重放一次，把依赖名补成子条目的标题。
    apply_workshop_details(&mut db, &workshop);
    db
}

fn finish_db_update(state: &AppState, task_id: &str, outcome: Result<String, String>) {
    match outcome {
        Ok(message) => {
            state.update_task(task_id, TaskStatus::Succeeded, Some(100), &message);
            state.emit(ServerEvent::DbsChanged);
        }
        Err(message) => {
            state.update_task(task_id, TaskStatus::Failed, None, &message);
        }
    }
}

/// 覆盖前先整份备份，命名与规则库一致（纳秒后缀防同秒覆盖）。
fn backup_db(path: &std::path::Path, dir: &std::path::Path) -> Result<(), String> {
    if !path.is_file() {
        return Ok(());
    }
    std::fs::create_dir_all(dir).map_err(|error| format!("创建备份目录失败：{error}"))?;
    let bytes = std::fs::read(path).map_err(|error| format!("读取原库失败：{error}"))?;
    let backup = dir.join(rules_backup_name(path));
    std::fs::write(&backup, bytes).map_err(|error| format!("写备份失败：{error}"))
}

// ---- Player.log 分析（ADR 0001 P3）----

#[derive(Debug, Deserialize)]
pub struct PlayerLogQuery {
    /// 只取最后多少行，收敛到 100–20000（默认 5000）。
    pub tail: Option<usize>,
}

/// `GET /api/logs/player?tail=5000`：读日志尾部、按行分类、抹掉绝对路径。
///
/// 找不到日志不是错误：返回 `available = false`，界面显示「没有日志」即可。
pub async fn player_log(
    State(state): State<AppState>,
    Query(query): Query<PlayerLogQuery>,
) -> Result<Json<rimsort_core::PlayerLogReport>, ApiError> {
    let tail = query.tail.unwrap_or(5000).clamp(100, 20_000);
    let Some(path) = state.player_log() else {
        return Ok(Json(rimsort_core::PlayerLogReport::missing(
            std::path::Path::new("Player.log"),
        )));
    };
    let report = tokio::task::spawn_blocking(move || rimsort_core::analyze_player_log(&path, tail))
        .await
        .map_err(|error| ApiError::internal(format!("读取 Player.log 失败：{error}")))?
        .map_err(|error| ApiError::internal(format!("读取 Player.log 失败：{error}")))?;
    Ok(Json(report))
}
