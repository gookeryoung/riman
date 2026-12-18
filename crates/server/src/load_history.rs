//! 加载耗时历史与新增模组开销估算的 HTTP 层（ADR 0042 F9）。
//!
//! 只读解析 `Player.log` 头部，结果落 `dbs/aux.db` 的 `load_time_history` 表；
//! 所有响应不含日志路径与模组名称以外的信息（H12）。

use std::collections::{BTreeMap, HashMap};

use axum::Json;
use axum::extract::{Query, State};
use riman_core::load_time::{
    LOAD_TIME_RETENTION, LoadTimeEntry, LoadTimeInsert, ParseOutcome, estimate_mod_costs,
    parse_load_time,
};
use riman_core::{AuxStore, ListedMod};
use serde::{Deserialize, Serialize};

use crate::state::AppState;
use crate::{ApiError, task::now_secs};

const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;
const MAX_DIFF_REFS: usize = 20;

#[derive(Debug, Clone, Serialize)]
pub struct LoadModRef {
    pub id: String,
    pub name: String,
    pub package_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SyncEntry {
    pub id: i64,
    pub captured_at: i64,
    pub duration_ms: i64,
    pub mod_count: i64,
}

#[derive(Debug, Serialize)]
pub struct SyncResponse {
    pub recorded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<SyncEntry>,
}

#[derive(Debug, Serialize)]
pub struct LoadHistoryEntryView {
    pub id: i64,
    pub captured_at: i64,
    pub duration_ms: i64,
    pub mod_count: i64,
    pub added_count: usize,
    pub removed_count: usize,
    pub added: Vec<LoadModRef>,
    pub removed: Vec<LoadModRef>,
}

#[derive(Debug, Serialize)]
pub struct ModEstimateView {
    pub package_id: String,
    pub name: String,
    pub installed: bool,
    pub sample_count: usize,
    pub median_delta_ms: i64,
}

#[derive(Debug, Serialize)]
pub struct LoadHistoryResponse {
    pub available: bool,
    pub total: usize,
    pub entries: Vec<LoadHistoryEntryView>,
    pub mod_estimates: Vec<ModEstimateView>,
}

#[derive(Debug, Deserialize)]
pub struct LoadHistoryQuery {
    pub limit: Option<i64>,
}

fn read_only_error(state: &AppState) -> Option<ApiError> {
    let health = state.settings_health();
    if !health.read_only {
        return None;
    }
    let reason = health.reason.unwrap_or_default();
    Some(ApiError::conflict(format!("设置处于只读模式：{reason}")))
}

/// `POST /api/load-history/sync`：解析当前 Player.log 并幂等写入历史。
pub async fn sync(State(state): State<AppState>) -> Result<Json<SyncResponse>, ApiError> {
    if let Some(error) = read_only_error(&state) {
        return Err(error);
    }
    let Some(log_path) = state.player_log() else {
        return Ok(Json(SyncResponse {
            recorded: false,
            reason: Some("log_unavailable"),
            entry: None,
        }));
    };
    let outcome = tokio::task::spawn_blocking(move || parse_load_time(&log_path))
        .await
        .map_err(|error| ApiError::internal(format!("读取加载耗时失败：{error}")))?;
    let sample = match outcome {
        ParseOutcome::Skipped(reason) => {
            return Ok(Json(SyncResponse {
                recorded: false,
                reason: Some(reason.as_str()),
                entry: None,
            }));
        }
        ParseOutcome::Sample(sample) => sample,
    };
    let active_mods = state.mods_in_active_order();
    let mod_ids: Vec<String> = active_mods
        .iter()
        .filter_map(|item| item.package_id().map(|id| id.as_str().to_string()))
        .collect();
    let mod_count = i64::try_from(mod_ids.len()).unwrap_or(i64::MAX);
    let duration_ms = i64::try_from(sample.duration_ms).unwrap_or(i64::MAX);
    let captured_at = i64::try_from(now_secs()).unwrap_or(i64::MAX);
    let insert = LoadTimeInsert {
        launch_id: sample.launch_id,
        captured_at,
        duration_ms,
        mod_count,
        mod_ids,
    };
    let db_path = state.paths().dbs_dir().join("aux.db");
    let (recorded, entry) = tokio::task::spawn_blocking(move || {
        let store = AuxStore::open(&db_path).map_err(|_| ApiError::internal("打开辅助库失败"))?;
        let inserted = store
            .insert_load_time(&insert)
            .map_err(|_| ApiError::internal("写入加载耗时记录失败"))?;
        if !inserted {
            return Ok::<_, ApiError>((false, None));
        }
        let row = store
            .load_time_history(1)
            .ok()
            .and_then(|rows| rows.into_iter().next());
        Ok((
            true,
            row.map(|item| SyncEntry {
                id: item.id,
                captured_at: item.captured_at,
                duration_ms: item.duration_ms,
                mod_count: item.mod_count,
            }),
        ))
    })
    .await
    .map_err(|error| ApiError::internal(format!("写入加载耗时记录失败：{error}")))??;
    if !recorded {
        return Ok(Json(SyncResponse {
            recorded: false,
            reason: Some("duplicate"),
            entry: None,
        }));
    }
    Ok(Json(SyncResponse {
        recorded: true,
        reason: None,
        entry,
    }))
}

fn mod_map(mod_ids: &[String]) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for id in mod_ids {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            continue;
        }
        map.entry(trimmed.to_ascii_lowercase())
            .or_insert_with(|| trimmed.to_string());
    }
    map
}

