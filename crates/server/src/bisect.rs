//! 二分排查坏模组的 HTTP 层（ADR 0042 F8）。
//!
//! 状态机在 core 纯函数里；这里只负责装配、会话文件原子读写、内存激活列表切换与
//! 互斥守卫。响应只含 `path_hash`、名称与 `package_id`，不含绝对路径（H12）。

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use riman_core::bisect::{
    BisectAnswer, BisectCandidate, BisectContext, BisectError, BisectOutcome, BisectSession,
    BisectStart, BisectStep, answer_bisect, read_session_file, remove_session_file,
    save_session_file, start_bisect,
};
use riman_core::{ListedMod, is_official_mod};
use serde::Serialize;
use serde_json::Value;

use crate::event::ServerEvent;
use crate::state::AppState;
use crate::{ApiError, task::now_secs};

const SESSION_FILE_NAME: &str = "bisect.json";

#[derive(Debug, Clone, Serialize)]
pub struct ModRef {
    pub id: String,
    pub name: String,
    pub package_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BisectResultView {
    pub kind: &'static str,
    pub mods: Vec<ModRef>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BisectSessionView {
    pub id: String,
    pub instance_name: Option<String>,
    pub started_at: u64,
    pub round_number: u32,
    pub total_candidates: usize,
    pub remaining_count: usize,
    pub disabled: Vec<ModRef>,
    pub remaining: Vec<ModRef>,
    pub test_active: Vec<ModRef>,
    pub result: Option<BisectResultView>,
}

#[derive(Debug, Serialize)]
pub struct BisectGetResponse {
    pub active: bool,
    pub session: Option<BisectSessionView>,
}

#[derive(Debug, Serialize)]
pub struct BisectAnswerResponse {
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<BisectSessionView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<BisectResultView>,
}

#[derive(Debug, Serialize)]
pub struct BisectCancelResponse {
    pub active: bool,
    pub restored: bool,
}

/// 修改激活 / 实例 / 模组列表的端点入口守卫：会话进行中返回 409 `bisect_active`。
pub(crate) fn ensure_not_active(state: &AppState) -> Result<(), ApiError> {
    if state.bisect_active() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "bisect_active",
            "二分排查进行中，请先结束或取消后再操作",
        ));
    }
    Ok(())
}

fn session_path(state: &AppState) -> PathBuf {
    state.paths().sessions_dir().join(SESSION_FILE_NAME)
}

fn new_session_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("b-{nanos:x}-{}", std::process::id())
}

fn build_context(state: &AppState) -> (BisectContext, BTreeMap<String, ListedMod>) {
    let mods = state.mods();
    let active_paths = state.active_order();
    let by_path: HashMap<PathBuf, String> = mods
        .iter()
        .map(|item| (item.path.clone(), item.path_hash.clone()))
        .collect();
    let active_order: Vec<String> = active_paths
        .iter()
        .filter_map(|path| by_path.get(path).cloned())
        .collect();
    let candidates = mods.iter().map(BisectCandidate::from_listed).collect();
    let by_hash = mods
        .into_iter()
        .map(|item| (item.path_hash.clone(), item))
        .collect();
    (
        BisectContext {
            active_order,
            mods: candidates,
        },
        by_hash,
    )
}

fn paths_for_hashes(hashes: &[String], by_hash: &BTreeMap<String, ListedMod>) -> Vec<PathBuf> {
    hashes
        .iter()
        .filter_map(|hash| by_hash.get(hash).map(|item| item.path.clone()))
        .collect()
}

fn paths_for_hashes_from_list(hashes: &[String], mods: &[ListedMod]) -> Vec<PathBuf> {
    let by_hash: HashMap<&str, &ListedMod> = mods
        .iter()
        .map(|item| (item.path_hash.as_str(), item))
        .collect();
    hashes
        .iter()
        .filter_map(|hash| by_hash.get(hash.as_str()).map(|item| item.path.clone()))
        .collect()
}

fn mod_ref(hash: &str, by_hash: &BTreeMap<String, ListedMod>) -> Option<ModRef> {
    let item = by_hash.get(hash)?;
    Some(ModRef {
        id: item.path_hash.clone(),
        name: item.name().to_string(),
        package_id: item.package_id().map(|id| id.as_str().to_string()),
    })
}

fn mod_refs(hashes: &[String], by_hash: &BTreeMap<String, ListedMod>) -> Vec<ModRef> {
    hashes
        .iter()
        .filter_map(|hash| mod_ref(hash, by_hash))
        .collect()
}

fn eligible_count(ctx: &BisectContext) -> usize {
    let by_hash: HashMap<&str, &BisectCandidate> = ctx
        .mods
        .iter()
        .map(|item| (item.path_hash.as_str(), item))
        .collect();
    ctx.active_order
        .iter()
        .filter(|hash| {
            by_hash
                .get(hash.as_str())
                .is_some_and(|item| item.valid && !item.official)
        })
        .count()
}

