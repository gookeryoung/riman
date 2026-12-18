//! HTTP 处理器：只做协议与装配，不写领域规则（H5）。

use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::sync::{Mutex, OnceLock};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::stream::{self, Stream};
use riman_core::db::{
    DbKind, ExternalRules, MergeOptions, SteamDb, WorkshopDetail, apply_workshop_details, db_path,
    load_external_rules, load_steam_db, save_external_rules, update_steam_db,
};
use riman_core::sort::{ExternalRule as SortExternalRule, SortAlgorithm, SortOptions, Sorter};
use riman_core::{AuxStore, ListedMod, ModsConfig, PackageId, Paths, SettingsStore};
use riman_integrations::CancelToken;
use riman_integrations::steam::ApiKey;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;

use crate::db_build::{SteamBuildConfig, build_steam_db_with_cancel, workshop_detail};
use crate::error::ApiError;
use crate::event::ServerEvent;
use crate::instance_paths::{DetectedSuggestions, InstancePaths, InstancePathsPatch};
use crate::mods_view::{
    self, GroupFilter, KindFilter, ListQuery, ModDetail, ModListResponse, SearchField, SortKey,
    TagMatchMode, ToddsFilter,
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
    Json(state.settings_health())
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
            path_hash: riman_core::hash::path_hash(&instance.config_folder),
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
    let backup_dir = state.paths().backups_dir().join("db");
    let dbs = tokio::task::spawn_blocking(move || collect_db_statuses(&dbs_dir, &backup_dir))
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
    let external_changed = !patch.external.is_empty();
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
    let rescanned = if let Some(boot) = rescanned {
        if let Some(instance) = boot.instance {
            state.set_instance(instance);
        }
        state.replace_mods_keep_active(boot.mods);
        true
    } else {
        false
    };
    if rescanned || external_changed {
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
    crate::bisect::ensure_not_active(&state)?;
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
    crate::bisect::ensure_not_active(&state)?;
    let busy = state.tasks().iter().any(|task| {
        matches!(task.kind.as_str(), "sort" | "apply" | "instance") && !task.status.is_terminal()
    });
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
    crate::bisect::ensure_not_active(&state)?;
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
    /// `all` / `converted` / `unconverted`（ADR 0025 P1）。
    pub todds: Option<String>,
    /// `ungrouped` 或正整数分组 id；缺省 / 空 = 不过滤（ADR 0031 D6）。
    pub group: Option<String>,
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
    let todds = match query.todds.as_deref() {
        Some(value) => ToddsFilter::parse(value)?,
        None => ToddsFilter::All,
    };
    let group = match query.group.as_deref() {
        Some(value) => GroupFilter::parse(value)?,
        None => GroupFilter::All,
    };
    let sort = match query.sort.as_deref() {
        Some(value) => Some(SortKey::parse(value)?),
        None => None,
    };
    // 活动列表按激活顺序展示，忽略 sort / desc（S0006）。
    let active_only = list == Some("active");
    let summary = state.settings_summary();
    let include_notes_in_name = summary.include_mod_notes_in_mod_name_filter;
    let translation_locale = summary.locale;
    let saves_dir = (active_only && summary.show_save_comparison_indicators)
        .then(|| {
            state
                .instance()
                .and_then(|instance| instance.config_folder.parent().map(|p| p.join("Saves")))
        })
        .flatten();

    let params = ListQuery {
        needle,
        field,
        sources,
        kind,
        tags,
        tag_mode,
        include_no_tags: query.include_no_tags.unwrap_or(false),
        todds,
        include_notes_in_name,
        group,
        sort: if active_only { None } else { sort },
        desc: !active_only && query.desc.unwrap_or(false),
    };
    let dbs_dir = state.paths().dbs_dir().to_path_buf();
    let hint_options = hint_options_for(&state);
    let todds_converted = state.todds_converted_state();
    let result = tokio::task::spawn_blocking(move || {
        let save_comparison = saves_dir
            .as_deref()
            .map(|dir| crate::mods_compare::latest_save_comparison(dir, &mods));
        let context = mods_view::ListContext {
            dbs_dir: &dbs_dir,
            hint_options: &hint_options,
            todds_converted: &todds_converted,
            translation_locale,
        };
        let mut response = mods_view::list(mods, &active_paths, &context, &params, offset, limit);
        response.save_comparison = save_comparison;
        response
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取模组列表失败：{error}")))?;
    Ok(Json(result))
}

/// 列表 / 详情共享的辅助库提示选项：当前实例的 ModsConfig 与两个库的来源开关。
fn hint_options_for(state: &AppState) -> mods_view::HintOptions {
    let summary = state.settings_summary();
    let instance = state.instance();
    mods_view::HintOptions {
        mods_config_path: instance
            .as_ref()
            .map(|instance| instance.mods_config.clone()),
        version_txt_path: instance
            .as_ref()
            .and_then(|instance| instance.game_folder.as_ref())
            .map(|game_folder| game_folder.join("Version.txt")),
        no_version_warning_enabled: !riman_core::db::source::is_disabled_source(
            &summary.external_no_version_warning_metadata_source,
        ),
        use_this_instead_enabled: !riman_core::db::source::is_disabled_source(
            &summary.external_use_this_instead_metadata_source,
        ),
    }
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
    let hint_options = hint_options_for(&state);
    let todds_converted = state.todds_converted_entry(&item);
    let translation_locale = state.settings_summary().locale;
    let detail = tokio::task::spawn_blocking(move || {
        mods_view::detail(
            &item,
            &all,
            active,
            &dbs_dir,
            &hint_options,
            todds_converted,
            translation_locale,
        )
    })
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
    let hint_options = hint_options_for(&state);
    let todds_converted = state.todds_converted_entry(&item);
    let translation_locale = state.settings_summary().locale;
    let detail = tokio::task::spawn_blocking(move || {
        let write_error = |error: riman_core::DbError| {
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
        Ok::<_, ApiError>(mods_view::detail(
            &item,
            &all,
            active,
            &dbs_dir,
            &hint_options,
            todds_converted,
            translation_locale,
        ))
    })
    .await
    .map_err(|error| ApiError::internal(format!("保存 aux 元数据失败：{error}")))??;
    Ok(Json(detail))
}

#[derive(Debug, Serialize)]
pub struct TaskRef {
    pub task_id: String,
}

/// `GET /api/check` 与 `POST /api/check/fix-plan` 共享的检查输入。
pub(crate) struct CheckInputs {
    mods: Vec<ListedMod>,
    active_order: Vec<std::path::PathBuf>,
    sort_options: SortOptions,
    community: SortRuleMap,
    user: SortRuleMap,
    context: riman_core::check::CheckContext,
}

/// 读取排序规则、实例环境与辅助库，组装与 `GET /api/check` 完全一致的检查上下文。
pub(crate) fn load_check_inputs(
    mods: Vec<ListedMod>,
    active_order: Vec<std::path::PathBuf>,
    sort_options: SortOptions,
    dbs_dir: &std::path::Path,
    instance: Option<crate::state::InstanceRuntime>,
    hint_options: mods_view::HintOptions,
) -> Result<CheckInputs, ApiError> {
    let (community, user) = load_sort_rules(dbs_dir).map_err(ApiError::internal)?;
    let mut context = riman_core::check::CheckContext::default();
    let mut mods_config: Option<ModsConfig> = None;
    let mut mods_config_unreadable = false;
    let mut missing_directories = Vec::new();
    let mut version_txt: Option<String> = None;
    if let Some(instance) = instance.as_ref() {
        match instance.game_folder.as_deref() {
            Some(game_folder) if game_folder.is_dir() => {
                version_txt = std::fs::read_to_string(game_folder.join("Version.txt")).ok();
            }
            _ => missing_directories.push(riman_core::check::InstanceDirectory::GameFolder),
        }
        if instance.config_folder.is_dir() {
            match ModsConfig::from_file(&instance.mods_config) {
                Ok(config) => mods_config = Some(config),
                Err(_) => mods_config_unreadable = true,
            }
        } else {
            missing_directories.push(riman_core::check::InstanceDirectory::ConfigFolder);
        }
        if !instance
            .local_folder
            .as_deref()
            .is_some_and(|path| path.is_dir())
        {
            missing_directories.push(riman_core::check::InstanceDirectory::LocalFolder);
        }
        if !instance
            .workshop_folder
            .as_deref()
            .is_some_and(|path| path.is_dir())
        {
            missing_directories.push(riman_core::check::InstanceDirectory::WorkshopFolder);
        }
    }
    context.game_version = riman_core::check::resolve_game_version_major_minor(
        version_txt.as_deref(),
        mods_config.as_ref().map(|config| config.version()),
    );
    context.mods_config = mods_config;
    context.mods_config_unreadable = mods_config_unreadable;
    context.missing_directories = missing_directories;
    if hint_options.no_version_warning_enabled {
        context.no_version_warning =
            riman_core::db::load_mod_ids_to_fix(&riman_core::db::mod_ids_to_fix_path(dbs_dir))
                .map(|ids| ids.into_iter().collect())
                .unwrap_or_default();
    }
    if hint_options.use_this_instead_enabled {
        context.replacements =
            riman_core::db::load_replacements(&riman_core::db::replacements_path(dbs_dir))
                .unwrap_or_default();
    }
    let aux_path = dbs_dir.join("aux.db");
    if aux_path.is_file()
        && let Ok(store) = AuxStore::open_read_only(&aux_path)
    {
        for listed in &mods {
            let key = listed.path.to_string_lossy();
            if let Ok(Some(entry)) = store.get(&key)
                && entry.ignore_warnings
            {
                context.ignored_warning_paths.insert(listed.path.clone());
            }
        }
    }
    Ok(CheckInputs {
        mods,
        active_order,
        sort_options,
        community,
        user,
        context,
    })
}

/// `GET /api/check`：检查活动 + 未活动模组的依赖、不兼容、加载顺序、无效条目与重复 packageId。
///
/// 显式检查动作，不受 `check_dependencies_on_sort` 开关影响；只读、不修改任何状态。
/// 规则合并与环检测复用 `riman_core::check`，对外只回脱敏视图（不含真实路径）。
/// 共享检查管线：`/api/check` 与 `/api/mods/diagnostics` 使用同一输入与视图映射（ADR 0040 D2）。
pub(crate) async fn build_check_view(
    state: &AppState,
) -> Result<crate::check_view::CheckReportView, ApiError> {
    let mods = state.mods();
    let active_order = state.active_order();
    let summary = state.settings_summary();
    let sort_options = SortOptions {
        use_moddependencies_as_load_these_before: summary.use_moddependencies_as_loadTheseBefore,
        use_alternative_package_ids: summary.use_alternative_package_ids_as_satisfying_dependencies,
    };
    let dbs_dir = state.paths().dbs_dir().to_path_buf();
    let instance = state.instance();
    let hint_options = hint_options_for(state);
    tokio::task::spawn_blocking(move || {
        let inputs = load_check_inputs(
            mods,
            active_order,
            sort_options,
            &dbs_dir,
            instance,
            hint_options,
        )?;
        let report = riman_core::check::check_with_context(
            &inputs.mods,
            &inputs.active_order,
            inputs.sort_options,
            &inputs.community,
            &inputs.user,
            &inputs.context,
        );
        Ok::<_, ApiError>(crate::check_view::CheckReportView::from_report(
            &report,
            &inputs.mods,
            &inputs.active_order,
        ))
    })
    .await
    .map_err(|error| ApiError::internal(format!("检查模组失败：{error}")))?
}

pub async fn check_mods(
    State(state): State<AppState>,
) -> Result<Json<crate::check_view::CheckReportView>, ApiError> {
    Ok(Json(build_check_view(&state).await?))
}

/// `POST /api/check/fix-plan`：按当前检查上下文计算一键修复计划（ADR 0037）。
///
/// 请求体为空或 `{}`；纯只读计算，不修改内存激活列表、不写文件、不改规则库（I1）。
/// 响应只含 `path_hash`、packageId 与模组名，不含真实路径或描述正文（I5）。
/// `POST /api/check/fix-plan` 请求体（ADR 0037 P1）；字段均可省略。
///
/// - `categories`：启用的检查类别子集（`dependency` / `duplicate` / `load_order`）；省略表示全部。
/// - `exclude`：排除的动作 key（`enable:<package_id>`、`disable:<path_hash>`、`replace:<path_hash>`、`reorder`）。
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixPlanRequest {
    #[serde(default)]
    pub categories: Option<Vec<String>>,
    #[serde(default)]
    pub exclude: Vec<String>,
}

impl FixPlanRequest {
    fn into_scope(
        self,
        mods: &[ListedMod],
    ) -> Result<riman_core::fix_plan::FixPlanScope, ApiError> {
        let mut scope = riman_core::fix_plan::FixPlanScope::default();
        if let Some(categories) = self.categories {
            scope.dependencies = false;
            scope.duplicates = false;
            scope.load_order = false;
            for category in categories {
                match category.as_str() {
                    "dependency" => scope.dependencies = true,
                    "duplicate" => scope.duplicates = true,
                    "load_order" => scope.load_order = true,
                    _ => {
                        return Err(ApiError::invalid_request(
                            "categories 只接受 dependency / duplicate / load_order",
                        ));
                    }
                }
            }
        }
        let paths_by_id: HashMap<&str, &std::path::Path> = mods
            .iter()
            .map(|listed| (listed.path_hash.as_str(), listed.path.as_path()))
            .collect();
        for key in &self.exclude {
            if key == "reorder" {
                scope.load_order = false;
                continue;
            }
            let Some((kind, value)) = key.split_once(':') else {
                return Err(ApiError::invalid_request(
                    "exclude 项必须形如 enable:<package_id> / disable:<id> / replace:<id> / reorder",
                ));
            };
            if value.is_empty() {
                return Err(ApiError::invalid_request("exclude 项的取值不能为空"));
            }
            match kind {
                "enable" => {
                    scope.excluded_enables.insert(PackageId::new(value));
                }
                "disable" => {
                    if let Some(path) = paths_by_id.get(value) {
                        scope.excluded_disables.insert(path.to_path_buf());
                    }
                }
                "replace" => {
                    if let Some(path) = paths_by_id.get(value) {
                        scope.excluded_replaces.insert(path.to_path_buf());
                    }
                }
                _ => {
                    return Err(ApiError::invalid_request(
                        "exclude 项只接受 enable / disable / replace 前缀或 reorder",
                    ));
                }
            }
        }
        Ok(scope)
    }
}

pub async fn check_fix_plan(
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> Result<Json<crate::check_view::FixPlanView>, ApiError> {
    let request: FixPlanRequest = if body.is_empty() {
        FixPlanRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|_| ApiError::invalid_request("修复方案请求体必须是合法的 JSON 对象"))?
    };
    let mods = state.mods();
    let scope = request.into_scope(&mods)?;
    let active_order = state.active_order();
    let summary = state.settings_summary();
    let sort_options = SortOptions {
        use_moddependencies_as_load_these_before: summary.use_moddependencies_as_loadTheseBefore,
        use_alternative_package_ids: summary.use_alternative_package_ids_as_satisfying_dependencies,
    };
    let dbs_dir = state.paths().dbs_dir().to_path_buf();
    let instance = state.instance();
    let hint_options = hint_options_for(&state);
    let view = tokio::task::spawn_blocking(move || {
        let inputs = load_check_inputs(
            mods,
            active_order,
            sort_options,
            &dbs_dir,
            instance,
            hint_options,
        )?;
        let plan = riman_core::fix_plan::compute_fix_plan_scoped(
            &inputs.mods,
            &inputs.active_order,
            inputs.sort_options,
            &inputs.community,
            &inputs.user,
            &inputs.context,
            &scope,
        );
        Ok::<_, ApiError>(crate::check_view::FixPlanView::from_plan(
            &plan,
            &inputs.mods,
        ))
    })
    .await
    .map_err(|error| ApiError::internal(format!("生成修复方案失败：{error}")))??;
    Ok(Json(view))
}

/// `/api/sort`：起一个排序任务，立刻返回 `202 + task_id`（S0001 §4）。
///
/// 请求体忽略：排序算法取设置快照的 `sorting_algorithm`（`PATCH /api/settings` 可改）。
/// 排序是 CPU 活，扔进 blocking 池，不占 async worker（AGENTS.md §5.2）。
pub async fn start_sort(
    State(state): State<AppState>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    crate::bisect::ensure_not_active(&state)?;
    let task = state.create_task("sort");
    let worker = state.clone();
    let task_id = task.id.clone();
    tokio::task::spawn_blocking(move || run_sort(worker, task_id));
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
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
    let previous_order = state.active_order();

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
            let order_changed = result.order != previous_order;
            let mut detail =
                SortWarningsDetail::from_warnings(&result.warnings, &mods, check_dependencies);
            detail.order_changed = order_changed;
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

/// 写回（apply）与恢复（restore）互斥的任务类型（ADR 0036 D5）。
const CONFIG_WRITE_TASK_KINDS: &[&str] = &["apply", "restore"];
/// `GET /api/mods/config-backups` 最多返回的条数。
const CONFIG_BACKUP_LIST_LIMIT: usize = 200;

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
    let task = state
        .try_create_exclusive_task("apply", CONFIG_WRITE_TASK_KINDS)
        .ok_or_else(|| ApiError::conflict("已有写回或恢复任务进行中"))?;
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
            if let Err(error) = riman_core::backups::prune_files(&backup_dir, max_backups) {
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

fn parse_restore_config_id(body: &serde_json::Value) -> Result<String, ApiError> {
    let object = body
        .as_object()
        .ok_or_else(|| ApiError::invalid_request("请求体必须是 JSON 对象"))?;
    if object.len() != 1 || !object.contains_key("id") {
        return Err(ApiError::invalid_request("请求体必须且只能包含 id"));
    }
    let id = object
        .get("id")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| ApiError::invalid_request("id 必须是字符串"))?;
    if !riman_core::backups::is_valid_mods_config_backup_id(id) {
        return Err(ApiError::invalid_request("备份 id 不合法"));
    }
    Ok(id.to_string())
}

fn validate_restore(state: &AppState, id: &str) -> Result<(), ApiError> {
    let Some(instance) = state.instance() else {
        return Err(ApiError::invalid_request(
            "没有激活实例：无法恢复 ModsConfig.xml",
        ));
    };
    let backup_path = state.paths().backups_dir().join("mods_config").join(id);
    if !backup_path.is_file() {
        return Err(ApiError::not_found("备份文件不存在"));
    }
    let backup = ModsConfig::from_file(&backup_path).map_err(|_| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "parse_error",
            "备份不是有效的 ModsConfig.xml",
        )
    })?;
    let mod_count = backup
        .active_mods()
        .iter()
        .filter(|entry| !entry.as_str().trim().is_empty())
        .count();
    if mod_count == 0 {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "parse_error",
            "备份的 activeMods 为空，无法恢复",
        ));
    }
    if !instance.mods_config.is_file() {
        return Err(ApiError::invalid_request(
            "当前实例缺少 ModsConfig.xml，无法恢复",
        ));
    }
    ModsConfig::from_file(&instance.mods_config)
        .map_err(|_| ApiError::invalid_request("当前 ModsConfig.xml 无法解析，无法恢复"))?;
    Ok(())
}

/// `/api/mods/config-backups`：列出可恢复的 `ModsConfig.xml` 历史备份（只读、不含绝对路径）。
pub async fn list_config_backups(
    State(state): State<AppState>,
) -> Result<Json<ConfigBackupList>, ApiError> {
    let dir = state.paths().backups_dir().join("mods_config");
    let items = tokio::task::spawn_blocking(move || {
        riman_core::backups::list_mods_config_backups(&dir, CONFIG_BACKUP_LIST_LIMIT)
    })
    .await
    .map_err(|_| ApiError::internal("读取加载顺序历史失败"))?
    .map_err(|_| ApiError::internal("读取加载顺序历史失败"))?;
    Ok(Json(ConfigBackupList { items }))
}

/// `/api/mods/config-backups` 的响应体。
#[derive(Debug, Serialize)]
pub struct ConfigBackupList {
    pub items: Vec<riman_core::backups::ModsConfigBackupInfo>,
}

#[derive(Debug, Deserialize)]
pub struct ConfigBackupDiffQuery {
    pub id: Option<String>,
}

/// `GET /api/mods/config-backup-diff?id=<文件名>`：恢复前差异预览（只读、ADR 0036 P1）。
///
/// 比较备份的 `activeMods` 与当前激活列表：`added` 恢复后将启用、`removed` 恢复后将停用、
/// `moved` 为共有模组中位置变化者。校验口径与恢复一致：非法 id 400、备份不存在 404、
/// 解析失败或 `activeMods` 为空 422、无活动实例 400；响应不含绝对路径（H12）。
pub async fn config_backup_diff(
    State(state): State<AppState>,
    Query(query): Query<ConfigBackupDiffQuery>,
) -> Result<Json<riman_core::backups::ModsConfigBackupDiff>, ApiError> {
    let id = query
        .id
        .ok_or_else(|| ApiError::invalid_request("缺少备份 id"))?;
    if !riman_core::backups::is_valid_mods_config_backup_id(&id) {
        return Err(ApiError::invalid_request("备份 id 不合法"));
    }
    if state.instance().is_none() {
        return Err(ApiError::invalid_request(
            "没有激活实例：无法对比当前激活列表",
        ));
    }
    let backup_dir = state.paths().backups_dir().join("mods_config");
    let mods = state.mods();
    let active_order = state.active_order();
    let diff = tokio::task::spawn_blocking(move || {
        let backup_path = backup_dir.join(&id);
        if !backup_path.is_file() {
            return Err(ApiError::not_found("备份文件不存在"));
        }
        let backup = ModsConfig::from_file(&backup_path).map_err(|_| {
            ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "parse_error",
                "备份不是有效的 ModsConfig.xml",
            )
        })?;
        let mod_count = backup
            .active_mods()
            .iter()
            .filter(|entry| !entry.as_str().trim().is_empty())
            .count();
        if mod_count == 0 {
            return Err(ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "parse_error",
                "备份的 activeMods 为空，无法恢复",
            ));
        }
        Ok::<_, ApiError>(riman_core::backups::diff_mods_config_backup(
            &id,
            backup.active_mods(),
            &mods,
            &active_order,
        ))
    })
    .await
    .map_err(|_| ApiError::internal("对比加载顺序备份失败"))??;
    Ok(Json(diff))
}