fn load_mod_ref(package_id: &str, names: &HashMap<String, String>) -> LoadModRef {
    let key = package_id.to_ascii_lowercase();
    let name = names
        .get(&key)
        .cloned()
        .unwrap_or_else(|| package_id.to_string());
    LoadModRef {
        id: package_id.to_string(),
        name,
        package_id: Some(package_id.to_string()),
    }
}

fn diff_entries(
    previous: &LoadTimeEntry,
    current: &LoadTimeEntry,
    names: &HashMap<String, String>,
) -> (usize, usize, Vec<LoadModRef>, Vec<LoadModRef>) {
    let prev = mod_map(&previous.mod_ids);
    let cur = mod_map(&current.mod_ids);
    let added_ids: Vec<&String> = cur
        .iter()
        .filter(|(key, _)| !prev.contains_key(*key))
        .map(|(_, id)| id)
        .collect();
    let removed_ids: Vec<&String> = prev
        .iter()
        .filter(|(key, _)| !cur.contains_key(*key))
        .map(|(_, id)| id)
        .collect();
    let added_count = added_ids.len();
    let removed_count = removed_ids.len();
    let added = added_ids
        .into_iter()
        .take(MAX_DIFF_REFS)
        .map(|id| load_mod_ref(id, names))
        .collect();
    let removed = removed_ids
        .into_iter()
        .take(MAX_DIFF_REFS)
        .map(|id| load_mod_ref(id, names))
        .collect();
    (added_count, removed_count, added, removed)
}

fn installed_names(mods: &[ListedMod]) -> HashMap<String, String> {
    let mut names = HashMap::new();
    for item in mods {
        if let Some(id) = item.package_id() {
            names
                .entry(id.key().to_string())
                .or_insert_with(|| item.name().to_string());
        }
    }
    names
}

/// `GET /api/load-history?limit=50`：最近记录（含相邻差集）与前 10 新增开销估算。
pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<LoadHistoryQuery>,
) -> Result<Json<LoadHistoryResponse>, ApiError> {
    let limit = query
        .limit
        .unwrap_or(DEFAULT_LIMIT as i64)
        .clamp(1, MAX_LIMIT as i64) as usize;
    let db_path = state.paths().dbs_dir().join("aux.db");
    let exists = db_path.is_file();
    let loaded = if exists {
        tokio::task::spawn_blocking(move || {
            let store = match AuxStore::open_read_only(&db_path) {
                Ok(store) => store,
                Err(_) => return (false, Vec::new()),
            };
            match store.load_time_history(LOAD_TIME_RETENTION) {
                Ok(rows) => (true, rows),
                Err(_) => (false, Vec::new()),
            }
        })
        .await
        .map_err(|error| ApiError::internal(format!("读取加载耗时历史失败：{error}")))?
    } else {
        (false, Vec::new())
    };
    let (available, all) = loaded;
    let names = installed_names(&state.mods());
    let total = all.len();
    let start = total.saturating_sub(limit);
    let mut entries = Vec::with_capacity(total.saturating_sub(start));
    for (index, entry) in all.iter().enumerate().skip(start) {
        let (added_count, removed_count, added, removed) = if index == 0 {
            (0, 0, Vec::new(), Vec::new())
        } else {
            diff_entries(&all[index - 1], entry, &names)
        };
        entries.push(LoadHistoryEntryView {
            id: entry.id,
            captured_at: entry.captured_at,
            duration_ms: entry.duration_ms,
            mod_count: entry.mod_count,
            added_count,
            removed_count,
            added,
            removed,
        });
    }
    let mod_estimates = estimate_mod_costs(&all)
        .into_iter()
        .map(|estimate| {
            let key = estimate.package_id.to_ascii_lowercase();
            let name = names
                .get(&key)
                .cloned()
                .unwrap_or_else(|| estimate.package_id.clone());
            ModEstimateView {
                package_id: estimate.package_id,
                name,
                installed: names.contains_key(&key),
                sample_count: estimate.sample_count,
                median_delta_ms: estimate.median_delta_ms,
            }
        })
        .collect();
    Ok(Json(LoadHistoryResponse {
        available,
        total,
        entries,
        mod_estimates,
    }))
}