fn outcome_hashes(outcome: &BisectOutcome) -> Vec<String> {
    match outcome {
        BisectOutcome::Single(hash) => vec![hash.clone()],
        BisectOutcome::Pair(left, right) => vec![left.clone(), right.clone()],
        BisectOutcome::Inconclusive(items) => items.clone(),
    }
}

fn result_view(outcome: &BisectOutcome, by_hash: &BTreeMap<String, ListedMod>) -> BisectResultView {
    let (kind, hashes): (&'static str, Vec<String>) = match outcome {
        BisectOutcome::Single(hash) => ("single", vec![hash.clone()]),
        BisectOutcome::Pair(left, right) => ("pair", vec![left.clone(), right.clone()]),
        BisectOutcome::Inconclusive(items) => ("inconclusive", items.clone()),
    };
    BisectResultView {
        kind,
        mods: hashes
            .iter()
            .filter_map(|hash| mod_ref(hash, by_hash))
            .collect(),
    }
}

fn session_view(
    session: &BisectSession,
    by_hash: &BTreeMap<String, ListedMod>,
    result: Option<BisectResultView>,
) -> BisectSessionView {
    let total_candidates = session
        .original_active
        .iter()
        .filter(|hash| {
            by_hash
                .get(hash.as_str())
                .is_some_and(|item| item.valid && !is_official_mod(item))
        })
        .count();
    BisectSessionView {
        id: session.session_id.clone(),
        instance_name: session.instance_name.clone(),
        started_at: session.started_at,
        round_number: u32::try_from(session.history.len() + 1).unwrap_or(u32::MAX),
        total_candidates,
        remaining_count: session.remaining.len(),
        disabled: mod_refs(&session.disabled, by_hash),
        remaining: mod_refs(&session.remaining, by_hash),
        test_active: mod_refs(&session.test_active, by_hash),
        result,
    }
}

fn immediate_view(
    ctx: &BisectContext,
    by_hash: &BTreeMap<String, ListedMod>,
    outcome: &BisectOutcome,
    instance_name: Option<String>,
    now: u64,
) -> BisectSessionView {
    let hashes = outcome_hashes(outcome);
    let total_candidates = eligible_count(ctx);
    BisectSessionView {
        id: String::new(),
        instance_name,
        started_at: now,
        round_number: 1,
        total_candidates,
        remaining_count: hashes.len(),
        disabled: Vec::new(),
        remaining: mod_refs(&hashes, by_hash),
        test_active: mod_refs(&ctx.active_order, by_hash),
        result: Some(result_view(outcome, by_hash)),
    }
}

fn emit_active_changed(state: &AppState) {
    state.emit(ServerEvent::ModsChanged {
        lists: vec!["active".to_string()],
    });
}

fn read_only_error(state: &AppState) -> Option<ApiError> {
    let health = state.settings_health();
    if !health.read_only {
        return None;
    }
    let reason = health.reason.unwrap_or_default();
    Some(ApiError::conflict(format!("设置处于只读模式：{reason}")))
}

/// `GET /api/bisect`：当前活跃会话视图；只读模式可用。
pub async fn get(State(state): State<AppState>) -> Json<BisectGetResponse> {
    let (_, by_hash) = build_context(&state);
    let session = state.bisect_session();
    let view = session
        .as_ref()
        .map(|item| session_view(item, &by_hash, None));
    Json(BisectGetResponse {
        active: view.is_some(),
        session: view,
    })
}

/// `POST /api/bisect/start`：建立会话并把第一轮测试列表写入内存（不写 ModsConfig.xml）。
pub async fn start(State(state): State<AppState>) -> Result<Json<BisectSessionView>, ApiError> {
    if let Some(error) = read_only_error(&state) {
        return Err(error);
    }
    let _guard = state.lock_bisect();
    if state.bisect_active() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "bisect_active",
            "二分排查会话已在进行中",
        ));
    }
    if state.tasks().iter().any(|task| !task.status.is_terminal()) {
        return Err(ApiError::conflict(
            "有任务正在进行，请等待任务结束后再开始二分排查",
        ));
    }
    let Some(instance) = state.instance() else {
        return Err(ApiError::invalid_request("没有激活实例：无法开始二分排查"));
    };
    let (ctx, by_hash) = build_context(&state);
    let now = now_secs();
    match start_bisect(new_session_id(), Some(instance.name), &ctx, now) {
        Err(BisectError::NoCandidates) => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "no_candidates",
            "没有可排查的激活模组",
        )),
        Ok(BisectStart::Outcome(outcome)) => Ok(Json(immediate_view(
            &ctx,
            &by_hash,
            &outcome,
            state.instance().map(|item| item.name),
            now,
        ))),
        Ok(BisectStart::Session(session)) => {
            let path = session_path(&state);
            save_session_file(&path, &session).map_err(|error| {
                tracing::error!(%error, "保存二分排查会话失败");
                ApiError::internal("保存二分排查会话失败")
            })?;
            let active_paths = paths_for_hashes(&session.test_active, &by_hash);
            state.set_active_order(active_paths);
            state.set_bisect_session(Some(session.clone()));
            emit_active_changed(&state);
            Ok(Json(session_view(&session, &by_hash, None)))
        }
    }
}