/// `/api/mods/config-restore`：用一条历史备份的 `activeMods` 恢复当前 `ModsConfig.xml`。
///
/// 前置校验失败直接返回 4xx；通过后创建互斥的 `restore` 任务，先备份当前文件再原子写回。
pub async fn restore_config_backup(
    State(state): State<AppState>,
    Json(body): Json<serde_json::Value>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    crate::bisect::ensure_not_active(&state)?;
    let id = parse_restore_config_id(&body)?;
    let check_state = state.clone();
    let check_id = id.clone();
    tokio::task::spawn_blocking(move || validate_restore(&check_state, &check_id))
        .await
        .map_err(|_| ApiError::internal("校验备份失败"))??;
    let task = state
        .try_create_exclusive_task("restore", CONFIG_WRITE_TASK_KINDS)
        .ok_or_else(|| ApiError::conflict("已有写回或恢复任务进行中"))?;
    let task_id = task.id.clone();
    let worker = state.clone();
    tokio::task::spawn_blocking(move || run_restore(worker, task_id, id));
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

fn run_restore(state: AppState, task_id: String, id: String) {
    if state
        .update_task(&task_id, TaskStatus::Running, Some(0), "读取加载顺序备份")
        .is_none()
    {
        return;
    }
    let Some(instance) = state.instance() else {
        state.update_task(&task_id, TaskStatus::Failed, None, "没有激活实例");
        return;
    };
    let backup_dir = state.paths().backups_dir().join("mods_config");
    let backup = match ModsConfig::from_file(&backup_dir.join(&id)) {
        Ok(config) => config,
        Err(_) => {
            state.update_task(&task_id, TaskStatus::Failed, None, "读取加载顺序备份失败");
            return;
        }
    };
    let entries: Vec<String> = backup
        .active_mods()
        .iter()
        .map(|entry| entry.as_str().trim().to_string())
        .filter(|entry| !entry.is_empty())
        .collect();
    if entries.is_empty() {
        state.update_task(
            &task_id,
            TaskStatus::Failed,
            None,
            "备份的 activeMods 为空，无法恢复",
        );
        return;
    }
    let mut config = match ModsConfig::from_file(&instance.mods_config) {
        Ok(config) => config,
        Err(_) => {
            state.update_task(
                &task_id,
                TaskStatus::Failed,
                None,
                "读取当前 ModsConfig.xml 失败",
            );
            return;
        }
    };
    config.set_active_mods(&entries);

    if !state.task_is_active(&task_id) {
        return;
    }
    if let Err(error) = std::fs::create_dir_all(&backup_dir) {
        tracing::warn!(%error, "创建 ModsConfig 备份目录失败");
        state.update_task(&task_id, TaskStatus::Failed, None, "创建备份目录失败");
        return;
    }

    match config.write_to_with_backup(&instance.mods_config, &backup_dir) {
        Ok(()) => {
            if !state.task_is_active(&task_id) {
                return;
            }
            let max_backups = state.settings_summary().max_backups;
            if let Err(error) = riman_core::backups::prune_files(&backup_dir, max_backups) {
                tracing::warn!(%error, "清理旧 ModsConfig 备份失败");
            }
            let mods = state.mods();
            let order = crate::instance::active_order_from_config(&config, &mods);
            let restored = config
                .active_mods()
                .iter()
                .filter(|entry| !entry.as_str().trim().is_empty())
                .count();
            let matched = order.len();
            let unmatched = restored.saturating_sub(matched);
            state.set_active_order(order);
            state.update_task(
                &task_id,
                TaskStatus::Succeeded,
                Some(100),
                format!("已恢复 {restored} 个 activeMods 条目（其中 {unmatched} 个未匹配本实例已安装模组）"),
            );
            state.emit(ServerEvent::ModsChanged {
                lists: vec!["active".to_string(), "inactive".to_string()],
            });
        }
        Err(error) => {
            tracing::warn!(%error, "写回 ModsConfig.xml 失败");
            state.update_task(
                &task_id,
                TaskStatus::Failed,
                None,
                "写回 ModsConfig.xml 失败",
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
#[derive(Debug, Clone, Serialize)]
pub struct DbStatus {
    pub key: &'static str,
    pub label: &'static str,
    pub version: i64,
    pub entries: usize,
    /// unix 秒；文件不存在或取不到修改时间为 `null`。
    pub updated_at: Option<u64>,
    pub exists: bool,
    /// `backups/db/` 内属于该库的备份文件名（最多 50 个，最新在前）。
    pub backups: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DbList {
    pub items: Vec<DbStatus>,
}

/// `/api/dbs`：`dbs/` 下六个元数据库的状态（只读，不联网）。
///
/// 读取整份文件才能拿到条目数与版本号，所以扔进 blocking 池；
/// steam / community / user 报版本号，`use_this_instead` 与 `rimworld_versions` 只报条目数。
pub async fn list_dbs(State(state): State<AppState>) -> Result<Json<DbList>, ApiError> {
    let dbs_dir = state.paths().dbs_dir().to_path_buf();
    let backup_dir = state.paths().backups_dir().join("db");
    let items = tokio::task::spawn_blocking(move || load_db_statuses_cached(&dbs_dir, &backup_dir))
        .await
        .map_err(|error| ApiError::internal(format!("读取元数据库状态失败：{error}")))?;
    Ok(Json(DbList { items }))
}

/// 单个源文件 / 备份条目的变更指纹：路径、长度与修改时间（纳秒）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified_nanos: u128,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DbStatusFingerprint {
    files: Vec<(std::path::PathBuf, Option<FileStamp>)>,
    backups: Vec<(String, FileStamp)>,
}

struct CachedDbStatuses {
    fingerprint: DbStatusFingerprint,
    items: Vec<DbStatus>,
}

static DB_STATUS_CACHE: OnceLock<Mutex<HashMap<std::path::PathBuf, CachedDbStatuses>>> =
    OnceLock::new();

fn db_status_cache() -> &'static Mutex<HashMap<std::path::PathBuf, CachedDbStatuses>> {
    DB_STATUS_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn file_stamp(path: &std::path::Path) -> Option<FileStamp> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    Some(FileStamp {
        len: metadata.len(),
        modified_nanos: metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0),
    })
}

fn db_status_fingerprint(
    dbs_dir: &std::path::Path,
    backup_dir: &std::path::Path,
) -> DbStatusFingerprint {
    const KINDS: [DbKind; 6] = [
        DbKind::Steam,
        DbKind::CommunityRules,
        DbKind::UserRules,
        DbKind::NoVersionWarning,
        DbKind::UseThisInstead,
        DbKind::RimworldVersions,
    ];
    let files = KINDS
        .iter()
        .map(|kind| {
            let path = db_path(dbs_dir, *kind);
            let stamp = file_stamp(&path);
            (path, stamp)
        })
        .collect();
    let mut backups: Vec<(String, FileStamp)> = std::fs::read_dir(backup_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let stamp = file_stamp(&entry.path())?;
            Some((name, stamp))
        })
        .collect();
    backups.sort_by(|left, right| left.0.cmp(&right.0));
    DbStatusFingerprint { files, backups }
}

/// `/api/dbs` 的进程内缓存：按六个库文件与备份目录的指纹（路径 + 长度 + 修改时间）失效，
/// 写操作成功后由 `invalidate_db_status_cache` 主动清掉该 `dbs/` 目录的缓存。
fn load_db_statuses_cached(
    dbs_dir: &std::path::Path,
    backup_dir: &std::path::Path,
) -> Vec<DbStatus> {
    let fingerprint = db_status_fingerprint(dbs_dir, backup_dir);
    {
        let guard = db_status_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(cached) = guard.get(dbs_dir)
            && cached.fingerprint == fingerprint
        {
            return cached.items.clone();
        }
    }
    let items = collect_db_statuses(dbs_dir, backup_dir);
    let mut guard = db_status_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.insert(
        dbs_dir.to_path_buf(),
        CachedDbStatuses {
            fingerprint,
            items: items.clone(),
        },
    );
    items
}

/// 写操作（规则写回、库构建 / 更新 / 合并）成功后主动失效对应 `dbs/` 目录的缓存。
pub(crate) fn invalidate_db_status_cache(dbs_dir: &std::path::Path) {
    let mut guard = db_status_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.remove(dbs_dir);
}

fn collect_db_statuses(dbs_dir: &std::path::Path, backup_dir: &std::path::Path) -> Vec<DbStatus> {
    vec![
        with_backups(steam_db_status(dbs_dir), backup_dir, DbKind::Steam),
        with_backups(
            rules_db_status(
                dbs_dir,
                DbKind::CommunityRules,
                "community_rules",
                "社区规则",
            ),
            backup_dir,
            DbKind::CommunityRules,
        ),
        with_backups(
            rules_db_status(dbs_dir, DbKind::UserRules, "user_rules", "用户规则"),
            backup_dir,
            DbKind::UserRules,
        ),
        with_backups(
            replacements_db_status(dbs_dir),
            backup_dir,
            DbKind::UseThisInstead,
        ),
        with_backups(
            rimworld_versions_db_status(dbs_dir),
            backup_dir,
            DbKind::RimworldVersions,
        ),
        with_backups(
            no_version_warning_db_status(dbs_dir),
            backup_dir,
            DbKind::NoVersionWarning,
        ),
    ]
}

/// 备份文件名沿用 `rules_backup_name`：`<stem>-<nanos><ext>`。
fn with_backups(mut status: DbStatus, backup_dir: &std::path::Path, kind: DbKind) -> DbStatus {
    let path = db_path(std::path::Path::new(""), kind);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    let prefix = format!("{stem}-");
    let mut entries: Vec<(u64, String)> = std::fs::read_dir(backup_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with(&prefix) || !entry.path().is_file() {
                return None;
            }
            let modified = entry
                .metadata()
                .ok()
                .and_then(|meta| meta.modified().ok())
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|elapsed| elapsed.as_nanos() as u64)
                .unwrap_or(0);
            Some((modified, name))
        })
        .collect();
    entries.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| right.1.cmp(&left.1)));
    entries.truncate(50);
    status.backups = entries.into_iter().map(|(_, name)| name).collect();
    status
}

