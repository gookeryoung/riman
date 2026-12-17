//! `POST /api/mods/delete`：批量删除模组（ADR 0020）。
//!
//! 领域规则在 `rimsort_core::delete_mod_dir`：只允许删除当前实例模组根目录的直接
//! 子目录，官方内容（Ludeon）一律跳过。本模块负责：
//! - HTTP 校验与只读 / Steamworks 门控（门控在删文件之前完成）；
//! - 删除成功后按 `aux_db_time_limit` 清理 / 标记 aux 记录；
//! - SteamCMD 模组按 `steamcmd_auto_clear_depot_cache` 调 `acf_ops::purge_mods`；
//! - 重扫当前实例、保留内存激活顺序并推 `mods_changed`；
//! - `delete_unsubscribe` / `delete_resubscribe` 在删除成功后提交 `steamworks` 任务
//!   （复用 `/api/steam/unsubscribe` / `/api/steam/resubscribe` 的门控与任务骨架）。

use std::path::PathBuf;

use axum::Json;
use axum::extract::State;
use rimsort_core::settings::SettingsStore;
use rimsort_core::{
    AuxStore, DeleteAction, DeleteError, Instance, ListedMod, ModType, Paths, delete_mod_dir,
};
use rimsort_integrations::steam::{acf_ops, validate_published_file_id};
use serde::Serialize;
use serde_json::Value;

use crate::error::ApiError;
use crate::event::ServerEvent;
use crate::instance::{self, InstanceBootstrap};
use crate::state::AppState;
use crate::steam;

/// 单条失败 / 跳过的原因（`id` 为 `path_hash`，不含真实路径）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModDeleteFailure {
    pub id: String,
    pub reason: String,
}

/// `POST /api/mods/delete` 响应（前端 `ModDeleteResult`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModDeleteResult {
    /// 删除成功的 `path_hash`（保持请求顺序）。
    pub deleted: Vec<String>,
    pub failed: Vec<ModDeleteFailure>,
    /// 按规则不参与删除的条目（如官方内容 `official_expansion`）。
    pub skipped: Vec<ModDeleteFailure>,
    /// 删除后提交的 `steamworks` 任务 id；未提交时为 `null`。
    pub subscription_task_id: Option<String>,
    /// 非致命告警（ACF 清理 / 订阅任务提交失败等）。
    pub warning: Option<String>,
}

struct DeleteRequest {
    action: DeleteAction,
    ids: Vec<String>,
}

struct DiskOutcome {
    deleted: Vec<String>,
    failed: Vec<ModDeleteFailure>,
    skipped: Vec<ModDeleteFailure>,
    /// 可联动取消 / 重新订阅的 Workshop id（仅整目录删除成功的模组）。
    steam_pfids: Vec<String>,
    purge_warning: Option<String>,
}

fn parse_request(body: &Value) -> Result<DeleteRequest, String> {
    let Some(map) = body.as_object() else {
        return Err("请求体必须是 JSON 对象".to_string());
    };
    if let Some(key) = map
        .keys()
        .find(|key| !matches!(key.as_str(), "ids" | "action"))
    {
        return Err(format!("未知字段：{key}"));
    }
    let Some(action) = map.get("action").and_then(Value::as_str) else {
        return Err("缺少字符串字段 action".to_string());
    };
    let Some(action) = DeleteAction::parse(action) else {
        return Err(
            "action 只接受 delete / delete_keep_dds / delete_dds_only / delete_unsubscribe / delete_resubscribe"
                .to_string(),
        );
    };
    let Some(items) = map.get("ids").and_then(Value::as_array) else {
        return Err("缺少字符串数组字段 ids".to_string());
    };
    let mut ids: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        let Some(id) = item.as_str() else {
            return Err("ids 的元素必须是字符串".to_string());
        };
        if id.is_empty() {
            return Err("ids 不能包含空字符串".to_string());
        }
        if !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_string());
        }
    }
    if ids.is_empty() {
        return Err("ids 不能为空".to_string());
    }
    Ok(DeleteRequest { action, ids })
}

fn failure(item: &ListedMod, reason: &str) -> ModDeleteFailure {
    ModDeleteFailure {
        id: item.path_hash.clone(),
        reason: reason.to_string(),
    }
}

pub(crate) fn is_official_expansion(item: &ListedMod) -> bool {
    if item.mod_type == ModType::Ludeon {
        return true;
    }
    item.package_id().is_some_and(|id| {
        id.as_str()
            .to_ascii_lowercase()
            .starts_with("ludeon.rimworld")
    })
}

