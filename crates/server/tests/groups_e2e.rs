//! 分组 / 联动 / 标签管理的 HTTP E2E（ADR 0031、ADR 0032 D7、S0016）。
//!
//! 与 api_e2e.rs 同样的 `tower::ServiceExt::oneshot` 写法；每个用例独立临时根目录。

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use rimsort_core::{AboutXml, AuxStore, ListedMod, ModType, PackageId, Paths, Rules};
use rimsort_server::{AppState, Token, router};
use serde_json::Value;
use tower::ServiceExt;

const TOKEN: &str = "test-token";

fn listed(path: &str, package_id: &str, name: &str, mod_type: ModType) -> ListedMod {
    ListedMod {
        path: PathBuf::from(path),
        path_hash: path.replace(['/', '\\'], "-"),
        mod_type,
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
        valid: true,
        invalid_reason: None,
    }
}

fn unique_root(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("系统时间应晚于 UNIX_EPOCH")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "rimsort-groups-{tag}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(dir.join("instances")).expect("建实例目录");
    std::fs::create_dir_all(dir.join("backups").join("settings")).expect("建备份目录");
    dir
}

/// 四个模组：a / b / c（本地）与 core（官方 Ludeon）。
fn test_state(tag: &str) -> (AppState, PathBuf) {
    let root = unique_root(tag);
    let paths = Paths::from_root(root.clone());
    let state = AppState::with_token(paths, Token::new(TOKEN));
    state.set_mods(vec![
        listed("C:/mods/Alpha", "Alpha", "Alpha", ModType::Local),
        listed("C:/mods/Beta", "Beta", "Beta", ModType::Local),
        listed("C:/mods/Gamma", "Gamma", "Gamma", ModType::Local),
        listed("C:/RimWorld/Data/Core", "Core", "Core", ModType::Ludeon),
    ]);
    (state, root)
}

const HASH_A: &str = "C:-mods-Alpha";
const HASH_B: &str = "C:-mods-Beta";
const HASH_C: &str = "C:-mods-Gamma";
const HASH_CORE: &str = "C:-RimWorld-Data-Core";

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

fn req(method: &str, uri: &str, body: Option<&Value>) -> Request<Body> {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-rimsort-token", TOKEN);
    match body {
        Some(value) => builder
            .header("content-type", "application/json")
            .body(Body::from(value.to_string()))
            .expect("构造请求"),
        None => builder.body(Body::empty()).expect("构造请求"),
    }
}

async fn get(app: &Router, uri: &str) -> (StatusCode, Value) {
    call(app.clone(), req("GET", uri, None)).await
}

async fn send(app: &Router, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    call(app.clone(), req(method, uri, Some(&body))).await
}