/// `dbs/ModIdsToFix.xml`：只报条目数与修改时间（ADR 0015 P1 新增状态项）。
fn no_version_warning_db_status(dbs_dir: &std::path::Path) -> DbStatus {
    let path = riman_core::db::mod_ids_to_fix_path(dbs_dir);
    let mut status = base_db_status("no_version_warning", "免版本警告", &path);
    if status.exists {
        match riman_core::db::load_mod_ids_to_fix(&path) {
            Ok(ids) => status.entries = ids.len(),
            Err(error) => status.error = Some(error.to_string()),
        }
    }
    status
}

/// `UseThisInstead/replacements.json.gz`：没有版本号，只报条目数与修改时间。
fn replacements_db_status(dbs_dir: &std::path::Path) -> DbStatus {
    let path = riman_core::db::replacements_path(dbs_dir);
    let mut status = base_db_status("use_this_instead", "Use This Instead", &path);
    if status.exists {
        match riman_core::db::load_replacements(&path) {
            Ok(replacements) => status.entries = replacements.len(),
            Err(error) => status.error = Some(error.to_string()),
        }
    }
    status
}

/// `rimworld-versions/rimworld_versions.json`：结构由上游维护，只按顶层对象 / 数组计条目。
fn rimworld_versions_db_status(dbs_dir: &std::path::Path) -> DbStatus {
    let path = riman_core::db::db_path(dbs_dir, riman_core::db::DbKind::RimworldVersions);
    let mut status = base_db_status("rimworld_versions", "版本兼容库", &path);
    if status.exists {
        match riman_core::db::read_json_value(&path) {
            Ok(value) => status.entries = riman_core::db::json_entry_count(&value),
            Err(error) => status.error = Some(error.to_string()),
        }
    }
    status
}