fn parse_answer(body: &Value) -> Result<BisectAnswer, ApiError> {
    let Some(map) = body.as_object() else {
        return Err(ApiError::invalid_request("请求体必须是 JSON 对象"));
    };
    if map.len() != 1 || !map.contains_key("answer") {
        return Err(ApiError::invalid_request("请求体必须且只能包含 answer"));
    }
    match map.get("answer").and_then(Value::as_str) {
        Some("gone") => Ok(BisectAnswer::Gone),
        Some("persists") => Ok(BisectAnswer::Persists),
        _ => Err(ApiError::invalid_request("answer 只能是 gone 或 persists")),
    }
}

/// `POST /api/bisect/answer`：推进一轮；先写会话文件成功再换内存并广播。
pub async fn answer(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<BisectAnswerResponse>, ApiError> {
    if let Some(error) = read_only_error(&state) {
        return Err(error);
    }
    let answer = parse_answer(&body)?;
    let _guard = state.lock_bisect();
    let Some(session) = state.bisect_session() else {
        return Err(ApiError::conflict("没有进行中的二分排查会话"));
    };
    let (ctx, by_hash) = build_context(&state);
    let step = answer_bisect(&session, &ctx, answer, now_secs());
    let path = session_path(&state);
    match step {
        BisectStep::Continue(next) => {
            save_session_file(&path, &next).map_err(|error| {
                tracing::error!(%error, "保存二分排查会话失败");
                ApiError::internal("保存二分排查会话失败")
            })?;
            let active_paths = paths_for_hashes(&next.test_active, &by_hash);
            state.set_active_order(active_paths);
            state.set_bisect_session(Some(next.clone()));
            emit_active_changed(&state);
            Ok(Json(BisectAnswerResponse {
                active: true,
                session: Some(session_view(&next, &by_hash, None)),
                result: None,
            }))
        }
        BisectStep::Finished(outcome) => {
            remove_session_file(&path).map_err(|error| {
                tracing::error!(%error, "删除二分排查会话文件失败");
                ApiError::internal("结束二分排查会话失败")
            })?;
            let active_paths = paths_for_hashes(&session.original_active, &by_hash);
            state.set_active_order(active_paths);
            state.set_bisect_session(None);
            emit_active_changed(&state);
            Ok(Json(BisectAnswerResponse {
                active: false,
                session: None,
                result: Some(result_view(&outcome, &by_hash)),
            }))
        }
    }
}

/// `POST /api/bisect/cancel`：恢复原顺序并删除会话文件；无会话时幂等返回。
pub async fn cancel(State(state): State<AppState>) -> Result<Json<BisectCancelResponse>, ApiError> {
    if let Some(error) = read_only_error(&state) {
        return Err(error);
    }
    let _guard = state.lock_bisect();
    let Some(session) = state.bisect_session() else {
        return Ok(Json(BisectCancelResponse {
            active: false,
            restored: false,
        }));
    };
    let path = session_path(&state);
    remove_session_file(&path).map_err(|error| {
        tracing::error!(%error, "删除二分排查会话文件失败");
        ApiError::internal("取消二分排查会话失败")
    })?;
    let mods = state.mods();
    let active_paths = paths_for_hashes_from_list(&session.original_active, &mods);
    state.set_active_order(active_paths);
    state.set_bisect_session(None);
    emit_active_changed(&state);
    Ok(Json(BisectCancelResponse {
        active: false,
        restored: true,
    }))
}

/// 服务启动时（对外监听前）恢复残留会话：只覆盖内存激活列表并删除会话文件。
pub fn recover_on_startup(state: &AppState) {
    let path = session_path(state);
    let Some(session) = read_session_file(&path) else {
        if path.is_file() {
            tracing::warn!("二分会话文件损坏或版本不兼容，视为无会话并保持原样");
        }
        return;
    };
    if let Some(current) = state.instance()
        && session
            .instance_name
            .as_deref()
            .is_some_and(|name| name != current.name)
    {
        tracing::warn!(
            code = "instance_mismatch",
            "instance_mismatch：二分会话与当前实例名称不一致，按当前实例恢复可匹配项"
        );
    }
    let mods = state.mods();
    let by_hash: HashMap<&str, &ListedMod> = mods
        .iter()
        .map(|item| (item.path_hash.as_str(), item))
        .collect();
    let mut restored = Vec::new();
    let mut missing = 0_usize;
    for hash in &session.original_active {
        match by_hash.get(hash.as_str()) {
            Some(item) => restored.push(item.path.clone()),
            None => missing += 1,
        }
    }
    state.set_active_order(restored);
    state.set_bisect_session(None);
    if missing > 0 {
        tracing::info!(missing, "二分会话启动恢复时跳过已不存在的模组");
    }
    if let Err(error) = remove_session_file(&path) {
        tracing::warn!(%error, "删除残留二分会话文件失败");
    }
}