#[tokio::test]
async fn groups_crud_assignment_filter_and_sort_end_to_end() {
    let (state, root) = test_state("crud");
    let app = router(state);

    // 初始空列表（aux.db 尚未创建也不报错）。
    let (status, body) = get(&app, "/api/groups").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["items"], serde_json::json!([]));

    // 新建：名称去空白、颜色校验、重名 400。
    let (status, ui) = send(
        &app,
        "POST",
        "/api/groups",
        serde_json::json!({"name":"  UI  ","color":"#4c9aff"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ui}");
    assert_eq!(ui["name"], "UI");
    assert_eq!(ui["color"], "#4c9aff");
    assert_eq!(ui["sort_order"], 0);
    assert_eq!(ui["count"], 0);
    let ui_id = ui["id"].as_i64().expect("分组 id");

    let (status, qol) = send(
        &app,
        "POST",
        "/api/groups",
        serde_json::json!({"name":"QoL"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{qol}");
    assert!(qol["color"].is_null());
    assert_eq!(qol["sort_order"], 1);
    let qol_id = qol["id"].as_i64().expect("分组 id");

    let cases = [
        serde_json::json!({"name":" UI "}),
        serde_json::json!({"name":""}),
        serde_json::json!({"name":"x","color":"red"}),
        serde_json::json!({"name":"x","color":"#12345"}),
        serde_json::json!({"name":"x","extra":1}),
    ];
    for case in cases {
        let (status, body) = send(&app, "POST", "/api/groups", case.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{case} → {body}");
        assert_eq!(body["code"], "invalid_request");
    }

    // 改名称 / 改色 / 清色 / 未知 id 404 / 空 patch 400。
    let (status, body) = send(
        &app,
        "PATCH",
        &format!("/api/groups/{ui_id}"),
        serde_json::json!({"name":"界面"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["name"], "界面");
    assert_eq!(body["color"], "#4c9aff");
    let (status, body) = send(
        &app,
        "PATCH",
        &format!("/api/groups/{ui_id}"),
        serde_json::json!({"name":"QoL"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = send(
        &app,
        "PATCH",
        &format!("/api/groups/{ui_id}"),
        serde_json::json!({"color":null}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["color"].is_null());
    let (status, _) = send(
        &app,
        "PATCH",
        &format!("/api/groups/{ui_id}"),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        &app,
        "PATCH",
        "/api/groups/9999",
        serde_json::json!({"name":"x"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 重排：qol 在前，ui 在后；未知 id 404、重复 400、非整数 400。
    let (status, body) = send(
        &app,
        "PUT",
        "/api/groups/order",
        serde_json::json!({"ids":[qol_id, ui_id]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ids: Vec<i64> = body["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|g| g["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![qol_id, ui_id]);
    let (status, _) = send(
        &app,
        "PUT",
        "/api/groups/order",
        serde_json::json!({"ids":[9999]}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &app,
        "PUT",
        "/api/groups/order",
        serde_json::json!({"ids":[ui_id, ui_id]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        &app,
        "PUT",
        "/api/groups/order",
        serde_json::json!({"ids":["x"]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 批量设组：去重计数、未知 / 官方 400、未知分组 404、空 ids 400。
    let (status, body) = send(
        &app,
        "POST",
        "/api/mods/group",
        serde_json::json!({"ids":[HASH_A, HASH_B, HASH_A], "group_id": ui_id}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["updated"], 2);

    let (status, body) = send(
        &app,
        "POST",
        "/api/mods/group",
        serde_json::json!({"ids":[HASH_CORE], "group_id": ui_id}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, _) = send(
        &app,
        "POST",
        "/api/mods/group",
        serde_json::json!({"ids":["missing"], "group_id": ui_id}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        &app,
        "POST",
        "/api/mods/group",
        serde_json::json!({"ids":[HASH_C], "group_id": 9999}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &app,
        "POST",
        "/api/mods/group",
        serde_json::json!({"ids":[], "group_id": ui_id}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        &app,
        "POST",
        "/api/mods/group",
        serde_json::json!({"ids":[HASH_C]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = get(&app, "/api/groups").await;
    assert_eq!(status, StatusCode::OK);
    let item = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["id"] == ui_id)
        .cloned()
        .expect("UI 分组");
    assert_eq!(item["count"], 2);

    // 列表契约：group_id 回落 null、group 过滤、sort=group。
    let (status, body) = send(
        &app,
        "POST",
        "/api/mods/group",
        serde_json::json!({"ids":[HASH_B], "group_id": qol_id}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["updated"], 1);

    let (status, body) = get(&app, "/api/mods").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let group_of = |body: &Value, id: &str| -> Value {
        body["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .map(|m| m["group_id"].clone())
            .unwrap_or(Value::Null)
    };
    assert_eq!(group_of(&body, HASH_A), serde_json::json!(ui_id));
    assert_eq!(group_of(&body, HASH_B), serde_json::json!(qol_id));
    assert!(group_of(&body, HASH_C).is_null());
    assert!(group_of(&body, HASH_CORE).is_null());
    assert!(
        body["items"][0].get("link_id").is_some(),
        "应有 link_id 字段"
    );

    let (status, body) = get(&app, &format!("/api/mods?group={ui_id}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ids: Vec<&str> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![HASH_A]);

    let (status, body) = get(&app, "/api/mods?group=ungrouped").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut ids: Vec<&str> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    ids.sort();
    let mut expected = vec![HASH_C, HASH_CORE];
    expected.sort();
    assert_eq!(ids, expected);

    let (status, _) = get(&app, "/api/mods?group=nope").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // sort=group：qol（sort_order 0）→ ui（sort_order 1）→ 未分组最后。
    let (status, body) = get(&app, "/api/mods?sort=group").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ids: Vec<&str> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(&ids[..2], &[HASH_B, HASH_A]);
    assert!(ids[2..].contains(&HASH_C));
    assert!(ids[2..].contains(&HASH_CORE));

    // 清空归属（幂等）后删除分组：成员回落未分组。
    let (status, body) = send(
        &app,
        "POST",
        "/api/mods/group",
        serde_json::json!({"ids":[HASH_A], "group_id": null}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["updated"], 1);
    let (status, body) = call(
        app.clone(),
        req("DELETE", &format!("/api/groups/{qol_id}"), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["deleted"], true);
    let (status, _) = call(
        app.clone(),
        req("DELETE", &format!("/api/groups/{qol_id}"), None),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (_, body) = get(&app, "/api/mods").await;
    assert!(group_of(&body, HASH_B).is_null());
    assert!(group_of(&body, HASH_A).is_null());

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn mod_links_merge_unlink_and_list_contract_end_to_end() {
    let (state, root) = test_state("links");
    let app = router(state);

    let (status, body) = get(&app, "/api/mod-links").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["items"], serde_json::json!([]));

    // 少于 2 个、官方内容、未知 id、空列表都 400。
    let (status, _) = send(
        &app,
        "POST",
        "/api/mod-links",
        serde_json::json!({"ids":[HASH_A, HASH_A]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        &app,
        "POST",
        "/api/mod-links",
        serde_json::json!({"ids":[HASH_A, HASH_CORE]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        &app,
        "POST",
        "/api/mod-links",
        serde_json::json!({"ids":[HASH_A, "missing"]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        &app,
        "POST",
        "/api/mod-links",
        serde_json::json!({"ids":[]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = send(
        &app,
        "POST",
        "/api/mod-links",
        serde_json::json!({"ids":[HASH_B, HASH_A]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sets = body["items"].as_array().expect("items");
    assert_eq!(sets.len(), 1);
    let link_id = sets[0]["link_id"].as_i64().expect("link_id");
    let mut ids: Vec<&str> = sets[0]["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    ids.sort();
    assert_eq!(ids, vec![HASH_A, HASH_B]);

    // 列表契约带上 link_id。
    let (_, mods) = get(&app, "/api/mods").await;
    let link_of = |mods: &Value, id: &str| -> Value {
        mods["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .map(|m| m["link_id"].clone())
            .unwrap_or(Value::Null)
    };
    assert_eq!(link_of(&mods, HASH_A), serde_json::json!(link_id));
    assert_eq!(link_of(&mods, HASH_C), Value::Null);

    // 已有成员把第三个模组并入同一集合（取最小既有 link_id）。
    let (status, body) = send(
        &app,
        "POST",
        "/api/mod-links",
        serde_json::json!({"ids":[HASH_C, HASH_B]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sets = body["items"].as_array().expect("items");
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0]["link_id"], serde_json::json!(link_id));
    assert_eq!(sets[0]["ids"].as_array().unwrap().len(), 3);

    // 解除一个成员：集合还剩 2 个成员，保留。
    let (status, body) = send(
        &app,
        "POST",
        "/api/mod-links/unlink",
        serde_json::json!({"ids":[HASH_A]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sets = body["items"].as_array().expect("items");
    assert_eq!(sets.len(), 1);
    assert_eq!(sets[0]["ids"].as_array().unwrap().len(), 2);
    assert!(
        !sets[0]["ids"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == HASH_A)
    );

    // 再解除一个：剩余 1 个成员的集合自动清除。
    let (status, body) = send(
        &app,
        "POST",
        "/api/mod-links/unlink",
        serde_json::json!({"ids":[HASH_B]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"], serde_json::json!([]));

    // 未知 id 解除 400。
    let (status, _) = send(
        &app,
        "POST",
        "/api/mod-links/unlink",
        serde_json::json!({"ids":["missing"]}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn tags_list_rename_merge_and_delete_end_to_end() {
    let (state, root) = test_state("tags");
    let paths = state.paths().clone();
    std::fs::create_dir_all(paths.dbs_dir()).expect("建 dbs 目录");
    let store = AuxStore::open(paths.dbs_dir().join("aux.db")).expect("打开 aux.db");
    store
        .add_tags("C:/mods/Alpha", &["UI".into(), "qol".into()])
        .expect("加标签");
    store
        .add_tags("C:/mods/Beta", &["ui".into()])
        .expect("加标签");
    drop(store);

    let app = router(state);
    let (status, body) = get(&app, "/api/tags").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let tag_of = |body: &Value, tag: &str| -> Value {
        body["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["tag"] == tag)
            .map(|t| t["count"].clone())
            .unwrap_or(Value::Null)
    };
    assert_eq!(tag_of(&body, "ui"), serde_json::json!(2));
    assert_eq!(tag_of(&body, "qol"), serde_json::json!(1));

    // 重命名到新名称（去空白转小写）。
    let (status, body) = send(
        &app,
        "POST",
        "/api/tags/rename",
        serde_json::json!({"from":"UI","to":"  界面  "}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["renamed"], 2);
    let (_, body) = get(&app, "/api/tags").await;
    assert_eq!(tag_of(&body, "界面"), serde_json::json!(2));
    assert!(tag_of(&body, "ui").is_null());

    // 合并到已存在标签：去重引用。
    let (status, body) = send(
        &app,
        "POST",
        "/api/tags/rename",
        serde_json::json!({"from":"qol","to":"界面"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["renamed"], 1);
    let (_, body) = get(&app, "/api/tags").await;
    assert_eq!(tag_of(&body, "界面"), serde_json::json!(2));
    assert!(tag_of(&body, "qol").is_null());

    // 空参数 400。
    let (status, _) = send(
        &app,
        "POST",
        "/api/tags/rename",
        serde_json::json!({"from":" ","to":"x"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        &app,
        "POST",
        "/api/tags/rename",
        serde_json::json!({"from":"x","to":" "}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 删除标签及引用。
    let (status, body) = send(
        &app,
        "POST",
        "/api/tags/delete",
        serde_json::json!({"tag":"界面"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["deleted"], 2);
    let (status, body) = send(
        &app,
        "POST",
        "/api/tags/delete",
        serde_json::json!({"tag":"界面"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["deleted"], 0);
    let (_, body) = get(&app, "/api/tags").await;
    assert_eq!(body["items"], serde_json::json!([]));

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn group_writes_are_rejected_in_read_only_mode() {
    let root = unique_root("readonly");
    // 设置文件不可读（未来版本）→ 只读降级。
    std::fs::write(root.join("settings.json"), r#"{"schema_version": 99}"#).expect("未来版本设置");
    let paths = Paths::from_root(root.clone());
    let state = AppState::with_token(paths, Token::new(TOKEN));
    state.set_mods(vec![listed(
        "C:/mods/Alpha",
        "Alpha",
        "Alpha",
        ModType::Local,
    )]);
    let app = router(state);

    let writes: [(&str, &str, Value); 6] = [
        ("POST", "/api/groups", serde_json::json!({"name":"UI"})),
        ("PATCH", "/api/groups/1", serde_json::json!({"name":"X"})),
        ("PUT", "/api/groups/order", serde_json::json!({"ids":[]})),
        (
            "POST",
            "/api/mods/group",
            serde_json::json!({"ids":[HASH_A], "group_id": null}),
        ),
        (
            "POST",
            "/api/mod-links",
            serde_json::json!({"ids":[HASH_A, HASH_B]}),
        ),
        ("POST", "/api/tags/delete", serde_json::json!({"tag":"x"})),
    ];
    for (method, uri, body) in writes {
        let (status, reply) = send(&app, method, uri, body.clone()).await;
        assert_eq!(status, StatusCode::CONFLICT, "{method} {uri} → {reply}");
        assert_eq!(reply["code"], "conflict", "{method} {uri} → {reply}");
    }
    // 只读时读端点仍返回空列表而不报错。
    let (status, body) = get(&app, "/api/groups").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"], serde_json::json!([]));

    std::fs::remove_dir_all(&root).ok();
}