fn steam_db_status(dbs_dir: &std::path::Path) -> DbStatus {
    let path = riman_core::db::db_path(dbs_dir, riman_core::db::DbKind::Steam);
    let mut status = base_db_status("steam", "Steam 元数据", &path);
    if status.exists {
        match riman_core::db::load_steam_db(&path) {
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
    kind: riman_core::db::DbKind,
    key: &'static str,
    label: &'static str,
) -> DbStatus {
    let path = riman_core::db::db_path(dbs_dir, kind);
    let mut status = base_db_status(key, label, &path);
    if status.exists {
        match riman_core::db::load_external_rules(&path) {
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
        backups: Vec::new(),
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

/// 只读体检结果，字段与 `riman db verify` 的打印同源（ADR 0004 D9）。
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
            "未知的库：{key}，可用 steam / community / user / no_version_warning / use_this_instead / rimworld_versions"
        ))
    })?;
    let (db_key, label) = db_key_label(kind);
    let dbs_dir = state.paths().dbs_dir().to_path_buf();
    let result = tokio::task::spawn_blocking(move || verify_one_db(&dbs_dir, kind, db_key, label))
        .await
        .map_err(|error| ApiError::internal(format!("校验元数据库失败：{error}")))?;
    Ok(Json(result))
}

fn parse_db_key(value: &str) -> Option<riman_core::db::DbKind> {
    match value {
        "community_rules" => Some(riman_core::db::DbKind::CommunityRules),
        "user_rules" => Some(riman_core::db::DbKind::UserRules),
        other => riman_core::db::DbKind::parse(other),
    }
}

fn db_key_label(kind: riman_core::db::DbKind) -> (&'static str, &'static str) {
    match kind {
        riman_core::db::DbKind::Steam => ("steam", "Steam 元数据"),
        riman_core::db::DbKind::CommunityRules => ("community_rules", "社区规则"),
        riman_core::db::DbKind::UserRules => ("user_rules", "用户规则"),
        riman_core::db::DbKind::NoVersionWarning => ("no_version_warning", "免版本警告"),
        riman_core::db::DbKind::UseThisInstead => ("use_this_instead", "Use This Instead"),
        riman_core::db::DbKind::RimworldVersions => ("rimworld_versions", "版本兼容库"),
    }
}

fn verify_one_db(
    dbs_dir: &std::path::Path,
    kind: riman_core::db::DbKind,
    key: &'static str,
    label: &'static str,
) -> DbVerifyResult {
    let path = riman_core::db::db_path(dbs_dir, kind);
    if !path.exists() {
        return DbVerifyResult {
            key,
            label,
            exists: false,
            report: None,
            error: None,
        };
    }
    match riman_core::db::verify(kind, &path) {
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

    invalidate_db_status_cache(&state.paths().dbs_dir());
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
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| format!(".{value}"))
        .unwrap_or_else(|| ".json".to_string());
    format!("{stem}-{nanos}{extension}")
}

// ---- 数据库更新（ADR 0001 P3 / ADR 0004 的数据面）----

#[derive(Debug, Deserialize)]
pub struct DbUpdateBody {
    /// `steam` / `community_rules`。
    pub key: String,
}

/// 数据库更新的取数方式。
enum DbSource {
    /// 设置里的本地文件。
    Local(std::path::PathBuf),
    /// 外部库 `Configured URL`：在线 ZIP 下载（ADR 0015 P0 / P1）。
    ExternalDownload(ExternalDbDownload),
    /// 外部库 `Configured git repository`：clone / 同步仓库（ADR 0015 P1）。
    ExternalGit(ExternalDbGit),
    /// Steam 公开详情端点：只刷新已知 pfid（现有库 + 已装模组），不做全量发现。
    SteamOnline,
    /// Steam 全量发现（`QueryFiles` + `GetDetails`）：配置了 `steam_apikey` 时走这里。
    SteamFull(SteamFullOptions),
}

/// ADR 0015 P1 接线的四个外部库。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExternalDbKind {
    CommunityRules,
    NoVersionWarning,
    UseThisInstead,
    RimworldVersions,
}

impl ExternalDbKind {
    fn label(self) -> &'static str {
        match self {
            Self::CommunityRules => "社区规则库",
            Self::NoVersionWarning => "免版本警告名单",
            Self::UseThisInstead => "Use This Instead 库",
            Self::RimworldVersions => "版本兼容库",
        }
    }

    /// Python 版 `_resolve_db_path` 在 `dbs/<仓库名>/` 下读取的文件名。
    fn file_name(self) -> &'static str {
        match self {
            Self::CommunityRules => "communityRules.json",
            Self::NoVersionWarning => "ModIdsToFix.xml",
            Self::UseThisInstead => "replacements.json.gz",
            Self::RimworldVersions => "rimworld_versions.json",
        }
    }

    /// Rust 规范库路径（S0002）。
    fn canonical_path(self, dbs_dir: &std::path::Path) -> std::path::PathBuf {
        match self {
            Self::CommunityRules => db_path(dbs_dir, DbKind::CommunityRules),
            Self::NoVersionWarning => riman_core::db::mod_ids_to_fix_path(dbs_dir),
            Self::UseThisInstead => riman_core::db::replacements_path(dbs_dir),
            Self::RimworldVersions => dbs_dir
                .join("rimworld-versions")
                .join("rimworld_versions.json"),
        }
    }
}

/// 在线 ZIP 下载所需参数（来自 `settings.json`；不打印 URL 之外的凭据，H12）。
struct ExternalDbDownload {
    kind: ExternalDbKind,
    url: String,
    repo_name: String,
}

/// Git 来源所需参数（来自 `settings.json`）。
struct ExternalDbGit {
    kind: ExternalDbKind,
    repo_url: String,
    repo_name: String,
}

/// 全量发现的参数（来自 `settings.json`；不实现 `Debug`，避免 key 进日志，H12）。
struct SteamFullOptions {
    api_key: String,
    expiry_secs: i64,
    include_dlc_deps: bool,
}

/// 决定这次更新从哪取数。
///
/// `steam` 看 `external_steam_metadata_source`：`Configured file path`（兼容旧写法
/// `Configured Path`）读本地文件；其余值配置了 `steam_apikey` 走全量发现（`QueryFiles`），
/// 没有 key 时降级为公开端点刷新已知 pfid。
/// `community_rules` 与 Python 版 `_resolve_db_path` 同口径：`Configured file path` 读
/// `external_community_rules_file_path`；`Configured URL` 走在线 ZIP 下载（ADR 0015 P0）；
/// `Configured git repository` 读 `dbs/<仓库名>/communityRules.json`；`Disabled` 直接拒绝。
fn resolve_db_source(paths: &Paths, key: &str) -> Result<DbSource, String> {
    let loaded = SettingsStore::new(paths.clone())
        .load()
        .map_err(|error| format!("读取设置失败：{error}"))?;
    let settings = loaded.settings;
    match key {
        "community_rules" => resolve_external_db_source(
            paths,
            &ExternalSourceConfig {
                kind: ExternalDbKind::CommunityRules,
                source: &settings.external_community_rules_metadata_source,
                source_field: "external_community_rules_metadata_source",
                file_path: &settings.external_community_rules_file_path,
                repo_url: &settings.external_community_rules_repo,
                repo_field: "external_community_rules_repo",
                download_url: &settings.external_community_rules_url,
                url_field: "external_community_rules_url",
                label: "社区规则库",
            },
        ),
        "no_version_warning" => resolve_external_db_source(
            paths,
            &ExternalSourceConfig {
                kind: ExternalDbKind::NoVersionWarning,
                source: &settings.external_no_version_warning_metadata_source,
                source_field: "external_no_version_warning_metadata_source",
                file_path: &settings.external_no_version_warning_file_path,
                repo_url: &settings.external_no_version_warning_repo_path,
                repo_field: "external_no_version_warning_repo_path",
                download_url: &settings.external_no_version_warning_url,
                url_field: "external_no_version_warning_url",
                label: "免版本警告名单",
            },
        ),
        "use_this_instead" => resolve_external_db_source(
            paths,
            &ExternalSourceConfig {
                kind: ExternalDbKind::UseThisInstead,
                source: &settings.external_use_this_instead_metadata_source,
                source_field: "external_use_this_instead_metadata_source",
                file_path: &settings.external_use_this_instead_file_path,
                repo_url: &settings.external_use_this_instead_repo_path,
                repo_field: "external_use_this_instead_repo_path",
                download_url: &settings.external_use_this_instead_url,
                url_field: "external_use_this_instead_url",
                label: "Use This Instead 库",
            },
        ),
        "rimworld_versions" => resolve_external_db_source(
            paths,
            &ExternalSourceConfig {
                kind: ExternalDbKind::RimworldVersions,
                source: &settings.external_rimworld_versions_metadata_source,
                source_field: "external_rimworld_versions_metadata_source",
                file_path: &settings.external_rimworld_versions_file_path,
                repo_url: &settings.external_rimworld_versions_repo_path,
                repo_field: "external_rimworld_versions_repo_path",
                download_url: &settings.external_rimworld_versions_url,
                url_field: "external_rimworld_versions_url",
                label: "版本兼容库",
            },
        ),
        "steam" => {
            if riman_core::db::source::is_configured_file_source(
                &settings.external_steam_metadata_source,
            ) {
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

struct ExternalSourceConfig<'a> {
    kind: ExternalDbKind,
    source: &'a str,
    source_field: &'static str,
    file_path: &'a str,
    repo_url: &'a str,
    repo_field: &'static str,
    download_url: &'a str,
    url_field: &'static str,
    label: &'static str,
}

fn resolve_external_db_source(
    paths: &Paths,
    config: &ExternalSourceConfig<'_>,
) -> Result<DbSource, String> {
    let source = config.source.trim();
    if riman_core::db::source::is_disabled_source(source) {
        return Err(format!(
            "{}来源已禁用（{} = Disabled）",
            config.label, config.source_field
        ));
    }
    if source == "Configured URL" {
        let url = validate_download_url(config.download_url, config.url_field)?;
        let repo_name = riman_core::db::source::external_repo_dir_name(config.repo_url)
            .ok_or_else(|| {
                format!(
                    "{}无法解析出仓库名：请填写 https://github.com/... 形式的仓库地址",
                    config.repo_field
                )
            })?;
        return Ok(DbSource::ExternalDownload(ExternalDbDownload {
            kind: config.kind,
            url,
            repo_name,
        }));
    }
    if source == "Configured git repository" {
        let repo_url = validate_git_repo_url(config.repo_url, config.repo_field)?;
        let repo_name =
            riman_core::db::source::external_repo_dir_name(&repo_url).ok_or_else(|| {
                format!(
                    "{}无法解析出仓库名：请填写 https://github.com/... 形式的仓库地址",
                    config.repo_field
                )
            })?;
        return Ok(DbSource::ExternalGit(ExternalDbGit {
            kind: config.kind,
            repo_url,
            repo_name,
        }));
    }
    let path = riman_core::db::source::resolve_external_db_path(
        &paths.dbs_dir(),
        source,
        config.file_path,
        config.repo_url,
        config.kind.file_name(),
    )?;
    let Some(path) = path else {
        return Err(format!(
            "{}来源已禁用（{} = Disabled）",
            config.label, config.source_field
        ));
    };
    if !path.is_file() {
        if config.kind == ExternalDbKind::CommunityRules
            && riman_core::db::source::is_configured_file_source(source)
        {
            return Err(format!("社区规则文件不存在：{}", path.display()));
        }
        return Err(format!(
            "{}文件不存在：{}（来源：{source}）",
            config.label,
            path.display()
        ));
    }
    Ok(DbSource::Local(path))
}

/// Git 来源只接受 `http(s)://`、`file://`、SSH 地址或本地路径；错误文案不回显原地址（H12）。
pub(crate) fn validate_git_repo_url(raw: &str, field: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("设置里没有配置 Git 仓库地址（{field} 为空）"));
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(format!("{field} 不是有效的 Git 仓库地址"));
    }
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        let scheme = scheme.to_ascii_lowercase();
        if !matches!(scheme.as_str(), "http" | "https" | "file") {
            return Err(format!("{field} 只支持 http(s) / file:// Git 仓库地址"));
        }
        if rest.is_empty() || (scheme != "file" && rest.starts_with('/')) {
            return Err(format!("{field} 不是有效的 Git 仓库地址"));
        }
    }
    Ok(trimmed.to_string())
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

/// 校验在线下载地址：只接受 `http://` / `https://`，错误文案不回显原地址（H12）。
pub(crate) fn validate_download_url(raw: &str, field: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("设置里没有配置下载地址（{field} 为空）"));
    }
    let lower = trimmed.to_ascii_lowercase();
    let scheme_len = if lower.starts_with("https://") {
        "https://".len()
    } else if lower.starts_with("http://") {
        "http://".len()
    } else {
        return Err(format!("{field} 只支持 http:// 或 https:// 地址"));
    };
    let rest = &trimmed[scheme_len..];
    if rest.is_empty() || rest.starts_with('/') {
        return Err(format!("{field} 不是有效的 http(s) 地址"));
    }
    Ok(trimmed.to_string())
}

