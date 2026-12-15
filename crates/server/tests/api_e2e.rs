//! HTTP 面 E2E：用 `tower::ServiceExt::oneshot` 直接打路由，不起真实端口（ADR 0001 测试清单）。

use std::path::PathBuf;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use rimsort_core::{AboutXml, ListedMod, ModType, PackageId, Paths, Rules};
use rimsort_server::{AppState, ServerEvent, TaskStatus, Token, router};
use serde_json::Value;
use tower::ServiceExt;

const TOKEN: &str = "test-token";

fn listed(path: &str, package_id: &str, name: &str, valid: bool) -> ListedMod {
    ListedMod {
        path: PathBuf::from(path),
        path_hash: path.replace(['/', '\\'], "-"),
        mod_type: ModType::Local,
        published_file_id: None,
        about: Some(AboutXml {
            package_id: PackageId::new(package_id),
            name: name.to_string(),
            authors: vec!["tester".to_string()],
            mod_version: None,
            supported_versions: vec!["1.5".to_string()],
            url: None,
            description: None,
            mod_icon_path: None,
            rules: Rules::default(),
        }),
        valid,
        invalid_reason: None,
    }
}

/// 测试用状态：数据目录在临时目录下，绝不读写真实用户数据（H14）。
fn state() -> AppState {
    let paths = Paths::from_root(std::env::temp_dir().join("rimsort-api-e2e"));
    let state = AppState::with_token(paths, Token::new(TOKEN));
    state.set_mods(vec![
        listed("C:/mods/Bob.Tools", "Bob.Tools", "Tools", true),
        listed("C:/mods/Carol.Broken", "Carol.Broken", "Broken", false),
    ]);
    state
}