fn allowed_roots(instance: &Instance) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for raw in [
        instance.local_folder.trim(),
        instance.workshop_folder.trim(),
    ] {
        if !raw.is_empty() {
            roots.push(PathBuf::from(raw));
        }
    }
    let steamcmd = instance.steamcmd_install_path.trim();
    if !steamcmd.is_empty() {
        roots.push(steam::steamcmd_workshop_content_dir(&PathBuf::from(
            steamcmd,
        )));
    }
    roots
}

/// 删除成功后按 `aux_db_time_limit` 更新 aux 库（对齐 Python 版 `delete_mod_from_aux_db`）：
/// `< 0` 保留，`0` 删除，`> 0` 标记 outdated。
fn update_aux_db(paths: &Paths, limit: i64, deleted_paths: &[String]) -> Result<(), String> {
    if limit < 0 || deleted_paths.is_empty() {
        return Ok(());
    }
    let store = AuxStore::open(paths.dbs_dir().join("aux.db")).map_err(|e| e.to_string())?;
    for path in deleted_paths {
        if limit == 0 {
            store.delete(path).map_err(|e| e.to_string())?;
        } else if store.get(path).map_err(|e| e.to_string())?.is_some() {
            store.set_outdated(path, true).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// SteamCMD 模组整目录删除后清理 ACF / depotcache（ADR 0018 D2）。
fn purge_steamcmd(instance: &Instance, pfids: &[String]) -> Option<String> {
    if pfids.is_empty() || !instance.steamcmd_auto_clear_depot_cache {
        return None;
    }
    let raw = instance.steamcmd_install_path.trim();
    if raw.is_empty() {
        return None;
    }
    let install_dir = PathBuf::from(raw);
    if !install_dir.is_absolute() {
        return Some("SteamCMD 内容目录不是绝对路径，未清理其 ACF 记录".to_string());
    }
    let acf_path = steam::steamcmd_acf_path(&install_dir);
    let depotcache = steam::steamcmd_depotcache_dir(&install_dir);
    match acf_ops::purge_mods(&acf_path, pfids, Some(&depotcache)) {
        Ok(report) if report.skipped => {
            Some("SteamCMD ACF 缺失或无法解析，未清理其记录".to_string())
        }
        Ok(_) => None,
        Err(error) => {
            tracing::warn!(%error, "删除模组后清理 SteamCMD ACF 失败");
            Some("清理 SteamCMD ACF 失败，旧记录保持不变".to_string())
        }
    }
}

fn delete_on_disk(
    paths: &Paths,
    targets: &[ListedMod],
    action: DeleteAction,
) -> Result<DiskOutcome, ApiError> {
    let store = SettingsStore::new(paths.clone());
    let loaded = store
        .load()
        .map_err(|error| ApiError::internal(format!("读取设置失败：{error}")))?;
    let mut settings = loaded.settings;
    settings.ensure_instance_defaults(paths.root());
    let Some(instance) = settings.active_instance().cloned() else {
        return Err(ApiError::conflict("当前没有可用实例，无法定位模组目录"));
    };
    let roots = allowed_roots(&instance);
    let mut outcome = DiskOutcome {
        deleted: Vec::new(),
        failed: Vec::new(),
        skipped: Vec::new(),
        steam_pfids: Vec::new(),
        purge_warning: None,
    };
    let mut deleted_paths: Vec<String> = Vec::new();
    let mut purge_eligible_pfids: Vec<String> = Vec::new();

    for item in targets {
        if is_official_expansion(item) {
            outcome.skipped.push(failure(item, "official_expansion"));
            continue;
        }
        match delete_mod_dir(&item.path, &roots, action) {
            Ok(result) => {
                outcome.deleted.push(item.path_hash.clone());
                deleted_paths.push(item.path.to_string_lossy().into_owned());
                if !result.removed_dir {
                    // keep_dds / dds_only 只删了部分文件：不触发整模组级的 Steam 联动。
                    continue;
                }
                let valid_pfid = item
                    .published_file_id
                    .as_deref()
                    .filter(|pfid| validate_published_file_id(pfid).is_ok());
                if let Some(pfid) = valid_pfid
                    && action.is_steam_action()
                    && !outcome.steam_pfids.iter().any(|seen| seen == pfid)
                {
                    outcome.steam_pfids.push(pfid.to_string());
                }
                if item.mod_type == ModType::SteamCmd
                    && let Some(pfid) = valid_pfid
                    && !purge_eligible_pfids.iter().any(|seen| seen == pfid)
                {
                    purge_eligible_pfids.push(pfid.to_string());
                }
            }
            Err(DeleteError::Missing) => outcome.failed.push(failure(item, "missing")),
            Err(DeleteError::NotAllowed) => outcome.failed.push(failure(item, "not_allowed")),
            Err(DeleteError::Io) => outcome.failed.push(failure(item, "io_error")),
        }
    }

    if action != DeleteAction::DeleteDdsOnly
        && !deleted_paths.is_empty()
        && let Err(_error) = update_aux_db(paths, settings.aux_db_time_limit, &deleted_paths)
    {
        tracing::warn!("删除模组后更新 aux 元数据失败");
    }
    outcome.purge_warning = purge_steamcmd(&instance, &purge_eligible_pfids);
    Ok(outcome)
}

/// `POST /api/mods/delete`：批量删除模组。
///
/// body `{ action, ids: string[] }`（未知字段 / 空列表 / 非法 action `400`）；
/// 任一 id 不存在 `404`；设置只读 `409`；带 Steam 联动但所选模组没有有效
/// `published_file_id`、Steamworks 未就绪 `400`；已有未终态 `steamworks` 任务 `409`。
/// 全部校验在删文件之前完成：失败时磁盘保持原样。
pub async fn delete_mods(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<ModDeleteResult>, ApiError> {
    let request = parse_request(&body).map_err(ApiError::invalid_request)?;
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.clone().unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }

    let mut targets = Vec::with_capacity(request.ids.len());
    for id in &request.ids {
        let Some(item) = state.find_mod(id) else {
            return Err(ApiError::not_found("模组不存在或已被删除"));
        };
        targets.push(item);
    }

    if request.action.is_steam_action() {
        let has_pfid = targets.iter().any(|item| {
            item.published_file_id
                .as_deref()
                .is_some_and(|pfid| validate_published_file_id(pfid).is_ok())
        });
        if !has_pfid {
            return Err(ApiError::invalid_request(
                "所选模组都没有有效的 Workshop 编号，无法联动取消 / 重新订阅",
            ));
        }
        state
            .require_steamworks()
            .map_err(ApiError::invalid_request)?;
        if state
            .tasks()
            .iter()
            .any(|task| task.kind == "steamworks" && !task.status.is_terminal())
        {
            return Err(ApiError::conflict("已有订阅类任务进行中"));
        }
    }

    let paths = state.paths().clone();
    let action = request.action;
    let (outcome, rescanned) = tokio::task::spawn_blocking(move || {
        let outcome = delete_on_disk(&paths, &targets, action)?;
        let rescanned = if outcome.deleted.is_empty() {
            None
        } else {
            match instance::rescan_current(&paths) {
                Ok(boot) => boot,
                Err(error) => {
                    tracing::warn!(%error, "删除模组后重扫失败，按内存列表剔除");
                    None
                }
            }
        };
        Ok::<_, ApiError>((outcome, rescanned))
    })
    .await
    .map_err(|error| ApiError::internal(format!("删除模组失败：{error}")))??;

    if !outcome.deleted.is_empty() {
        apply_rescan(&state, rescanned, &outcome.deleted);
        state.emit(ServerEvent::ModsChanged {
            lists: vec!["active".to_string(), "inactive".to_string()],
        });
    }

    let mut subscription_task_id = None;
    let mut warning = outcome.purge_warning;
    if action.is_steam_action() && !outcome.steam_pfids.is_empty() {
        let payload = serde_json::json!({ "pfids": outcome.steam_pfids });
        let result = match action {
            DeleteAction::DeleteUnsubscribe => {
                steam::unsubscribe(State(state.clone()), Json(payload)).await
            }
            DeleteAction::DeleteResubscribe => {
                steam::resubscribe(State(state.clone()), Json(payload)).await
            }
            _ => unreachable!("is_steam_action 只包含 unsubscribe / resubscribe"),
        };
        match result {
            Ok((_, Json(task_ref))) => subscription_task_id = Some(task_ref.task_id),
            Err(error) => {
                let message = format!("模组已删除，但未能启动 Steam 订阅任务：{}", error.message);
                warning = Some(match warning {
                    Some(existing) => format!("{existing}；{message}"),
                    None => message,
                });
            }
        }
    }

    Ok(Json(ModDeleteResult {
        deleted: outcome.deleted,
        failed: outcome.failed,
        skipped: outcome.skipped,
        subscription_task_id,
        warning,
    }))
}

fn apply_rescan(state: &AppState, rescanned: Option<InstanceBootstrap>, deleted: &[String]) {
    if let Some(boot) = rescanned {
        if let Some(runtime) = boot.instance {
            state.set_instance(runtime);
        }
        state.replace_mods_keep_active(boot.mods);
        return;
    }
    let remaining: Vec<ListedMod> = state
        .mods()
        .into_iter()
        .filter(|item| !deleted.iter().any(|id| id == &item.path_hash))
        .collect();
    state.replace_mods_keep_active(remaining);
}