/// `POST /api/dbs/update`：按设置里的来源更新 Steam 与四个外部库。
///
/// 配置问题在起任务前就 `400`；真正读写库放进任务，进度和结果走 `/api/tasks` 与 SSE。
/// `steam` 且配置了 `steam_apikey` 时走 `QueryFiles` 全量发现；没有 key 时降级为公开端点
/// 刷新已知 pfid。外部库（`community_rules` / `no_version_warning` /
/// `use_this_instead` / `rimworld_versions`）按 `Configured URL` / Git / 本地文件分流。
pub async fn update_db(
    State(state): State<AppState>,
    Json(body): Json<DbUpdateBody>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let key = body.key.trim().to_string();
    if !matches!(
        key.as_str(),
        "steam"
            | "community_rules"
            | "no_version_warning"
            | "use_this_instead"
            | "rimworld_versions"
    ) {
        return Err(ApiError::invalid_request(format!(
            "暂不支持更新 {key}：可用 steam / community_rules / no_version_warning / use_this_instead / rimworld_versions"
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
        DbSource::ExternalDownload(download) => {
            let task = state.create_task("db");
            let worker = state.clone();
            let task_id = task.id.clone();
            tokio::spawn(async move {
                run_external_db_download(worker, task_id, download).await;
            });
            Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
        }
        DbSource::ExternalGit(git) => {
            let task = state.create_task("db");
            let worker = state.clone();
            let task_id = task.id.clone();
            tokio::spawn(async move {
                run_external_db_git(worker, task_id, git).await;
            });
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

// ---- DB Builder / Compare / Merge（ADR 0016 D5 / D6）----

#[derive(Debug, Clone, Copy)]
struct DbBuildOptions {
    include_dlc_deps: bool,
    update_existing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DbFileRef {
    Current,
    Backup(String),
}

#[derive(Debug, Serialize)]
pub struct DbMergeResponse {
    pub entries: usize,
    pub message: String,
}

fn parse_json_object_body(
    body: &[u8],
    allow_empty: bool,
) -> Result<serde_json::Map<String, serde_json::Value>, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        if allow_empty {
            return Ok(serde_json::Map::new());
        }
        return Err(ApiError::invalid_request("请求体必须是 JSON 对象"));
    }
    let value: serde_json::Value = serde_json::from_slice(body)
        .map_err(|_| ApiError::invalid_request("请求体不是合法 JSON"))?;
    value
        .as_object()
        .cloned()
        .ok_or_else(|| ApiError::invalid_request("请求体必须是 JSON 对象"))
}

fn parse_build_options(body: &[u8]) -> Result<DbBuildOptions, ApiError> {
    let map = parse_json_object_body(body, true)?;
    let mut options = DbBuildOptions {
        include_dlc_deps: true,
        update_existing: false,
    };
    for (key, value) in map {
        match key.as_str() {
            "include_dlc_deps" => {
                options.include_dlc_deps = value
                    .as_bool()
                    .ok_or_else(|| ApiError::invalid_request("include_dlc_deps 必须是布尔值"))?;
            }
            "update_existing" => {
                options.update_existing = value
                    .as_bool()
                    .ok_or_else(|| ApiError::invalid_request("update_existing 必须是布尔值"))?;
            }
            other => {
                return Err(ApiError::invalid_request(format!(
                    "未知的构建参数：{other}"
                )));
            }
        }
    }
    Ok(options)
}

fn parse_db_file_ref(value: &serde_json::Value, field: &str) -> Result<DbFileRef, ApiError> {
    let map = value
        .as_object()
        .ok_or_else(|| ApiError::invalid_request(format!("{field} 必须是对象")))?;
    for key in map.keys() {
        if !matches!(key.as_str(), "kind" | "name") {
            return Err(ApiError::invalid_request(format!(
                "{field} 含未知字段：{key}"
            )));
        }
    }
    let kind = map
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| ApiError::invalid_request(format!("{field}.kind 必须是字符串")))?;
    match kind {
        "current" => {
            if map.contains_key("name") {
                return Err(ApiError::invalid_request(format!(
                    "{field}.kind=current 不接受 name"
                )));
            }
            Ok(DbFileRef::Current)
        }
        "backup" => {
            let name = map
                .get("name")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| ApiError::invalid_request(format!("{field}.name 必须是字符串")))?;
            validate_backup_name(name).map_err(|message| {
                ApiError::invalid_request(format!("{field}.name 不合法：{message}"))
            })?;
            Ok(DbFileRef::Backup(name.to_string()))
        }
        other => Err(ApiError::invalid_request(format!(
            "{field}.kind 只接受 current / backup，收到 {other}"
        ))),
    }
}

fn validate_backup_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name
            .chars()
            .any(|ch| matches!(ch, '/' | '\\' | ':' | '\0' | '\r' | '\n') || ch.is_control())
        || name.contains("..")
        || !name.starts_with("steamDB-")
        || !name.ends_with(".json")
    {
        return Err("只接受 backups/db/ 内的 steamDB-*.json 备份文件名".to_string());
    }
    Ok(())
}

fn resolve_db_file_ref(
    dbs_dir: &std::path::Path,
    backup_dir: &std::path::Path,
    reference: &DbFileRef,
) -> Result<std::path::PathBuf, ApiError> {
    match reference {
        DbFileRef::Current => {
            let path = db_path(dbs_dir, DbKind::Steam);
            if !path.is_file() {
                return Err(ApiError::not_found("当前 Steam 数据库不存在"));
            }
            Ok(path)
        }
        DbFileRef::Backup(name) => {
            let path = backup_dir.join(name);
            if !path.is_file() {
                return Err(ApiError::not_found(format!("备份文件不存在：{name}")));
            }
            Ok(path)
        }
    }
}

fn read_db_ref_json(
    dbs_dir: &std::path::Path,
    backup_dir: &std::path::Path,
    reference: &DbFileRef,
) -> Result<serde_json::Value, ApiError> {
    let path = resolve_db_file_ref(dbs_dir, backup_dir, reference)?;
    riman_core::db::read_json_value(&path).map_err(|error| {
        tracing::warn!(%error, "读取数据库 JSON 失败");
        ApiError::invalid_request("数据库文件不是合法 JSON")
    })
}

/// `POST /api/dbs/build`：Steam 全量构建任务（进度 / 取消 / 备份，ADR 0016 D5）。
pub async fn build_db(
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.clone().unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }
    let options = parse_build_options(&body)?;
    let paths = state.paths().clone();
    let loaded = tokio::task::spawn_blocking(move || SettingsStore::new(paths).load())
        .await
        .map_err(|error| ApiError::internal(format!("读取设置失败：{error}")))?
        .map_err(|error| ApiError::internal(format!("读取设置失败：{error}")))?;
    if let Some(read_only) = loaded.read_only {
        return Err(ApiError::conflict(format!(
            "设置处于只读模式：{}",
            read_only.reason
        )));
    }
    let settings = loaded.settings;
    let api_key = settings.steam_apikey.trim().to_string();
    if api_key.is_empty() {
        return Err(ApiError::invalid_request(
            "设置里没有配置 Steam WebAPI key（steam_apikey 为空）",
        ));
    }
    ApiKey::parse(&api_key)
        .map_err(|error| ApiError::invalid_request(format!("{error}（设置项 steam_apikey）")))?;

    let task = state.create_task("db");
    let worker = state.clone();
    let task_id = task.id.clone();
    let expiry_secs = settings.database_expiry;
    tokio::spawn(async move {
        run_db_build(worker, task_id, api_key, expiry_secs, options).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

async fn run_db_build(
    state: AppState,
    task_id: String,
    api_key: String,
    expiry_secs: i64,
    options: DbBuildOptions,
) {
    if state
        .update_task(&task_id, TaskStatus::Running, Some(1), "连接 Steam WebAPI")
        .is_none()
    {
        return;
    }
    let mut config = SteamBuildConfig::new(api_key);
    config.base_url = state.steam_base();
    config.expiry_secs = expiry_secs;
    config.include_dlc_deps = options.include_dlc_deps;

    let built = build_steam_with_task_progress(&state, &task_id, config).await;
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
    let stage = if options.update_existing {
        "合并写入 Steam 库"
    } else {
        "写入 Steam 库"
    };
    if state
        .update_task(&task_id, TaskStatus::Running, Some(95), stage)
        .is_none()
    {
        return;
    }

    let dbs_dir = state.paths().dbs_dir();
    let backup_dir = state.paths().backups_dir().join("db");
    let outcome = tokio::task::spawn_blocking(move || {
        let target = db_path(&dbs_dir, DbKind::Steam);
        backup_db(&target, &backup_dir)?;
        let mut message = if options.update_existing {
            let merged = update_steam_db(&target, &report.db, &MergeOptions::default())
                .map_err(|error| format!("写入 Steam 库失败：{error}"))?;
            format!(
                "Steam 库已更新：{} 条（新增 {}，更新 {}）",
                merged.entries, merged.added, merged.updated
            )
        } else {
            riman_core::db::save_steam_db(&target, &report.db)
                .map_err(|error| format!("写入 Steam 库失败：{error}"))?;
            format!("Steam 库已构建：{} 条", report.db.len())
        };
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

/// `POST /api/dbs/compare`：只读比较两份 Steam 数据库的依赖集合。
pub async fn compare_db(
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> Result<Json<riman_core::db::CompareReport>, ApiError> {
    let map = parse_json_object_body(&body, false)?;
    for key in map.keys() {
        if !matches!(key.as_str(), "a" | "b") {
            return Err(ApiError::invalid_request(format!("未知的比较参数：{key}")));
        }
    }
    let a = map
        .get("a")
        .ok_or_else(|| ApiError::invalid_request("缺少参数 a"))?;
    let b = map
        .get("b")
        .ok_or_else(|| ApiError::invalid_request("缺少参数 b"))?;
    let a = parse_db_file_ref(a, "a")?;
    let b = parse_db_file_ref(b, "b")?;
    let paths = state.paths().clone();
    let report = tokio::task::spawn_blocking(move || -> Result<_, ApiError> {
        let dbs_dir = paths.dbs_dir();
        let backup_dir = paths.backups_dir().join("db");
        let value_a = read_db_ref_json(&dbs_dir, &backup_dir, &a)?;
        let value_b = read_db_ref_json(&dbs_dir, &backup_dir, &b)?;
        Ok(riman_core::db::compare_steam_databases(&value_a, &value_b))
    })
    .await
    .map_err(|error| ApiError::internal(format!("比较数据库失败：{error}")))??;
    Ok(Json(report))
}

/// `POST /api/dbs/merge`：把 source 合并进 base 并写回当前 `steamDB.json`（写前备份）。
pub async fn merge_db(
    State(state): State<AppState>,
    body: axum::body::Bytes,
) -> Result<Json<DbMergeResponse>, ApiError> {
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.clone().unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }
    let map = parse_json_object_body(&body, false)?;
    for key in map.keys() {
        if !matches!(key.as_str(), "base" | "source") {
            return Err(ApiError::invalid_request(format!("未知的合并参数：{key}")));
        }
    }
    let base = map
        .get("base")
        .ok_or_else(|| ApiError::invalid_request("缺少参数 base"))?;
    let source = map
        .get("source")
        .ok_or_else(|| ApiError::invalid_request("缺少参数 source"))?;
    let base = parse_db_file_ref(base, "base")?;
    let source = parse_db_file_ref(source, "source")?;
    let paths = state.paths().clone();
    let response = tokio::task::spawn_blocking(move || -> Result<DbMergeResponse, ApiError> {
        let dbs_dir = paths.dbs_dir();
        let backup_dir = paths.backups_dir().join("db");
        let mut value = read_db_ref_json(&dbs_dir, &backup_dir, &base)?;
        let patch = read_db_ref_json(&dbs_dir, &backup_dir, &source)?;
        riman_core::db::merge_value(&mut value, &patch, &MergeOptions::db_builder());
        let target = db_path(&dbs_dir, DbKind::Steam);
        backup_db(&target, &backup_dir).map_err(|error| {
            tracing::warn!(%error, "备份 Steam 库失败");
            ApiError::internal("合并 Steam 库失败")
        })?;
        riman_core::db::write::write_json_value(&target, &value).map_err(|error| {
            tracing::warn!(%error, "写入 Steam 库失败");
            ApiError::internal("合并 Steam 库失败")
        })?;
        let entries = value
            .get("database")
            .and_then(serde_json::Value::as_object)
            .map(|database| database.len())
            .unwrap_or(0);
        Ok(DbMergeResponse {
            entries,
            message: format!("Steam 库已合并：{entries} 条"),
        })
    })
    .await
    .map_err(|error| ApiError::internal(format!("合并 Steam 库失败：{error}")))??;
    invalidate_db_status_cache(&state.paths().dbs_dir());
    state.emit(ServerEvent::DbsChanged);
    Ok(Json(response))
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
        riman_core::db::for_each_steam_entry(&target, |pfid, _| {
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
        "no_version_warning" => {
            let target = riman_core::db::mod_ids_to_fix_path(&dbs_dir);
            riman_core::db::load_mod_ids_to_fix(&source)
                .map_err(|error| format!("解析免版本警告名单失败：{error}"))
                .and_then(|ids| {
                    backup_db(&target, &backup_dir)?;
                    riman_core::db::write_mod_ids_to_fix(&target, &ids)
                        .map_err(|error| format!("写入免版本警告名单失败：{error}"))?;
                    Ok(format!("免版本警告名单已更新：{} 条", ids.len()))
                })
        }
        "use_this_instead" => {
            let target = riman_core::db::replacements_path(&dbs_dir);
            riman_core::db::load_replacements(&source)
                .map_err(|error| format!("解析 Use This Instead 库失败：{error}"))
                .and_then(|replacements| {
                    backup_db(&target, &backup_dir)?;
                    copy_local_db_file(&source, &target)?;
                    Ok(format!(
                        "Use This Instead 库已更新：{} 条",
                        replacements.len()
                    ))
                })
        }
        "rimworld_versions" => {
            let target = dbs_dir
                .join("rimworld-versions")
                .join("rimworld_versions.json");
            riman_core::db::read_json_value(&source)
                .map_err(|error| format!("解析版本兼容库失败：{error}"))
                .and_then(|value| {
                    let count = json_entry_count(&value);
                    backup_db(&target, &backup_dir)?;
                    copy_local_db_file(&source, &target)?;
                    Ok(format!("版本兼容库已更新：{count} 条"))
                })
        }
        _ => Err(format!("未知的数据库：{key}")),
    };

    finish_db_update(&state, &task_id, outcome);
}

/// 外部库 ZIP 下载的大小上限（ADR 0015 D3）。
const EXTERNAL_DB_ARCHIVE_MAX_BYTES: u64 = 128 * 1024 * 1024;

/// `.http_cache.json` 与 Python 版同名键；`downloaded_at` 兼容字符串与数字。
#[derive(Debug, Default, Serialize, Deserialize)]
struct HttpCacheFile {
    #[serde(default)]
    etag: Option<String>,
    #[serde(default)]
    last_modified: Option<String>,
    #[serde(default)]
    downloaded_at: Option<serde_json::Value>,
}

fn read_http_cache(path: &std::path::Path) -> HttpCacheFile {
    let Ok(bytes) = std::fs::read(path) else {
        return HttpCacheFile::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn unique_download_suffix() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    format!("{nanos}_{}", std::process::id())
}

/// 任务进入终态（被用户取消）时通知 HTTP 客户端停止下载。
fn spawn_task_cancel_watcher(
    state: &AppState,
    task_id: &str,
    cancel: &CancelToken,
) -> tokio::task::JoinHandle<()> {
    let state = state.clone();
    let task_id = task_id.to_string();
    let cancel = cancel.clone();
    tokio::spawn(async move {
        loop {
            if !state.task_is_active(&task_id) {
                cancel.cancel();
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
}

/// `Configured URL` 外部库更新：检查缓存 → 下载 ZIP → 严格解压校验 →
/// 原子替换 `dbs/<仓库名>/` → 备份并写入 Rust 规范库（ADR 0015 P0 / P1）。
async fn run_external_db_download(state: AppState, task_id: String, download: ExternalDbDownload) {
    let label = download.kind.label();
    if state
        .update_task(
            &task_id,
            TaskStatus::Running,
            Some(2),
            format!("检查{label}缓存"),
        )
        .is_none()
    {
        return;
    }
    let cancel = CancelToken::new();
    let watcher = spawn_task_cancel_watcher(&state, &task_id, &cancel);
    let outcome = execute_external_db_download(&state, &task_id, &cancel, &download).await;
    watcher.abort();
    if !state.task_is_active(&task_id) {
        return;
    }
    finish_db_update(&state, &task_id, outcome);
}

async fn execute_external_db_download(
    state: &AppState,
    task_id: &str,
    cancel: &CancelToken,
    download: &ExternalDbDownload,
) -> Result<String, String> {
    let kind = download.kind;
    let label = kind.label();
    let dbs_dir = state.paths().dbs_dir();
    let backup_dir = state.paths().backups_dir().join("db");
    let repo_dir = dbs_dir.join(&download.repo_name);
    let cache_file = repo_dir.join(".http_cache.json");
    let canonical = kind.canonical_path(&dbs_dir);

    std::fs::create_dir_all(&dbs_dir).map_err(|error| format!("创建 dbs 目录失败：{error}"))?;

    // 只有仓库目录里已有目标文件时才发条件头；否则强制全量下载。
    let cached = if find_repo_target(kind, &repo_dir).is_some() {
        read_http_cache(&cache_file)
    } else {
        HttpCacheFile::default()
    };
    let conditional = riman_integrations::http::ConditionalHeaders {
        if_none_match: cached.etag.clone(),
        if_modified_since: cached.last_modified.clone(),
    };

    let client = riman_integrations::http::HttpClient::new(
        riman_integrations::http::HttpClientConfig::default(),
        cancel.clone(),
        None,
    )
    .map_err(|error| format!("初始化下载客户端失败：{error}"))?;

    let suffix = unique_download_suffix();
    let temp_zip = dbs_dir.join(format!(".{}_download_{suffix}.zip", download.repo_name));
    state.update_task(
        task_id,
        TaskStatus::Running,
        Some(15),
        format!("下载{label}压缩包"),
    );

    let outcome = client
        .download_to_file(
            &download.url,
            &conditional,
            EXTERNAL_DB_ARCHIVE_MAX_BYTES,
            &temp_zip,
        )
        .await;

    let result = match outcome {
        Ok(riman_integrations::http::DownloadOutcome::NotModified) => {
            if find_repo_target(kind, &repo_dir).is_none() {
                Err(format!("下载失败：服务器返回 304 但本地没有{label}缓存"))
            } else if canonical.is_file() {
                Ok(format!("{label}已是最新"))
            } else {
                // 规范库被手工删掉时，用已下载的仓库文件补回（社区规则不改 timestamp）。
                let backup_dir = backup_dir.clone();
                let repo_dir = repo_dir.clone();
                let canonical = canonical.clone();
                tokio::task::spawn_blocking(move || -> Result<String, String> {
                    let count =
                        import_repo_canonical(kind, &backup_dir, &repo_dir, &canonical, false)?;
                    Ok(format!("{label}已是最新（已导入 {count} 条）"))
                })
                .await
                .map_err(|error| format!("{label}导入任务异常：{error}"))?
            }
        }
        Ok(riman_integrations::http::DownloadOutcome::Downloaded(validators)) => {
            if state
                .update_task(
                    task_id,
                    TaskStatus::Running,
                    Some(40),
                    format!("校验并解压{label}"),
                )
                .is_none()
            {
                let _ = tokio::fs::remove_file(&temp_zip).await;
                return Err("操作已取消".to_string());
            }

            let extract_dir = dbs_dir.join(format!(".{}_extracting_{suffix}", download.repo_name));
            let old_dir = dbs_dir.join(format!(".{}_bak_{suffix}", download.repo_name));
            let worker_state = state.clone();
            let worker_task_id = task_id.to_string();
            let worker_cancel = cancel.clone();
            let temp_zip_worker = temp_zip.clone();
            let backup_dir_worker = backup_dir.clone();
            let repo_dir_worker = repo_dir.clone();
            let canonical_worker = canonical.clone();

            let applied = tokio::task::spawn_blocking(move || -> Result<usize, String> {
                let cleanup_extract = || {
                    let _ = std::fs::remove_dir_all(&extract_dir);
                };
                let apply = (|| -> Result<usize, String> {
                    std::fs::create_dir_all(&extract_dir)
                        .map_err(|error| format!("创建解压临时目录失败：{error}"))?;
                    riman_integrations::archive::extract_zip_strict(
                        &temp_zip_worker,
                        &extract_dir,
                        &riman_integrations::archive::DATABASE_ARCHIVE_LIMITS,
                    )
                    .map_err(|error| format!("解压{label}压缩包失败：{error}"))?;
                    riman_integrations::archive::unwrap_single_top_directory(&extract_dir)
                        .map_err(|error| format!("整理{label}目录失败：{error}"))?;

                    validate_repo_target(kind, &extract_dir)?;

                    if worker_cancel.is_cancelled() || !worker_state.task_is_active(&worker_task_id)
                    {
                        return Err("操作已取消".to_string());
                    }

                    let cache = HttpCacheFile {
                        etag: validators.etag.clone(),
                        last_modified: validators.last_modified.clone(),
                        downloaded_at: Some(serde_json::Value::from(crate::task::now_secs())),
                    };
                    let cache_bytes = serde_json::to_vec_pretty(&cache)
                        .map_err(|error| format!("序列化下载缓存失败：{error}"))?;
                    std::fs::write(extract_dir.join(".http_cache.json"), cache_bytes)
                        .map_err(|error| format!("写入下载缓存失败：{error}"))?;

                    // 规范库就在仓库目录里的库（UseThisInstead / rimworld-versions）
                    // 在替换目录前先备份旧文件。
                    if canonical_worker.starts_with(&repo_dir_worker) {
                        backup_db(&canonical_worker, &backup_dir_worker)?;
                    }
                    let had_old = repo_dir_worker.exists();
                    if had_old {
                        std::fs::rename(&repo_dir_worker, &old_dir)
                            .map_err(|error| format!("备份旧{label}仓库目录失败：{error}"))?;
                    }
                    if let Err(error) = std::fs::rename(&extract_dir, &repo_dir_worker) {
                        if had_old {
                            let _ = std::fs::rename(&old_dir, &repo_dir_worker);
                        }
                        return Err(format!("替换{label}仓库目录失败：{error}"));
                    }

                    let write_result = import_repo_canonical(
                        kind,
                        &backup_dir_worker,
                        &repo_dir_worker,
                        &canonical_worker,
                        true,
                    );
                    let count = match write_result {
                        Ok(count) => count,
                        Err(error) => {
                            let _ = std::fs::remove_dir_all(&repo_dir_worker);
                            if had_old {
                                let _ = std::fs::rename(&old_dir, &repo_dir_worker);
                            }
                            return Err(error);
                        }
                    };
                    if had_old {
                        let _ = std::fs::remove_dir_all(&old_dir);
                    }
                    Ok(count)
                })();
                if apply.is_err() {
                    cleanup_extract();
                }
                apply
            })
            .await
            .map_err(|error| format!("{label}更新任务异常：{error}"))?;

            match applied {
                Ok(count) => {
                    let _ = tokio::fs::remove_file(&temp_zip).await;
                    Ok(format!("{label}已更新：{count} 条"))
                }
                Err(error) => {
                    let _ = tokio::fs::remove_file(&temp_zip).await;
                    Err(error)
                }
            }
        }
        Err(error) => Err(format!("下载{label}失败：{error}")),
    };

    let _ = tokio::fs::remove_file(&temp_zip).await;
    result
}

/// `Configured git repository` 外部库更新：缺失时克隆到临时目录再移入，已有仓库走
/// `sync_repository`（fast-forward），随后校验并导入规范库（ADR 0015 P1）。
async fn run_external_db_git(state: AppState, task_id: String, git: ExternalDbGit) {
    let label = git.kind.label();
    if state
        .update_task(
            &task_id,
            TaskStatus::Running,
            Some(10),
            format!("同步{label} Git 仓库"),
        )
        .is_none()
    {
        return;
    }
    let cancel = CancelToken::new();
    let watcher = spawn_task_cancel_watcher(&state, &task_id, &cancel);
    let outcome = execute_external_db_git(&state, &task_id, &cancel, &git).await;
    watcher.abort();
    if !state.task_is_active(&task_id) {
        return;
    }
    finish_db_update(&state, &task_id, outcome);
}

async fn execute_external_db_git(
    state: &AppState,
    task_id: &str,
    cancel: &CancelToken,
    git: &ExternalDbGit,
) -> Result<String, String> {
    let kind = git.kind;
    let label = kind.label();
    let dbs_dir = state.paths().dbs_dir();
    let backup_dir = state.paths().backups_dir().join("db");
    let repo_dir = dbs_dir.join(&git.repo_name);
    let canonical = kind.canonical_path(&dbs_dir);
    let suffix = unique_download_suffix();
    let temp_clone = dbs_dir.join(format!(".{}_clone_{suffix}", git.repo_name));
    let worker_state = state.clone();
    let worker_task_id = task_id.to_string();
    let worker_cancel = cancel.clone();
    let repo_url = git.repo_url.clone();
    let temp_clone_worker = temp_clone.clone();
    std::fs::create_dir_all(&dbs_dir).map_err(|error| format!("创建 dbs 目录失败：{error}"))?;

    let result = tokio::task::spawn_blocking(move || -> Result<String, String> {
        // 规范库在仓库目录里时，同步前先备份旧版本。
        if canonical.starts_with(&repo_dir) {
            backup_db(&canonical, &backup_dir)?;
        }
        let mut sync_options = riman_integrations::git::sync::SyncOptions::new();
        sync_options.git =
            riman_integrations::git::GitOptions::default().with_cancel(worker_cancel.clone());

        let changed = if repo_dir.join(".git").is_dir() {
            if worker_cancel.is_cancelled() || !worker_state.task_is_active(&worker_task_id) {
                return Err("操作已取消".to_string());
            }
            match riman_integrations::git::sync::sync_repository(&repo_dir, &sync_options)
                .map_err(|error| format!("同步{label} Git 仓库失败：{error}"))?
            {
                riman_integrations::git::sync::SyncOutcome::Updated { .. } => true,
                riman_integrations::git::sync::SyncOutcome::UpToDate { .. }
                | riman_integrations::git::sync::SyncOutcome::Ahead { .. } => false,
            }
        } else if repo_dir.exists() {
            let is_empty = std::fs::read_dir(&repo_dir)
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(false);
            if !is_empty {
                return Err(format!(
                    "目标目录已存在且不是 Git 仓库：{}，请移走该目录或改用 Configured URL",
                    repo_dir.display()
                ));
            }
            let clone_options = riman_integrations::git::CloneOptions {
                depth: Some(1),
                git: riman_integrations::git::GitOptions::default()
                    .with_cancel(worker_cancel.clone()),
                ..Default::default()
            };
            riman_integrations::git::clone_repo(&repo_url, &repo_dir, &clone_options)
                .map_err(|error| format!("克隆{label} Git 仓库失败：{error}"))?;
            true
        } else {
            std::fs::create_dir_all(&dbs_dir)
                .map_err(|error| format!("创建 dbs 目录失败：{error}"))?;
            let clone_options = riman_integrations::git::CloneOptions {
                depth: Some(1),
                git: riman_integrations::git::GitOptions::default()
                    .with_cancel(worker_cancel.clone()),
                ..Default::default()
            };
            riman_integrations::git::clone_repo(&repo_url, &temp_clone_worker, &clone_options)
                .map_err(|error| format!("克隆{label} Git 仓库失败：{error}"))?;
            if worker_cancel.is_cancelled() || !worker_state.task_is_active(&worker_task_id) {
                let _ = std::fs::remove_dir_all(&temp_clone_worker);
                return Err("操作已取消".to_string());
            }
            if repo_dir.exists() {
                let _ = std::fs::remove_dir_all(&temp_clone_worker);
                return Err(format!(
                    "目标目录在克隆期间已出现：{}，请重试",
                    repo_dir.display()
                ));
            }
            if let Err(error) = std::fs::rename(&temp_clone_worker, &repo_dir) {
                let _ = std::fs::remove_dir_all(&temp_clone_worker);
                return Err(format!("放置{label}克隆仓库失败：{error}"));
            }
            true
        };

        if worker_cancel.is_cancelled() || !worker_state.task_is_active(&worker_task_id) {
            return Err("操作已取消".to_string());
        }
        if !changed && canonical.is_file() {
            return Ok(format!("{label}已是最新"));
        }
        let count = import_repo_canonical(kind, &backup_dir, &repo_dir, &canonical, changed)?;
        if changed {
            Ok(format!("{label}已更新：{count} 条"))
        } else {
            Ok(format!("{label}已是最新（已导入 {count} 条）"))
        }
    })
    .await
    .map_err(|error| format!("{label} Git 更新任务异常：{error}"))?;

    if result.is_err() {
        let _ = std::fs::remove_dir_all(&temp_clone);
    }
    result
}

fn json_entry_count(value: &serde_json::Value) -> usize {
    riman_core::db::json_entry_count(value)
}

fn copy_local_db_file(source: &std::path::Path, target: &std::path::Path) -> Result<(), String> {
    let bytes = std::fs::read(source).map_err(|error| format!("读取来源文件失败：{error}"))?;
    riman_core::fs::atomic_write(target, &bytes)
        .map_err(|error| format!("写入数据库文件失败：{error}"))
}

/// 在解压目录 / 仓库目录里定位目标文件。NoVersionWarning 仓库按版本子目录存放，
/// 优先根目录文件，否则取版本号最高的 `<主>.<次>/ModIdsToFix.xml`。
fn find_repo_target(
    kind: ExternalDbKind,
    repo_dir: &std::path::Path,
) -> Option<std::path::PathBuf> {
    if kind == ExternalDbKind::NoVersionWarning {
        return find_no_version_warning_file(repo_dir);
    }
    let file = repo_dir.join(kind.file_name());
    file.is_file().then_some(file)
}

fn find_no_version_warning_file(repo_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let root = repo_dir.join("ModIdsToFix.xml");
    if root.is_file() {
        return Some(root);
    }
    let entries = std::fs::read_dir(repo_dir).ok()?;
    let mut candidates: Vec<((u64, u64), std::path::PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let mut parts = name.split('.');
        let (Some(major), Some(minor), None) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(major), Ok(minor)) = (major.parse::<u64>(), minor.parse::<u64>()) else {
            continue;
        };
        let candidate = path.join("ModIdsToFix.xml");
        if candidate.is_file() {
            candidates.push(((major, minor), candidate));
        }
    }
    candidates.sort_by_key(|(version, _)| *version);
    candidates.pop().map(|(_, path)| path)
}

fn repo_target_missing_message(kind: ExternalDbKind) -> String {
    match kind {
        ExternalDbKind::CommunityRules => {
            "压缩包内缺少 communityRules.json（需位于仓库根目录或单层包装顶层）".to_string()
        }
        ExternalDbKind::NoVersionWarning => {
            "压缩包内缺少 ModIdsToFix.xml（需位于仓库根目录或 <主版本.次版本>/ 子目录）".to_string()
        }
        ExternalDbKind::UseThisInstead => "压缩包内缺少 replacements.json.gz".to_string(),
        ExternalDbKind::RimworldVersions => "压缩包内缺少 rimworld_versions.json".to_string(),
    }
}

fn validate_repo_target(kind: ExternalDbKind, dir: &std::path::Path) -> Result<usize, String> {
    let file = find_repo_target(kind, dir).ok_or_else(|| repo_target_missing_message(kind))?;
    match kind {
        ExternalDbKind::CommunityRules => riman_core::db::load_external_rules(&file)
            .map(|rules| rules.len())
            .map_err(|error| format!("解析社区规则失败：{error}")),
        ExternalDbKind::NoVersionWarning => riman_core::db::load_mod_ids_to_fix(&file)
            .map(|ids| ids.len())
            .map_err(|error| format!("解析免版本警告名单失败：{error}")),
        ExternalDbKind::UseThisInstead => riman_core::db::load_replacements(&file)
            .map(|replacements| replacements.len())
            .map_err(|error| format!("解析 Use This Instead 库失败：{error}")),
        ExternalDbKind::RimworldVersions => riman_core::db::read_json_value(&file)
            .map(|value| json_entry_count(&value))
            .map_err(|error| format!("解析版本兼容库失败：{error}")),
    }
}

/// 把仓库目录里的目标文件导入 Rust 规范库。`update=true` 时社区规则重盖 timestamp；
/// `false` 用于 304 / UpToDate 后补回缺失规范库，保留文件原 timestamp（ADR 0015 D2）。
fn import_repo_canonical(
    kind: ExternalDbKind,
    backup_dir: &std::path::Path,
    repo_dir: &std::path::Path,
    canonical: &std::path::Path,
    update: bool,
) -> Result<usize, String> {
    let file = find_repo_target(kind, repo_dir).ok_or_else(|| repo_target_missing_message(kind))?;
    match kind {
        ExternalDbKind::CommunityRules => {
            let mut rules = riman_core::db::load_external_rules(&file)
                .map_err(|error| format!("解析社区规则失败：{error}"))?;
            if update {
                rules.timestamp = crate::task::now_secs() as i64;
            }
            backup_db(canonical, backup_dir)?;
            riman_core::db::save_external_rules(canonical, &rules)
                .map_err(|error| format!("写入社区规则失败：{error}"))?;
            Ok(rules.len())
        }
        ExternalDbKind::NoVersionWarning => {
            let ids = riman_core::db::load_mod_ids_to_fix(&file)
                .map_err(|error| format!("解析免版本警告名单失败：{error}"))?;
            backup_db(canonical, backup_dir)?;
            riman_core::db::write_mod_ids_to_fix(canonical, &ids)
                .map_err(|error| format!("写入免版本警告名单失败：{error}"))?;
            Ok(ids.len())
        }
        ExternalDbKind::UseThisInstead => {
            let replacements = riman_core::db::load_replacements(&file)
                .map_err(|error| format!("解析 Use This Instead 库失败：{error}"))?;
            if canonical != file {
                backup_db(canonical, backup_dir)?;
                copy_local_db_file(&file, canonical)?;
            }
            Ok(replacements.len())
        }
        ExternalDbKind::RimworldVersions => {
            let value = riman_core::db::read_json_value(&file)
                .map_err(|error| format!("解析版本兼容库失败：{error}"))?;
            if canonical != file {
                backup_db(canonical, backup_dir)?;
                copy_local_db_file(&file, canonical)?;
            }
            Ok(json_entry_count(&value))
        }
    }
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

    let api = match riman_integrations::steam::public_api::SteamPublicApi::new(
        state.steam_base(),
        riman_integrations::http::HttpClientConfig::default(),
        riman_integrations::CancelToken::new(),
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
async fn build_steam_with_task_progress(
    state: &AppState,
    task_id: &str,
    config: SteamBuildConfig,
) -> Result<crate::db_build::SteamBuildReport, String> {
    let cancel = CancelToken::new();
    let watcher = spawn_task_cancel_watcher(state, task_id, &cancel);
    let progress_state = state.clone();
    let progress_task = task_id.to_string();
    let progress_cancel = cancel.clone();
    let result = build_steam_db_with_cancel(config, cancel, move |progress| {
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
    watcher.abort();
    result
}

async fn run_steam_full_update(state: AppState, task_id: String, options: SteamFullOptions) {
    if state
        .update_task(&task_id, TaskStatus::Running, Some(1), "连接 Steam WebAPI")
        .is_none()
    {
        return;
    }

    let mut config = SteamBuildConfig::new(options.api_key);
    config.base_url = state.steam_base();
    config.expiry_secs = options.expiry_secs;
    config.include_dlc_deps = options.include_dlc_deps;

    let built = build_steam_with_task_progress(&state, &task_id, config).await;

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
    details: &[riman_integrations::steam::webapi::PublishedFileDetails],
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
            invalidate_db_status_cache(&state.paths().dbs_dir());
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
/// `GET /api/logs/crash-report`：Player.log 崩溃归因与最近变更（只读，ADR 0038）。
///
/// 日志缺失返回 `200 + available=false / status=unavailable`；读取 IO 错误返回 500；
/// 只读模式不受影响；响应只含脱敏证据行与 path_hash，不含绝对路径。
pub async fn crash_report(
    State(state): State<AppState>,
) -> Result<Json<riman_core::crash_report::CrashReport>, ApiError> {
    let log_path = state.player_log();
    let mods = state.mods();
    let active_order = state.active_order();
    let backups_dir = state.paths().backups_dir().join("mods_config");
    let saves_dir = crate::saves::saves_dir(&state);
    let report = tokio::task::spawn_blocking(move || {
        riman_core::crash_report::build_crash_report(
            log_path.as_deref(),
            &mods,
            &active_order,
            &backups_dir,
            saves_dir.as_deref(),
        )
    })
    .await
    .map_err(|error| ApiError::internal(format!("分析 Player.log 失败：{error}")))?
    .map_err(|error| ApiError::internal(format!("分析 Player.log 失败：{error}")))?;
    Ok(Json(report))
}

pub async fn player_log(
    State(state): State<AppState>,
    Query(query): Query<PlayerLogQuery>,
) -> Result<Json<riman_core::PlayerLogReport>, ApiError> {
    let tail = query.tail.unwrap_or(5000).clamp(100, 20_000);
    let Some(path) = state.player_log() else {
        return Ok(Json(riman_core::PlayerLogReport::missing(
            std::path::Path::new("Player.log"),
        )));
    };
    let report = tokio::task::spawn_blocking(move || riman_core::analyze_player_log(&path, tail))
        .await
        .map_err(|error| ApiError::internal(format!("读取 Player.log 失败：{error}")))?
        .map_err(|error| ApiError::internal(format!("读取 Player.log 失败：{error}")))?;
    Ok(Json(report))
}

#[cfg(test)]
mod sort_rules_tests {
    use super::*;

    #[test]
    fn external_incompatible_with_is_not_consumed_by_sorter_rules() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("riman-sort-rules-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let document = r#"{
            "timestamp": 1,
            "rules": {
                "author.mod": {
                    "loadAfter": { "base.mod": { "name": "Base", "comment": ["note"] } },
                    "incompatibleWith": { "other.mod": { "name": "Other" } },
                    "loadTop": { "value": true }
                }
            }
        }"#;
        std::fs::write(dir.join("communityRules.json"), document).expect("write rules");

        let (community, user) = load_sort_rules(&dir).expect("load sort rules");
        let rule = community
            .get(&PackageId::new("author.mod"))
            .expect("converted rule");
        assert!(rule.load_after.contains(&PackageId::new("base.mod")));
        assert!(rule.load_before.is_empty());
        assert!(rule.load_top);
        assert!(!rule.load_bottom);
        assert!(user.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod db_status_cache_tests {
    use super::*;

    #[test]
    fn cache_hits_by_fingerprint_and_invalidates_when_file_changes() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("riman-dbs-cache-{}-{unique}", std::process::id()));
        let dbs_dir = root.join("dbs");
        let backup_dir = root.join("backups").join("db");
        std::fs::create_dir_all(&dbs_dir).expect("temp dbs dir");
        let sample = include_str!("../../core/tests/fixtures/steamdb-sample.json");
        let steam = dbs_dir.join("steamDB.json");
        std::fs::write(&steam, sample).expect("write steam db");

        let first = load_db_statuses_cached(&dbs_dir, &backup_dir);
        assert_eq!(first[0].key, "steam");
        assert_eq!(first[0].version, 0);
        let second = load_db_statuses_cached(&dbs_dir, &backup_dir);
        assert_eq!(second[0].version, 0);
        assert_eq!(first[0].entries, second[0].entries);

        // 文件内容变化（长度变化）→ 指纹失效，重新解析出新版本。
        let changed = sample.replace("\"version\": 0", "\"version\": 70");
        std::fs::write(&steam, changed).expect("rewrite steam db");
        let refreshed = load_db_statuses_cached(&dbs_dir, &backup_dir);
        assert_eq!(refreshed[0].version, 70);

        // 写操作主动失效：清掉缓存条目，下一次读取重新入表。
        invalidate_db_status_cache(&dbs_dir);
        {
            let guard = db_status_cache()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            assert!(!guard.contains_key(&dbs_dir));
        }
        let reloaded = load_db_statuses_cached(&dbs_dir, &backup_dir);
        assert_eq!(reloaded[0].version, 70);
        let guard = db_status_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert!(guard.contains_key(&dbs_dir));
        drop(guard);

        let _ = std::fs::remove_dir_all(&root);
    }
}