async fn call(app: Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.oneshot(request).await.expect("路由应返回响应");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("读取响应体")
        .to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

fn get(path: &str) -> Request<Body> {
    Request::builder()
        .uri(path)
        .body(Body::empty())
        .expect("构造请求")
}

fn get_with_token(path: &str) -> Request<Body> {
    Request::builder()
        .uri(path)
        .header("x-rimsort-token", TOKEN)
        .body(Body::empty())
        .expect("构造请求")
}

#[tokio::test]
async fn health_is_public_and_reports_version() {
    let (status, body) = call(router(state()), get("/api/health")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
}

#[tokio::test]
async fn bootstrap_requires_token() {
    let (status, body) = call(router(state()), get("/api/bootstrap")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["code"], "unauthorized");
}

#[tokio::test]
async fn bootstrap_counts_valid_and_invalid() {
    let (status, body) = call(router(state()), get_with_token("/api/bootstrap")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["mods"]["total"], 2);
    assert_eq!(body["mods"]["valid"], 1);
    assert_eq!(body["mods"]["invalid"], 1);
}

#[tokio::test]
async fn mods_list_returns_summaries_without_absolute_paths() {
    let (status, body) = call(router(state()), get_with_token("/api/mods")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 2);
    let items = body["items"].as_array().expect("items 是数组");
    assert_eq!(items.len(), 2);
    assert!(items[0].get("path").is_none(), "列表不下发绝对路径");
    assert_eq!(items[0]["package_id"], "Bob.Tools");
}

#[tokio::test]
async fn mods_list_filters_and_paginates() {
    let (status, body) = call(
        router(state()),
        get_with_token("/api/mods?filter=tools&limit=1&offset=0"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"].as_array().expect("items").len(), 1);
    assert_eq!(body["items"][0]["name"], "Tools");

    let (status, body) = call(
        router(state()),
        get_with_token("/api/mods?limit=1&offset=1"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 2);
    assert_eq!(body["items"].as_array().expect("items").len(), 1);
}

#[tokio::test]
async fn mod_detail_returns_full_record() {
    let (status, body) = call(
        router(state()),
        get_with_token("/api/mods/C:-mods-Bob.Tools"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["about"]["package_id"], "Bob.Tools");
    assert_eq!(body["about"]["authors"][0], "tester");
    assert!(
        body.get("path").is_none(),
        "详情也不下发绝对路径，只给 path_hash（S0001 §9）"
    );
    assert_eq!(body["path_hash"], "C:-mods-Bob.Tools");
}

#[tokio::test]
async fn unknown_path_hash_is_404_with_code() {
    let (status, body) = call(router(state()), get_with_token("/api/mods/nope")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "not_found");
}

#[tokio::test]
async fn wrong_token_is_rejected() {
    let request = Request::builder()
        .uri("/api/mods")
        .header("x-rimsort-token", "wrong")
        .body(Body::empty())
        .expect("构造请求");
    let (status, body) = call(router(state()), request).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["code"], "unauthorized");
}

fn post_with_token(path: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(path)
        .header("x-rimsort-token", TOKEN)
        .body(Body::empty())
        .expect("构造请求")
}

/// 带 `loadAfter` 的两模组状态：扫描顺序是 Bob → Carol，排序后必须反过来。
fn sortable_state() -> AppState {
    let paths = Paths::from_root(std::env::temp_dir().join("rimsort-api-sort"));
    let state = AppState::with_token(paths, Token::new(TOKEN));
    let mut bob = listed("C:/mods/Bob.Tools", "Bob.Tools", "Tools", true);
    bob.about
        .as_mut()
        .expect("构造的模组带 About")
        .rules
        .load_after = vec![PackageId::new("Carol.Core")];
    let carol = listed("C:/mods/Carol.Core", "Carol.Core", "Core", true);
    state.set_mods(vec![bob, carol]);
    state
}

/// 轮询任务到终态；超过 2 s 视为失败（任务系统的最坏预期是毫秒级）。
async fn wait_for_task(app: Router, task_id: &str) -> Value {
    for _ in 0..200 {
        let (status, body) = call(app.clone(), get_with_token("/api/tasks")).await;
        assert_eq!(status, StatusCode::OK);
        if let Some(task) = body["items"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["id"] == task_id))
            && matches!(
                task["status"].as_str(),
                Some("succeeded" | "failed" | "cancelled")
            )
        {
            return task.clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("任务 {task_id} 在 2 s 内没有结束");
}

#[tokio::test]
async fn sort_task_orders_the_active_list() {
    let app = router(sortable_state());
    let (status, body) = call(app.clone(), post_with_token("/api/sort")).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let task_id = body["task_id"].as_str().expect("task_id 是字符串");

    let task = wait_for_task(app.clone(), task_id).await;
    assert_eq!(task["kind"], "sort");
    assert_eq!(task["status"], "succeeded");
    assert_eq!(task["progress"], 100);
    assert!(task["finished_at"].as_u64().is_some(), "终态要带结束时间");

    let (status, body) = call(app, get_with_token("/api/mods?list=active")).await;
    assert_eq!(status, StatusCode::OK);
    let items = body["items"].as_array().expect("items 是数组");
    assert_eq!(items.len(), 2);
    assert_eq!(
        items[0]["package_id"], "Carol.Core",
        "被 loadAfter 的模组排前面"
    );
    assert_eq!(items[1]["package_id"], "Bob.Tools");
}

#[tokio::test]
async fn sort_task_publishes_task_events() {
    let state = sortable_state();
    let mut events = state.subscribe();
    let app = router(state);

    let (status, _) = call(app.clone(), post_with_token("/api/sort")).await;
    assert_eq!(status, StatusCode::ACCEPTED);

    let mut seen = Vec::new();
    for _ in 0..8 {
        let event = tokio::time::timeout(Duration::from_secs(2), events.recv())
            .await
            .expect("2 s 内应收到事件")
            .expect("事件通道应活着");
        if let ServerEvent::Task { task } = event {
            seen.push(task.status);
            if task.status.is_terminal() {
                break;
            }
        }
    }
    assert!(
        seen.contains(&TaskStatus::Running),
        "任务至少经过 running，实际 {seen:?}"
    );
    assert_eq!(seen.last(), Some(&TaskStatus::Succeeded));
}

#[tokio::test]
async fn tasks_list_is_newest_first() {
    let app = router(sortable_state());
    let (_, first) = call(app.clone(), post_with_token("/api/sort")).await;
    let (_, second) = call(app.clone(), post_with_token("/api/sort")).await;
    let first_id = first["task_id"].as_str().expect("task_id").to_string();
    let second_id = second["task_id"].as_str().expect("task_id").to_string();

    let (status, body) = call(app, get_with_token("/api/tasks")).await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<&str> = body["items"]
        .as_array()
        .expect("items 是数组")
        .iter()
        .map(|item| item["id"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(ids, vec![second_id.as_str(), first_id.as_str()]);
}

#[tokio::test]
async fn cancel_task_is_idempotent_and_unknown_is_404() {
    let app = router(sortable_state());
    let (_, body) = call(app.clone(), post_with_token("/api/sort")).await;
    let task_id = body["task_id"].as_str().expect("task_id");

    let (status, task) = call(
        app.clone(),
        post_with_token(&format!("/api/tasks/{task_id}/cancel")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        matches!(task["status"].as_str(), Some("cancelled" | "succeeded")),
        "取消只对未结束任务生效，实际 {}",
        task["status"]
    );

    let (status, body) = call(app, post_with_token("/api/tasks/task-999999/cancel")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "not_found");
}

#[tokio::test]
async fn tasks_require_token() {
    let (status, body) = call(router(state()), get("/api/tasks")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["code"], "unauthorized");
}

#[tokio::test]
async fn events_require_token_and_stream_events() {
    let app = router(state());

    let unauthorized = app
        .clone()
        .oneshot(get("/api/events"))
        .await
        .expect("路由应返回响应");
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/events")
                .header("x-rimsort-token", TOKEN)
                .header("accept", "text/event-stream")
                .body(Body::empty())
                .expect("构造请求"),
        )
        .await
        .expect("路由应返回响应");
    assert_eq!(response.status(), StatusCode::OK);
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    assert!(
        content_type.starts_with("text/event-stream"),
        "SSE 的 content-type 应为 text/event-stream，实际 {content_type}"
    );
    // 流不主动结束，拿到头就可以丢弃。
    drop(response);
}

#[tokio::test]
async fn unknown_list_filter_is_rejected() {
    let (status, body) = call(router(state()), get_with_token("/api/mods?list=all")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "invalid_request");
}

#[tokio::test]
async fn list_filters_split_active_from_invalid() {
    // fixture 里 Bob 有效、Carol 无效（valid = false）：无效模组不进任何一侧。
    let (status, body) = call(router(state()), get_with_token("/api/mods?list=inactive")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 0);
    let (status, body) = call(router(state()), get_with_token("/api/mods?list=active")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["package_id"], "Bob.Tools");
}
