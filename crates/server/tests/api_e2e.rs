//! HTTP 面 E2E：用 `tower::ServiceExt::oneshot` 直接打路由，不起真实端口（ADR 0001 测试清单）。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use riman_core::{AboutXml, AuxStore, ListedMod, ModType, PackageId, Paths, Rules};
use riman_server::{
    AppState, InstanceRuntime, LaunchHandler, LaunchRequest, ProbeOutcome, ProbeTarget,
    ServerEvent, TaskStatus, Token, router,
};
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
    let paths = Paths::from_root(std::env::temp_dir().join("riman-api-e2e"));
    let state = AppState::with_token(paths, Token::new(TOKEN));
    state.set_mods(vec![
        listed("C:/mods/Bob.Tools", "Bob.Tools", "Tools", true),
        listed("C:/mods/Carol.Broken", "Carol.Broken", "Broken", false),
    ]);
    state
}

/// 每次调用都换一个新目录：需要预置坏文件的用例不能污染共享临时目录。
fn unique_root(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("系统时间应晚于 UNIX_EPOCH")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("riman-api-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(dir.join("instances")).expect("建实例目录");
    std::fs::create_dir_all(dir.join("backups").join("settings")).expect("建备份目录");
    dir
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
        .header("x-riman-token", TOKEN)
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
async fn settings_health_reports_schema_and_writable_state() {
    let (status, body) = call(router(state()), get_with_token("/api/settings/health")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["schema_version"], 1);
    // 共享临时目录时，文件可能已由前一次 `state()` 创建；只要求是已知状态之一。
    assert!(
        matches!(
            body["status"].as_str(),
            Some("created" | "unchanged" | "migrated" | "normalized")
        ),
        "unexpected status: {}",
        body["status"]
    );
    assert_eq!(body["read_only"], false);
    assert!(body["warnings"].as_array().is_some_and(Vec::is_empty));
    let file = body["settings_file"].as_str().expect("settings_file");
    assert!(file.ends_with("settings.json"), "实际：{file}");
    let backup = body["backup_dir"].as_str().expect("backup_dir");
    assert!(backup.ends_with("backups\\settings") || backup.ends_with("backups/settings"));
}

#[tokio::test]
async fn settings_health_requires_token() {
    let (status, body) = call(router(state()), get("/api/settings/health")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["code"], "unauthorized");
}

#[tokio::test]
async fn settings_health_reports_unreadable_config_instead_of_crashing() {
    let root = unique_root("settings-error");
    std::fs::write(
        root.join("settings.json"),
        "{\"schema_version\": 99, \"unknown\": true}",
    )
    .expect("预置未来版本配置");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let (status, body) = call(router(state), get_with_token("/api/settings/health")).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "error");
    assert_eq!(body["read_only"], true);
    let reason = body["reason"].as_str().expect("reason");
    assert!(
        reason.contains("99") || reason.contains("schema"),
        "实际：{reason}"
    );
    assert_eq!(body["schema_version"], 0);
    // 失败时绝不改写文件（ADR 0008 D5）。
    let on_disk = std::fs::read_to_string(root.join("settings.json")).expect("文件仍在");
    assert!(on_disk.contains("\"schema_version\": 99"));

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn bootstrap_requires_token() {
    let (status, body) = call(router(state()), get("/api/bootstrap")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["code"], "unauthorized");
}

#[tokio::test]
async fn bootstrap_matches_frontend_contract() {
    let (status, body) = call(router(state()), get_with_token("/api/bootstrap")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(body["counts"]["total"], 2);
    assert_eq!(body["counts"]["active"], 1);
    assert_eq!(body["counts"]["inactive"], 1);
    assert_eq!(body["counts"]["warnings"], 0);
    assert_eq!(body["counts"]["errors"], 1);
    assert_eq!(body["read_only"], false);
    assert!(body["read_only_reason"].is_null());
    assert!(
        body["dbs"].as_array().is_some_and(|dbs| dbs.len() == 6),
        "bootstrap 应带六库状态"
    );
    let settings = &body["settings"];
    assert_eq!(settings["theme"], "light");
    assert_eq!(settings["locale"], "en");
    assert_eq!(settings["mod_type_filter"], true);
    assert_eq!(settings["show_tags"], false);
    assert_eq!(settings["show_startup_impact"], false);
    assert_eq!(settings["sorting_algorithm"], "Topological");
    assert_eq!(settings["use_moddependencies_as_loadTheseBefore"], false);
    assert_eq!(
        settings["use_alternative_package_ids_as_satisfying_dependencies"],
        true
    );
    assert_eq!(settings["prefer_versioned_about_tags"], true);
    assert_eq!(
        settings["case_insensitive_about_xml_lookup"],
        cfg!(target_os = "linux")
    );
    assert_eq!(settings["check_dependencies_on_sort"], true);
    assert_eq!(body["instance"]["name"], "");
    assert!(body["instance"]["path_hash"].is_string());
}

#[tokio::test]
async fn settings_get_returns_frontend_summary() {
    let root = unique_root("settings-get");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let (status, body) = call(router(state), get_with_token("/api/settings")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["theme"], "light");
    assert_eq!(body["locale"], "en");
    assert_eq!(body["mod_type_filter"], true);
    assert_eq!(body["show_tags"], false);
    assert_eq!(body["show_startup_impact"], false);
    assert_eq!(body["sorting_algorithm"], "Topological");
    assert_eq!(body["use_moddependencies_as_loadTheseBefore"], false);
    assert_eq!(
        body["use_alternative_package_ids_as_satisfying_dependencies"],
        true
    );
    assert_eq!(body["prefer_versioned_about_tags"], true);
    assert_eq!(
        body["case_insensitive_about_xml_lookup"],
        cfg!(target_os = "linux")
    );
    assert_eq!(body["check_dependencies_on_sort"], true);
    assert_eq!(body["run_args"], "");
    assert_eq!(body["launch_via_steam_protocol"], false);
    assert_eq!(body["auto_run_todds_before_launch"], false);
    assert_eq!(body["backup_saves_on_launch"], false);
    assert_eq!(body["auto_backup_retention_count"], 10);
    assert_eq!(body["max_backups"], 30);
    assert_eq!(body["clear_moves_dlc"], false);
    std::fs::remove_dir_all(&root).ok();
}

fn patch_json_with_token(body: &str) -> Request<Body> {
    Request::builder()
        .method("PATCH")
        .uri("/api/settings")
        .header("x-riman-token", TOKEN)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("构造请求")
}

#[tokio::test]
async fn settings_patch_persists_to_disk_and_survives_restart() {
    let root = unique_root("settings-patch");
    // 预置一个未知字段：PATCH 写回后它必须还在（ADR 0008 I4）。
    std::fs::write(
        root.join("settings.json"),
        r#"{"schema_version": 1, "my_future_field": "keep-me"}"#,
    )
    .expect("预置设置");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let count_backups = || {
        std::fs::read_dir(root.join("backups").join("settings"))
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter(|entry| entry.file_name().to_string_lossy().starts_with("settings-"))
                    .count()
            })
            .unwrap_or(0)
    };
    // 启动时补齐默认字段也会备份一次（Normalized）；这里只数 PATCH 新增的备份。
    let backups_before = count_backups();

    let request = patch_json_with_token(
        r#"{"theme":"light","locale":"zh","show_tags":true,"show_startup_impact":true,"mod_type_filter":false,"sorting_algorithm":"Alphabetical","use_moddependencies_as_loadTheseBefore":true,"use_alternative_package_ids_as_satisfying_dependencies":false,"prefer_versioned_about_tags":false,"case_insensitive_about_xml_lookup":true,"check_dependencies_on_sort":false}"#,
    );
    let (status, body) = call(router(state.clone()), request).await;
    assert_eq!(status, StatusCode::OK, "响应：{body}");
    assert_eq!(body["theme"], "light");
    assert_eq!(body["locale"], "zh");
    assert_eq!(body["show_tags"], true);
    assert_eq!(body["show_startup_impact"], true);
    assert_eq!(body["mod_type_filter"], false);
    assert_eq!(body["sorting_algorithm"], "Alphabetical");
    assert_eq!(body["use_moddependencies_as_loadTheseBefore"], true);
    assert_eq!(
        body["use_alternative_package_ids_as_satisfying_dependencies"],
        false
    );
    assert_eq!(body["prefer_versioned_about_tags"], false);
    assert_eq!(body["case_insensitive_about_xml_lookup"], true);
    assert_eq!(body["check_dependencies_on_sort"], false);

    // GET 与 PATCH 响应一致（内存快照已更新）。
    let (_, again) = call(router(state), get_with_token("/api/settings")).await;
    assert_eq!(again, body);

    // ui-prefs.json 只写界面偏好。
    let prefs = std::fs::read_to_string(root.join("ui-prefs.json")).expect("读 ui-prefs.json");
    assert!(prefs.contains("\"theme\": \"light\""), "实际：{prefs}");
    assert!(prefs.contains("\"show_tags\": true"), "实际：{prefs}");

    // settings.json 写的是 Python 兼容字段名。
    let saved: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("settings.json")).expect("读 settings.json"),
    )
    .expect("设置是 JSON");
    assert_eq!(saved["language"], "zh_CN");
    assert_eq!(saved["mod_list_startup_impact"], true);
    assert_eq!(saved["mod_type_filter"], false);
    assert_eq!(saved["sorting_algorithm"], "Alphabetical");
    assert_eq!(saved["use_moddependencies_as_loadTheseBefore"], true);
    assert_eq!(
        saved["use_alternative_package_ids_as_satisfying_dependencies"],
        false
    );
    assert_eq!(saved["prefer_versioned_about_tags"], false);
    assert_eq!(saved["case_insensitive_about_xml_lookup"], true);
    assert_eq!(saved["check_dependencies_on_sort"], false);
    assert_eq!(saved["schema_version"], 1);
    assert_eq!(saved["my_future_field"], "keep-me");
    assert!(saved.get("theme").is_none(), "界面偏好不进 settings.json");

    // 改设置前先备份原文件（ADR 0008 D4）。
    assert_eq!(count_backups(), backups_before + 1, "应新增一份改前备份");

    // 重启（新 AppState）后快照来自磁盘。
    let restarted = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let (status, reloaded) = call(router(restarted), get_with_token("/api/settings")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reloaded, body);

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn settings_patch_rejects_unknown_fields_and_bad_values() {
    let root = unique_root("settings-patch-bad");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let before = std::fs::read_to_string(root.join("settings.json")).expect("设置已建");

    for body in [
        r#"{"nope":true}"#,
        r#"{"theme":"solarized"}"#,
        r#"{"locale":"fr"}"#,
        r#"{"show_tags":"yes"}"#,
        r#"{"sorting_algorithm":"Random"}"#,
        r#"{"check_dependencies_on_sort":"yes"}"#,
        r#"{"prefer_versioned_about_tags":1}"#,
        r#"[]"#,
    ] {
        let (status, response) = call(router(state.clone()), patch_json_with_token(body)).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "body={body} 响应：{response}"
        );
        assert_eq!(response["code"], "invalid_request");
    }

    assert_eq!(
        std::fs::read_to_string(root.join("settings.json")).expect("设置仍在"),
        before,
        "非法请求不得改盘"
    );
    assert!(!root.join("ui-prefs.json").exists());
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn settings_patch_is_rejected_in_read_only_mode() {
    let root = unique_root("settings-patch-readonly");
    std::fs::write(root.join("settings.json"), r#"{"schema_version": 99}"#).expect("未来版本设置");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));

    let (status, body) = call(router(state), patch_json_with_token(r#"{"theme":"light"}"#)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "conflict");
    assert!(!root.join("ui-prefs.json").exists(), "只读模式不写盘");
    std::fs::remove_dir_all(&root).ok();
}

fn json_request(method: &str, uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("x-riman-token", TOKEN)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("构造请求")
}

/// 造一个能通过校验的假游戏目录，返回应填进 `game_folder` 的路径。
fn fake_game_dir(base: &std::path::Path) -> PathBuf {
    std::fs::create_dir_all(base).expect("建游戏目录");
    #[cfg(windows)]
    {
        std::fs::write(base.join("RimWorldWin64.exe"), b"").expect("写假 exe");
        base.to_path_buf()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::fs::PermissionsExt;
        let exe = base.join("RimWorldLinux");
        std::fs::write(&exe, b"").expect("写假 exe");
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("加可执行位");
        base.to_path_buf()
    }
    #[cfg(target_os = "macos")]
    {
        let bundle = base.join("RimWorldMac.app");
        std::fs::create_dir_all(&bundle).expect("建 .app");
        bundle
    }
}

#[tokio::test]
async fn instance_get_returns_current_paths() {
    let root = unique_root("instance-get");
    std::fs::write(
        root.join("settings.json"),
        r#"{"schema_version":1,"current_instance":"Default","instances":{"Default":{"name":"Default","game_folder":"C:/Game","config_folder":"C:/Config","local_folder":"C:/Game/Mods","workshop_folder":"C:/Workshop"}}}"#,
    )
    .expect("预置设置");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));

    let (status, body) = call(router(state), get_with_token("/api/instance")).await;
    assert_eq!(status, StatusCode::OK, "响应：{body}");
    assert_eq!(body["name"], "Default");
    assert_eq!(body["game_folder"], "C:/Game");
    assert_eq!(body["config_folder"], "C:/Config");
    assert_eq!(body["local_folder"], "C:/Game/Mods");
    assert_eq!(body["workshop_folder"], "C:/Workshop");
    assert!(body.get("extra").is_none());
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn instance_patch_validates_persists_and_rescans_mods() {
    let root = unique_root("instance-patch");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    // 初始实例的目录全空：还没扫描到任何模组。
    let (_, before) = call(router(state.clone()), get_with_token("/api/bootstrap")).await;
    assert_eq!(before["counts"]["total"], 0);

    let game_folder = fake_game_dir(&root.join("game"));
    let local_folder = game_folder.join("Mods");
    let about = local_folder.join("Bob.Workbench").join("About");
    std::fs::create_dir_all(&about).expect("建本地模组");
    std::fs::write(
        about.join("About.xml"),
        "<ModMetaData><packageId>Bob.Workbench</packageId><name>Workbench</name></ModMetaData>",
    )
    .expect("写 About.xml");
    let config_folder = root.join("config");
    std::fs::create_dir_all(&config_folder).expect("建配置目录");
    std::fs::write(
        config_folder.join("ModsConfig.xml"),
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><ModsConfigData><version>1.6.0</version><activeMods><li>Bob.Workbench</li></activeMods><knownExpansions /></ModsConfigData>",
    )
    .expect("写 ModsConfig.xml");
    let workshop_folder = root.join("workshop");
    std::fs::create_dir_all(&workshop_folder).expect("建创意工坊目录");

    let body = serde_json::json!({
        "game_folder": game_folder.display().to_string(),
        "config_folder": config_folder.display().to_string(),
        "local_folder": local_folder.display().to_string(),
        "workshop_folder": workshop_folder.display().to_string(),
    })
    .to_string();
    let (status, patched) = call(
        router(state.clone()),
        json_request("PATCH", "/api/instance", &body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "响应：{patched}");
    assert_eq!(patched["name"], "Default");
    assert_eq!(patched["game_folder"], game_folder.display().to_string());
    assert_eq!(patched["local_folder"], local_folder.display().to_string());

    // 落盘 + 写前备份（ADR 0008 D4）。
    let saved: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("settings.json")).expect("读 settings.json"),
    )
    .expect("settings.json 是 JSON");
    assert_eq!(
        saved["instances"]["Default"]["game_folder"],
        game_folder.display().to_string()
    );
    let backups = std::fs::read_dir(root.join("backups").join("settings"))
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().starts_with("settings-"))
                .count()
        })
        .unwrap_or(0);
    assert!(backups >= 1, "改前应备份原文件");

    // 不重启：bootstrap 与模组列表已经按新目录重扫。
    let (_, boot) = call(router(state.clone()), get_with_token("/api/bootstrap")).await;
    assert_eq!(boot["counts"]["total"], 1, "响应：{boot}");
    assert_eq!(boot["counts"]["active"], 1);
    assert_eq!(boot["instance"]["name"], "Default");
    let (_, mods) = call(router(state), get_with_token("/api/mods?list=active")).await;
    assert_eq!(mods["total"], 1);
    assert_eq!(mods["items"][0]["package_id"], "Bob.Workbench");

    // 重启（新 AppState）后 GET 仍读到落盘的值。
    let restarted = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let (_, reloaded) = call(router(restarted), get_with_token("/api/instance")).await;
    assert_eq!(reloaded, patched);

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn instance_patch_rejects_bad_paths_and_leaves_disk_unchanged() {
    let root = unique_root("instance-patch-bad");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let before = std::fs::read_to_string(root.join("settings.json")).expect("设置已建");

    let empty_game = root.join("not-a-game");
    std::fs::create_dir_all(&empty_game).expect("建空目录");
    let game = fake_game_dir(&root.join("game"));
    let local = game.join("Mods");
    std::fs::create_dir_all(&local).expect("建 Mods 目录");
    let stray_local = root.join("stray-mods");
    std::fs::create_dir_all(&stray_local).expect("建无关目录");

    let cases = [
        serde_json::json!({ "nope": "x" }).to_string(),
        serde_json::json!({ "game_folder": 42 }).to_string(),
        "[]".to_string(),
        serde_json::json!({ "game_folder": "relative/game" }).to_string(),
        serde_json::json!({ "game_folder": empty_game.display().to_string() }).to_string(),
        serde_json::json!({ "config_folder": root.join("no-config").display().to_string() })
            .to_string(),
        serde_json::json!({
            "game_folder": game.display().to_string(),
            "local_folder": stray_local.display().to_string(),
        })
        .to_string(),
    ];
    for body in &cases {
        let (status, response) = call(
            router(state.clone()),
            json_request("PATCH", "/api/instance", body),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "body={body} 响应：{response}"
        );
        assert_eq!(response["code"], "invalid_request");
    }

    assert_eq!(
        std::fs::read_to_string(root.join("settings.json")).expect("设置仍在"),
        before,
        "非法请求不得改盘"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn instance_patch_is_rejected_in_read_only_mode() {
    let root = unique_root("instance-patch-readonly");
    std::fs::write(root.join("settings.json"), r#"{"schema_version": 99}"#).expect("未来版本设置");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));

    let (status, body) = call(
        router(state),
        json_request("PATCH", "/api/instance", r#"{"game_folder":"C:/Game"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "conflict");
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn autodetect_instance_paths_returns_four_candidate_fields() {
    let (status, body) = call(
        router(state()),
        json_request("POST", "/api/instance/autodetect", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let object = body.as_object().expect("响应是对象");
    for key in [
        "game_folder",
        "config_folder",
        "local_folder",
        "workshop_folder",
    ] {
        let value = object.get(key).unwrap_or_else(|| panic!("缺少 {key}"));
        assert!(
            value.is_null() || value.as_str().is_some_and(|text| !text.is_empty()),
            "{key} 应是 null 或非空字符串，实际：{value}"
        );
    }
}

#[tokio::test]
async fn instances_list_and_switch_keep_instance_lists_isolated() {
    let root = unique_root("instances-switch");
    let alpha_dir = root.join("alpha");
    let beta_dir = root.join("beta");
    let mut instances = serde_json::Map::new();
    for (name, dir, package_ids, active) in [
        (
            "Alpha",
            &alpha_dir,
            ["Alpha.One", "Alpha.Two"],
            ["Alpha.Two", "Alpha.One"],
        ),
        (
            "Beta",
            &beta_dir,
            ["Beta.One", "Beta.Two"],
            ["Beta.One", "Gone.Missing"],
        ),
    ] {
        let local = dir.join("Mods");
        for package_id in package_ids {
            let about = local.join(package_id).join("About");
            std::fs::create_dir_all(&about).expect("建本地模组");
            std::fs::write(
                about.join("About.xml"),
                format!(
                    "<ModMetaData><packageId>{package_id}</packageId><name>{package_id}</name></ModMetaData>"
                ),
            )
            .expect("写 About.xml");
        }
        let config = dir.join("Config");
        std::fs::create_dir_all(&config).expect("建配置目录");
        let items: String = active.iter().map(|id| format!("<li>{id}</li>")).collect();
        std::fs::write(
            config.join("ModsConfig.xml"),
            format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><ModsConfigData><version>1.6.0</version><activeMods>{items}</activeMods><knownExpansions /></ModsConfigData>"
            ),
        )
        .expect("写 ModsConfig.xml");
        instances.insert(
            name.to_string(),
            serde_json::json!({
                "name": name,
                "config_folder": config.display().to_string(),
                "local_folder": local.display().to_string(),
            }),
        );
    }
    std::fs::write(
        root.join("settings.json"),
        serde_json::json!({
            "schema_version": 1,
            "current_instance": "Alpha",
            "instances": instances,
        })
        .to_string(),
    )
    .expect("写 settings.json");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);

    let (status, listed) = call(app.clone(), get_with_token("/api/instances")).await;
    assert_eq!(status, StatusCode::OK, "响应：{listed}");
    assert_eq!(listed["current"], "Alpha");
    let items = listed["items"].as_array().expect("items 是数组");
    assert_eq!(items.len(), 2);
    assert_eq!(
        items[0],
        serde_json::json!({"name": "Alpha", "current": true})
    );
    assert_eq!(
        items[1],
        serde_json::json!({"name": "Beta", "current": false})
    );

    // 先切到 Alpha（幂等，也会按当前实例装配一次内存列表）。
    let (status, alpha) = call(
        app.clone(),
        post_json_with_token("/api/instances/switch", r#"{"name":"Alpha"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "响应：{alpha}");
    assert_eq!(alpha["current"], "Alpha");
    let (_, mods) = call(app.clone(), get_with_token("/api/mods?list=active")).await;
    let ids: Vec<&str> = mods["items"]
        .as_array()
        .expect("items 是数组")
        .iter()
        .filter_map(|item| item["package_id"].as_str())
        .collect();
    assert_eq!(ids, ["Alpha.Two", "Alpha.One"], "按 ModsConfig 恢复顺序");

    // 切到 Beta：列表整体替换，设置落盘并留备份。
    let (status, beta) = call(
        app.clone(),
        post_json_with_token("/api/instances/switch", r#"{"name":"Beta"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "响应：{beta}");
    assert_eq!(beta["current"], "Beta");
    let (_, boot) = call(app.clone(), get_with_token("/api/bootstrap")).await;
    assert_eq!(boot["instance"]["name"], "Beta");
    assert_eq!(boot["counts"]["total"], 2);
    assert_eq!(boot["counts"]["active"], 1);
    let (_, mods) = call(app.clone(), get_with_token("/api/mods?list=active")).await;
    assert_eq!(mods["items"][0]["package_id"], "Beta.One");
    let beta_one_id = mods["items"][0]["id"].as_str().expect("id").to_string();
    let (_, inactive) = call(app.clone(), get_with_token("/api/mods?list=inactive")).await;
    assert_eq!(inactive["items"][0]["package_id"], "Beta.Two");
    let beta_two_id = inactive["items"][0]["id"].as_str().expect("id").to_string();

    let saved: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("settings.json")).expect("读 settings.json"),
    )
    .expect("settings.json 是 JSON");
    assert_eq!(saved["current_instance"], "Beta");
    assert_eq!(
        saved["current_instance_path"],
        root.join("instances").join("Beta").display().to_string()
    );
    assert!(
        std::fs::read_dir(root.join("backups").join("settings"))
            .map(|entries| entries.filter_map(Result::ok).count())
            .unwrap_or(0)
            >= 1,
        "切换前应备份 settings.json"
    );

    // 在 Beta 里改序并保存：只写 Beta 的 ModsConfig.xml，Alpha 的文件不受影响。
    let beta_active = serde_json::json!({ "active": [beta_two_id, beta_one_id] }).to_string();
    let (status, reply) = call(
        app.clone(),
        post_json_with_token("/api/mods/active", &beta_active),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "响应：{reply}");
    let (status, task_ref) = call(app.clone(), post_with_token("/api/sort/apply")).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let task = wait_for_task(app.clone(), task_ref["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "任务：{task}");
    let beta_xml =
        std::fs::read_to_string(beta_dir.join("Config").join("ModsConfig.xml")).expect("读 Beta");
    let alpha_xml =
        std::fs::read_to_string(alpha_dir.join("Config").join("ModsConfig.xml")).expect("读 Alpha");
    assert!(
        beta_xml.find("beta.two") < beta_xml.find("beta.one"),
        "写回应按规范小写落盘：{beta_xml}"
    );
    assert!(!beta_xml.contains("Beta.Two"), "{beta_xml}");
    assert!(
        alpha_xml.find("Alpha.Two") < alpha_xml.find("Alpha.One"),
        "Alpha 的 ModsConfig.xml 不得被 Beta 的保存改动：{alpha_xml}"
    );

    // 切回 Alpha：列表与激活顺序和切换前一致。
    let (status, back) = call(
        app.clone(),
        post_json_with_token("/api/instances/switch", r#"{"name":"Alpha"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "响应：{back}");
    assert_eq!(back["current"], "Alpha");
    let (_, mods) = call(app, get_with_token("/api/mods?list=active")).await;
    let ids: Vec<&str> = mods["items"]
        .as_array()
        .expect("items 是数组")
        .iter()
        .filter_map(|item| item["package_id"].as_str())
        .collect();
    assert_eq!(ids, ["Alpha.Two", "Alpha.One"]);

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn instance_switch_rejects_bad_requests() {
    let root = unique_root("instances-switch-bad");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);
    for body in [
        r#"{}"#,
        r#"{"name":""}"#,
        r#"{"name":"  "}"#,
        r#"{"name":42}"#,
        r#"{"name":"Default","extra":true}"#,
        r#"[]"#,
    ] {
        let (status, reply) = call(
            app.clone(),
            post_json_with_token("/api/instances/switch", body),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body={body} 响应：{reply}");
        assert_eq!(reply["code"], "invalid_request");
    }
    let (status, reply) = call(
        app.clone(),
        post_json_with_token("/api/instances/switch", r#"{"name":"Missing"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "响应：{reply}");
    assert_eq!(reply["code"], "not_found");

    let readonly_root = unique_root("instances-switch-readonly");
    std::fs::write(
        readonly_root.join("settings.json"),
        r#"{"schema_version": 99}"#,
    )
    .expect("未来版本设置");
    let readonly = AppState::with_token(Paths::from_root(readonly_root.clone()), Token::new(TOKEN));
    let (status, reply) = call(
        router(readonly),
        post_json_with_token("/api/instances/switch", r#"{"name":"Default"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "响应：{reply}");
    assert_eq!(reply["code"], "conflict");
    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&readonly_root).ok();
}

fn delete_with_token(path: &str) -> Request<Body> {
    Request::builder()
        .method("DELETE")
        .uri(path)
        .header("x-riman-token", TOKEN)
        .body(Body::empty())
        .expect("构造 DELETE 请求")
}

#[tokio::test]
async fn instance_lifecycle_create_clone_backup_restore_delete_end_to_end() {
    let root = unique_root("instances-lifecycle");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);

    // 创建空白实例：工作区与两个默认目录落在受管 instances/ 下。
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/instances", r#"{"name":"Alpha"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["kind"], "instance");
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["detail"]["action"], "create");
    assert_eq!(task["detail"]["name"], "Alpha");

    let alpha_ws = root.join("instances").join("Alpha");
    let alpha_config = alpha_ws.join("InstanceData").join("Config");
    let alpha_local = alpha_ws.join("Mods");
    assert!(alpha_config.is_dir(), "空白实例应建配置目录");
    assert!(alpha_local.is_dir(), "空白实例应建本地模组目录");

    // 写入可克隆的配置与本地模组。
    std::fs::write(alpha_config.join("ModsConfig.xml"), b"<ModsConfigData/>").expect("写配置");
    let alpha_mod = alpha_local.join("Alpha.Mod").join("About");
    std::fs::create_dir_all(&alpha_mod).expect("建本地模组");
    std::fs::write(alpha_mod.join("About.xml"), b"<ModMetaData/>").expect("写模组");

    let settings_text = std::fs::read_to_string(root.join("settings.json")).expect("设置已建");
    let settings: Value = serde_json::from_str(&settings_text).expect("settings JSON");
    assert_eq!(
        settings["instances"]["Alpha"]["config_folder"].as_str(),
        Some(alpha_config.display().to_string().as_str())
    );
    assert_eq!(
        settings["instances"]["Alpha"]["local_folder"].as_str(),
        Some(alpha_local.display().to_string().as_str())
    );

    // 克隆：复制 config 与本地模组，不复制游戏目录；不复制 workshop（继承源路径）。
    let (status, body) = call(
        app.clone(),
        post_json_with_token(
            "/api/instances",
            r#"{"name":"Beta","clone_from":"Alpha","copy_local_mods":true}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["detail"]["action"], "clone");
    let beta_ws = root.join("instances").join("Beta");
    assert_eq!(
        std::fs::read(
            beta_ws
                .join("InstanceData")
                .join("Config")
                .join("ModsConfig.xml")
        )
        .expect("Beta 配置已复制"),
        b"<ModsConfigData/>"
    );
    assert!(
        beta_ws
            .join("Mods")
            .join("Alpha.Mod")
            .join("About")
            .join("About.xml")
            .is_file(),
        "Beta 本地模组应复制"
    );
    assert!(!beta_ws.join("Workshop").exists(), "默认不复制 workshop");

    // 备份 Alpha。
    let (status, body) = call(app.clone(), post_with_token("/api/instances/Alpha/backup")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["detail"]["action"], "backup");
    let archive = task["detail"]["file"]
        .as_str()
        .expect("备份文件名")
        .to_string();
    assert!(archive.ends_with(".zip"));
    let archive_path = root.join("backups").join("instances").join(&archive);
    assert!(archive_path.is_file(), "受管备份文件应存在");
    assert!(!archive.contains(&root.display().to_string()));

    // 改动 Alpha 后再覆盖恢复：内容回到备份时刻，旧工作区先自动留档。
    std::fs::write(alpha_config.join("ModsConfig.xml"), b"changed").expect("改配置");
    let restore_body = serde_json::json!({
        "archive": archive,
        "name": "Alpha",
        "overwrite": true
    })
    .to_string();
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/instances/restore", &restore_body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["detail"]["action"], "restore");
    assert_eq!(task["detail"]["name"], "Alpha");
    assert_eq!(
        std::fs::read(alpha_config.join("ModsConfig.xml")).expect("恢复后配置存在"),
        b"<ModsConfigData/>"
    );
    let backup_count = std::fs::read_dir(root.join("backups").join("instances"))
        .expect("备份目录")
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".zip"))
        .count();
    assert!(backup_count >= 2, "覆盖恢复前应先备份旧工作区");

    // 已存在且未允许覆盖 → 409；非法名称 / 重复名称 / 缺失克隆源校验。
    let (status, reply) = call(
        app.clone(),
        post_json_with_token(
            "/api/instances/restore",
            &serde_json::json!({"archive": archive, "name": "Alpha"}).to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{reply}");
    let (status, reply) = call(
        app.clone(),
        post_json_with_token("/api/instances", r#"{"name":"Default"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{reply}");
    let (status, reply) = call(
        app.clone(),
        post_json_with_token("/api/instances", r#"{"name":"Alpha"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{reply}");
    let (status, reply) = call(
        app.clone(),
        post_json_with_token(
            "/api/instances",
            r#"{"name":"NoSource","clone_from":"Missing"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{reply}");

    // 从同一归档恢复成新名称：工作区路径被改写到新实例目录。
    let (status, body) = call(
        app.clone(),
        post_json_with_token(
            "/api/instances/restore",
            &serde_json::json!({"archive": archive, "name": "Gamma"}).to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["detail"]["name"], "Gamma");
    let gamma_ws = root.join("instances").join("Gamma");
    assert_eq!(
        std::fs::read(
            gamma_ws
                .join("InstanceData")
                .join("Config")
                .join("ModsConfig.xml")
        )
        .expect("Gamma 配置存在"),
        b"<ModsConfigData/>"
    );
    let settings_text = std::fs::read_to_string(root.join("settings.json")).expect("设置");
    let settings: Value = serde_json::from_str(&settings_text).expect("settings JSON");
    assert_eq!(
        settings["instances"]["Gamma"]["config_folder"].as_str(),
        Some(
            gamma_ws
                .join("InstanceData")
                .join("Config")
                .display()
                .to_string()
                .as_str()
        )
    );

    // 删除：自定义非当前实例可删，工作区与设置条目都移除；当前 / Default 被拒绝。
    let (status, body) = call(app.clone(), delete_with_token("/api/instances/Gamma")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["detail"]["action"], "delete");
    assert!(!gamma_ws.exists(), "删除后工作区应移除");
    let settings_text = std::fs::read_to_string(root.join("settings.json")).expect("设置");
    let settings: Value = serde_json::from_str(&settings_text).expect("settings JSON");
    assert!(settings["instances"].get("Gamma").is_none());

    let (status, reply) = call(app.clone(), delete_with_token("/api/instances/Default")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{reply}");

    let (status, _) = call(
        app.clone(),
        post_json_with_token("/api/instances/switch", r#"{"name":"Beta"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, reply) = call(app.clone(), delete_with_token("/api/instances/Beta")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{reply}");

    // 所有任务响应不含本机绝对路径（H12）。
    let (_, tasks) = call(app.clone(), get_with_token("/api/tasks")).await;
    assert!(
        !tasks.to_string().contains(&root.display().to_string()),
        "任务响应不能回显绝对路径：{tasks}"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn instance_restore_rejects_corrupt_and_zip_slip_archives() {
    use std::io::Write as _;

    let root = unique_root("instances-archive-bad");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);
    let backups = root.join("backups").join("instances");
    std::fs::create_dir_all(&backups).expect("建受管备份目录");

    // 损坏归档：任务失败并给出固定错误码，不写入实例。
    std::fs::write(backups.join("broken.zip"), b"not a zip").expect("写坏归档");
    let (status, body) = call(
        app.clone(),
        post_json_with_token(
            "/api/instances/restore",
            r#"{"archive":"broken.zip","name":"Broken"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "{task}");
    assert_eq!(task["detail"]["code"], "instance.invalid_archive");
    assert!(!root.join("instances").join("Broken").exists());

    // Zip Slip 归档：整包拒绝，绝不在实例目录外落文件。
    let slip_path = backups.join("slip.zip");
    let manifest = serde_json::json!({
        "schema_version": 1,
        "name": "Sneaky",
        "instance": {"name": "Sneaky"}
    });
    let file = std::fs::File::create(&slip_path).expect("建 slip.zip");
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    writer
        .start_file("riman-instance.json", options)
        .expect("写 manifest");
    writer
        .write_all(manifest.to_string().as_bytes())
        .expect("写 manifest 字节");
    writer
        .add_directory("workspace/", options)
        .expect("写 workspace 目录");
    writer
        .start_file("workspace/../../evil.txt", options)
        .expect("写越界条目");
    writer.write_all(b"evil").expect("写越界字节");
    writer.finish().expect("收尾 zip");

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/instances/restore", r#"{"archive":"slip.zip"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "{task}");
    assert_eq!(task["detail"]["code"], "instance.invalid_archive");
    assert!(!root.join("evil.txt").exists(), "越界文件不能写出");
    assert!(!root.join("instances").join("Sneaky").exists());

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn instance_lifecycle_rejects_busy_and_read_only() {
    let root = unique_root("instances-busy-readonly");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state.clone());
    let active = state.create_task("sort");
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/instances", r#"{"name":"Busy"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    state.cancel_task(&active.id);
    std::fs::remove_dir_all(&root).ok();

    let readonly_root = unique_root("instances-readonly");
    std::fs::write(
        readonly_root.join("settings.json"),
        r#"{"schema_version": 99}"#,
    )
    .expect("未来版本设置");
    let readonly = AppState::with_token(Paths::from_root(readonly_root.clone()), Token::new(TOKEN));
    let app = router(readonly);
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/instances", r#"{"name":"ReadOnly"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, body) = call(app, delete_with_token("/api/instances/Default")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    std::fs::remove_dir_all(&readonly_root).ok();
}

#[tokio::test]
async fn mods_list_returns_frontend_summary_shape() {
    let (status, body) = call(router(state()), get_with_token("/api/mods")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 2);
    assert_eq!(body["offset"], 0);
    assert_eq!(body["limit"], 200);
    let items = body["items"].as_array().expect("items 是数组");
    assert_eq!(items.len(), 2);
    assert!(items[0].get("path").is_none(), "列表不下发绝对路径");
    assert_eq!(items[0]["id"], "C:-mods-Bob.Tools");
    assert_eq!(items[0]["package_id"], "Bob.Tools");
    assert_eq!(items[0]["name"], "Tools");
    assert_eq!(items[0]["authors"][0], "tester");
    assert_eq!(items[0]["supported_versions"][0], "1.5");
    assert_eq!(items[0]["source"], "local");
    assert_eq!(
        items[0]["kind"], "xml",
        "不存在的目录没有 Assemblies，按 XML"
    );
    assert_eq!(items[0]["valid"], true);
    assert_eq!(items[0]["active"], true);
    assert!(items[0]["color"].is_null());
    assert_eq!(items[0]["tags"], serde_json::json!([]));
    assert_eq!(items[0]["warnings"], serde_json::json!([]));
    assert_eq!(items[0]["errors"], serde_json::json!([]));
    assert!(items[0]["updated_at"].is_null());
    // 第二个是无效模组：不在激活列表里，留在「未激活」侧。
    assert_eq!(items[1]["valid"], false);
    assert_eq!(items[1]["active"], false);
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
async fn mods_list_filters_by_query_field_sources_and_type() {
    // 按 package_id 搜（`query` + `field` 是前端契约参数）。
    let (status, body) = call(
        router(state()),
        get_with_token("/api/mods?list=inactive&query=carol&field=package_id"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["package_id"], "Carol.Broken");

    // `sources=` 空串 = 一个来源都不选（不是「不限」）。
    let (status, body) = call(router(state()), get_with_token("/api/mods?sources=")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 0);

    let (status, body) = call(
        router(state()),
        get_with_token("/api/mods?sources=workshop"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 0, "fixture 全是 Local 模组");

    let (status, body) = call(
        router(state()),
        get_with_token("/api/mods?sources=workshop,local&type=xml&sort=name&desc=true"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 2);
    assert_eq!(body["items"][0]["name"], "Tools", "desc 按名称倒序");

    // 标签没有命中项；`include_no_tags=true` 时无标签项也算进来。
    let (status, body) = call(
        router(state()),
        get_with_token("/api/mods?tags=core&tag_mode=all&include_no_tags=true"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 2);
}

#[tokio::test]
async fn mods_list_rejects_bad_enum_values() {
    for uri in [
        "/api/mods?field=nope",
        "/api/mods?type=binary",
        "/api/mods?tag_mode=some",
        "/api/mods?sort=random",
    ] {
        let (status, body) = call(router(state()), get_with_token(uri)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
        assert_eq!(body["code"], "invalid_request");
    }
}

#[tokio::test]
async fn mod_detail_matches_frontend_contract() {
    let (status, body) = call(
        router(state()),
        get_with_token("/api/mods/C:-mods-Bob.Tools"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["id"], "C:-mods-Bob.Tools");
    assert_eq!(body["package_id"], "Bob.Tools");
    assert_eq!(body["authors"][0], "tester");
    assert_eq!(body["folder"], "Bob.Tools");
    assert_eq!(body["description"], "");
    assert_eq!(body["notes"], "");
    assert_eq!(body["dependencies"], serde_json::json!([]));
    assert_eq!(body["dependents"], serde_json::json!([]));
    assert!(body["preview_url"].is_null());
    assert!(body["steam_url"].is_null());
    assert!(
        body.get("path").is_none(),
        "详情也不下发绝对路径，只给 path_hash（S0001 §9）"
    );
}

#[tokio::test]
async fn mod_detail_embeds_about_preview_png_as_data_url() {
    let root = unique_root("preview");
    let mod_dir = root.join("mods").join("Bob.Tools");
    let about = mod_dir.join("about");
    std::fs::create_dir_all(&about).expect("建 About 目录");
    let png = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3];
    std::fs::write(about.join("preview.png"), png).expect("写预览图");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let mut bob = listed("placeholder", "Bob.Tools", "Tools", true);
    bob.path = mod_dir.clone();
    bob.path_hash = riman_core::hash::path_hash(&mod_dir);
    state.set_mods(vec![bob]);

    let hash = riman_core::hash::path_hash(&mod_dir);
    let (status, body) = call(router(state), get_with_token(&format!("/api/mods/{hash}"))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["preview_url"], "data:image/png;base64,iVBORw0KGgoBAgM=",
        "About/preview.png 大小写不敏感命中，内嵌为 data URL"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn mod_detail_resolves_dependencies_and_dependents() {
    let paths = Paths::from_root(std::env::temp_dir().join("riman-api-deps"));
    let state = AppState::with_token(paths, Token::new(TOKEN));
    let mut bob = listed("C:/mods/Bob.Tools", "Bob.Tools", "Tools", true);
    let about = bob.about.as_mut().expect("构造的模组带 About");
    about.rules.dependencies.push(riman_core::ModDependency {
        package_id: PackageId::new("Carol.Core"),
        display_name: Some("Core Library".to_string()),
        workshop_url: None,
        alternative_package_ids: Vec::new(),
    });
    let carol = listed("C:/mods/Carol.Core", "Carol.Core", "Core", true);
    state.set_mods(vec![bob, carol]);

    let (status, body) = call(
        router(state.clone()),
        get_with_token("/api/mods/C:-mods-Bob.Tools"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let dep = &body["dependencies"][0];
    assert_eq!(dep["package_id"], "Carol.Core");
    assert_eq!(dep["name"], "Core Library");
    assert_eq!(dep["id"], "C:-mods-Carol.Core");
    assert_eq!(dep["present"], true);

    let (status, body) = call(
        router(state),
        get_with_token("/api/mods/C:-mods-Carol.Core"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let dependent = &body["dependents"][0];
    assert_eq!(dependent["package_id"], "Bob.Tools");
    assert_eq!(dependent["name"], "Tools");
    assert_eq!(dependent["present"], true);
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
        .header("x-riman-token", "wrong")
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
        .header("x-riman-token", TOKEN)
        .body(Body::empty())
        .expect("构造请求")
}

fn post_json_with_token(path: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(path)
        .header("x-riman-token", TOKEN)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("构造请求")
}

fn put_json_with_token(path: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("PUT")
        .uri(path)
        .header("x-riman-token", TOKEN)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("构造请求")
}

/// 带 `loadAfter` 的两模组状态：扫描顺序是 Bob → Carol，排序后必须反过来。
fn sortable_state() -> AppState {
    let paths = Paths::from_root(std::env::temp_dir().join("riman-api-sort"));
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
    assert_eq!(task["detail"]["order_changed"], true, "{task}");

    let (status, body) = call(app.clone(), get_with_token("/api/mods?list=active")).await;
    assert_eq!(status, StatusCode::OK);
    let items = body["items"].as_array().expect("items 是数组");
    assert_eq!(items.len(), 2);
    assert_eq!(
        items[0]["package_id"], "Carol.Core",
        "被 loadAfter 的模组排前面"
    );
    assert_eq!(items[1]["package_id"], "Bob.Tools");

    // 顺序已排好后再排一次：detail 标记 order_changed=false，前端不应据此启用保存。
    let (status, body) = call(app.clone(), post_with_token("/api/sort")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task_id = body["task_id"].as_str().expect("task_id 是字符串");
    let task = wait_for_task(app, task_id).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["detail"]["order_changed"], false, "{task}");
}

#[tokio::test]
async fn active_list_keeps_load_order_and_ignores_sort_params() {
    let app = router(sortable_state());
    let (status, body) = call(
        app,
        get_with_token("/api/mods?list=active&sort=name&desc=false"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        active_package_ids(&body),
        vec!["Bob.Tools", "Carol.Core"],
        "活动列表按激活顺序返回，忽略 sort / desc"
    );
}

fn plain_three_mods() -> Vec<ListedMod> {
    vec![
        listed("C:/mods/Alpha.Mod", "a.mod", "Alpha", true),
        listed("C:/mods/Bravo.Mod", "b.mod", "Bravo", true),
        listed("C:/mods/Charlie.Mod", "c.mod", "Charlie", true),
    ]
}

fn active_package_ids(body: &Value) -> Vec<&str> {
    body["items"]
        .as_array()
        .expect("items 是数组")
        .iter()
        .map(|item| item["package_id"].as_str().unwrap_or_default())
        .collect()
}

#[tokio::test]
async fn sort_task_uses_user_rules_saved_through_rules_api() {
    let root = unique_root("sort-user-rules");
    let state = AppState::with_token(Paths::from_root(root), Token::new(TOKEN));
    state.set_mods(plain_three_mods());
    let app = router(state);

    // 默认字母序 Alpha → Bravo → Charlie；经规则编辑器同一接口把 a.mod 置底。
    let body = r#"{"timestamp": 0, "rules": {"a.mod": {"loadBottom": {"value": true}}}}"#;
    let (status, saved) = call(app.clone(), put_json_with_token("/api/rules/user", body)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    let (status, body) = call(app.clone(), post_with_token("/api/sort")).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let task_id = body["task_id"].as_str().expect("task_id 是字符串");
    let task = wait_for_task(app.clone(), task_id).await;
    assert_eq!(task["status"], "succeeded", "{task}");

    let (status, body) = call(app, get_with_token("/api/mods?list=active")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        active_package_ids(&body),
        vec!["b.mod", "c.mod", "a.mod"],
        "规则编辑器保存的 loadBottom 应在下一次排序生效"
    );
}

#[tokio::test]
async fn sort_task_applies_community_rules() {
    let root = unique_root("sort-community-rules");
    let paths = Paths::from_root(root);
    let dbs_dir = paths.dbs_dir();
    std::fs::create_dir_all(&dbs_dir).expect("建 dbs 目录");
    std::fs::write(
        dbs_dir.join("communityRules.json"),
        r#"{"timestamp": 1, "rules": {"b.mod": {"loadAfter": {"c.mod": {"name": "Charlie"}}}}}"#,
    )
    .expect("预置社区规则");
    let state = AppState::with_token(paths, Token::new(TOKEN));
    state.set_mods(plain_three_mods());
    let app = router(state);

    let (status, body) = call(app.clone(), post_with_token("/api/sort")).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let task_id = body["task_id"].as_str().expect("task_id 是字符串");
    let task = wait_for_task(app.clone(), task_id).await;
    assert_eq!(task["status"], "succeeded", "{task}");

    let (_, body) = call(app, get_with_token("/api/mods?list=active")).await;
    assert_eq!(
        active_package_ids(&body),
        vec!["a.mod", "c.mod", "b.mod"],
        "社区规则里 b.mod loadAfter c.mod 应把 Charlie 排到 Bravo 前"
    );
}

#[tokio::test]
async fn sort_task_fails_when_rules_file_is_corrupt() {
    let root = unique_root("sort-bad-rules");
    let paths = Paths::from_root(root);
    let dbs_dir = paths.dbs_dir();
    std::fs::create_dir_all(&dbs_dir).expect("建 dbs 目录");
    std::fs::write(dbs_dir.join("communityRules.json"), "{ not json").expect("写坏规则文件");
    let state = AppState::with_token(paths, Token::new(TOKEN));
    state.set_mods(plain_three_mods());
    let app = router(state);

    let (status, body) = call(app.clone(), post_with_token("/api/sort")).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let task_id = body["task_id"].as_str().expect("task_id 是字符串");
    let task = wait_for_task(app, task_id).await;
    assert_eq!(task["status"], "failed", "{task}");
    assert!(
        task["message"]
            .as_str()
            .is_some_and(|message| message.contains("读取社区规则库失败")),
        "失败消息应说明规则库读取失败：{}",
        task["message"]
    );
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
                .header("x-riman-token", TOKEN)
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
async fn graceful_shutdown_closes_open_sse_streams() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let state = state();
    let listener = riman_server::bind_local(0).await.expect("绑定回环端口");
    let addr = listener.local_addr().expect("读取监听地址");
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        riman_server::serve_with_shutdown(listener, state, async {
            let _ = shutdown_rx.await;
        })
        .await
    });

    // 模拟桌面端一直挂着的 `/api/events`：读完响应头后连接保持打开。
    let mut sse = tokio::net::TcpStream::connect(addr)
        .await
        .expect("连接本地 server");
    let request = format!(
        "GET /api/events HTTP/1.1\r\nHost: {addr}\r\nx-riman-token: {TOKEN}\r\naccept: text/event-stream\r\n\r\n"
    );
    sse.write_all(request.as_bytes())
        .await
        .expect("发送 SSE 请求");
    let mut headers = Vec::new();
    let mut buf = [0u8; 512];
    while !headers.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = sse.read(&mut buf).await.expect("读取 SSE 响应头");
        assert!(read > 0, "SSE 连接在响应头之前关闭");
        headers.extend_from_slice(&buf[..read]);
    }
    assert!(
        String::from_utf8_lossy(&headers).starts_with("HTTP/1.1 200"),
        "SSE 应返回 200：{}",
        String::from_utf8_lossy(&headers)
    );

    shutdown_tx.send(()).expect("发送关停信号");
    let result = tokio::time::timeout(Duration::from_secs(1), server)
        .await
        .expect("优雅关闭不应被 SSE 长连接卡住")
        .expect("server 任务不应 panic");
    assert!(result.is_ok(), "server 应正常退出：{result:?}");
    drop(sse);
}

#[tokio::test]
async fn unknown_list_filter_is_rejected() {
    let (status, body) = call(router(state()), get_with_token("/api/mods?list=all")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "invalid_request");
}

#[tokio::test]
async fn list_filters_split_active_from_inactive_including_invalid() {
    // fixture 里 Bob 有效（在激活列表）、Carol 无效（不在激活列表）：
    // 无效模组不进 active，但留在 inactive 一侧，才能和 `counts.inactive = total - active` 对账。
    let (status, body) = call(router(state()), get_with_token("/api/mods?list=inactive")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["valid"], false);
    let (status, body) = call(router(state()), get_with_token("/api/mods?list=active")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["package_id"], "Bob.Tools");
    assert_eq!(body["items"][0]["active"], true);
}

#[tokio::test]
async fn dbs_report_missing_files_as_absent() {
    let root = std::env::temp_dir().join("riman-api-dbs-empty");
    let _ = std::fs::remove_dir_all(&root);
    let state = AppState::with_token(Paths::from_root(root), Token::new(TOKEN));

    let (status, body) = call(router(state), get_with_token("/api/dbs")).await;
    assert_eq!(status, StatusCode::OK);
    let items = body["items"].as_array().expect("items 是数组");
    assert_eq!(items.len(), 6);
    assert!(
        items.iter().all(|item| item["exists"] == false),
        "空 dbs 目录下六个库都应标不存在"
    );
    assert_eq!(items[0]["key"], "steam");
    assert!(items[0]["updated_at"].is_null());
    assert_eq!(items[0]["entries"], 0);
}

#[tokio::test]
async fn dbs_status_cache_hits_and_put_rules_invalidates_it() {
    let root = unique_root("dbs-cache");
    let state = AppState::with_token(Paths::from_root(root), Token::new(TOKEN));
    let app = router(state);

    let (status, before) = call(app.clone(), get_with_token("/api/dbs")).await;
    assert_eq!(status, StatusCode::OK);
    let user_rules = before["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["key"] == "user_rules")
        .expect("user_rules 项");
    assert_eq!(user_rules["entries"], 0);

    let body = r#"{"timestamp": 0, "rules": {"a.mod": {"loadBottom": {"value": true}}}}"#;
    let (status, saved) = call(app.clone(), put_json_with_token("/api/rules/user", body)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    for _ in 0..2 {
        let (status, after) = call(app.clone(), get_with_token("/api/dbs")).await;
        assert_eq!(status, StatusCode::OK);
        let user_rules = after["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|item| item["key"] == "user_rules")
            .expect("user_rules 项");
        assert_eq!(user_rules["entries"], 1, "写回后缓存应主动失效并反映新条目");
    }
}

#[tokio::test]
async fn dbs_read_version_and_entries_from_files() {
    let root = std::env::temp_dir().join("riman-api-dbs-filled");
    let _ = std::fs::remove_dir_all(&root);
    let paths = Paths::from_root(root);
    let dbs_dir = paths.dbs_dir();
    std::fs::create_dir_all(&dbs_dir).expect("创建 dbs 目录");
    std::fs::write(
        dbs_dir.join("steamDB.json"),
        include_str!("../../core/tests/fixtures/steamdb-sample.json"),
    )
    .expect("写入 steamDB.json");
    std::fs::write(
        dbs_dir.join("communityRules.json"),
        include_str!("../../core/tests/fixtures/community-rules-sample.json"),
    )
    .expect("写入 communityRules.json");

    let state = AppState::with_token(paths, Token::new(TOKEN));
    let (status, body) = call(router(state), get_with_token("/api/dbs")).await;
    assert_eq!(status, StatusCode::OK);
    let items = body["items"].as_array().expect("items 是数组");
    assert_eq!(items[0]["key"], "steam");
    assert!(
        items[0]["entries"].as_u64().unwrap_or(0) > 0,
        "steamDB 应有条目"
    );
    assert!(
        items[0]["updated_at"].as_u64().is_some(),
        "存在的库要带修改时间"
    );
    assert_eq!(items[1]["key"], "community_rules");
    assert!(
        items[1]["entries"].as_u64().unwrap_or(0) > 0,
        "社区规则应有条目"
    );
    assert_eq!(items[2]["key"], "user_rules");
    assert_eq!(items[2]["exists"], false);
}

#[tokio::test]
async fn dbs_report_replacements_and_versions_files() {
    let root = unique_root("dbs-extra");
    let paths = Paths::from_root(root);
    let dbs_dir = paths.dbs_dir();
    std::fs::create_dir_all(dbs_dir.join("UseThisInstead")).expect("建 UseThisInstead");
    std::fs::create_dir_all(dbs_dir.join("rimworld-versions")).expect("建版本库目录");
    std::fs::write(
        dbs_dir.join("UseThisInstead").join("replacements.json.gz"),
        br#"{"A.B":{"newPackageId":"C.D","newName":"Renamed"}}"#,
    )
    .expect("写 replacements");
    std::fs::write(
        dbs_dir
            .join("rimworld-versions")
            .join("rimworld_versions.json"),
        br#"{"1.5":["A.B"],"1.6":["A.B","C.D"]}"#,
    )
    .expect("写版本库");
    std::fs::write(
        dbs_dir.join("ModIdsToFix.xml"),
        "<modIds><li>A.B</li><li>C.D</li></modIds>",
    )
    .expect("写免版本警告名单");

    let state = AppState::with_token(paths, Token::new(TOKEN));
    let (status, body) = call(router(state), get_with_token("/api/dbs")).await;
    assert_eq!(status, StatusCode::OK);
    let items = body["items"].as_array().expect("items 是数组");
    assert_eq!(items.len(), 6);
    assert_eq!(items[3]["key"], "use_this_instead");
    assert_eq!(items[3]["exists"], true);
    assert_eq!(items[3]["entries"], 1);
    assert_eq!(items[4]["key"], "rimworld_versions");
    assert_eq!(items[4]["entries"], 2);
    assert_eq!(items[5]["key"], "no_version_warning");
    assert_eq!(items[5]["exists"], true);
    assert_eq!(items[5]["entries"], 2);
}

#[tokio::test]
async fn db_verify_rejects_unknown_key() {
    let state = AppState::with_token(
        Paths::from_root(unique_root("db-verify-bad")),
        Token::new(TOKEN),
    );
    let (status, body) = call(router(state), get_with_token("/api/dbs/nope/verify")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "invalid_request");
}

#[tokio::test]
async fn db_verify_reports_absent_file_without_error() {
    let root = unique_root("db-verify-empty");
    let state = AppState::with_token(Paths::from_root(root), Token::new(TOKEN));

    let (status, body) = call(router(state), get_with_token("/api/dbs/user_rules/verify")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["key"], "user_rules");
    assert_eq!(body["exists"], false);
    assert!(body["report"].is_null());
    assert!(body["error"].is_null(), "文件不存在不算校验错误");
}

#[tokio::test]
async fn db_verify_returns_report_for_existing_steam_db() {
    let root = unique_root("db-verify-filled");
    let paths = Paths::from_root(root);
    let dbs_dir = paths.dbs_dir();
    std::fs::create_dir_all(&dbs_dir).expect("创建 dbs 目录");
    std::fs::write(
        dbs_dir.join("steamDB.json"),
        include_str!("../../core/tests/fixtures/steamdb-sample.json"),
    )
    .expect("写入 steamDB.json");
    let state = AppState::with_token(paths, Token::new(TOKEN));

    let (status, body) = call(router(state), get_with_token("/api/dbs/steam/verify")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["exists"], true);
    let report = body["report"].as_object().expect("report 是对象");
    assert!(report["entries"].as_u64().unwrap_or(0) > 0);
    assert!(report["duplicate_keys"].is_array());
    assert!(report["unknown_fields"].is_array());
    assert!(report["has_issues"].is_boolean());
}

#[tokio::test]
async fn apply_requires_instance() {
    let state = AppState::with_token(
        Paths::from_root(unique_root("apply-no-instance")),
        Token::new(TOKEN),
    );
    let (status, body) = call(router(state), post_with_token("/api/sort/apply")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "invalid_request");
}

#[tokio::test]
async fn apply_writes_active_order_with_backup() {
    let root = unique_root("apply-writes");
    let config_dir = root.join("config");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    let mods_config = config_dir.join("ModsConfig.xml");
    std::fs::write(
        &mods_config,
        include_str!("../../core/tests/fixtures/mods_config/ModsConfig.xml"),
    )
    .expect("写 ModsConfig.xml");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![
        listed("C:/mods/Bob.Tools", "Bob.Tools", "Tools", true),
        listed("C:/mods/Carol.Core", "Carol.Core", "Core", true),
    ]);
    state.set_active_order(vec![
        PathBuf::from("C:/mods/Carol.Core"),
        PathBuf::from("C:/mods/Bob.Tools"),
    ]);
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config: mods_config.clone(),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });

    let app = router(state);
    let (status, body) = call(app.clone(), post_with_token("/api/sort/apply")).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let task_id = body["task_id"].as_str().expect("task_id").to_string();
    let task = wait_for_task(app, &task_id).await;
    assert_eq!(task["status"], "succeeded");
    assert_eq!(task["kind"], "apply");

    let text = std::fs::read_to_string(&mods_config).expect("读回 ModsConfig.xml");
    let carol = text.find("carol.core").expect("写回 carol.core");
    let bob = text.find("bob.tools").expect("写回 bob.tools");
    assert!(carol < bob, "激活顺序应写回成 Carol 在前：\n{text}");
    assert!(
        !text.contains("Carol.Core") && !text.contains("Bob.Tools"),
        "activeMods 应写规范小写 packageId：\n{text}"
    );

    let backups = std::fs::read_dir(root.join("backups").join("mods_config"))
        .expect("备份目录应存在")
        .count();
    assert!(backups >= 1, "改写前应留下备份");
}

#[tokio::test]
async fn config_backups_lists_valid_entries_without_paths() {
    let root = unique_root("config-backups-list");
    let dir = root.join("backups").join("mods_config");
    std::fs::create_dir_all(&dir).expect("建备份目录");
    std::fs::write(
        dir.join("ModsConfig-1700000000.xml"),
        "<ModsConfigData><version>1.5</version><activeMods><li>a</li><li>b</li></activeMods><knownExpansions /></ModsConfigData>",
    )
    .expect("写旧备份");
    std::fs::write(
        dir.join("ModsConfig-1700000100-1.xml"),
        "<ModsConfigData><version>1.5</version><activeMods><li>a</li></activeMods><knownExpansions /></ModsConfigData>",
    )
    .expect("写新备份");
    std::fs::write(dir.join("ModsConfig-1700000200.xml"), "<broken").expect("写坏备份");
    std::fs::write(
        dir.join("ModsConfig-1700000300.xml"),
        "<ModsConfigData><version>1.5</version><activeMods /><knownExpansions /></ModsConfigData>",
    )
    .expect("写空备份");
    std::fs::write(dir.join("notes.xml"), "<ModsConfigData />").expect("写无关文件");
    std::fs::write(dir.join("ModsConfig-1700000400.txt"), "x").expect("写非 xml");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let (status, body) = call(router(state), get_with_token("/api/mods/config-backups")).await;
    assert_eq!(status, StatusCode::OK, "响应：{body}");
    let items = body["items"].as_array().expect("items 是数组");
    assert_eq!(items.len(), 2, "{body}");
    assert_eq!(items[0]["id"], "ModsConfig-1700000100-1.xml");
    assert_eq!(items[0]["created_at"], 1_700_000_100_i64);
    assert_eq!(items[0]["mod_count"], 1);
    assert_eq!(items[1]["id"], "ModsConfig-1700000000.xml");
    assert_eq!(items[1]["mod_count"], 2);
    let text = body.to_string();
    assert!(
        !text.contains(&root.display().to_string()) && !text.contains("mods_config"),
        "列表不得包含绝对路径或目录：{text}"
    );

    // 目录不存在时返回空列表。
    let empty_root = unique_root("config-backups-empty");
    let empty_state = AppState::with_token(Paths::from_root(empty_root.clone()), Token::new(TOKEN));
    let (status, empty) = call(
        router(empty_state),
        get_with_token("/api/mods/config-backups"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(empty["items"].as_array().is_some_and(Vec::is_empty));

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&empty_root).ok();
}

#[tokio::test]
async fn config_restore_restores_active_mods_and_backs_up_current() {
    let root = unique_root("config-restore");
    let config_dir = root.join("config");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    let mods_config = config_dir.join("ModsConfig.xml");
    std::fs::write(
        &mods_config,
        r#"<ModsConfigData>
  <version>1.5.4243 rev1261</version>
  <activeMods>
    <li>ludeon.rimworld</li>
    <li>zeta.current</li>
  </activeMods>
  <knownExpansions>
    <li>ludeon.rimworld.royalty</li>
  </knownExpansions>
  <futureCustom field="keep">1</futureCustom>
</ModsConfigData>
"#,
    )
    .expect("写当前 ModsConfig.xml");
    let backup_dir = root.join("backups").join("mods_config");
    std::fs::create_dir_all(&backup_dir).expect("建备份目录");
    std::fs::write(
        backup_dir.join("ModsConfig-1700000000.xml"),
        r#"<ModsConfigData>
  <version>1.4.0000</version>
  <activeMods>
    <li>Ludeon.RimWorld</li>
    <li>Alpha.One</li>
    <li>Missing.Mod</li>
  </activeMods>
  <knownExpansions>
    <li>ludeon.rimworld.ideology</li>
  </knownExpansions>
</ModsConfigData>
"#,
    )
    .expect("写历史备份");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![
        listed("C:/mods/Core", "Ludeon.RimWorld", "Core", true),
        listed("C:/mods/Alpha", "Alpha.One", "Alpha", true),
    ]);
    state.set_active_order(vec![
        PathBuf::from("C:/mods/Core"),
        PathBuf::from("C:/mods/Alpha"),
    ]);
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config: mods_config.clone(),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    let app = router(state);

    let (status, reply) = call(
        app.clone(),
        post_json_with_token(
            "/api/mods/config-restore",
            r#"{"id":"ModsConfig-1700000000.xml"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "响应：{reply}");
    let task_id = reply["task_id"].as_str().expect("task_id").to_string();
    let task = wait_for_task(app.clone(), &task_id).await;
    assert_eq!(task["status"], "succeeded", "任务：{task}");
    assert_eq!(task["kind"], "restore");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("3 个 activeMods 条目") && message.contains("其中 1 个未匹配"),
        "任务消息应报告写回与未匹配数量：{message}"
    );

    let text = std::fs::read_to_string(&mods_config).expect("读回 ModsConfig.xml");
    let core = text.find("<li>ludeon.rimworld</li>").expect("恢复 core");
    let alpha = text.find("<li>alpha.one</li>").expect("恢复 alpha 小写");
    let missing = text.find("<li>missing.mod</li>").expect("保留未安装条目");
    assert!(core < alpha && alpha < missing, "按备份顺序恢复：\n{text}");
    assert!(
        text.contains("1.5.4243 rev1261"),
        "保留当前 version：\n{text}"
    );
    assert!(
        text.contains("ludeon.rimworld.royalty") && !text.contains("ideology"),
        "保留当前 knownExpansions：\n{text}"
    );
    assert!(
        text.contains("<futureCustom field=\"keep\">1</futureCustom>"),
        "保留当前未知字段：\n{text}"
    );

    // 恢复前必须先备份当前文件：备份目录里应出现含 zeta.current 的新备份。
    let backed_up = std::fs::read_dir(&backup_dir)
        .expect("列备份目录")
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name() != "ModsConfig-1700000000.xml")
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .any(|content| content.contains("zeta.current"));
    assert!(backed_up, "恢复前应备份当前 ModsConfig.xml");

    let (_, active) = call(app.clone(), get_with_token("/api/mods?list=active")).await;
    let ids: Vec<&str> = active["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["package_id"].as_str())
        .collect();
    assert_eq!(ids, ["Ludeon.RimWorld", "Alpha.One"], "内存激活顺序应刷新");

    let (_, listed_backup) = call(app, get_with_token("/api/mods/config-backups")).await;
    let items = listed_backup["items"].as_array().expect("items");
    assert!(items.len() >= 2, "应列出新备份：{listed_backup}");
    assert!(
        items
            .iter()
            .any(|item| item["id"] == "ModsConfig-1700000000.xml"),
        "历史备份仍应保留（默认保留 30 份）"
    );
    assert!(
        items.iter().any(|item| item["mod_count"] == 2
            && item["created_at"].as_i64().unwrap_or(0) > 1_700_000_000),
        "新备份应含当前 2 个模组：{listed_backup}"
    );

    std::fs::remove_dir_all(&root).ok();
}

fn restore_fixture(tag: &str) -> (PathBuf, ModsConfigFixture) {
    let root = unique_root(tag);
    let config_dir = root.join("config");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    let mods_config = config_dir.join("ModsConfig.xml");
    let backup_dir = root.join("backups").join("mods_config");
    std::fs::create_dir_all(&backup_dir).expect("建备份目录");
    let fixture = ModsConfigFixture {
        config_dir,
        mods_config,
        backup_dir,
    };
    (root, fixture)
}

struct ModsConfigFixture {
    config_dir: PathBuf,
    mods_config: PathBuf,
    backup_dir: PathBuf,
}

#[tokio::test]
async fn config_restore_rejects_bad_requests() {
    // 无激活实例：400。
    let root = unique_root("config-restore-no-instance");
    let backup_dir = root.join("backups").join("mods_config");
    std::fs::create_dir_all(&backup_dir).expect("建备份目录");
    std::fs::write(
        backup_dir.join("ModsConfig-1700000000.xml"),
        "<ModsConfigData><version>1.5</version><activeMods><li>a</li></activeMods><knownExpansions /></ModsConfigData>",
    )
    .expect("写备份");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let (status, body) = call(
        router(state),
        post_json_with_token(
            "/api/mods/config-restore",
            r#"{"id":"ModsConfig-1700000000.xml"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "响应：{body}");
    assert_eq!(body["code"], "invalid_request");
    std::fs::remove_dir_all(&root).ok();

    let (root, fixture) = restore_fixture("config-restore-bad");
    std::fs::write(&fixture.mods_config, "<ModsConfigData><version>1.5</version><activeMods><li>a</li></activeMods><knownExpansions /></ModsConfigData>").expect("写当前配置");
    std::fs::write(fixture.backup_dir.join("broken.xml"), "<broken").expect("写坏备份");
    std::fs::write(
        fixture.backup_dir.join("empty.xml"),
        "<ModsConfigData><version>1.5</version><activeMods /><knownExpansions /></ModsConfigData>",
    )
    .expect("写空备份");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: fixture.config_dir.clone(),
        mods_config: fixture.mods_config.clone(),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    let app = router(state);

    for body in [
        r#"{}"#,
        r#"[]"#,
        r#"{"id":42}"#,
        r#"{"id":"../ModsConfig-1.xml"}"#,
        r#"{"id":"sub/ModsConfig-1.xml"}"#,
        r#"{"id":"sub\\ModsConfig-1.xml"}"#,
        r#"{"id":"ModsConfig-1.txt"}"#,
        r#"{"id":"ModsConfig-1.xml","extra":true}"#,
    ] {
        let (status, reply) = call(
            app.clone(),
            post_json_with_token("/api/mods/config-restore", body),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body={body} 响应：{reply}");
        assert_eq!(reply["code"], "invalid_request", "body={body}");
    }

    let (status, reply) = call(
        app.clone(),
        post_json_with_token("/api/mods/config-restore", r#"{"id":"ModsConfig-999.xml"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "响应：{reply}");
    assert_eq!(reply["code"], "not_found");

    for id in ["broken.xml", "empty.xml"] {
        let (status, reply) = call(
            app.clone(),
            post_json_with_token("/api/mods/config-restore", &format!(r#"{{"id":"{id}"}}"#)),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "id={id} 响应：{reply}"
        );
        assert_eq!(reply["code"], "parse_error", "id={id}");
    }

    // 有效备份，但当前 ModsConfig.xml 缺失或损坏：400。
    let valid_backup = "<ModsConfigData><version>1.5</version><activeMods><li>a</li></activeMods><knownExpansions /></ModsConfigData>";
    std::fs::write(fixture.backup_dir.join("valid.xml"), valid_backup).expect("写有效备份");
    std::fs::remove_file(&fixture.mods_config).expect("删当前配置");
    let (status, reply) = call(
        app.clone(),
        post_json_with_token("/api/mods/config-restore", r#"{"id":"valid.xml"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "响应：{reply}");
    assert_eq!(reply["code"], "invalid_request");

    std::fs::write(&fixture.mods_config, "<broken").expect("写坏当前配置");
    let (status, reply) = call(
        app.clone(),
        post_json_with_token("/api/mods/config-restore", r#"{"id":"valid.xml"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "响应：{reply}");
    assert_eq!(reply["code"], "invalid_request");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn config_backup_diff_previews_restore_changes() {
    let (root, fixture) = restore_fixture("config-backup-diff");
    std::fs::write(
        &fixture.mods_config,
        "<ModsConfigData><version>1.5</version><activeMods><li>a</li></activeMods><knownExpansions /></ModsConfigData>",
    )
    .expect("写当前配置");
    std::fs::write(
        fixture.backup_dir.join("ModsConfig-1700000000.xml"),
        r#"<ModsConfigData>
  <version>1.4.0000</version>
  <activeMods>
    <li>Ludeon.RimWorld</li>
    <li>Beta.Two</li>
    <li>Gamma.Three</li>
    <li>Alpha.One</li>
    <li>ghost.mod</li>
  </activeMods>
  <knownExpansions />
</ModsConfigData>
"#,
    )
    .expect("写备份");
    std::fs::write(fixture.backup_dir.join("broken.xml"), "<broken").expect("写坏备份");
    std::fs::write(
        fixture.backup_dir.join("empty.xml"),
        "<ModsConfigData><version>1.5</version><activeMods /><knownExpansions /></ModsConfigData>",
    )
    .expect("写空备份");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![
        listed("C:/mods/Core", "Ludeon.RimWorld", "Core", true),
        listed("C:/mods/Alpha", "Alpha.One", "Alpha", true),
        listed("C:/mods/Beta", "Beta.Two", "Beta", true),
        listed("C:/mods/Gamma", "Gamma.Three", "Gamma", true),
        listed("C:/mods/Delta", "Delta.Four", "Delta", true),
    ]);
    state.set_active_order(vec![
        PathBuf::from("C:/mods/Core"),
        PathBuf::from("C:/mods/Gamma"),
        PathBuf::from("C:/mods/Beta"),
        PathBuf::from("C:/mods/Delta"),
    ]);
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: fixture.config_dir.clone(),
        mods_config: fixture.mods_config.clone(),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    let app = router(state);

    let (status, body) = call(
        app.clone(),
        get_with_token("/api/mods/config-backup-diff?id=ModsConfig-1700000000.xml"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "响应：{body}");
    assert_eq!(body["id"], "ModsConfig-1700000000.xml");
    // 备份有、当前未激活：已安装的 Alpha 与未安装的 ghost。
    assert_eq!(body["added_count"], 2, "{body}");
    let added = body["added"].as_array().expect("added");
    assert_eq!(added[0]["package_id"], "Alpha.One");
    assert_eq!(added[0]["name"], "Alpha");
    assert_eq!(added[0]["installed"], true);
    assert!(added[0]["id"].is_string(), "已安装模组应带 id：{body}");
    assert_eq!(added[1]["package_id"], "ghost.mod");
    assert_eq!(added[1]["installed"], false);
    assert!(added[1]["id"].is_null(), "未安装模组不应带 id：{body}");
    // 当前激活、备份没有：Delta。
    assert_eq!(body["removed_count"], 1, "{body}");
    assert_eq!(body["removed"][0]["package_id"], "Delta.Four");
    assert_eq!(body["removed"][0]["name"], "Delta");
    assert_eq!(body["removed"][0]["installed"], true);
    // 共有的 Core/Beta/Gamma 中 Beta 与 Gamma 位置互换。
    assert_eq!(body["moved_count"], 2, "{body}");
    let moved: Vec<&str> = body["moved"]
        .as_array()
        .expect("moved")
        .iter()
        .filter_map(|item| item["package_id"].as_str())
        .collect();
    assert_eq!(moved, ["Beta.Two", "Gamma.Three"]);

    let text = body.to_string();
    assert!(
        !text.contains(&root.display().to_string()) && !text.contains("mods_config"),
        "差异预览不得包含绝对路径或目录：{text}"
    );

    let (status, reply) = call(app.clone(), get_with_token("/api/mods/config-backup-diff")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "缺 id 响应：{reply}");
    assert_eq!(reply["code"], "invalid_request");
    let (status, reply) = call(
        app.clone(),
        get_with_token("/api/mods/config-backup-diff?id=..%2FModsConfig-1.xml"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "非法 id 响应：{reply}");
    assert_eq!(reply["code"], "invalid_request");
    let (status, reply) = call(
        app.clone(),
        get_with_token("/api/mods/config-backup-diff?id=ModsConfig-999.xml"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "响应：{reply}");
    assert_eq!(reply["code"], "not_found");
    for id in ["broken.xml", "empty.xml"] {
        let (status, reply) = call(
            app.clone(),
            get_with_token(&format!("/api/mods/config-backup-diff?id={id}")),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "id={id} 响应：{reply}"
        );
        assert_eq!(reply["code"], "parse_error", "id={id}");
    }

    // 无活动实例：400。
    let no_instance = AppState::with_token(
        Paths::from_root(unique_root("config-diff-no-inst")),
        Token::new(TOKEN),
    );
    let (status, reply) = call(
        router(no_instance),
        get_with_token("/api/mods/config-backup-diff?id=ModsConfig-1700000000.xml"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "响应：{reply}");
    assert_eq!(reply["code"], "invalid_request");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn apply_and_restore_are_mutually_exclusive() {
    let (root, fixture) = restore_fixture("config-restore-conflict");
    let valid = "<ModsConfigData><version>1.5</version><activeMods><li>a</li></activeMods><knownExpansions /></ModsConfigData>";
    std::fs::write(&fixture.mods_config, valid).expect("写当前配置");
    std::fs::write(fixture.backup_dir.join("valid.xml"), valid).expect("写备份");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: fixture.config_dir.clone(),
        mods_config: fixture.mods_config.clone(),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    let held = state
        .try_create_exclusive_task("apply", &["apply", "restore"])
        .expect("创建占位任务");
    let app = router(state.clone());

    let (status, reply) = call(
        app.clone(),
        post_json_with_token("/api/mods/config-restore", r#"{"id":"valid.xml"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "响应：{reply}");
    assert_eq!(reply["code"], "conflict");

    let (status, reply) = call(app.clone(), post_with_token("/api/sort/apply")).await;
    assert_eq!(status, StatusCode::CONFLICT, "响应：{reply}");
    assert_eq!(reply["code"], "conflict");

    // 占位任务进入终态后允许创建恢复任务。
    state.update_task(&held.id, TaskStatus::Succeeded, Some(100), "占位完成");
    let (status, reply) = call(
        app.clone(),
        post_json_with_token("/api/mods/config-restore", r#"{"id":"valid.xml"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "响应：{reply}");
    let task = wait_for_task(app, reply["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "任务：{task}");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn set_active_replaces_order_and_returns_it() {
    let app = router(sortable_state());
    let body = r#"{"active":["C:-mods-Carol.Core","C:-mods-Bob.Tools"]}"#;
    let (status, reply) = call(app.clone(), post_json_with_token("/api/mods/active", body)).await;
    assert_eq!(status, StatusCode::OK, "响应体：{reply}");
    assert_eq!(
        reply["active"],
        serde_json::json!(["C:-mods-Carol.Core", "C:-mods-Bob.Tools"])
    );

    let (status, list) = call(app, get_with_token("/api/mods?list=active")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["items"][0]["package_id"], "Carol.Core");
    assert_eq!(list["items"][1]["package_id"], "Bob.Tools");
}

#[tokio::test]
async fn set_active_rejects_unknown_path_hash() {
    let app = router(sortable_state());
    let body = r#"{"active":["C:-mods-Carol.Core","C:-mods-Nope"]}"#;
    let (status, reply) = call(app.clone(), post_json_with_token("/api/mods/active", body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        reply["message"]
            .as_str()
            .unwrap_or_default()
            .contains("C:-mods-Nope"),
        "错误消息应指出未知的 path_hash：{reply}"
    );

    // 拒绝时不能改动已有顺序：Bob 仍然在前。
    let (_, list) = call(app, get_with_token("/api/mods?list=active")).await;
    assert_eq!(list["items"][0]["package_id"], "Bob.Tools");
}

#[tokio::test]
async fn rules_for_missing_user_library_return_empty_document() {
    let root = unique_root("rules-empty");
    let state = AppState::with_token(Paths::from_root(root), Token::new(TOKEN));
    let (status, body) = call(router(state), get_with_token("/api/rules/user")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["timestamp"], 0);
    assert_eq!(body["rules"], serde_json::json!({}));
}

#[tokio::test]
async fn rules_reject_unknown_source() {
    let root = unique_root("rules-bad");
    let state = AppState::with_token(Paths::from_root(root), Token::new(TOKEN));
    let (status, body) = call(router(state), get_with_token("/api/rules/other")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "invalid_request");
}

#[tokio::test]
async fn rules_put_round_trips_stamps_time_and_backs_up() {
    let root = unique_root("rules-put");
    let paths = Paths::from_root(root.clone());
    let dbs_dir = paths.dbs_dir();
    std::fs::create_dir_all(&dbs_dir).expect("建 dbs 目录");
    std::fs::write(
        dbs_dir.join("communityRules.json"),
        include_str!("../../core/tests/fixtures/community-rules-sample.json"),
    )
    .expect("预置社区规则");
    let state = AppState::with_token(paths, Token::new(TOKEN));
    let app = router(state);

    let body = include_str!("../../core/tests/fixtures/community-rules-sample.json");
    let (status, saved) = call(
        app.clone(),
        put_json_with_token("/api/rules/community", body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(
        saved["timestamp"].as_i64().unwrap_or(0) > 1_700_000_000,
        "timestamp 应换成服务端当前时间：{saved}"
    );
    assert_eq!(saved["rules"].as_object().map(|rules| rules.len()), Some(2));
    assert_eq!(saved["futureTop"]["keep"], true, "未知顶层字段要保留");

    let (status, fetched) = call(app.clone(), get_with_token("/api/rules/community")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fetched["timestamp"], saved["timestamp"]);
    assert_eq!(
        fetched["rules"]["test.test1"]["loadBefore"]["a.a"]["name"],
        "AA"
    );

    let backups = std::fs::read_dir(root.join("backups").join("rules"))
        .expect("备份目录应存在")
        .count();
    assert!(backups >= 1, "覆盖已有规则库前要留备份");
}

#[tokio::test]
async fn player_log_is_unavailable_without_a_path() {
    let root = unique_root("log-none");
    let state = AppState::with_token(Paths::from_root(root), Token::new(TOKEN));
    let (status, body) = call(router(state), get_with_token("/api/logs/player?tail=500")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["available"], false);
    assert_eq!(body["name"], "Player.log");
    assert_eq!(body["lines"], serde_json::json!([]));
    assert_eq!(body["stats"]["total"], 0);
}

#[tokio::test]
async fn crash_report_is_unavailable_without_a_log_path() {
    let root = unique_root("crash-none");
    let state = AppState::with_token(Paths::from_root(root), Token::new(TOKEN));
    let (status, body) = call(router(state), get_with_token("/api/logs/crash-report")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["available"], false);
    assert_eq!(body["status"], "unavailable");
    assert_eq!(body["candidates"], serde_json::json!([]));
    assert_eq!(body["recent_changes"]["backup_available"], false);
}

#[tokio::test]
async fn crash_report_attributes_candidate_and_recent_changes_without_paths() {
    let root = unique_root("crash-report");
    let backups = root.join("backups").join("mods_config");
    std::fs::create_dir_all(&backups).expect("建备份目录");
    std::fs::write(
        backups.join("ModsConfig-200.xml"),
        "<ModsConfigData><version>1.5</version><activeMods><li>Bob.Tools</li><li>Old.Mod</li></activeMods><knownExpansions/></ModsConfigData>",
    )
    .expect("写备份");
    let log = root.join("Player.log");
    std::fs::write(
        &log,
        "[Error] Exception in Bob.Tools loader from C:\\Users\\zhou\\mods\\Bob.Tools\n  at Bob.Tools.Loader () [0x00000]\n",
    )
    .expect("写日志");
    let state = AppState::with_token(Paths::from_root(root), Token::new(TOKEN));
    state.set_mods(vec![
        listed("C:/mods/Bob.Tools", "Bob.Tools", "Tools", true),
        listed("C:/mods/Carol.Core", "Carol.Core", "Core", true),
    ]);
    state.set_active_order(vec![
        PathBuf::from("C:/mods/Bob.Tools"),
        PathBuf::from("C:/mods/Carol.Core"),
    ]);
    state.set_player_log(Some(log));

    let (status, body) = call(router(state), get_with_token("/api/logs/crash-report")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["available"], true);
    assert_eq!(body["status"], "ok");
    let candidates = body["candidates"].as_array().expect("candidates 数组");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0]["package_id"], "Bob.Tools");
    assert_eq!(candidates[0]["confidence"], "high");
    let evidence = candidates[0]["evidence"].as_array().expect("evidence 数组");
    assert_eq!(evidence.len(), 2);
    assert!(
        evidence
            .iter()
            .all(|item| !item["text"].as_str().unwrap_or_default().contains("zhou")),
        "证据行要脱敏"
    );
    let changes = &body["recent_changes"];
    assert_eq!(changes["backup_available"], true);
    assert_eq!(changes["added_count"], 1);
    assert_eq!(changes["added"][0]["package_id"], "Carol.Core");
    assert_eq!(changes["removed_count"], 1);
    assert_eq!(changes["removed"][0]["package_id"], "Old.Mod");
}

#[tokio::test]
async fn crash_report_compares_latest_save_mods_and_order() {
    let root = unique_root("crash-save");
    let saves = root.join("Saves");
    let config_dir = root.join("config");
    std::fs::create_dir_all(&saves).expect("建存档目录");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    let old = saves.join("old.rws");
    let latest = saves.join("latest.rws");
    std::fs::write(
        &old,
        "<savegame><meta><modIds><li>Bob.Tools</li></modIds></meta></savegame>",
    )
    .expect("写旧存档");
    std::fs::write(
        &latest,
        "<savegame><meta><modIds><li>Carol.Core</li><li>Bob.Tools</li><li>Old.Mod</li></modIds></meta></savegame>",
    )
    .expect("写新存档");
    let old_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
    let latest_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(2_000);
    std::fs::File::options()
        .write(true)
        .open(&old)
        .expect("打开旧存档")
        .set_modified(old_time)
        .expect("设旧存档时间");
    std::fs::File::options()
        .write(true)
        .open(&latest)
        .expect("打开新存档")
        .set_modified(latest_time)
        .expect("设新存档时间");
    let log = root.join("Player.log");
    std::fs::write(&log, "[Error] Bob.Tools failed\n").expect("写日志");
    let state = AppState::with_token(Paths::from_root(root), Token::new(TOKEN));
    state.set_mods(vec![
        listed("C:/mods/Bob.Tools", "Bob.Tools", "Tools", true),
        listed("C:/mods/Carol.Core", "Carol.Core", "Core", true),
    ]);
    state.set_active_order(vec![
        PathBuf::from("C:/mods/Bob.Tools"),
        PathBuf::from("C:/mods/Carol.Core"),
    ]);
    let mods_config = config_dir.join("ModsConfig.xml");
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config,
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    state.set_player_log(Some(log));

    let (status, body) = call(router(state), get_with_token("/api/logs/crash-report")).await;
    assert_eq!(status, StatusCode::OK);
    let save = &body["latest_save"];
    assert_eq!(save["available"], true);
    assert_eq!(save["save_id"], "latest.rws");
    assert_eq!(save["modified_at"], 2_000);
    assert_eq!(save["mod_count"], 3);
    assert_eq!(save["added_count"], 0);
    assert_eq!(save["removed_count"], 1);
    assert_eq!(save["removed"][0]["package_id"], "Old.Mod");
    assert_eq!(save["removed"][0]["name"], "Old.Mod");
    assert_eq!(save["order_changed"], true);
    assert!(
        !body.to_string().contains("Saves"),
        "响应不得回显存档目录路径：{body}"
    );
}

#[tokio::test]
async fn player_log_returns_tail_with_levels_and_scrubbed_paths() {
    let root = unique_root("log-tail");
    let log = root.join("Player.log");
    let mut content = String::new();
    for index in 1..=115 {
        content.push_str(&format!("plain line {index}\n"));
    }
    content.push_str("[Warning] deprecated field\n");
    content.push_str("NullReferenceException: boom\n");
    content.push_str("load C:\\Users\\zhou\\mod.xml failed\n");
    content.push_str("Key binding conflict: Ctrl+F\n");
    content.push_str("done loading\n");
    std::fs::write(&log, content).expect("写日志");
    let state = AppState::with_token(Paths::from_root(root), Token::new(TOKEN));
    state.set_player_log(Some(log));

    let (status, body) = call(router(state), get_with_token("/api/logs/player?tail=100")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["available"], true);
    assert_eq!(body["name"], "Player.log");
    let lines = body["lines"].as_array().expect("lines 数组");
    assert_eq!(lines.len(), 100, "tail 收敛到 100 后正好 100 行");
    assert_eq!(lines[0]["number"], 21, "行号按整个文件计");
    assert_eq!(lines[95]["number"], 116);
    assert_eq!(lines[95]["level"], "warning");
    assert_eq!(lines[96]["level"], "exception");
    assert_eq!(lines[97]["level"], "error");
    assert!(
        !lines[97]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("zhou"),
        "绝对路径要脱敏：{}",
        lines[97]["text"]
    );
    assert!(
        lines[97]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("<path>")
    );
    assert_eq!(lines[98]["level"], "keybind");
    assert_eq!(lines[99]["level"], "info");
    assert_eq!(body["stats"]["total"], 100);
    assert_eq!(body["stats"]["warning"], 1);
    assert_eq!(body["stats"]["exception"], 1);
    assert_eq!(body["stats"]["error"], 1);
    assert_eq!(body["stats"]["keybind"], 1);
    assert_eq!(body["stats"]["other"], 95);
    assert!(body["modified_at"].as_u64().is_some());
}

#[tokio::test]
async fn db_update_rejects_unconfigured_source() {
    let root = unique_root("db-update-none");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let (status, body) = call(
        router(state),
        post_json_with_token("/api/dbs/update", r#"{"key":"steam"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "invalid_request");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("没有可更新"), "实际：{message}");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn db_update_rejects_unknown_key() {
    let root = unique_root("db-update-unknown");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let (status, body) = call(
        router(state),
        post_json_with_token("/api/dbs/update", r#"{"key":"user_rules"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "invalid_request");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn db_update_steam_from_configured_file() {
    let root = unique_root("db-update-steam");
    let source = root.join("steam-source.json");
    std::fs::write(
        &source,
        include_str!("../../core/tests/fixtures/steamdb-sample.json"),
    )
    .expect("写本地 Steam 元数据");
    let settings = serde_json::json!({
        "schema_version": 1,
        "external_steam_metadata_source": "Configured file path",
        "external_steam_metadata_file_path": source.display().to_string(),
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");

    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"steam"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let task_id = body["task_id"].as_str().expect("task_id");
    let task = wait_for_task(app.clone(), task_id).await;
    assert_eq!(task["kind"], "db");
    assert_eq!(task["status"], "succeeded");
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("Steam")
    );

    let (_, body) = call(app.clone(), get_with_token("/api/dbs")).await;
    let steam = body["items"]
        .as_array()
        .expect("dbs 是数组")
        .iter()
        .find(|item| item["key"] == "steam")
        .expect("有 steam 库");
    assert_eq!(steam["exists"], true);
    assert_eq!(steam["entries"], 3);
    assert!(root.join("dbs").join("steamDB.json").is_file());

    // 历史写法 `Configured Path` 仍兼容（旧文档 / 旧测试用过的字符串）。
    let legacy = serde_json::json!({
        "schema_version": 1,
        "external_steam_metadata_source": "Configured Path",
        "external_steam_metadata_file_path": source.display().to_string(),
    });
    std::fs::write(root.join("settings.json"), legacy.to_string()).expect("写旧拼写设置");
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"steam"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "兼容旧拼写：{body}");
    let task = wait_for_task(app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn db_update_community_from_configured_file() {
    let root = unique_root("db-update-community");
    let source = root.join("community-source.json");
    std::fs::write(
        &source,
        include_str!("../../core/tests/fixtures/community-rules-sample.json"),
    )
    .expect("写本地社区规则");
    let settings = serde_json::json!({
        "schema_version": 1,
        "external_community_rules_metadata_source": "Configured file path",
        "external_community_rules_file_path": source.display().to_string(),
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");

    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"community_rules"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let task_id = body["task_id"].as_str().expect("task_id");
    let task = wait_for_task(app.clone(), task_id).await;
    assert_eq!(task["status"], "succeeded");

    let (_, body) = call(app.clone(), get_with_token("/api/dbs")).await;
    let community = body["items"]
        .as_array()
        .expect("dbs 是数组")
        .iter()
        .find(|item| item["key"] == "community_rules")
        .expect("有社区规则库");
    assert_eq!(community["entries"], 2);

    let (status, rules) = call(app, get_with_token("/api/rules/community")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        rules["timestamp"].as_i64().unwrap_or(0) > 1_715_795_801,
        "服务端要盖新版本号：{rules}"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn community_rules_seed_from_python_repo_layout_and_update() {
    let root = unique_root("community-python-layout");
    let repo_dir = root.join("dbs").join("Community-Rules-Database");
    std::fs::create_dir_all(&repo_dir).expect("建仓库目录");
    let source = repo_dir.join("communityRules.json");
    let fixture = include_str!("../../core/tests/fixtures/community-rules-sample.json");
    std::fs::write(&source, fixture).expect("写 Python 版规则库");
    // 与 Python 迁移来的设置一致：来源是 Configured URL，根目录下没有 communityRules.json。
    let settings = serde_json::json!({
        "schema_version": 1,
        "external_community_rules_metadata_source": "Configured URL",
        "external_community_rules_file_path": root.join("communityRules.json").display().to_string(),
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");

    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));

    let canonical = root.join("dbs").join("communityRules.json");
    assert!(
        canonical.is_file(),
        "启动时应导入 Python 目录布局到规范位置"
    );
    let seeded = riman_core::db::load_external_rules(&canonical).expect("读规范库");
    assert_eq!(seeded.len(), 2);
    assert_eq!(seeded.timestamp, 1_715_795_801, "导入保留原版本号");
    assert_eq!(
        std::fs::read(&source).expect("读来源文件"),
        fixture.as_bytes(),
        "导入不改写来源文件"
    );

    let (status, dbs) = call(app.clone(), get_with_token("/api/dbs")).await;
    assert_eq!(status, StatusCode::OK);
    let community = dbs["items"]
        .as_array()
        .expect("dbs 是数组")
        .iter()
        .find(|item| item["key"] == "community_rules")
        .expect("有社区规则库");
    assert_eq!(community["exists"], true);
    assert_eq!(community["entries"], 2);

    // 离线验证本地文件更新：改用 Configured file path 指向已解压目录的文件，
    // 避免 Configured URL 触发真实网络（在线下载与 git 同步由各自用例覆盖，H14）。
    let offline_settings = serde_json::json!({
        "schema_version": 1,
        "external_community_rules_metadata_source": "Configured file path",
        "external_community_rules_file_path": source.display().to_string(),
    });
    std::fs::write(root.join("settings.json"), offline_settings.to_string()).expect("写设置");

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"community_rules"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("社区规则已更新：2 条"),
        "实际：{task}"
    );

    let updated = riman_core::db::load_external_rules(&canonical).expect("读规范库");
    assert!(
        updated.timestamp > 1_715_795_801,
        "更新要盖服务端 timestamp：{}",
        updated.timestamp
    );
    assert_eq!(
        std::fs::read(&source).expect("读来源文件"),
        fixture.as_bytes(),
        "更新不改写来源文件"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn community_rules_seed_from_configured_file_path() {
    let root = unique_root("community-file-seed");
    let source = root.join("community-source.json");
    let fixture = include_str!("../../core/tests/fixtures/community-rules-sample.json");
    std::fs::write(&source, fixture).expect("写本地社区规则");
    let settings = serde_json::json!({
        "schema_version": 1,
        "external_community_rules_metadata_source": "Configured file path",
        "external_community_rules_file_path": source.display().to_string(),
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");

    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));
    let canonical = root.join("dbs").join("communityRules.json");
    assert!(
        canonical.is_file(),
        "Configured file path 来源也应导入规范位置"
    );
    let seeded = riman_core::db::load_external_rules(&canonical).expect("读规范库");
    assert_eq!(seeded.len(), 2);
    assert_eq!(seeded.timestamp, 1_715_795_801);

    let (status, rules) = call(app, get_with_token("/api/rules/community")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rules["timestamp"], 1_715_795_801, "导入不应篡改版本号");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn community_rules_seed_keeps_existing_canonical_file() {
    let root = unique_root("community-seed-keep");
    let dbs = root.join("dbs");
    std::fs::create_dir_all(&dbs).expect("建 dbs");
    let canonical = dbs.join("communityRules.json");
    let fixture = include_str!("../../core/tests/fixtures/community-rules-sample.json");
    std::fs::write(&canonical, fixture).expect("预算规范库");
    let repo_dir = dbs.join("Community-Rules-Database");
    std::fs::create_dir_all(&repo_dir).expect("建仓库目录");
    std::fs::write(
        repo_dir.join("communityRules.json"),
        r#"{"timestamp": 1, "rules": {}}"#,
    )
    .expect("写不同内容的来源库");
    let settings = serde_json::json!({
        "schema_version": 1,
        "external_community_rules_metadata_source": "Configured URL",
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");

    let _state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let kept = riman_core::db::load_external_rules(&canonical).expect("读规范库");
    assert_eq!(kept.len(), 2, "已有规范库不应被来源文件覆盖");
    assert_eq!(kept.timestamp, 1_715_795_801);

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn community_rules_url_source_rejects_empty_or_non_http_url() {
    let root = unique_root("community-url-invalid");
    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));

    let settings = serde_json::json!({
        "schema_version": 1,
        "external_community_rules_metadata_source": "Configured URL",
        "external_community_rules_url": "",
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"community_rules"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("external_community_rules_url"),
        "实际：{message}"
    );

    let settings = serde_json::json!({
        "schema_version": 1,
        "external_community_rules_metadata_source": "Configured URL",
        "external_community_rules_url": "file:///tmp/community-rules.zip",
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");
    let (status, body) = call(
        app,
        post_json_with_token("/api/dbs/update", r#"{"key":"community_rules"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("http://") && message.contains("https://"),
        "实际：{message}"
    );
    assert!(
        !message.contains("file:///tmp"),
        "错误不回显原地址：{message}"
    );
    assert!(!root.join("dbs").join("communityRules.json").is_file());

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn community_rules_git_source_clones_syncs_local_repo() {
    let root = unique_root("community-git-local");
    let source = root.join("source-community");
    std::fs::create_dir_all(&source).expect("建本地仓库目录");
    let fixture = include_str!("../../core/tests/fixtures/community-rules-sample.json");
    std::fs::write(source.join("communityRules.json"), fixture).expect("写仓库规则");
    create_git_repo(&source, "ignored", "ignored", false);

    let settings = serde_json::json!({
        "schema_version": 1,
        "external_community_rules_metadata_source": "Configured git repository",
        "external_community_rules_repo": file_url(&source),
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");

    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"community_rules"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("社区规则库已更新：2 条"),
        "{task}"
    );

    let repo_dir = root.join("dbs").join("source-community");
    assert!(repo_dir.join(".git").is_dir(), "应克隆成 git 仓库目录");
    assert!(repo_dir.join("communityRules.json").is_file());
    let canonical = root.join("dbs").join("communityRules.json");
    let first = riman_core::db::load_external_rules(&canonical).expect("读规范库");
    assert_eq!(first.len(), 2);
    assert!(first.timestamp > 1_715_795_801, "更新要盖 timestamp");
    let first_ts = first.timestamp;

    // 无新提交：sync_repository 报 UpToDate，任务成功且不改 timestamp。
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"community_rules"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("社区规则库已是最新"),
        "{task}"
    );
    assert_eq!(
        riman_core::db::load_external_rules(&canonical)
            .expect("读规范库")
            .timestamp,
        first_ts,
        "已是最新时不应改 timestamp"
    );

    // 上游新增一条规则后再次更新：fast-forward 并导入新条目。
    let mut document: Value = serde_json::from_str(fixture).expect("解析 fixture");
    let existing = document["rules"]
        .as_object()
        .and_then(|rules| rules.values().next())
        .cloned()
        .expect("fixture 至少有一条规则");
    document["rules"]
        .as_object_mut()
        .expect("rules 是对象")
        .insert("new.mod".to_string(), existing);
    std::fs::write(
        source.join("communityRules.json"),
        serde_json::to_vec(&document).expect("序列化规则"),
    )
    .expect("写新规则");
    commit_git_repo(&source, "add rule");

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"community_rules"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("社区规则库已更新：3 条"),
        "{task}"
    );
    assert_eq!(
        riman_core::db::load_external_rules(&canonical)
            .expect("读规范库")
            .len(),
        3
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn community_rules_disabled_source_is_rejected() {
    let root = unique_root("community-disabled");
    let settings = serde_json::json!({
        "schema_version": 1,
        "external_community_rules_metadata_source": "Disabled",
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");

    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));
    let (status, body) = call(
        app,
        post_json_with_token("/api/dbs/update", r#"{"key":"community_rules"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "invalid_request");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("禁用"), "实际：{message}");
    assert!(!root.join("dbs").join("communityRules.json").is_file());

    std::fs::remove_dir_all(&root).ok();
}

fn repo_zip(prefix: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write as _;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in files {
            writer
                .start_file(format!("{prefix}/{name}"), options)
                .expect("写 ZIP 条目");
            writer.write_all(bytes).expect("写 ZIP 内容");
        }
        writer.finish().expect("完成 ZIP");
    }
    cursor.into_inner()
}

/// 生成 GitHub 风格的单层包装 ZIP（`Community-Rules-Database-main/communityRules.json`）。
fn community_zip(rule_json: &[u8], extras: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write as _;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        writer
            .start_file("Community-Rules-Database-main/communityRules.json", options)
            .expect("写规则条目");
        writer.write_all(rule_json).expect("写规则内容");
        for (name, bytes) in extras {
            writer.start_file(*name, options).expect("写附加条目");
            writer.write_all(bytes).expect("写附加内容");
        }
        writer.finish().expect("完成 ZIP");
    }
    cursor.into_inner()
}

#[derive(Clone)]
enum DbStubReply {
    Zip(Vec<u8>),
    NotModified { etag: String },
    Status(u16),
    SlowStream(Vec<u8>),
}

/// 启动本地回环 HTTP stub，返回 ZIP 地址（H14：绝不访问真实 GitHub）。
async fn spawn_db_stub(reply: DbStubReply) -> String {
    use axum::body::{Body, Bytes};
    use axum::http::HeaderMap;
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    use futures_util::stream::{self, StreamExt};

    let reply = Arc::new(reply);
    let app = Router::new().route(
        "/archive.zip",
        get(move |headers: HeaderMap| {
            let reply = reply.clone();
            async move {
                match reply.as_ref() {
                    DbStubReply::Zip(bytes) => (
                        StatusCode::OK,
                        [
                            ("etag", "\"v1\""),
                            ("last-modified", "Thu, 22 Oct 2015 07:28:00 GMT"),
                        ],
                        bytes.clone(),
                    )
                        .into_response(),
                    DbStubReply::NotModified { etag } => {
                        if headers
                            .get("if-none-match")
                            .and_then(|value| value.to_str().ok())
                            == Some(etag.as_str())
                        {
                            StatusCode::NOT_MODIFIED.into_response()
                        } else {
                            (StatusCode::PRECONDITION_FAILED, "missing If-None-Match")
                                .into_response()
                        }
                    }
                    DbStubReply::Status(code) => StatusCode::from_u16(*code)
                        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
                        .into_response(),
                    DbStubReply::SlowStream(bytes) => {
                        let first = Bytes::from(bytes.clone());
                        let tail = first.clone();
                        let body_stream = stream::once(
                            async move { Ok::<_, std::io::Error>(first) },
                        )
                        .chain(stream::once(async move {
                            tokio::time::sleep(Duration::from_millis(1500)).await;
                            Ok::<_, std::io::Error>(tail)
                        }));
                        Response::builder()
                            .status(StatusCode::OK)
                            .body(Body::from_stream(body_stream))
                            .expect("构造慢速响应")
                    }
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定本地 stub");
    let address = listener.local_addr().expect("stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("stub 服务运行");
    });
    format!("http://{address}/archive.zip")
}

fn dbs_temp_entries(dbs: &std::path::Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dbs) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| name.starts_with(".Community-Rules-Database"))
        .collect()
}

#[tokio::test]
async fn community_rules_url_update_downloads_zip_and_writes_cache() {
    let root = unique_root("community-url-download");
    let fixture = include_str!("../../core/tests/fixtures/community-rules-sample.json");
    let downloaded_json = fixture.replace("\"test.test2\"", "\"test.test3\"");
    let zip_bytes = community_zip(
        downloaded_json.as_bytes(),
        &[("Community-Rules-Database-main/README.md", b"hi")],
    );
    let url = spawn_db_stub(DbStubReply::Zip(zip_bytes)).await;

    let dbs = root.join("dbs");
    std::fs::create_dir_all(&dbs).expect("建 dbs");
    let canonical = dbs.join("communityRules.json");
    std::fs::write(&canonical, fixture).expect("预算旧规范库");

    let settings = serde_json::json!({
        "schema_version": 1,
        "external_community_rules_metadata_source": "Configured URL",
        "external_community_rules_url": url,
        "external_community_rules_repo": "https://github.com/example/Community-Rules-Database",
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");

    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"community_rules"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("社区规则库已更新：2 条"),
        "实际：{task}"
    );

    let repo_dir = dbs.join("Community-Rules-Database");
    let repo_rules = repo_dir.join("communityRules.json");
    assert!(repo_rules.is_file());
    assert_eq!(
        std::fs::read_to_string(&repo_rules).expect("读仓库规则"),
        downloaded_json
    );
    assert!(repo_dir.join("README.md").is_file(), "单层包装应拆开");

    let cache: Value =
        serde_json::from_slice(&std::fs::read(repo_dir.join(".http_cache.json")).expect("读缓存"))
            .expect("缓存是 JSON");
    assert_eq!(cache["etag"], "\"v1\"");
    assert_eq!(cache["last_modified"], "Thu, 22 Oct 2015 07:28:00 GMT");
    assert!(
        cache.get("downloaded_at").is_some(),
        "缓存应含 downloaded_at：{cache}"
    );

    let updated = riman_core::db::load_external_rules(&canonical).expect("读规范库");
    assert_eq!(updated.len(), 2);
    assert!(
        updated.rules.contains_key("test.test3"),
        "规范库应来自在线下载：{:?}",
        updated.rules.keys().collect::<Vec<_>>()
    );
    assert!(updated.timestamp > 1_715_795_801);

    let backups: Vec<_> = std::fs::read_dir(root.join("backups").join("db"))
        .expect("读备份目录")
        .filter_map(Result::ok)
        .collect();
    assert_eq!(backups.len(), 1, "覆盖规范库前应备份");
    assert!(
        dbs_temp_entries(&dbs).is_empty(),
        "临时文件应清理：{:?}",
        dbs_temp_entries(&dbs)
    );
    assert!(!root.join("communityRules.json").exists());

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn community_rules_url_update_304_is_up_to_date_without_writes() {
    let root = unique_root("community-url-304");
    let fixture = include_str!("../../core/tests/fixtures/community-rules-sample.json");
    let dbs = root.join("dbs");
    let repo_dir = dbs.join("Community-Rules-Database");
    std::fs::create_dir_all(&repo_dir).expect("建仓库目录");
    let canonical = dbs.join("communityRules.json");
    let repo_rules = repo_dir.join("communityRules.json");
    let cache_path = repo_dir.join(".http_cache.json");
    std::fs::write(&canonical, fixture).expect("预算规范库");
    std::fs::write(&repo_rules, fixture).expect("预算仓库规则");
    let cache_bytes = br#"{"etag":"\"v1\"","last_modified":"Thu, 22 Oct 2015 07:28:00 GMT","downloaded_at":"2026-12-16T00:00:00Z"}"#;
    std::fs::write(&cache_path, cache_bytes).expect("预算缓存");

    let url = spawn_db_stub(DbStubReply::NotModified {
        etag: "\"v1\"".to_string(),
    })
    .await;
    let settings = serde_json::json!({
        "schema_version": 1,
        "external_community_rules_metadata_source": "Configured URL",
        "external_community_rules_url": url,
        "external_community_rules_repo": "https://github.com/example/Community-Rules-Database",
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");

    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"community_rules"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("已是最新"),
        "实际：{task}"
    );

    assert_eq!(
        std::fs::read(&canonical).expect("读规范库"),
        fixture.as_bytes()
    );
    assert_eq!(
        std::fs::read(&repo_rules).expect("读仓库规则"),
        fixture.as_bytes()
    );
    assert_eq!(std::fs::read(&cache_path).expect("读缓存"), cache_bytes);
    assert!(!root.join("backups").join("db").exists(), "304 不应写备份");
    assert!(
        dbs_temp_entries(&dbs).is_empty(),
        "临时文件应清理：{:?}",
        dbs_temp_entries(&dbs)
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn community_rules_url_update_failures_keep_existing_data() {
    let fixture = include_str!("../../core/tests/fixtures/community-rules-sample.json");
    let scenarios: Vec<(&str, DbStubReply)> = vec![
        ("http404", DbStubReply::Status(404)),
        ("invalid-zip", DbStubReply::Zip(b"not a zip".to_vec())),
        (
            "zip-slip",
            DbStubReply::Zip(community_zip(
                fixture.as_bytes(),
                &[("../escape.txt", b"evil")],
            )),
        ),
        (
            "bad-json",
            DbStubReply::Zip(community_zip(b"{not json", &[])),
        ),
    ];

    for (tag, reply) in scenarios {
        let root = unique_root(&format!("community-url-fail-{tag}"));
        let dbs = root.join("dbs");
        let repo_dir = dbs.join("Community-Rules-Database");
        std::fs::create_dir_all(&repo_dir).expect("建仓库目录");
        let canonical = dbs.join("communityRules.json");
        let repo_rules = repo_dir.join("communityRules.json");
        std::fs::write(&canonical, fixture).expect("预算规范库");
        std::fs::write(&repo_rules, fixture).expect("预算仓库规则");

        let url = spawn_db_stub(reply).await;
        let settings = serde_json::json!({
            "schema_version": 1,
            "external_community_rules_metadata_source": "Configured URL",
            "external_community_rules_url": url,
            "external_community_rules_repo": "https://github.com/example/Community-Rules-Database",
        });
        std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");

        let app = router(AppState::with_token(
            Paths::from_root(root.clone()),
            Token::new(TOKEN),
        ));
        let (status, body) = call(
            app.clone(),
            post_json_with_token("/api/dbs/update", r#"{"key":"community_rules"}"#),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{tag}: {body}");
        let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
        assert_eq!(task["status"], "failed", "{tag}: {task}");
        assert!(
            !task["message"].as_str().unwrap_or_default().is_empty(),
            "{tag}: 失败任务应有可读原因"
        );

        assert_eq!(
            std::fs::read(&canonical).expect("读规范库"),
            fixture.as_bytes(),
            "{tag}: 失败不应改写规范库"
        );
        assert_eq!(
            std::fs::read(&repo_rules).expect("读仓库规则"),
            fixture.as_bytes(),
            "{tag}: 失败不应替换仓库目录"
        );
        assert!(
            !dbs.join("escape.txt").exists() && !root.join("escape.txt").exists(),
            "{tag}: 越界条目不应落盘"
        );
        assert!(
            dbs_temp_entries(&dbs).is_empty(),
            "{tag}: 临时文件应清理：{:?}",
            dbs_temp_entries(&dbs)
        );

        std::fs::remove_dir_all(&root).ok();
    }
}

#[tokio::test]
async fn community_rules_cancel_download_keeps_existing_data() {
    let root = unique_root("community-url-cancel");
    let fixture = include_str!("../../core/tests/fixtures/community-rules-sample.json");
    let dbs = root.join("dbs");
    let repo_dir = dbs.join("Community-Rules-Database");
    std::fs::create_dir_all(&repo_dir).expect("建仓库目录");
    let canonical = dbs.join("communityRules.json");
    let repo_rules = repo_dir.join("communityRules.json");
    std::fs::write(&canonical, fixture).expect("预算规范库");
    std::fs::write(&repo_rules, fixture).expect("预算仓库规则");

    let url = spawn_db_stub(DbStubReply::SlowStream(b"partial-zip-bytes".to_vec())).await;
    let settings = serde_json::json!({
        "schema_version": 1,
        "external_community_rules_metadata_source": "Configured URL",
        "external_community_rules_url": url,
        "external_community_rules_repo": "https://github.com/example/Community-Rules-Database",
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");

    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"community_rules"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task_id = body["task_id"].as_str().expect("task_id");

    for _ in 0..100 {
        let (_, tasks) = call(app.clone(), get_with_token("/api/tasks")).await;
        let running = tasks["items"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["id"] == task_id))
            .and_then(|item| item["status"].as_str())
            .is_some_and(|status| status == "running");
        if running {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;

    let (status, body) = call(
        app.clone(),
        post_with_token(&format!("/api/tasks/{task_id}/cancel")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let task = wait_for_task(app.clone(), task_id).await;
    assert_eq!(task["status"], "cancelled", "{task}");

    let mut cleaned = false;
    for _ in 0..100 {
        if dbs_temp_entries(&dbs).is_empty() {
            cleaned = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        cleaned,
        "取消后临时文件应清理：{:?}",
        dbs_temp_entries(&dbs)
    );
    assert_eq!(
        std::fs::read(&canonical).expect("读规范库"),
        fixture.as_bytes()
    );
    assert_eq!(
        std::fs::read(&repo_rules).expect("读仓库规则"),
        fixture.as_bytes()
    );
    assert!(!root.join("backups").join("db").exists(), "取消不应写备份");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn auxiliary_db_url_updates_map_to_canonical_paths() {
    // 1) NoVersionWarning：版本子目录取最高版本并写规范 dbs/ModIdsToFix.xml。
    let root = unique_root("aux-nvw-url");
    let dbs = root.join("dbs");
    std::fs::create_dir_all(&dbs).expect("建 dbs");
    let canonical = dbs.join("ModIdsToFix.xml");
    std::fs::write(&canonical, b"<modIds><li>old.mod</li></modIds>").expect("写旧规范库");
    let xml = b"<ModIdsToFix><li>Author.B</li><li>Other.Mod</li></ModIdsToFix>";
    let old_xml = b"<ModIdsToFix><li>Old.Version</li></ModIdsToFix>";
    let zip = repo_zip(
        "NoVersionWarning-main",
        &[
            ("1.5/ModIdsToFix.xml", old_xml.as_slice()),
            ("1.6/ModIdsToFix.xml", xml.as_slice()),
        ],
    );
    let url = spawn_db_stub(DbStubReply::Zip(zip)).await;
    let settings = serde_json::json!({
        "schema_version": 1,
        "external_no_version_warning_metadata_source": "Configured URL",
        "external_no_version_warning_url": url,
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");
    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"no_version_warning"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("免版本警告名单已更新：2 条"),
        "{task}"
    );
    assert_eq!(
        riman_core::db::load_mod_ids_to_fix(&canonical).expect("读规范库"),
        vec!["author.b".to_string(), "other.mod".to_string()]
    );
    assert!(
        dbs.join("NoVersionWarning")
            .join("1.6")
            .join("ModIdsToFix.xml")
            .is_file(),
        "仓库版本目录要保留给 Python 互读"
    );
    assert!(
        dbs.join("NoVersionWarning")
            .join(".http_cache.json")
            .is_file()
    );
    assert!(
        root.join("backups").join("db").is_dir(),
        "更新前应备份旧规范库"
    );
    let (_, body) = call(app.clone(), get_with_token("/api/dbs")).await;
    let item = body["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["key"] == "no_version_warning")
        .expect("status item");
    assert_eq!(item["entries"], 2);
    assert_eq!(item["exists"], true);
    std::fs::remove_dir_all(&root).ok();

    // 2) UseThisInstead：上游 {"rules":[...]} 形状可读，规范文件即仓库内文件。
    let root = unique_root("aux-uti-url");
    let dbs = root.join("dbs");
    let repo_dir = dbs.join("UseThisInstead");
    std::fs::create_dir_all(&repo_dir).expect("建旧目录");
    let canonical = repo_dir.join("replacements.json.gz");
    std::fs::write(&canonical, b"old-replacements").expect("写旧文件");
    let replacements = br#"{"version":"1","rules":[{"oldWorkshopId":"111","newWorkshopId":"222","newName":"New Mod"}]}"#;
    let url = spawn_db_stub(DbStubReply::Zip(repo_zip(
        "UseThisInstead-main",
        &[("replacements.json.gz", replacements.as_slice())],
    )))
    .await;
    let settings = serde_json::json!({
        "schema_version": 1,
        "external_use_this_instead_metadata_source": "Configured URL",
        "external_use_this_instead_url": url,
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");
    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"use_this_instead"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("Use This Instead 库已更新：1 条"),
        "{task}"
    );
    let loaded = riman_core::db::load_replacements(&canonical).expect("读规范库");
    assert_eq!(loaded["111"].new_name, "New Mod");
    assert_eq!(loaded["111"].new_workshop_id, "222");
    assert!(
        std::fs::read_dir(root.join("backups").join("db"))
            .expect("备份目录")
            .next()
            .is_some(),
        "替换前应备份旧文件"
    );
    let (_, body) = call(app.clone(), get_with_token("/api/dbs")).await;
    let item = body["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["key"] == "use_this_instead")
        .expect("status item");
    assert_eq!(item["entries"], 1);
    assert!(item.get("error").is_none(), "不应有解析错误：{item}");
    std::fs::remove_dir_all(&root).ok();

    // 3) rimworld_versions：规范文件同样在仓库目录里。
    let root = unique_root("aux-rv-url");
    let dbs = root.join("dbs");
    let repo_dir = dbs.join("rimworld-versions");
    std::fs::create_dir_all(&repo_dir).expect("建旧目录");
    let canonical = repo_dir.join("rimworld_versions.json");
    std::fs::write(&canonical, br#"{"old":["X"]}"#).expect("写旧文件");
    let versions = br#"{"1.5":["A.B"],"1.6":["A.B","C.D"]}"#;
    let url = spawn_db_stub(DbStubReply::Zip(repo_zip(
        "rimworld-versions-main",
        &[("rimworld_versions.json", versions.as_slice())],
    )))
    .await;
    let settings = serde_json::json!({
        "schema_version": 1,
        "external_rimworld_versions_metadata_source": "Configured URL",
        "external_rimworld_versions_url": url,
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");
    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"rimworld_versions"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("版本兼容库已更新：2 条"),
        "{task}"
    );
    assert_eq!(
        riman_core::db::read_json_value(&canonical).expect("读规范库"),
        serde_json::json!({"1.5":["A.B"],"1.6":["A.B","C.D"]})
    );
    let (_, body) = call(app.clone(), get_with_token("/api/dbs")).await;
    let item = body["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["key"] == "rimworld_versions")
        .expect("status item");
    assert_eq!(item["entries"], 2);
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn auxiliary_db_local_file_sources_update_canonical_paths() {
    let root = unique_root("aux-local-files");
    let dbs = root.join("dbs");
    std::fs::create_dir_all(&dbs).expect("建 dbs");
    let nvw_source = root.join("nvw.xml");
    let uti_source = root.join("replacements.json");
    let rv_source = root.join("versions.json");
    std::fs::write(
        &nvw_source,
        "<modIds><li>Local.One</li><li>Other.Two</li></modIds>",
    )
    .expect("写 nvw 源");
    std::fs::write(
        &uti_source,
        r#"{"rules":[{"oldWorkshopId":"42","newWorkshopId":"43","newName":"Local Replace"}]}"#,
    )
    .expect("写 uti 源");
    std::fs::write(&rv_source, r#"{"1.6":["A.B"]}"#).expect("写 rv 源");
    let settings = serde_json::json!({
        "schema_version": 1,
        "external_no_version_warning_metadata_source": "Configured file path",
        "external_no_version_warning_file_path": nvw_source.display().to_string(),
        "external_use_this_instead_metadata_source": "Configured file path",
        "external_use_this_instead_file_path": uti_source.display().to_string(),
        "external_rimworld_versions_metadata_source": "Configured file path",
        "external_rimworld_versions_file_path": rv_source.display().to_string(),
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");
    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));

    for (key, expected) in [
        ("no_version_warning", "免版本警告名单已更新：2 条"),
        ("use_this_instead", "Use This Instead 库已更新：1 条"),
        ("rimworld_versions", "版本兼容库已更新：1 条"),
    ] {
        let (status, body) = call(
            app.clone(),
            post_json_with_token("/api/dbs/update", &format!(r#"{{"key":"{key}"}}"#)),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{key}: {body}");
        let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
        assert_eq!(task["status"], "succeeded", "{key}: {task}");
        assert!(
            task["message"]
                .as_str()
                .unwrap_or_default()
                .contains(expected),
            "{key}: {task}"
        );
    }

    assert_eq!(
        riman_core::db::load_mod_ids_to_fix(&riman_core::db::mod_ids_to_fix_path(&dbs))
            .expect("读 nvw 规范库"),
        vec!["local.one".to_string(), "other.two".to_string()]
    );
    let replacements = riman_core::db::load_replacements(&riman_core::db::replacements_path(&dbs))
        .expect("读 uti 规范库");
    assert_eq!(replacements["42"].new_name, "Local Replace");
    assert!(
        dbs.join("rimworld-versions")
            .join("rimworld_versions.json")
            .is_file()
    );

    std::fs::remove_dir_all(&root).ok();
}

async fn steam_details_stub() -> String {
    use axum::extract::Form;
    use axum::routing::post;
    use std::collections::HashMap;

    async fn details(Form(form): Form<HashMap<String, String>>) -> axum::Json<Value> {
        let count: usize = form
            .get("itemcount")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let mut items = Vec::new();
        for index in 0..count {
            let pfid = form
                .get(&format!("publishedfileids[{index}]"))
                .cloned()
                .unwrap_or_default();
            let title = match pfid.as_str() {
                "111" => "Alpha Title",
                "222" => "Beta Title",
                _ => "Other Title",
            };
            items.push(serde_json::json!({
                "publishedfileid": pfid,
                "result": 1,
                "title": title,
                "tags": [{"tag": "1.5"}, {"tag": "1.4"}],
                "children": []
            }));
        }
        axum::Json(serde_json::json!({
            "response": {
                "resultcount": items.len(),
                "publishedfiledetails": items
            }
        }))
    }

    let app = Router::new().route(
        "/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
        post(details),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 stub 端口");
    let addr = listener.local_addr().expect("stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("stub 服务");
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn db_update_steam_online_refreshes_known_pfids() {
    let root = unique_root("db-update-online");
    std::fs::create_dir_all(root.join("dbs")).expect("建 dbs");
    let seeded = serde_json::json!({
        "version": 1,
        "database": {
            "111": {"packageId": "Alpha.Mod", "steamName": "old alpha"},
            "222": {"packageId": "Beta.Mod"}
        }
    });
    std::fs::write(root.join("dbs").join("steamDB.json"), seeded.to_string()).expect("写种子库");
    std::fs::write(
        root.join("settings.json"),
        serde_json::json!({
            "schema_version": 1,
            "external_steam_metadata_source": "Configured URL"
        })
        .to_string(),
    )
    .expect("写设置");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_base(steam_details_stub().await);
    let app = router(state);
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"steam"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let task = wait_for_task(app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded");
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("2 条"),
        "实际：{task}"
    );

    let saved: Value = serde_json::from_slice(
        &std::fs::read(root.join("dbs").join("steamDB.json")).expect("读回库"),
    )
    .expect("库是 JSON");
    assert!(saved["version"].as_i64().unwrap_or(0) > 1_797_000_000);
    assert_eq!(saved["database"]["111"]["packageId"], "Alpha.Mod");
    assert_eq!(saved["database"]["111"]["steamName"], "Alpha Title");
    assert_eq!(
        saved["database"]["111"]["url"],
        "https://steamcommunity.com/sharedfiles/filedetails/?id=111"
    );
    assert_eq!(saved["database"]["111"]["tags"][0]["tag"], "1.4");
    assert_eq!(saved["database"]["222"]["packageId"], "Beta.Mod");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn db_update_steam_online_without_known_pfids_is_rejected() {
    let root = unique_root("db-update-empty");
    std::fs::write(
        root.join("settings.json"),
        serde_json::json!({
            "schema_version": 1,
            "external_steam_metadata_source": "Configured URL"
        })
        .to_string(),
    )
    .expect("写设置");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let (status, body) = call(
        router(state),
        post_json_with_token("/api/dbs/update", r#"{"key":"steam"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("没有可更新"), "实际：{message}");

    std::fs::remove_dir_all(&root).ok();
}

/// Steam 全量发现 stub：QueryFiles 两页 + 按请求回 GetDetails。
async fn steam_full_stub() -> String {
    use axum::extract::Query;
    use axum::routing::get;
    use std::collections::HashMap;

    async fn query_files(Query(params): Query<HashMap<String, String>>) -> axum::Json<Value> {
        let cursor = params.get("cursor").map(String::as_str).unwrap_or("*");
        let (ids, next) = match cursor {
            "*" => (vec!["101", "102", "102"], "page2"),
            "page2" => (vec!["103", "104"], ""),
            _ => (Vec::new(), ""),
        };
        let details: Vec<Value> = ids
            .iter()
            .map(|id| serde_json::json!({ "publishedfileid": id }))
            .collect();
        axum::Json(serde_json::json!({
            "response": {
                "total": 4,
                "next_cursor": next,
                "publishedfiledetails": details
            }
        }))
    }

    async fn details(Query(params): Query<HashMap<String, String>>) -> axum::Json<Value> {
        let mut requested: Vec<String> = params
            .iter()
            .filter(|(key, _)| key.starts_with("publishedfileids["))
            .map(|(_, value)| value.clone())
            .collect();
        requested.sort();
        let mut items = Vec::new();
        for pfid in requested {
            let item = match pfid.as_str() {
                "101" => serde_json::json!({
                    "publishedfileid": "101",
                    "result": 1,
                    "title": "Alpha Title",
                    "tags": [{"tag": "1.5"}, {"tag": "1.4"}],
                    "children": [
                        {"publishedfileid": "102"},
                        {"publishedfileid": "999"}
                    ]
                }),
                "102" => serde_json::json!({
                    "publishedfileid": "102",
                    "result": 1,
                    "title": "Beta Title",
                    "tags": [],
                    "children": []
                }),
                "103" => serde_json::json!({
                    "publishedfileid": "103",
                    "result": 1,
                    "title": "Gamma Title",
                    "tags": [],
                    "children": [{"publishedfileid": "102"}]
                }),
                "104" => serde_json::json!({
                    "publishedfileid": "104",
                    "result": 9,
                    "title": "Removed Mod",
                    "tags": [],
                    "children": []
                }),
                "999" => serde_json::json!({
                    "publishedfileid": "999",
                    "result": 1,
                    "title": "Missing Child",
                    "tags": [],
                    "children": []
                }),
                _ => serde_json::json!({
                    "publishedfileid": pfid,
                    "result": 1,
                    "title": "Other Title",
                    "tags": [],
                    "children": []
                }),
            };
            items.push(item);
        }
        axum::Json(serde_json::json!({
            "response": {
                "resultcount": items.len(),
                "publishedfiledetails": items
            }
        }))
    }

    let app = Router::new()
        .route("/IPublishedFileService/QueryFiles/v1/", get(query_files))
        .route("/IPublishedFileService/GetDetails/v1/", get(details));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 stub 端口");
    let addr = listener.local_addr().expect("stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("stub 服务");
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn db_update_steam_full_discovery_uses_query_files_and_merges() {
    const KEY: &str = "0123456789abcdef0123456789abcdef";
    let root = unique_root("db-update-full");
    std::fs::create_dir_all(root.join("dbs")).expect("建 dbs");
    let seeded = serde_json::json!({
        "version": 1,
        "database": {
            "101": {"packageId": "Alpha.Mod", "steamName": "old alpha"},
            "777": {"packageId": "Old.Mod"}
        }
    });
    std::fs::write(root.join("dbs").join("steamDB.json"), seeded.to_string()).expect("写种子库");
    std::fs::write(
        root.join("settings.json"),
        serde_json::json!({
            "schema_version": 1,
            "external_steam_metadata_source": "Configured URL",
            "steam_apikey": KEY,
            "build_steam_database_dlc_data": false
        })
        .to_string(),
    )
    .expect("写设置");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_base(steam_full_stub().await);
    let app = router(state);
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"steam"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{body}");
    let task = wait_for_task(app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(message.contains("全量更新"), "实际：{message}");
    assert!(message.contains("发现 4 条"), "实际：{message}");
    assert!(!message.contains(KEY), "消息不能泄露 API key：{message}");

    let saved: Value = serde_json::from_slice(
        &std::fs::read(root.join("dbs").join("steamDB.json")).expect("读回库"),
    )
    .expect("库是 JSON");
    assert!(saved["version"].as_i64().unwrap_or(0) > 1_797_000_000);
    assert_eq!(saved["database"]["101"]["packageId"], "Alpha.Mod");
    assert_eq!(saved["database"]["101"]["steamName"], "Alpha Title");
    assert_eq!(
        saved["database"]["101"]["tags"][0]["tag"], "1.4",
        "标签要排序：{saved}"
    );
    assert_eq!(
        saved["database"]["101"]["dependencies"]["102"][0],
        "Beta Title"
    );
    assert_eq!(
        saved["database"]["101"]["dependencies"]["999"][0],
        "Missing Child"
    );
    assert_eq!(saved["database"]["102"]["steamName"], "Beta Title");
    assert_eq!(saved["database"]["104"]["unpublished"], true);
    assert_eq!(saved["database"]["777"]["packageId"], "Old.Mod");
    assert_eq!(saved["database"]["294100"]["packageid"], "ludeon.rimworld");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn db_update_steam_full_invalid_key_is_rejected_before_task() {
    let root = unique_root("db-update-bad-key");
    std::fs::write(
        root.join("settings.json"),
        serde_json::json!({
            "schema_version": 1,
            "external_steam_metadata_source": "Configured URL",
            "steam_apikey": "short-key"
        })
        .to_string(),
    )
    .expect("写设置");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"steam"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("无效"), "实际：{message}");
    assert!(!message.contains("short-key"), "不能回显 key：{message}");

    let (_, tasks) = call(app, get_with_token("/api/tasks")).await;
    assert!(
        tasks["items"]
            .as_array()
            .is_some_and(|items| items.is_empty()),
        "配置错误不应起任务：{tasks}"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn db_update_steam_full_failure_keeps_existing_db() {
    const KEY: &str = "0123456789abcdef0123456789abcdef";
    let root = unique_root("db-update-full-fail");
    std::fs::create_dir_all(root.join("dbs")).expect("建 dbs");
    let seeded = r#"{"version":1,"database":{"101":{"packageId":"Alpha.Mod"}}}"#;
    std::fs::write(root.join("dbs").join("steamDB.json"), seeded).expect("写种子库");
    std::fs::write(
        root.join("settings.json"),
        serde_json::json!({
            "schema_version": 1,
            "external_steam_metadata_source": "Configured URL",
            "steam_apikey": KEY,
            "build_steam_database_dlc_data": false
        })
        .to_string(),
    )
    .expect("写设置");

    let app_stub = Router::new().route(
        "/IPublishedFileService/QueryFiles/v1/",
        axum::routing::get(|| async { StatusCode::UNAUTHORIZED }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 stub 端口");
    let addr = listener.local_addr().expect("stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, app_stub).await.expect("stub 服务");
    });

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_base(format!("http://{addr}"));
    let app = router(state);
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/update", r#"{"key":"steam"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let task = wait_for_task(app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "实际：{task}");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(message.contains("失败"), "实际：{message}");
    assert!(
        !message.contains(KEY),
        "错误消息不能泄露 API key：{message}"
    );

    let saved = std::fs::read_to_string(root.join("dbs").join("steamDB.json")).expect("读回库");
    assert_eq!(saved, seeded, "失败的构建不能动旧库");

    std::fs::remove_dir_all(&root).ok();
}

async fn call_raw(
    app: Router,
    request: Request<Body>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let response = app.oneshot(request).await.expect("路由应返回响应");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("读取响应体")
        .to_bytes()
        .to_vec();
    (status, headers, bytes)
}

const TAURI_ORIGIN: &str = "http://tauri.localhost";

#[tokio::test]
async fn cors_preflight_is_answered_before_token_check() {
    let request = Request::builder()
        .method("OPTIONS")
        .uri("/api/bootstrap")
        .header("origin", TAURI_ORIGIN)
        .header("access-control-request-method", "GET")
        .header("access-control-request-headers", "x-riman-token")
        .body(Body::empty())
        .expect("构造预检请求");

    let (status, headers, _) = call_raw(router(state()), request).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        headers
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some(TAURI_ORIGIN)
    );
    let methods = headers
        .get("access-control-allow-methods")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    for method in ["GET", "POST", "PUT", "PATCH", "OPTIONS"] {
        assert!(methods.contains(method), "缺方法 {method}：{methods}");
    }
    assert_eq!(
        headers
            .get("access-control-allow-headers")
            .and_then(|v| v.to_str().ok()),
        Some("x-riman-token")
    );
    assert_eq!(
        headers
            .get("access-control-max-age")
            .and_then(|v| v.to_str().ok()),
        Some("600")
    );
    let vary = headers
        .get("vary")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(vary.contains("Origin"), "Vary 应含 Origin：{vary}");
}

#[tokio::test]
async fn cors_headers_are_added_to_actual_responses() {
    let request = Request::builder()
        .uri("/api/mods")
        .header("origin", TAURI_ORIGIN)
        .header("x-riman-token", TOKEN)
        .body(Body::empty())
        .expect("构造请求");

    let (status, headers, body) = call_raw(router(state()), request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some(TAURI_ORIGIN)
    );
    let json: Value = serde_json::from_slice(&body).expect("JSON 响应");
    assert_eq!(json["total"], 2);
}

#[tokio::test]
async fn cors_rejects_unlisted_origins_without_cors_headers() {
    let preflight = Request::builder()
        .method("OPTIONS")
        .uri("/api/bootstrap")
        .header("origin", "http://evil.example")
        .header("access-control-request-method", "GET")
        .body(Body::empty())
        .expect("构造预检请求");
    let (status, headers, _) = call_raw(router(state()), preflight).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(headers.get("access-control-allow-origin").is_none());

    let actual = Request::builder()
        .uri("/api/health")
        .header("origin", "http://evil.example")
        .body(Body::empty())
        .expect("构造请求");
    let (status, headers, _) = call_raw(router(state()), actual).await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers.get("access-control-allow-origin").is_none());
}

// ---------------------------------------------------------------------------
// SteamCMD 下载 / 合集导入（ADR 0001 P3 / ADR 0005）
// ---------------------------------------------------------------------------

const STEAM_TEST_KEY: &str = "0123456789abcdef0123456789abcdef";

/// 写一份带 `steam_apikey` 与活动实例下载目录的设置。
fn write_steam_settings(
    root: &std::path::Path,
    install_dir: Option<&std::path::Path>,
    api_key: Option<&str>,
) {
    let mut document = serde_json::json!({
        "schema_version": 1,
        "steamcmd_validate_downloads": true,
        "steamcmd_delete_before_update": false,
    });
    if let Some(key) = api_key {
        document["steam_apikey"] = Value::String(key.to_string());
    }
    if let Some(dir) = install_dir {
        document["current_instance"] = Value::String("Default".to_string());
        document["instances"] = serde_json::json!({
            "Default": {
                "name": "Default",
                "steamcmd_install_path": dir.display().to_string()
            }
        });
    }
    std::fs::write(root.join("settings.json"), document.to_string()).expect("写设置");
}

/// 跨平台假 SteamCMD：解析 `+force_install_dir` 与 `+workshop_download_item`，
/// 在目标目录落 `marker.txt`；`fail = true` 时模拟下载失败退出 1。
fn write_fake_steamcmd(root: &std::path::Path, fail: bool) -> PathBuf {
    #[cfg(windows)]
    {
        let path = root.join("fake-steamcmd.cmd");
        let fail_jump = if fail { "goto fail" } else { "rem" };
        let script = format!(
            "@echo off\r\n\
             setlocal EnableExtensions\r\n\
             set \"STAGING=\"\r\n\
             :loop\r\n\
             if \"%~1\"==\"\" goto done\r\n\
             if \"%~1\"==\"+force_install_dir\" goto force_dir\r\n\
             if \"%~1\"==\"+workshop_download_item\" goto workshop\r\n\
             shift\r\n\
             goto loop\r\n\
             :force_dir\r\n\
             set \"STAGING=%~2\"\r\n\
             shift\r\n\
             shift\r\n\
             goto loop\r\n\
             :workshop\r\n\
             set \"PFID=%~3\"\r\n\
             {fail_jump}\r\n\
             echo Downloading item %PFID% ...\r\n\
             mkdir \"%STAGING%\\steamapps\\workshop\\content\\294100\\%PFID%\" >nul 2>nul\r\n\
             echo ok-%PFID%>\"%STAGING%\\steamapps\\workshop\\content\\294100\\%PFID%\\marker.txt\"\r\n\
             echo Success. Downloaded item %PFID% to %STAGING%\r\n\
             shift\r\n\
             shift\r\n\
             shift\r\n\
             goto loop\r\n\
             :fail\r\n\
             echo ERROR! Download item %PFID% failed, no subscription.\r\n\
             exit /b 1\r\n\
             :done\r\n\
             exit /b 0\r\n"
        );
        std::fs::write(&path, script).expect("写假 SteamCMD 脚本");
        path
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = root.join("fake-steamcmd.sh");
        let fail_block = if fail {
            "    echo \"ERROR! Download item $pfid failed, no subscription.\"\n    exit 1\n"
        } else {
            ""
        };
        let script = format!(
            "#!/bin/sh\n\
             staging=\"\"\n\
             while [ $# -gt 0 ]; do\n\
               case \"$1\" in\n\
                 +force_install_dir)\n\
                   staging=\"$2\"\n\
                   shift 2\n\
                   ;;\n\
                 +workshop_download_item)\n\
                   pfid=\"$3\"\n\
             {fail_block}\
                   echo \"Downloading item $pfid ...\"\n\
                   mkdir -p \"$staging/steamapps/workshop/content/294100/$pfid\"\n\
                   echo \"ok-$pfid\" > \"$staging/steamapps/workshop/content/294100/$pfid/marker.txt\"\n\
                   echo \"Success. Downloaded item $pfid to $staging\"\n\
                   shift 3\n\
                   ;;\n\
                 *)\n\
                   shift\n\
                   ;;\n\
               esac\n\
             done\n\
             exit 0\n"
        );
        std::fs::write(&path, script).expect("写假 SteamCMD 脚本");
        let mut permissions = std::fs::metadata(&path).expect("脚本元数据").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).expect("脚本可执行位");
        path
    }
}

fn listed_with_pfid(
    path: &str,
    package_id: &str,
    name: &str,
    valid: bool,
    pfid: &str,
) -> ListedMod {
    let mut item = listed(path, package_id, name, valid);
    item.published_file_id = Some(pfid.to_string());
    item
}

#[tokio::test]
async fn steam_status_reports_capabilities_without_leaking_secrets() {
    let root = unique_root("steam-status");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_probe(|| false);
    let app = router(state.clone());

    let (status, body) = call(app.clone(), get_with_token("/api/steam/status")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        serde_json::json!({
            "metadata": false,
            "download": false,
            "steamworks": "disabled",
            "steam_running": false
        })
    );

    let fake = write_fake_steamcmd(&root, false);
    state.set_steamcmd(Some(fake));
    let (_, body) = call(app.clone(), get_with_token("/api/steam/status")).await;
    assert_eq!(body["download"], true, "实际：{body}");
    assert_eq!(body["metadata"], false, "没有 key：{body}");

    write_steam_settings(&root, None, Some(STEAM_TEST_KEY));
    let (_, body) = call(app.clone(), get_with_token("/api/steam/status")).await;
    assert_eq!(body["metadata"], true, "合法 key：{body}");
    let text = body.to_string();
    assert!(!text.contains(STEAM_TEST_KEY), "状态不能回显 key：{text}");

    write_steam_settings(&root, None, Some("short-key"));
    let (_, body) = call(app.clone(), get_with_token("/api/steam/status")).await;
    assert_eq!(body["metadata"], false, "非法 key 视为不可用：{body}");
    assert!(!body.to_string().contains("short-key"));

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn steam_download_rejects_missing_steamcmd_and_invalid_pfids() {
    let root = unique_root("steam-download-reject");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state.clone());

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steam/download", r#"{"pfids":["294100"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("SteamCMD 不可用"), "实际：{message}");

    let (_, tasks) = call(app.clone(), get_with_token("/api/tasks")).await;
    assert!(
        tasks["items"]
            .as_array()
            .is_some_and(|items| items.is_empty()),
        "缺少 SteamCMD 不应起任务：{tasks}"
    );

    let fake = write_fake_steamcmd(&root, false);
    state.set_steamcmd(Some(fake));
    write_steam_settings(&root, None, None);
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steam/download", r#"{"pfids":[]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("不能为空"),
        "实际：{body}"
    );

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steam/download", r#"{"pfids":["../escape"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("无效"),
        "实际：{body}"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn steam_download_task_uses_steamcmd_and_reports_progress() {
    let root = unique_root("steam-download-task");
    let install = root.join("steam-content");
    write_steam_settings(&root, Some(&install), None);
    let fake = write_fake_steamcmd(&root, false);
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steamcmd(Some(fake));
    let app = router(state);

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steam/download", r#"{"pfids":["111","222","111"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{body}");
    let task_id = body["task_id"].as_str().expect("task_id");
    let task = wait_for_task(app.clone(), task_id).await;
    assert_eq!(task["kind"], "download", "实际：{task}");
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["progress"], 100, "实际：{task}");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(message.contains("下载完成"), "实际：{message}");
    assert!(message.contains("2 个条目"), "去重后应为 2 个：{message}");

    for pfid in ["111", "222"] {
        let marker = install
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join("294100")
            .join(pfid)
            .join("marker.txt");
        assert_eq!(
            std::fs::read_to_string(&marker)
                .expect("下载应落盘 marker")
                .trim(),
            format!("ok-{pfid}")
        );
    }

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn steam_download_failure_marks_task_failed() {
    let root = unique_root("steam-download-fail");
    let install = root.join("steam-content");
    write_steam_settings(&root, Some(&install), None);
    let fake = write_fake_steamcmd(&root, true);
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steamcmd(Some(fake));
    let app = router(state);

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steam/download", r#"{"pfids":["111"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "实际：{task}");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(message.contains("下载失败"), "实际：{message}");
    assert!(message.contains("Steam 客户端"), "应给回退提示：{message}");

    let marker = install
        .join("steamapps")
        .join("workshop")
        .join("content")
        .join("294100")
        .join("111")
        .join("marker.txt");
    assert!(!marker.exists(), "失败时不应留下下载内容");

    std::fs::remove_dir_all(&root).ok();
}

/// 合集 stub：`GetCollectionDetails`，100 是根合集，200 是嵌套合集。
async fn collection_stub() -> String {
    use axum::extract::Form;
    use axum::routing::post;
    use std::collections::HashMap;

    async fn details(Form(params): Form<HashMap<String, String>>) -> axum::Json<Value> {
        let mut items = Vec::new();
        for pfid in params
            .iter()
            .filter(|(key, _)| key.starts_with("publishedfileids["))
            .map(|(_, value)| value.as_str())
        {
            let item = match pfid {
                "100" => serde_json::json!({
                    "publishedfileid": "100",
                    "result": 1,
                    "children": [
                        {"publishedfileid": "111", "sortorder": 0, "filetype": 0},
                        {"publishedfileid": "200", "sortorder": 1, "filetype": 2},
                        {"publishedfileid": "222", "sortorder": 2, "filetype": 0},
                        {"publishedfileid": "999", "sortorder": 3, "filetype": 0}
                    ]
                }),
                "200" => serde_json::json!({
                    "publishedfileid": "200",
                    "result": 1,
                    "children": [
                        {"publishedfileid": "333", "sortorder": 0, "filetype": 0},
                        {"publishedfileid": "444", "sortorder": 1, "filetype": 0},
                        {"publishedfileid": "555", "sortorder": 2, "filetype": 0}
                    ]
                }),
                _ => serde_json::json!({
                    "publishedfileid": pfid,
                    "result": 9,
                    "children": []
                }),
            };
            items.push(item);
        }
        axum::Json(serde_json::json!({
            "response": {
                "resultcount": items.len(),
                "collectiondetails": items
            }
        }))
    }

    let app = Router::new().route(
        "/ISteamRemoteStorage/GetCollectionDetails/v1/",
        post(details),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 stub 端口");
    let addr = listener.local_addr().expect("stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("stub 服务");
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn steam_collection_import_requires_key_and_valid_input() {
    let root = unique_root("steam-collection-reject");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);

    let (status, body) = call(
        app.clone(),
        post_json_with_token(
            "/api/steam/collections/import",
            r#"{"input":"https://steamcommunity.com/sharedfiles/filedetails/?id=100"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("Steam API key"), "实际：{message}");

    write_steam_settings(&root, None, Some(STEAM_TEST_KEY));
    let (status, body) = call(
        app.clone(),
        post_json_with_token(
            "/api/steam/collections/import",
            r#"{"input":"not a collection"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("无效"), "实际：{message}");
    assert!(!message.contains(STEAM_TEST_KEY), "不能回显 key：{message}");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn steam_collection_import_expands_nested_and_appends_active_mods() {
    let root = unique_root("steam-collection-import");
    write_steam_settings(&root, None, Some(STEAM_TEST_KEY));
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_base(collection_stub().await);
    state.set_mods(vec![
        listed_with_pfid("C:/mods/Bob.Tools", "Bob.Tools", "Tools", true, "111"),
        listed_with_pfid("C:/mods/Carol.Core", "Carol.Core", "Core", true, "222"),
        listed_with_pfid("C:/mods/Dave.Lib", "Dave.Lib", "Lib", true, "333"),
        listed_with_pfid("C:/mods/Eve.UI", "Eve.UI", "UI", true, "444"),
        listed_with_pfid("C:/mods/Bad.Mod", "Bad.Mod", "Bad", false, "555"),
    ]);
    // 初始只激活 Bob 与 Eve：Carol / Dave 待追加，Bad 无效跳过，999 未安装。
    state.set_active_order(vec![
        PathBuf::from("C:/mods/Bob.Tools"),
        PathBuf::from("C:/mods/Eve.UI"),
    ]);
    let app = router(state.clone());

    let (status, body) = call(
        app.clone(),
        post_json_with_token(
            "/api/steam/collections/import",
            r#"{"input":"https://steamcommunity.com/sharedfiles/filedetails/?id=100"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["collections"], serde_json::json!(["100", "200"]));
    assert_eq!(
        body["members"],
        serde_json::json!(["111", "333", "444", "555", "222", "999"])
    );
    assert_eq!(body["missing"], serde_json::json!([]));
    assert_eq!(
        body["already_active"],
        serde_json::json!(["C:-mods-Bob.Tools", "C:-mods-Eve.UI"])
    );
    assert_eq!(
        body["appended"],
        serde_json::json!(["C:-mods-Dave.Lib", "C:-mods-Carol.Core"])
    );
    assert_eq!(body["skipped_invalid"], serde_json::json!(["555"]));
    assert_eq!(body["not_installed"], serde_json::json!(["999"]));
    assert!(
        !body.to_string().contains(STEAM_TEST_KEY),
        "响应不能回显 key：{body}"
    );

    let order = state.active_order();
    let names: Vec<String> = order
        .iter()
        .map(|path| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        names,
        vec!["Bob.Tools", "Eve.UI", "Dave.Lib", "Carol.Core"],
        "新成员按合集顺序追加到激活列表末尾"
    );

    std::fs::remove_dir_all(&root).ok();
}

// ---------------------------------------------------------------------------
// Steam 收尾（ADR 0018：ACF 写操作、可用性探测、订阅门控、更新检查）
// ---------------------------------------------------------------------------

const STEAM_CURRENT_ACF: &str = "\"AppWorkshop\"\n{\n\t\"appid\"\t\t\"294100\"\n\t\"WorkshopItemsInstalled\"\n\t{\n\t\t\"1001\"\n\t\t{\n\t\t\t\"manifestid\"\t\t\"111\"\n\t\t\t\"timeupdated\"\t\t\"1\"\n\t\t}\n\t}\n}\n";

#[tokio::test]
async fn steam_status_reports_running_and_steamworks_states() {
    let root = unique_root("steam-status-p1");
    std::fs::write(
        root.join("settings.json"),
        serde_json::json!({
            "schema_version": 1,
            "current_instance": "Default",
            "instances": {
                "Default": {"name": "Default", "steam_client_integration": true}
            }
        })
        .to_string(),
    )
    .expect("写设置");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_probe(|| true);
    let app = router(state.clone());

    let (status, body) = call(app.clone(), get_with_token("/api/steam/status")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["steam_running"], true, "{body}");
    // 默认无 feature 构建恒为 disabled（ADR 0024：未编译 feature 不再报 unavailable）。
    assert_eq!(body["steamworks"], "disabled", "{body}");

    // 注入探测失败：Steam 已在运行 → 状态端点自动探测一次并缓存 unavailable（无需 ensure）。
    state.set_steamworks_probe(|| Err("Steam 未登录".to_string()));
    let (status, body) = call(app.clone(), get_with_token("/api/steam/status")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["steamworks"], "unavailable", "{body}");

    // 注入探测成功：状态端点再次探测 → ready。
    state.set_steamworks_probe(|| Ok(()));
    let (status, body) = call(app.clone(), get_with_token("/api/steam/status")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["steamworks"], "ready", "{body}");

    // Steam 客户端停止：旧 ready 缓存失效，状态回到 unavailable。
    state.set_steam_probe(|| false);
    let (status, body) = call(app.clone(), get_with_token("/api/steam/status")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["steam_running"], false, "{body}");
    assert_eq!(body["steamworks"], "unavailable", "{body}");

    // Steam 再次启动：未运行 → 运行边沿立即重新探测，无需冷却等待。
    let probes = Arc::new(std::sync::atomic::AtomicU32::new(0));
    {
        let probes = probes.clone();
        state.set_steamworks_probe(move || {
            probes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        });
    }
    state.set_steam_probe(|| true);
    let (status, body) = call(app, get_with_token("/api/steam/status")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["steamworks"], "ready", "{body}");
    assert_eq!(probes.load(std::sync::atomic::Ordering::SeqCst), 1);
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn steam_subscription_gate_auto_probes_when_steam_already_running() {
    let root = unique_root("steam-auto-probe-action");
    std::fs::write(
        root.join("settings.json"),
        serde_json::json!({
            "schema_version": 1,
            "current_instance": "Default",
            "instances": {
                "Default": {"name": "Default", "steam_client_integration": true}
            }
        })
        .to_string(),
    )
    .expect("写设置");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_probe(|| true);
    state.set_steamworks_probe(|| Ok(()));
    let app = router(state);

    // 未调用 /api/steam/ensure：Steam 已在运行时门控自行探测并放行。
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steam/unsubscribe", r#"{"pfids":["123"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["kind"], "steamworks", "{task}");
    std::fs::remove_dir_all(&root).ok();
}

fn steamcmd_test_zip() -> Vec<u8> {
    use std::io::Write as _;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in [
            ("steamcmd.exe", b"fake-exe".as_slice()),
            ("steamcmd.sh", b"#!/bin/sh\n".as_slice()),
            ("steamclient.dll", b"dll".as_slice()),
        ] {
            writer.start_file(name, options).expect("写 ZIP 条目");
            writer.write_all(bytes).expect("写 ZIP 内容");
        }
        writer.finish().expect("完成 ZIP");
    }
    cursor.into_inner()
}

async fn spawn_steamcmd_stub(zip_bytes: Vec<u8>) -> String {
    let app = Router::new().route(
        "/steamcmd.zip",
        axum::routing::get(move || {
            let bytes = zip_bytes.clone();
            async move {
                (
                    [(axum::http::header::CONTENT_TYPE, "application/zip")],
                    bytes,
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 SteamCMD stub 端口");
    let addr = listener.local_addr().expect("stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("stub 服务运行");
    });
    format!("http://{addr}/steamcmd.zip")
}

#[tokio::test]
async fn steamcmd_install_downloads_extracts_and_reports_managed() {
    let root = unique_root("steamcmd-install");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_probe(|| false);
    state.set_steamcmd_download_url(spawn_steamcmd_stub(steamcmd_test_zip()).await);
    let app = router(state.clone());

    // 未知字段 / 非布尔 reinstall → 400，且不创建任务。
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steamcmd/install", r#"{"foo":true}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, _) = call(
        app.clone(),
        post_json_with_token("/api/steamcmd/install", r#"{"reinstall":"yes"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steamcmd/install", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["kind"], "steamcmd_install", "{task}");
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["message"], "SteamCMD 安装完成", "{task}");

    let executable_name = if cfg!(windows) {
        "steamcmd.exe"
    } else {
        "steamcmd.sh"
    };
    let managed_dir = root.join("steamcmd");
    assert!(managed_dir.join(executable_name).is_file());
    assert!(managed_dir.join("steamclient.dll").is_file());

    let (_, body) = call(app.clone(), get_with_token("/api/tools/status")).await;
    assert_eq!(
        body["steamcmd"],
        serde_json::json!({"available": true, "managed": true}),
        "{body}"
    );
    let (_, steam) = call(app.clone(), get_with_token("/api/steam/status")).await;
    assert_eq!(steam["download"], true, "{steam}");

    // 已安装且未要求重装 → 400。
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steamcmd/install", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("已安装"),
        "{body}"
    );

    // reinstall=true 整目录替换（旧残留文件被清掉）。
    std::fs::write(managed_dir.join("stale.txt"), b"stale").expect("写残留文件");
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steamcmd/install", r#"{"reinstall":true}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert!(!managed_dir.join("stale.txt").exists());
    assert!(managed_dir.join(executable_name).is_file());
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn steamcmd_install_runs_self_update_and_ignores_its_failure() {
    let root = unique_root("steamcmd-self-update");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_probe(|| false);
    let stub = spawn_steamcmd_stub(steamcmd_test_zip()).await;
    let invoked = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let calls = invoked.clone();
    state.set_steamcmd_self_update(move |executable: PathBuf, _cancel| {
        calls.lock().expect("记自更新调用").push(executable);
        Box::pin(async { Err("模拟自更新失败".to_string()) })
    });
    let app = router(state);

    // 镜像地址来自设置（不走测试覆盖），顺带验证设置优先级与持久化。
    let (status, body) = call(
        app.clone(),
        patch_json_with_token(&serde_json::json!({ "steamcmd_download_url": stub }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["steamcmd_download_url"], stub, "{body}");

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steamcmd/install", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["message"], "SteamCMD 安装完成", "{task}");
    assert_eq!(task["progress"], 100, "{task}");
    let executable_name = if cfg!(windows) {
        "steamcmd.exe"
    } else {
        "steamcmd.sh"
    };
    assert_eq!(
        *invoked.lock().expect("读自更新调用"),
        vec![root.join("steamcmd").join(executable_name)]
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn steamcmd_install_cancelled_during_self_update_marks_task_cancelled() {
    let root = unique_root("steamcmd-self-update-cancel");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_probe(|| false);
    state.set_steamcmd_download_url(spawn_steamcmd_stub(steamcmd_test_zip()).await);
    state.set_steamcmd_self_update(|_executable: PathBuf, cancel| {
        Box::pin(async move {
            cancel.cancelled().await;
            Err("已取消".to_string())
        })
    });
    let app = router(state);

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steamcmd/install", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task_id = body["task_id"].as_str().expect("task_id").to_string();
    let mut initialized = false;
    for _ in 0..100 {
        let (_, body) = call(app.clone(), get_with_token("/api/tasks")).await;
        let message = body["items"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["id"] == task_id.as_str()))
            .map(|task| task["message"].clone())
            .unwrap_or(Value::Null);
        if message == "正在初始化 SteamCMD" {
            initialized = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(initialized, "任务应进入自更新前的初始化阶段");

    let (status, _) = call(
        app.clone(),
        post_with_token(&format!("/api/tasks/{task_id}/cancel")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let task = wait_for_task(app, &task_id).await;
    assert_eq!(task["status"], "cancelled", "{task}");
    assert_eq!(task["message"], "已取消", "{task}");
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn steamcmd_install_failure_marks_task_failed_and_keeps_old_install() {
    let root = unique_root("steamcmd-install-fail");
    let managed_dir = root.join("steamcmd");
    std::fs::create_dir_all(&managed_dir).expect("建托管目录");
    let executable_name = if cfg!(windows) {
        "steamcmd.exe"
    } else {
        "steamcmd.sh"
    };
    std::fs::write(managed_dir.join(executable_name), b"old").expect("写旧安装");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let fail_app = Router::new().route(
        "/steamcmd.zip",
        axum::routing::get(|| async { StatusCode::NOT_FOUND }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定失败 stub 端口");
    let addr = listener.local_addr().expect("stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, fail_app)
            .await
            .expect("stub 服务运行");
    });
    state.set_steamcmd_download_url(format!("http://{addr}/steamcmd.zip"));
    let app = router(state);

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steamcmd/install", r#"{"reinstall":true}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "{task}");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(message.contains("SteamCMD 安装失败"), "实际：{message}");
    assert_eq!(
        std::fs::read(managed_dir.join(executable_name)).expect("旧安装应保留"),
        b"old"
    );
    assert!(!managed_dir.join("stale.txt").exists());
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn tools_status_reports_steam_steamcmd_and_todds_availability() {
    let root = unique_root("tools-status");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_probe(|| false);
    state.set_todds_host_autodetect(false);
    let app = router(state.clone());

    let (status, body) = call(app.clone(), get_with_token("/api/tools/status")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        serde_json::json!({
            "steam": {"running": false, "integration_enabled": false, "steamworks": "disabled"},
            "steamcmd": {"available": false, "managed": false},
            "todds": {"available": false}
        })
    );

    let executable_name = if cfg!(windows) {
        "steamcmd.exe"
    } else {
        "steamcmd.sh"
    };
    let custom_dir = root.join("custom-steamcmd");
    std::fs::create_dir_all(&custom_dir).expect("建自定义 SteamCMD 目录");
    let custom_exe = custom_dir.join(executable_name);
    std::fs::write(&custom_exe, b"custom").expect("写自定义 SteamCMD");
    let todds = root.join("todds.bin");
    std::fs::write(&todds, b"todds").expect("写 TODDS");
    state.set_steamcmd(Some(custom_exe));
    state.set_todds(Some(todds));

    let (_, body) = call(app.clone(), get_with_token("/api/tools/status")).await;
    assert_eq!(
        body["steamcmd"],
        serde_json::json!({"available": true, "managed": false}),
        "{body}"
    );
    assert_eq!(body["todds"]["available"], true, "{body}");

    // 清掉覆盖值后回退托管目录；settings.json 的 steamcmd_path 又高于托管目录。
    state.set_steamcmd(None);
    let managed_dir = root.join("steamcmd");
    std::fs::create_dir_all(&managed_dir).expect("建托管目录");
    std::fs::write(managed_dir.join(executable_name), b"managed").expect("写托管 SteamCMD");
    let (_, body) = call(app.clone(), get_with_token("/api/tools/status")).await;
    assert_eq!(
        body["steamcmd"],
        serde_json::json!({"available": true, "managed": true}),
        "{body}"
    );

    let configured = format!("{}", custom_dir.display());
    let (status, body) = call(
        app.clone(),
        patch_json_with_token(&serde_json::json!({"steamcmd_path": configured}).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["steamcmd_path"], configured, "{body}");
    assert_eq!(body["steamcmd_validate_downloads"], true, "{body}");
    assert_eq!(body["steamcmd_delete_before_update"], false, "{body}");
    let (_, status_body) = call(app.clone(), get_with_token("/api/tools/status")).await;
    assert_eq!(status_body["steamcmd"]["available"], true, "{status_body}");
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn tools_status_autodetects_instance_steamcmd_and_todds_and_persists_tool_settings() {
    let root = unique_root("tools-autodetect");
    let instance = root.join("instances").join("Default");
    let steamcmd_dir = instance.join("steamcmd");
    std::fs::create_dir_all(&steamcmd_dir).expect("建实例 SteamCMD 目录");
    let steamcmd_name = if cfg!(windows) {
        "steamcmd.exe"
    } else {
        "steamcmd.sh"
    };
    std::fs::write(steamcmd_dir.join(steamcmd_name), b"steamcmd").expect("写 SteamCMD");
    let todds_dir = instance.join("todds");
    std::fs::create_dir_all(&todds_dir).expect("建实例 TODDS 目录");
    let todds_name = if cfg!(windows) { "todds.exe" } else { "todds" };
    std::fs::write(todds_dir.join(todds_name), b"todds").expect("写 TODDS");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_probe(|| false);
    let app = router(state.clone());

    // 未注入、未配置路径：按 Python 版兼容布局自动识别实例下的 steamcmd/ 与 todds/。
    let (status, body) = call(app.clone(), get_with_token("/api/tools/status")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["steamcmd"],
        serde_json::json!({"available": true, "managed": false}),
        "{body}"
    );
    assert_eq!(body["todds"]["available"], true, "{body}");
    let (_, steam_body) = call(app.clone(), get_with_token("/api/steam/status")).await;
    assert_eq!(steam_body["download"], true, "{steam_body}");

    // PATCH steam_apikey：写入 settings.json、摘要不回显，metadata 转为可用。
    let key = "0123456789abcdef0123456789abcdef";
    let (status, patch_body) = call(
        app.clone(),
        patch_json_with_token(&serde_json::json!({ "steam_apikey": key }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{patch_body}");
    assert!(patch_body.get("steam_apikey").is_none(), "{patch_body}");
    assert!(!patch_body.to_string().contains(key), "{patch_body}");
    let (_, steam_body) = call(app.clone(), get_with_token("/api/steam/status")).await;
    assert_eq!(steam_body["metadata"], true, "{steam_body}");
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("settings.json")).expect("读设置"))
            .expect("设置 JSON");
    assert_eq!(saved["steam_apikey"], key);

    // PATCH TODDS 设置：摘要与落盘字段一致，路径覆盖优先于自动识别。
    let custom_dir = root.join("custom-todds");
    std::fs::create_dir_all(&custom_dir).expect("建自定义 TODDS 目录");
    std::fs::write(custom_dir.join(todds_name), b"todds").expect("写自定义 TODDS");
    let custom_path = custom_dir.display().to_string();
    let (status, body) = call(
        app.clone(),
        patch_json_with_token(
            &serde_json::json!({
                "todds_path": custom_path,
                "todds_preset": "custom",
                "todds_custom_command": "-p -t 4",
                "todds_active_mods_target": false,
                "todds_dry_run": true,
                "todds_overwrite": true,
                "auto_delete_orphaned_dds": true
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["todds_path"], custom_path, "{body}");
    assert_eq!(body["todds_preset"], "custom", "{body}");
    assert_eq!(body["todds_custom_command"], "-p -t 4", "{body}");
    assert_eq!(body["todds_active_mods_target"], false, "{body}");
    assert_eq!(body["todds_dry_run"], true, "{body}");
    assert_eq!(body["todds_overwrite"], true, "{body}");
    assert_eq!(body["auto_delete_orphaned_dds"], true, "{body}");

    // 清空路径后回退自动识别，实例目录里的 TODDS 仍可用。
    let (status, body) = call(
        app.clone(),
        patch_json_with_token(&serde_json::json!({ "todds_path": "" }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, tools_body) = call(app.clone(), get_with_token("/api/tools/status")).await;
    assert_eq!(tools_body["todds"]["available"], true, "{tools_body}");

    // 非法字段返回 400 且不回显输入。
    for payload in [
        serde_json::json!({ "todds_preset": "fast" }),
        serde_json::json!({ "steam_apikey": "too-short" }),
    ] {
        let (status, body) = call(app.clone(), patch_json_with_token(&payload.to_string())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{payload} -> {body}");
        assert!(!body.to_string().contains("too-short"), "{body}");
    }

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn steam_ensure_launches_once_and_reports_failure() {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    let root = unique_root("steam-ensure");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let running = Arc::new(AtomicBool::new(false));
    let launches = Arc::new(AtomicU32::new(0));
    {
        let running_for_probe = running.clone();
        let running_for_launcher = running.clone();
        let launches_for_launcher = launches.clone();
        state.set_steam_probe(move || running_for_probe.load(Ordering::SeqCst));
        state.set_steam_launcher(move || {
            launches_for_launcher.fetch_add(1, Ordering::SeqCst);
            running_for_launcher.store(true, Ordering::SeqCst);
            Ok(())
        });
    }
    let app = router(state);
    let (status, body) = call(app.clone(), post_with_token("/api/steam/ensure")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        serde_json::json!({"started": true, "steam_running": true})
    );
    assert_eq!(launches.load(Ordering::SeqCst), 1);

    let (status, body) = call(app, post_with_token("/api/steam/ensure")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        serde_json::json!({"started": false, "steam_running": true})
    );
    assert_eq!(launches.load(Ordering::SeqCst), 1);

    let fail_root = unique_root("steam-ensure-fail");
    let fail_state = AppState::with_token(Paths::from_root(fail_root.clone()), Token::new(TOKEN));
    fail_state.set_steam_probe(|| false);
    fail_state.set_steam_launcher(|| Err("找不到 Steam 客户端".to_string()));
    let fail_app = router(fail_state);
    let (status, body) = call(fail_app, post_with_token("/api/steam/ensure")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "invalid_request");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("Steam 客户端")
    );
    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&fail_root).ok();
}

#[tokio::test]
async fn steam_depotcache_clear_requires_steamcmd_and_clears_directory() {
    let root = unique_root("steam-depotcache");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state.clone());

    // 未配置 SteamCMD → 400。
    let (status, body) = call(app.clone(), post_with_token("/api/steam/depotcache/clear")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "invalid_request");

    let fake = write_fake_steamcmd(&root, false);
    state.set_steamcmd(Some(fake));
    let install = root.join("scmd");
    let depotcache = install.join("depotcache");
    std::fs::create_dir_all(&depotcache).expect("建 depotcache");
    std::fs::write(depotcache.join("294100_111.manifest"), b"m").expect("写 manifest");
    write_steam_settings(&root, Some(&install), None);

    let (status, body) = call(app.clone(), post_with_token("/api/steam/depotcache/clear")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, serde_json::json!({"cleared": true}));
    assert!(!depotcache.exists());

    let (status, body) = call(app.clone(), post_with_token("/api/steam/depotcache/clear")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, serde_json::json!({"cleared": false}));

    // 内容目录不存在 → 400。
    write_steam_settings(&root, Some(&root.join("missing-install")), None);
    let (status, body) = call(app, post_with_token("/api/steam/depotcache/clear")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("SteamCMD 目录不存在")
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn steam_acf_import_merges_and_validates_input() {
    let root = unique_root("steam-acf-import");
    let install = root.join("scmd");
    let workshop = install.join("steamapps").join("workshop");
    std::fs::create_dir_all(&workshop).expect("建 workshop 目录");
    let acf_path = workshop.join("appworkshop_294100.acf");
    std::fs::write(&acf_path, STEAM_CURRENT_ACF).expect("写当前 ACF");
    write_steam_settings(&root, Some(&install), None);
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);

    let import = "\"AppWorkshop\"\n{\n\t\"WorkshopItemsInstalled\"\n\t{\n\t\t\"2002\"\n\t\t{\n\t\t\t\"manifestid\"\t\t\"222\"\n\t\t\t\"timeupdated\"\t\t\"2\"\n\t\t}\n\t}\n}\n";
    let body = serde_json::json!({"content": import}).to_string();
    let (status, report) = call(
        app.clone(),
        post_json_with_token("/api/steam/acf/import", &body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["applied"], true);
    assert_eq!(report["items_installed_before"], 1);
    assert_eq!(report["items_installed_after"], 2);
    let saved = std::fs::read_to_string(&acf_path).expect("读回 ACF");
    assert!(saved.contains("\"2002\""), "{saved}");
    assert!(workshop.join("appworkshop_294100.acf.backup").is_file());

    // 同一份再导入：200 且 applied = false。
    let (status, report) = call(
        app.clone(),
        post_json_with_token("/api/steam/acf/import", &body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["applied"], false);

    // 非法 ACF 内容 → 422 parse_error，不写文件。
    let before_invalid = std::fs::read_to_string(&acf_path).expect("读回 ACF");
    let (status, error) = call(
        app.clone(),
        post_json_with_token(
            "/api/steam/acf/import",
            r#"{"content":"\"AppWorkshop\" {"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error["code"], "parse_error");
    assert_eq!(
        std::fs::read_to_string(&acf_path).expect("读回 ACF"),
        before_invalid
    );

    // 未知字段 / 缺字段 → 400。
    let (status, error) = call(
        app.clone(),
        post_json_with_token(
            "/api/steam/acf/import",
            r#"{"content":"x","path":"/etc/passwd"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["code"], "invalid_request");
    let (status, _) = call(
        app.clone(),
        post_json_with_token("/api/steam/acf/import", r#"{}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 目标 ACF 缺失 → 400。
    write_steam_settings(&root, Some(&root.join("no-acf")), None);
    let (status, error) = call(app, post_json_with_token("/api/steam/acf/import", &body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap_or_default()
            .contains("ACF 文件不存在")
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn steam_subscription_endpoints_validate_and_gate_before_creating_tasks() {
    let root = unique_root("steam-subscribe-gate");
    write_steam_settings(&root, None, None);
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state.clone());

    for body in [
        serde_json::json!({"pfids": ["123"], "extra": true}).to_string(),
        serde_json::json!({"pfids": []}).to_string(),
        serde_json::json!({"pfids": ["../escape"]}).to_string(),
        serde_json::json!({"pfids": "123"}).to_string(),
    ] {
        let (status, error) = call(
            app.clone(),
            post_json_with_token("/api/steam/subscribe", &body),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body} -> {error}");
        assert_eq!(error["code"], "invalid_request");
    }

    // 未开启集成 → 400，不建任务。
    let (status, error) = call(
        app.clone(),
        post_json_with_token("/api/steam/subscribe", r#"{"pfids":["123"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap_or_default()
            .contains("steam_client_integration")
    );
    assert!(state.tasks().is_empty());

    // 开启集成但 Steamworks 未就绪 → 三个端点均 400，且不建任务。
    let root2 = unique_root("steam-subscribe-gate-2");
    std::fs::write(
        root2.join("settings.json"),
        serde_json::json!({
            "schema_version": 1,
            "current_instance": "Default",
            "instances": {
                "Default": {"name": "Default", "steam_client_integration": true}
            }
        })
        .to_string(),
    )
    .expect("写设置");
    let state2 = AppState::with_token(Paths::from_root(root2.clone()), Token::new(TOKEN));
    let app2 = router(state2.clone());
    for endpoint in [
        "/api/steam/subscribe",
        "/api/steam/unsubscribe",
        "/api/steam/resubscribe",
    ] {
        let (status, error) = call(
            app2.clone(),
            post_json_with_token(endpoint, r#"{"pfids":["123"]}"#),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{endpoint} -> {error}");
        assert_eq!(error["code"], "invalid_request");
        assert!(
            error["message"]
                .as_str()
                .unwrap_or_default()
                .contains("Steamworks"),
            "{error}"
        );
    }
    assert!(state2.tasks().is_empty());
    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&root2).ok();
}

async fn workshop_update_stub() -> String {
    use axum::extract::Form;
    use axum::routing::post;
    use std::collections::HashMap;

    async fn details(Form(form): Form<HashMap<String, String>>) -> axum::Json<Value> {
        let count: usize = form
            .get("itemcount")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let mut items = Vec::new();
        for index in 0..count {
            let pfid = form
                .get(&format!("publishedfileids[{index}]"))
                .cloned()
                .unwrap_or_default();
            match pfid.as_str() {
                "111" => items.push(serde_json::json!({
                    "publishedfileid": "111",
                    "result": 1,
                    "title": "Alpha",
                    "time_created": "1600000000",
                    "time_updated": "1700000000"
                })),
                "222" => items.push(serde_json::json!({
                    "publishedfileid": "222",
                    "result": 1,
                    "title": "Beta",
                    "time_updated": 1700000222u64
                })),
                // "333" 不返回：计入 failed_pfids。
                _ => {}
            }
        }
        axum::Json(serde_json::json!({
            "response": {
                "resultcount": items.len(),
                "publishedfiledetails": items
            }
        }))
    }

    let app = Router::new().route(
        "/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
        post(details),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 stub 端口");
    let addr = listener.local_addr().expect("stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("stub 服务");
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn steam_workshop_check_updates_requires_key_and_writes_aux_timestamps() {
    // 缺 key → 400 且不建任务。
    let no_key_root = unique_root("steam-update-nokey");
    write_steam_settings(&no_key_root, Some(&no_key_root.join("inst")), None);
    let no_key_state =
        AppState::with_token(Paths::from_root(no_key_root.clone()), Token::new(TOKEN));
    let (status, error) = call(
        router(no_key_state.clone()),
        post_with_token("/api/steam/workshop/check-updates"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["code"], "invalid_request");
    assert!(
        error["message"]
            .as_str()
            .unwrap_or_default()
            .contains("steam_apikey")
    );
    assert!(no_key_state.tasks().is_empty());
    std::fs::remove_dir_all(&no_key_root).ok();

    let root = unique_root("steam-update-check");
    write_steam_settings(&root, Some(&root.join("inst")), Some(STEAM_TEST_KEY));
    let dbs = root.join("dbs");
    std::fs::create_dir_all(&dbs).expect("建 dbs");
    {
        let store = riman_core::AuxStore::open(dbs.join("aux.db")).expect("开 aux");
        let mut entry = riman_core::AuxEntry::new("C:/mods/Alpha");
        entry.user_notes = "keep me".to_string();
        entry.external_time_created = 111;
        store.upsert(&entry).expect("写初始 aux");
    }
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_base(workshop_update_stub().await);
    let mut alpha = listed_with_pfid("C:/mods/Alpha", "Alpha.Mod", "Alpha", true, "111");
    alpha.mod_type = ModType::SteamWorkshop;
    let mut beta = listed_with_pfid("C:/mods/Beta", "Beta.Mod", "Beta", true, "222");
    beta.mod_type = ModType::SteamCmd;
    let mut gamma = listed_with_pfid("C:/mods/Gamma", "Gamma.Mod", "Gamma", true, "333");
    gamma.mod_type = ModType::SteamWorkshop;
    let local = listed("C:/mods/Local", "Local.Mod", "Local", true);
    state.set_mods(vec![alpha, beta, gamma, local]);
    let app = router(state);

    let (status, body) = call(
        app.clone(),
        post_with_token("/api/steam/workshop/check-updates"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["kind"], "workshop_update");
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["detail"]["checked"], 3, "{task}");
    assert_eq!(task["detail"]["updated"], 2, "{task}");
    assert_eq!(task["detail"]["failed_pfids"], serde_json::json!(["333"]));

    let store = riman_core::AuxStore::open_read_only(dbs.join("aux.db")).expect("只读打开");
    let alpha = store
        .get("C:/mods/Alpha")
        .expect("读 alpha")
        .expect("Alpha 行存在");
    assert_eq!(alpha.external_time_created, 1_600_000_000);
    assert_eq!(alpha.external_time_updated, 1_700_000_000);
    assert_eq!(alpha.user_notes, "keep me");
    let beta = store
        .get("C:/mods/Beta")
        .expect("读 beta")
        .expect("Beta 行存在");
    assert_eq!(beta.external_time_created, -1, "缺失字段不写");
    assert_eq!(beta.external_time_updated, 1_700_000_222);
    assert!(store.get("C:/mods/Gamma").expect("读 gamma").is_none());
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn launch_protocol_requires_steam_client_integration() {
    let root = unique_root("launch-protocol-gate");
    let mut settings = launch_base_settings(&root);
    settings["instances"]["Default"]["launch_via_steam_protocol"] = Value::Bool(true);
    settings["instances"]["Default"]["steam_client_integration"] = Value::Bool(false);
    let state = launch_app(&root, settings);
    let app = router(state.clone());

    let (status, body) = call(app, post_with_token("/api/launch")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "invalid_request");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("steam_client_integration")
    );
    assert!(state.tasks().is_empty());
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn launch_direct_syncs_steam_appid_txt_from_integration_flag() {
    let root = unique_root("launch-appid");
    let mut settings = launch_base_settings(&root);
    settings["instances"]["Default"]["steam_client_integration"] = Value::Bool(true);
    let state = launch_app(&root, settings);
    let (recorded, handler) = recording_launcher();
    state.set_launch_handler(Some(handler));
    let app = router(state);
    let appid_path = if cfg!(target_os = "macos") {
        root.join("steam_appid.txt")
    } else {
        root.join("game").join("steam_appid.txt")
    };

    // 开启集成 + 直启：写入 294100。
    let (status, body) = call(app.clone(), post_with_token("/api/launch")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["detail"]["steam_appid"]["status"], "created");
    assert_eq!(
        std::fs::read_to_string(&appid_path).expect("读 steam_appid.txt"),
        "294100"
    );

    // 已存在且内容一致：不重写。
    let (_, body) = call(app.clone(), post_with_token("/api/launch")).await;
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["detail"]["steam_appid"]["status"], "unchanged");

    // 关闭集成后直启：删除已存在的文件。
    let (status, body) = call(
        app.clone(),
        patch_json_with_token(r#"{"steam_client_integration":false}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, body) = call(app.clone(), post_with_token("/api/launch")).await;
    let task = wait_for_task(app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["detail"]["steam_appid"]["status"], "removed");
    assert!(!appid_path.exists());
    assert_eq!(recorded.lock().expect("锁").len(), 3);
    std::fs::remove_dir_all(&root).ok();
}

// ---- Git / GitHub（ADR 0006 的 HTTP 接线）----

fn write_github_settings(
    root: &std::path::Path,
    token: Option<&str>,
    update_enabled: bool,
    local_folder: Option<&std::path::Path>,
) {
    let mut document = serde_json::json!({
        "schema_version": 1,
        "github_update_check_enabled": update_enabled,
    });
    if let Some(token) = token {
        document["github_token"] = Value::String(token.to_string());
    }
    if let Some(folder) = local_folder {
        document["current_instance"] = Value::String("Default".to_string());
        document["instances"] = serde_json::json!({
            "Default": {
                "name": "Default",
                "local_folder": folder.display().to_string()
            }
        });
    }
    std::fs::write(root.join("settings.json"), document.to_string()).expect("写设置");
}

fn file_url(path: &std::path::Path) -> String {
    let normalized = path.display().to_string().replace('\\', "/");
    if normalized.starts_with('/') {
        format!("file://{normalized}")
    } else {
        format!("file:///{normalized}")
    }
}

fn create_git_repo(dir: &std::path::Path, package_id: &str, name: &str, with_about: bool) {
    std::fs::create_dir_all(dir).expect("建仓库目录");
    if with_about {
        let about = dir.join("About");
        std::fs::create_dir_all(&about).expect("建 About 目录");
        std::fs::write(
            about.join("About.xml"),
            format!(
                "<ModMetaData><packageId>{package_id}</packageId><name>{name}</name></ModMetaData>"
            ),
        )
        .expect("写 About.xml");
    }
    std::fs::write(dir.join("README.md"), b"fixture").expect("写文件");
    let repo = git2::Repository::init(dir).expect("初始化仓库");
    let mut index = repo.index().expect("索引");
    index
        .add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None)
        .expect("stage");
    index.write().expect("写索引");
    let tree_id = index.write_tree().expect("写树");
    let tree = repo.find_tree(tree_id).expect("读树");
    let signature = git2::Signature::now("riman Test", "test@example.com").expect("签名");
    repo.commit(Some("HEAD"), &signature, &signature, "init", &tree, &[])
        .expect("提交");
}

fn commit_git_repo(dir: &std::path::Path, message: &str) {
    let repo = git2::Repository::open(dir).expect("打开仓库");
    let mut index = repo.index().expect("索引");
    index
        .add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None)
        .expect("stage");
    index.write().expect("写索引");
    let tree_id = index.write_tree().expect("写树");
    let tree = repo.find_tree(tree_id).expect("读树");
    let signature = git2::Signature::now("riman Test", "test@example.com").expect("签名");
    let parent = repo.head().ok().and_then(|head| head.peel_to_commit().ok());
    let parents: Vec<&git2::Commit> = parent.iter().collect();
    repo.commit(
        Some("HEAD"),
        &signature,
        &signature,
        message,
        &tree,
        &parents,
    )
    .expect("提交");
}

fn cnb_release_html(tag: &str, release: Value) -> String {
    let next = serde_json::json!({
        "props": { "pageProps": {
            "tagName": tag,
            "releasesDetailData": { "release": release }
        }}
    });
    format!(
        "<!DOCTYPE html><html><body><script id=\"__NEXT_DATA__\" type=\"application/json\">{next}</script></body></html>"
    )
}

/// 本地 CNB 发布页 stub：`/releases/latest` 307 到详情页，详情页内嵌 `__NEXT_DATA__` JSON。
async fn cnb_release_stub(tag: &str, release: Value) -> String {
    use axum::extract::State;
    use axum::response::IntoResponse;
    use axum::routing::get;

    async fn latest(State((tag, _)): State<(String, Value)>) -> axum::response::Response {
        (
            StatusCode::TEMPORARY_REDIRECT,
            [(
                axum::http::header::LOCATION,
                format!("/gkzhou/riman/-/releases/tag/{tag}"),
            )],
        )
            .into_response()
    }

    async fn page(State((tag, release)): State<(String, Value)>) -> axum::response::Html<String> {
        axum::response::Html(cnb_release_html(&tag, release))
    }

    let app = Router::new()
        .route("/gkzhou/riman/-/releases/latest", get(latest))
        .route("/gkzhou/riman/-/releases/tag/{tag}", get(page))
        .with_state((tag.to_string(), release));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 stub 端口");
    let addr = listener.local_addr().expect("stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("stub 服务");
    });
    format!("http://{addr}")
}

/// 所有路径都 404 的 stub（模拟仓库无发布或不可公开访问）。
async fn cnb_not_found_stub() -> String {
    let app = Router::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 stub 端口");
    let addr = listener.local_addr().expect("stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("stub 服务");
    });
    format!("http://{addr}")
}

const APP_UPDATE_FIXTURE_PAYLOAD: &[u8] = b"riman-app-update-fixture-payload";
const APP_UPDATE_FIXTURE_SHA256: &str =
    "a4b745346cf366ee82cdc31fa9985dc6e3a68cc0f48f863649bf9fd740e2473c";

fn app_update_fixture_asset_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "riman-windows-x86_64-setup.exe"
    } else {
        "riman-linux-x86_64.AppImage"
    }
}

#[derive(Clone)]
struct AppUpdateStubState {
    html: String,
    payload: axum::body::Bytes,
    delay: Duration,
    requests: Arc<std::sync::atomic::AtomicUsize>,
}

struct AppUpdateStub {
    base: String,
    requests: Arc<std::sync::atomic::AtomicUsize>,
}

/// 本地 CNB 发布页 stub：`/releases/latest` 307 到详情页，
/// `/releases/download/v99.0.0/<asset>` 返回安装包字节。
async fn app_update_stub(
    asset_name: &str,
    digest: Option<&str>,
    size_override: Option<u64>,
    delay: Duration,
) -> AppUpdateStub {
    use axum::extract::State;
    use axum::response::IntoResponse;
    use axum::routing::get;

    async fn latest_handler() -> axum::response::Response {
        (
            StatusCode::TEMPORARY_REDIRECT,
            [(
                axum::http::header::LOCATION,
                "/gkzhou/riman/-/releases/tag/v99.0.0",
            )],
        )
            .into_response()
    }

    async fn page_handler(State(stub): State<AppUpdateStubState>) -> axum::response::Html<String> {
        axum::response::Html(stub.html)
    }

    async fn download_handler(State(stub): State<AppUpdateStubState>) -> axum::response::Response {
        stub.requests
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if !stub.delay.is_zero() {
            tokio::time::sleep(stub.delay).await;
        }
        (StatusCode::OK, stub.payload).into_response()
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 stub 端口");
    let addr = listener.local_addr().expect("stub 地址");
    let base = format!("http://{addr}");
    let size = size_override.unwrap_or(APP_UPDATE_FIXTURE_PAYLOAD.len() as u64);
    let (hash_algo, hash_value) = match digest {
        Some(digest) => ("sha256", digest.strip_prefix("sha256:").unwrap_or(digest)),
        None => ("", ""),
    };
    let release = serde_json::json!({
        "tagRef": "refs/tags/v99.0.0",
        "title": "riman v99",
        "body": "fixture",
        "publishedAt": "2026-12-17T00:00:00Z",
        "isPrerelease": false,
        "isDraft": false,
        "isLatest": true,
        "assets": [{
            "name": asset_name,
            "path": format!("/gkzhou/riman/-/releases/download/v99.0.0/{asset_name}"),
            "sizeInByte": size,
            "hashAlgo": hash_algo,
            "hashValue": hash_value,
        }],
    });
    let html = cnb_release_html("v99.0.0", release);
    let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let state = AppUpdateStubState {
        html,
        payload: axum::body::Bytes::from_static(APP_UPDATE_FIXTURE_PAYLOAD),
        delay,
        requests: requests.clone(),
    };
    let app = Router::new()
        .route("/gkzhou/riman/-/releases/latest", get(latest_handler))
        .route("/gkzhou/riman/-/releases/tag/v99.0.0", get(page_handler))
        .route(
            "/gkzhou/riman/-/releases/download/v99.0.0/{name}",
            get(download_handler),
        )
        .with_state(state);
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("stub 服务");
    });
    AppUpdateStub { base, requests }
}

async fn wait_app_update_task(app: &Router, task_id: &str) -> Value {
    for _ in 0..400 {
        tokio::time::sleep(Duration::from_millis(25)).await;
        let (status, body) = call(app.clone(), get_with_token("/api/tasks")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let Some(items) = body["items"].as_array() else {
            continue;
        };
        let Some(task) = items
            .iter()
            .find(|item| item["id"].as_str() == Some(task_id))
        else {
            continue;
        };
        let state = task["status"].as_str().unwrap_or_default();
        if matches!(state, "succeeded" | "failed" | "cancelled") {
            return task.clone();
        }
    }
    panic!("app-update 任务 {task_id} 未在超时内进入终态");
}

#[tokio::test]
async fn github_status_reports_token_source_without_leaking_secret() {
    let root = unique_root("github-status");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    let app = router(state.clone());

    let secret = "ghp_secret_1234567890abcdef";
    write_github_settings(&root, Some(secret), false, None);
    let (status, body) = call(app.clone(), get_with_token("/api/github/status")).await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["token_configured"], true);
    assert_eq!(body["token_source"], "settings");
    assert_eq!(body["token_masked"], "****cdef");
    assert_eq!(body["update_check_enabled"], false);
    assert!(!body.to_string().contains(secret), "不能回显 token：{body}");

    write_github_settings(&root, None, true, None);
    let env_secret = "env_secret_0000111122223333";
    state.set_github_env_token(Some(env_secret.to_string()));
    let (status, body) = call(app.clone(), get_with_token("/api/github/status")).await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["token_configured"], true);
    assert_eq!(body["token_source"], "environment");
    assert_eq!(body["token_masked"], "****3333");
    assert_eq!(body["update_check_enabled"], true);
    assert!(
        !body.to_string().contains(env_secret),
        "不能回显 token：{body}"
    );

    state.set_github_env_token(None);
    let (status, body) = call(app.clone(), get_with_token("/api/github/status")).await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["token_configured"], false);
    assert_eq!(body["token_source"], "none");
    assert!(body["token_masked"].is_null());

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn github_update_check_reports_newer_release_and_respects_toggle() {
    let root = unique_root("github-update");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    state.set_cnb_base(
        cnb_release_stub(
            "v99.0.0",
            serde_json::json!({
                "tagRef": "refs/tags/v99.0.0",
                "title": "riman v99",
                "body": "line1\nline2",
                "isPrerelease": false,
                "isDraft": false,
                "isLatest": true,
                "publishedAt": "2026-12-16T00:00:00Z",
                "assets": []
            }),
        )
        .await,
    );
    write_github_settings(&root, None, true, None);
    let app = router(state);

    let (status, body) = call(app.clone(), post_with_token("/api/github/update/check")).await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["available"], true);
    assert_eq!(body["current_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(body["latest_version"], "v99.0.0");
    assert_eq!(body["name"], "riman v99");
    assert_eq!(body["published_at"], "2026-12-16T00:00:00Z");
    assert_eq!(body["notes"], "line1\nline2");

    write_github_settings(&root, None, false, None);
    let (status, body) = call(app.clone(), post_with_token("/api/github/update/check")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{body}");
    assert_eq!(body["code"], "invalid_request");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("github_update_check_enabled"),
        "实际：{body}"
    );

    let no_release = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    no_release.set_github_env_token(None);
    no_release.set_cnb_base(cnb_not_found_stub().await);
    write_github_settings(&root, None, true, None);
    let app = router(no_release);
    let (status, body) = call(app, post_with_token("/api/github/update/check")).await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["available"], false);
    assert!(body["latest_version"].is_null());

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn github_update_download_prepares_and_verifies_installer() {
    let root = unique_root("app-update-ok");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    let asset_name = app_update_fixture_asset_name();
    let digest = format!("sha256:{APP_UPDATE_FIXTURE_SHA256}");
    let stub = app_update_stub(asset_name, Some(&digest), None, Duration::ZERO).await;
    state.set_cnb_base(stub.base.clone());
    write_github_settings(&root, None, true, None);
    let app = router(state.clone());

    let (status, body) = call(app.clone(), post_with_token("/api/github/update/download")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{body}");
    let task_id = body["task_id"].as_str().expect("task_id").to_string();
    let task = wait_app_update_task(&app, &task_id).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["kind"], "app-update");
    assert_eq!(task["progress"], 100);
    assert_eq!(task["detail"]["asset_name"], asset_name);
    assert_eq!(task["detail"]["sha256"], APP_UPDATE_FIXTURE_SHA256);
    let expected_installer = if cfg!(target_os = "windows") {
        "windows-exe"
    } else {
        "appimage"
    };
    assert_eq!(task["detail"]["installer"], expected_installer);
    assert_eq!(
        stub.requests.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "成功下载应只请求一次资产"
    );
    let root_text = root.display().to_string();
    assert!(
        !task.to_string().contains(&root_text),
        "任务响应不能泄露数据目录路径：{task}"
    );
    assert!(
        !task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("cache"),
        "任务消息只应包含资产名：{task}"
    );

    let prepared = state.prepared_update().expect("应保留 prepared 状态");
    assert_eq!(prepared.asset_name, asset_name);
    assert_eq!(prepared.sha256, APP_UPDATE_FIXTURE_SHA256);
    assert_eq!(
        prepared.path,
        root.join("cache").join("updates").join(asset_name)
    );
    assert_eq!(
        std::fs::read(&prepared.path).expect("读已下载安装包"),
        APP_UPDATE_FIXTURE_PAYLOAD
    );
    assert!(
        !root
            .join("cache")
            .join("updates")
            .join(format!("{asset_name}.part"))
            .exists(),
        "校验成功后不应残留 .part"
    );

    let taken = state.take_prepared_update().expect("壳应能取走 prepared");
    assert_eq!(taken.path, prepared.path);
    assert!(state.prepared_update().is_none(), "取走后应为空");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn github_update_download_rejects_bad_assets_without_installing() {
    let root = unique_root("app-update-reject");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    write_github_settings(&root, None, true, None);
    let app = router(state.clone());
    let asset_name = app_update_fixture_asset_name();

    // 缺 digest：任务失败且不请求资产下载。
    let missing = app_update_stub(asset_name, None, None, Duration::ZERO).await;
    state.set_cnb_base(missing.base.clone());
    let (status, body) = call(app.clone(), post_with_token("/api/github/update/download")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_app_update_task(&app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "{task}");
    assert_eq!(task["detail"]["code"], "update.missing_digest");
    assert_eq!(
        missing.requests.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "缺摘要不应发起下载"
    );
    assert!(state.prepared_update().is_none());

    // 摘要不匹配：任务失败，缓存不留 .part / 最终文件。
    let mismatch = app_update_stub(
        asset_name,
        Some("sha256:0000000000000000000000000000000000000000000000000000000000000000"),
        None,
        Duration::ZERO,
    )
    .await;
    state.set_cnb_base(mismatch.base.clone());
    let (status, body) = call(app.clone(), post_with_token("/api/github/update/download")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_app_update_task(&app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "{task}");
    assert_eq!(task["detail"]["code"], "update.checksum_mismatch");
    assert_eq!(
        mismatch.requests.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    assert!(
        std::fs::read_dir(root.join("cache").join("updates"))
            .expect("读缓存目录")
            .next()
            .is_none(),
        "校验失败后缓存目录应为空"
    );
    assert!(state.prepared_update().is_none());

    // 不支持的安装包类型（zip）：不请求下载。
    let zip_name = if cfg!(target_os = "windows") {
        "riman-windows-x86_64-portable.zip"
    } else {
        "riman-linux-x86_64-portable.zip"
    };
    let digest = format!("sha256:{APP_UPDATE_FIXTURE_SHA256}");
    let unsupported = app_update_stub(zip_name, Some(&digest), None, Duration::ZERO).await;
    state.set_cnb_base(unsupported.base.clone());
    let (status, body) = call(app.clone(), post_with_token("/api/github/update/download")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_app_update_task(&app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "{task}");
    assert_eq!(task["detail"]["code"], "update.unsupported_installer");
    assert_eq!(
        unsupported
            .requests
            .load(std::sync::atomic::Ordering::SeqCst),
        0,
        "不支持的安装包不应下载"
    );

    // 资产声明超过 100 MiB：不请求下载。
    let too_large = app_update_stub(
        asset_name,
        Some(&digest),
        Some(100 * 1024 * 1024 + 1),
        Duration::ZERO,
    )
    .await;
    state.set_cnb_base(too_large.base.clone());
    let (status, body) = call(app.clone(), post_with_token("/api/github/update/download")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_app_update_task(&app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "{task}");
    assert_eq!(task["detail"]["code"], "update.too_large");
    assert_eq!(
        too_large.requests.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert!(state.prepared_update().is_none());

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn github_update_download_respects_toggle_and_single_flight() {
    let root = unique_root("app-update-gate");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    let asset_name = app_update_fixture_asset_name();
    let digest = format!("sha256:{APP_UPDATE_FIXTURE_SHA256}");
    let stub = app_update_stub(asset_name, Some(&digest), None, Duration::ZERO).await;
    state.set_cnb_base(stub.base.clone());
    let app = router(state.clone());

    write_github_settings(&root, None, false, None);
    let (status, body) = call(app.clone(), post_with_token("/api/github/update/download")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{body}");
    assert_eq!(body["code"], "invalid_request");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("github_update_check_enabled"),
        "实际：{body}"
    );

    write_github_settings(&root, None, true, None);
    let holding = state.create_task("app-update");
    let (status, body) = call(app.clone(), post_with_token("/api/github/update/download")).await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{body}");
    assert_eq!(body["code"], "conflict");
    state.cancel_task(&holding.id);

    let (status, body) = call(app.clone(), post_with_token("/api/github/update/download")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{body}");
    let task_id = body["task_id"].as_str().expect("task_id");
    let task = wait_app_update_task(&app, task_id).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    let taken = state.take_prepared_update().expect("prepared");
    let _ = std::fs::remove_file(&taken.path);

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn github_update_download_cancellation_cleans_cache() {
    let root = unique_root("app-update-cancel");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    let asset_name = app_update_fixture_asset_name();
    let digest = format!("sha256:{APP_UPDATE_FIXTURE_SHA256}");
    let stub = app_update_stub(asset_name, Some(&digest), None, Duration::from_secs(5)).await;
    state.set_cnb_base(stub.base.clone());
    write_github_settings(&root, None, true, None);
    let app = router(state.clone());

    let (status, body) = call(app.clone(), post_with_token("/api/github/update/download")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task_id = body["task_id"].as_str().expect("task_id").to_string();

    let mut saw_download_stage = false;
    for _ in 0..200 {
        tokio::time::sleep(Duration::from_millis(25)).await;
        let (status, body) = call(app.clone(), get_with_token("/api/tasks")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let Some(task) = body["items"].as_array().and_then(|items| {
            items
                .iter()
                .find(|item| item["id"].as_str() == Some(&task_id))
        }) else {
            continue;
        };
        let message = task["message"].as_str().unwrap_or_default();
        if message.starts_with("正在下载") {
            assert!(
                message.contains(asset_name),
                "消息只应包含资产名：{message}"
            );
            assert!(
                !message.contains(&root.display().to_string()),
                "下载消息不能泄露本机路径：{message}"
            );
            saw_download_stage = true;
            break;
        }
    }
    assert!(saw_download_stage, "任务应进入下载阶段");

    let (status, body) = call(
        app.clone(),
        post_with_token(&format!("/api/tasks/{task_id}/cancel")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "cancelled", "{body}");

    let task = wait_app_update_task(&app, &task_id).await;
    assert_eq!(task["status"], "cancelled", "{task}");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(state.prepared_update().is_none(), "取消不能留下 prepared");
    let update_dir = root.join("cache").join("updates");
    if update_dir.exists() {
        let leftovers: Vec<_> = std::fs::read_dir(&update_dir)
            .expect("读缓存目录")
            .filter_map(Result::ok)
            .collect();
        assert!(leftovers.is_empty(), "取消后缓存目录不能有残留文件");
    }

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn git_install_rejects_invalid_url_and_missing_local_folder() {
    let root = unique_root("git-reject");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    write_github_settings(&root, None, true, None);
    let app = router(state);

    for (body, reason) in [
        (r#"{"url":"not-a-url"}"#, "无效的 Git 仓库地址"),
        (
            r#"{"url":"https://github.com/owner"}"#,
            "无效的 Git 仓库地址",
        ),
        (
            r#"{"url":"https://user:pass@github.com/owner/repo.git"}"#,
            "无效的 Git 仓库地址",
        ),
        (r#"{"url":"https://github.com/Owner/Repo"}"#, "local_folder"),
    ] {
        let (status, response) =
            call(app.clone(), post_json_with_token("/api/git/install", body)).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "body={body} 实际：{response}"
        );
        assert_eq!(response["code"], "invalid_request");
        let message = response["message"].as_str().unwrap_or_default();
        assert!(message.contains(reason), "实际：{message}");
        assert!(!message.contains("pass"), "错误里不能回显凭据：{message}");
    }

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn git_install_clones_local_repo_and_refreshes_mod_list() {
    let root = unique_root("git-install");
    let local = root.join("game").join("Mods");
    std::fs::create_dir_all(&local).expect("建本地模组目录");
    write_github_settings(&root, None, true, Some(&local));
    let source = root.join("source-mod");
    create_git_repo(&source, "Test.GitMod", "Git Mod", true);

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    let mut events = state.subscribe();
    let app = router(state);

    let body = serde_json::json!({"url": file_url(&source)}).to_string();
    let (status, response) =
        call(app.clone(), post_json_with_token("/api/git/install", &body)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["kind"], "git-install", "实际：{task}");
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["progress"], 100, "实际：{task}");
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("已安装模组"),
        "实际：{task}"
    );

    let installed_about = local.join("source-mod").join("About").join("About.xml");
    let about = std::fs::read_to_string(&installed_about).expect("应安装 About.xml");
    assert!(about.contains("Test.GitMod"));

    let (status, mods) = call(app.clone(), get_with_token("/api/mods")).await;
    assert_eq!(status, StatusCode::OK, "实际：{mods}");
    assert!(
        mods.to_string().contains("Test.GitMod"),
        "安装后列表应刷新：{mods}"
    );

    let mut saw_mods_changed = false;
    while let Ok(event) = events.try_recv() {
        if let ServerEvent::ModsChanged { lists } = event
            && lists.iter().any(|list| list == "inactive")
        {
            saw_mods_changed = true;
        }
    }
    assert!(saw_mods_changed, "安装完成后应推送 mods_changed");

    let (status, response) =
        call(app.clone(), post_json_with_token("/api/git/install", &body)).await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{response}");
    assert_eq!(response["code"], "conflict");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn git_install_failure_marks_task_failed_and_leaves_no_target() {
    let root = unique_root("git-install-fail");
    let local = root.join("game").join("Mods");
    std::fs::create_dir_all(&local).expect("建本地模组目录");
    write_github_settings(&root, None, true, Some(&local));
    let source = root.join("no-about");
    create_git_repo(&source, "No.About", "No About", false);

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    let app = router(state);
    let body = serde_json::json!({"url": file_url(&source)}).to_string();
    let (status, response) =
        call(app.clone(), post_json_with_token("/api/git/install", &body)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "实际：{task}");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(message.contains("安装失败"), "实际：{message}");
    assert!(message.contains("About/About.xml"), "实际：{message}");
    assert!(
        !local.join("no-about").exists(),
        "失败时不应在目标处留下半成品"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn git_check_and_update_reports_changes_and_refreshes() {
    let root = unique_root("git-update");
    let local = root.join("game").join("Mods");
    std::fs::create_dir_all(&local).expect("建本地模组目录");
    write_github_settings(&root, None, true, Some(&local));
    let source = root.join("source-mod");
    create_git_repo(&source, "Test.GitMod", "Git Mod", true);

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    let mut events = state.subscribe();
    let app = router(state.clone());

    let body = serde_json::json!({"url": file_url(&source)}).to_string();
    let (status, response) =
        call(app.clone(), post_json_with_token("/api/git/install", &body)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");

    let (status, mods) = call(app.clone(), get_with_token("/api/mods")).await;
    assert_eq!(status, StatusCode::OK, "实际：{mods}");
    let id = mods["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["package_id"] == "Test.GitMod")
        .and_then(|item| item["id"].as_str())
        .expect("Git 模组应在列表里")
        .to_string();
    let installed_readme = local.join("source-mod").join("README.md");

    // 首次检查：已是最新。
    let (status, response) =
        call(app.clone(), post_json_with_token("/api/git/check", r#"{}"#)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["kind"], "git-check", "实际：{task}");
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["items"][0]["id"], id);
    assert_eq!(task["detail"]["items"][0]["status"], "up_to_date");

    // 上游有新提交：检查报告可更新且不改本地内容。
    std::fs::write(source.join("README.md"), b"upstream-v2").expect("改上游文件");
    commit_git_repo(&source, "upstream v2");
    let (status, response) =
        call(app.clone(), post_json_with_token("/api/git/check", r#"{}"#)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["items"][0]["status"], "update_available");
    assert_eq!(task["detail"]["items"][0]["behind"], 1);
    assert_eq!(
        std::fs::read_to_string(&installed_readme).expect("读本地 README"),
        "fixture",
        "检查不得改工作区"
    );

    // 更新：fast-forward 并刷新模组列表。
    while events.try_recv().is_ok() {}
    let update_body = serde_json::json!({"ids": [id]}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/git/update", &update_body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["kind"], "git-update", "实际：{task}");
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["updated"], 1, "实际：{task}");
    assert_eq!(task["detail"]["failed"], 0, "实际：{task}");
    let item = &task["detail"]["items"][0];
    assert_eq!(item["outcome"], "updated");
    assert_eq!(item["from"].as_str().expect("from").len(), 7);
    assert_eq!(item["to"].as_str().expect("to").len(), 7);
    assert_eq!(
        std::fs::read_to_string(&installed_readme).expect("读本地 README"),
        "upstream-v2"
    );
    assert!(
        !task.to_string().contains(&root.display().to_string()),
        "任务 detail 不能泄露绝对路径：{task}"
    );
    let mut saw_mods_changed = false;
    while let Ok(event) = events.try_recv() {
        if let ServerEvent::ModsChanged { .. } = event {
            saw_mods_changed = true;
        }
    }
    assert!(saw_mods_changed, "更新完成后应推送 mods_changed");

    // 脏工作区：更新拒绝且保留本地内容。
    std::fs::write(&installed_readme, b"local-dirty").expect("本地改动");
    std::fs::write(source.join("README.md"), b"upstream-v3").expect("改上游文件");
    commit_git_repo(&source, "upstream v3");
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/git/update", &update_body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "实际：{task}");
    assert_eq!(task["detail"]["failed"], 1, "实际：{task}");
    assert_eq!(task["detail"]["items"][0]["outcome"], "dirty");
    assert_eq!(
        std::fs::read_to_string(&installed_readme).expect("读本地 README"),
        "local-dirty",
        "拒绝后本地内容必须保留"
    );

    // 任一 Git 任务未终态时互斥。
    let blocker = state.create_task("git-install");
    let (status, response) =
        call(app.clone(), post_json_with_token("/api/git/check", r#"{}"#)).await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{response}");
    assert_eq!(response["code"], "conflict");
    state.cancel_task(&blocker.id);

    // 检查为只读操作，不改工作区；重新检查仍报告可更新（脏工作区不影响判定）。
    let (status, response) =
        call(app.clone(), post_json_with_token("/api/git/check", r#"{}"#)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["detail"]["items"][0]["status"], "update_available");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn git_check_and_update_validate_and_respect_read_only() {
    let root = unique_root("git-update-validate");
    write_github_settings(&root, None, true, None);
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    let app = router(state.clone());

    let (status, response) =
        call(app.clone(), post_json_with_token("/api/git/check", r#"{}"#)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{response}");
    assert!(
        response["message"]
            .as_str()
            .unwrap_or_default()
            .contains("没有 Git 模组"),
        "实际：{response}"
    );
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/git/update", r#"{"ids":[]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{response}");
    assert_eq!(response["code"], "invalid_request");

    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/git/update", r#"{"ids":["missing"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{response}");
    assert!(
        response["message"]
            .as_str()
            .unwrap_or_default()
            .contains("不存在"),
        "实际：{response}"
    );

    let plain = listed("C:/mods/Plain", "Plain.Mod", "Plain", true);
    let plain_id = plain.path_hash.clone();
    state.set_mods(vec![plain]);
    let body = serde_json::json!({"ids": [plain_id]}).to_string();
    let (status, response) =
        call(app.clone(), post_json_with_token("/api/git/update", &body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{response}");
    assert!(
        response["message"]
            .as_str()
            .unwrap_or_default()
            .contains("仅支持 Git 模组"),
        "实际：{response}"
    );

    let readonly_root = unique_root("git-update-readonly");
    std::fs::write(
        readonly_root.join("settings.json"),
        r#"{"schema_version": 99}"#,
    )
    .expect("未来版本设置");
    let readonly = AppState::with_token(Paths::from_root(readonly_root.clone()), Token::new(TOKEN));
    readonly.set_github_env_token(None);
    let readonly_app = router(readonly);
    let (status, response) = call(
        readonly_app.clone(),
        post_json_with_token("/api/git/check", r#"{}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{response}");
    assert_eq!(response["code"], "conflict");
    let (status, response) = call(
        readonly_app,
        post_json_with_token("/api/git/update", r#"{"ids":["x"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{response}");
    assert_eq!(response["code"], "conflict");

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&readonly_root).ok();
}

fn zip_test_bytes(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, content) in entries {
            writer.start_file(*name, options).expect("start_file");
            use std::io::Write as _;
            writer.write_all(content.as_bytes()).expect("写 zip 条目");
        }
        writer.finish().expect("完成 zip");
    }
    cursor.into_inner()
}

fn post_zip_upload(name: &str, conflict: Option<&str>, bytes: Vec<u8>) -> Request<Body> {
    let mut uri = format!("/api/mods/install-zip/upload?name={name}");
    if let Some(conflict) = conflict {
        uri.push_str(&format!("&conflict={conflict}"));
    }
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("x-riman-token", TOKEN)
        .header("content-type", "application/zip")
        .body(Body::from(bytes))
        .expect("构造上传请求")
}

async fn zip_download_stub(path: &'static str, bytes: Vec<u8>) -> String {
    use axum::extract::State as AxumState;
    use axum::response::IntoResponse;
    use axum::routing::get;

    async fn handler(AxumState(bytes): AxumState<Vec<u8>>) -> impl IntoResponse {
        (
            [(axum::http::header::CONTENT_TYPE, "application/zip")],
            bytes,
        )
    }

    let app = Router::new().route(path, get(handler)).with_state(bytes);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 zip stub 端口");
    let addr = listener.local_addr().expect("zip stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("zip stub 服务");
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn zip_install_upload_conflict_policies_and_backup() {
    let root = unique_root("zip-upload");
    let local = root.join("game").join("Mods");
    std::fs::create_dir_all(&local).expect("建本地模组目录");
    write_github_settings(&root, None, true, Some(&local));
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    let mut events = state.subscribe();
    let app = router(state.clone());

    let zip_v1 = zip_test_bytes(&[("About/About.xml", "<ModMetaData/>"), ("Defs/a.xml", "v1")]);
    let (status, response) = call(
        app.clone(),
        post_zip_upload("BareZip.zip", None, zip_v1.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["kind"], "zip-install", "实际：{task}");
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["installed"], serde_json::json!(["BareZip"]));
    assert_eq!(task["detail"]["skipped_files"], 0);
    assert_eq!(task["detail"]["overwritten_files"], 0);
    assert!(local.join("BareZip/About/About.xml").is_file());
    assert!(!task.to_string().contains(&root.display().to_string()));
    let mut saw_mods_changed = false;
    while let Ok(event) = events.try_recv() {
        if let ServerEvent::ModsChanged { .. } = event {
            saw_mods_changed = true;
        }
    }
    assert!(saw_mods_changed, "安装后应推送 mods_changed");

    // 默认 abort：已有非空目标时不写盘，任务失败并给出结构化冲突 detail。
    let zip_v2 = zip_test_bytes(&[
        ("About/About.xml", "<ModMetaData/>"),
        ("Defs/a.xml", "v2"),
        ("Defs/new.xml", "new"),
    ]);
    let (status, response) = call(
        app.clone(),
        post_zip_upload("BareZip.zip", None, zip_v2.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "实际：{task}");
    assert_eq!(task["detail"]["code"], "zip_conflict");
    assert_eq!(task["detail"]["conflicts"], serde_json::json!(["BareZip"]));
    assert_eq!(task["detail"]["conflict_count"], 1);
    assert_eq!(
        std::fs::read_to_string(local.join("BareZip/Defs/a.xml")).expect("旧内容"),
        "v1"
    );
    assert!(!local.join("BareZip/Defs/new.xml").exists());

    // skip：只写归档中不存在的新文件。
    let (status, response) = call(
        app.clone(),
        post_zip_upload("BareZip.zip", Some("skip"), zip_v2.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["skipped_files"], 2);
    assert_eq!(
        std::fs::read_to_string(local.join("BareZip/Defs/a.xml")).expect("旧内容保留"),
        "v1"
    );
    assert!(local.join("BareZip/Defs/new.xml").is_file());

    // overwrite：备份受影响目标后覆盖同名文件，保留归档外旧文件。
    std::fs::write(local.join("BareZip/keep.txt"), "keep").expect("写归档外文件");
    let (status, response) = call(
        app.clone(),
        post_zip_upload("BareZip.zip", Some("overwrite"), zip_v2),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["overwritten_files"], 3);
    assert_eq!(
        std::fs::read_to_string(local.join("BareZip/Defs/a.xml")).expect("覆盖后"),
        "v2"
    );
    assert_eq!(
        std::fs::read_to_string(local.join("BareZip/keep.txt")).expect("保留"),
        "keep"
    );
    let backup_name = task["detail"]["backup_name"].as_str().expect("backup_name");
    assert!(root.join("backups/mods").join(backup_name).is_dir());

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn zip_install_url_and_validation_and_read_only() {
    let root = unique_root("zip-url");
    let local = root.join("game").join("Mods");
    std::fs::create_dir_all(&local).expect("建本地模组目录");
    write_github_settings(&root, None, true, Some(&local));
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    let app = router(state.clone());

    let bytes = zip_test_bytes(&[
        ("CoolMod/About/About.xml", "<ModMetaData/>"),
        ("CoolMod/Defs/a.xml", "a"),
    ]);
    let base = zip_download_stub("/files/CoolMod.zip", bytes.clone()).await;
    let body = serde_json::json!({"url": format!("{base}/files/CoolMod.zip")}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/mods/install-zip", &body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["installed"], serde_json::json!(["CoolMod"]));
    assert!(local.join("CoolMod/About/About.xml").is_file());

    // 非法 URL / 文件名 / 冲突策略 / 非 ZIP 魔数 400。
    for body in [
        r#"{"url":"ftp://example.com/a.zip"}"#,
        r#"{"url":"https://example.com/a.zip","conflict":"bad"}"#,
        r#"{"url":"https://example.com/a.zip","extra":1}"#,
        r#"{"url":"https://example.com/"}"#,
    ] {
        let (status, response) = call(
            app.clone(),
            post_json_with_token("/api/mods/install-zip", body),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "body={body} 实际：{response}"
        );
        assert_eq!(response["code"], "invalid_request");
    }
    let (status, response) = call(
        app.clone(),
        post_zip_upload("..%2Fevil.zip", None, bytes.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{response}");
    let (status, response) = call(
        app.clone(),
        post_zip_upload("Bad.zip", None, b"not-zip".to_vec()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{response}");

    // 同一时间只允许一个 zip-install 任务。
    let blocker = state.create_task("zip-install");
    let (status, response) = call(app.clone(), post_zip_upload("Another.zip", None, bytes)).await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{response}");
    assert_eq!(response["code"], "conflict");
    state.cancel_task(&blocker.id);

    // 只读设置 409。
    let readonly_root = unique_root("zip-readonly");
    std::fs::write(
        readonly_root.join("settings.json"),
        r#"{"schema_version": 99}"#,
    )
    .expect("未来版本设置");
    let readonly = AppState::with_token(Paths::from_root(readonly_root.clone()), Token::new(TOKEN));
    readonly.set_github_env_token(None);
    let readonly_app = router(readonly);
    let (status, response) = call(
        readonly_app,
        post_zip_upload(
            "ReadOnly.zip",
            None,
            zip_test_bytes(&[("About/About.xml", "x")]),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{response}");
    assert_eq!(response["code"], "conflict");

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&readonly_root).ok();
}

// ---------------------------------------------------------------------------
// TODDS 纹理优化 / 清理（ADR 0001 P3）
// ---------------------------------------------------------------------------

fn write_todds_settings(root: &std::path::Path, patch: Value) {
    let mut document = serde_json::json!({
        "schema_version": 1,
        "current_instance": "Default",
        "todds_preset": "optimized",
        "todds_custom_command": "",
        "todds_active_mods_target": true,
        "todds_dry_run": false,
        "todds_overwrite": true,
        "instances": {
            "Default": { "name": "Default" }
        }
    });
    if let Some(overrides) = patch.as_object() {
        for (key, value) in overrides {
            document[key] = value.clone();
        }
    }
    std::fs::write(root.join("settings.json"), document.to_string()).expect("写 TODDS 设置");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FakeTodds {
    Ok,
    Fail,
    Slow,
    /// 模拟 `todds -f ... <路径列表>`：为列表里的每个暂存 PNG 生成同名 `.dds`。
    Convert,
}

/// 跨平台假 TODDS：把收到的参数与路径列表内容写到脚本所在目录，便于断言参数口径。
fn write_fake_todds(root: &std::path::Path, behavior: FakeTodds) -> PathBuf {
    #[cfg(windows)]
    {
        let name = match behavior {
            FakeTodds::Ok => "fake-todds-ok.cmd",
            FakeTodds::Fail => "fake-todds-fail.cmd",
            FakeTodds::Slow => "fake-todds-slow.cmd",
            FakeTodds::Convert => "fake-todds-convert.cmd",
        };
        let path = root.join(name);
        let tail = match behavior {
            FakeTodds::Ok => "echo Processed %LAST%\r\nexit /b 0\r\n",
            FakeTodds::Fail => "echo todds failed 1>&2\r\nexit /b 7\r\n",
            FakeTodds::Slow => "ping -n 3 127.0.0.1 >nul\r\nexit /b 0\r\n",
            FakeTodds::Convert => {
                "if defined LAST if exist \"%LAST%\" (\r\n  for /f \"usebackq delims=\" %%L in (\"%LAST%\") do echo(fake-dds>\"%%~dpLtexture.dds\"\r\n)\r\nexit /b 0\r\n"
            }
        };
        let script = format!(
            "@echo off\r\n\
             setlocal EnableExtensions\r\n\
             set \"ARGS=%~dp0todds-args.txt\"\r\n\
             set \"SEEN=%~dp0todds-paths-seen.txt\"\r\n\
             type nul > \"%ARGS%\"\r\n\
             set \"LAST=\"\r\n\
             :loop\r\n\
             if \"%~1\"==\"\" goto done\r\n\
             echo(%~1>>\"%ARGS%\"\r\n\
             set \"LAST=%~1\"\r\n\
             shift\r\n\
             goto loop\r\n\
             :done\r\n\
             if defined LAST if exist \"%LAST%\" type \"%LAST%\" > \"%SEEN%\"\r\n\
             {tail}"
        );
        std::fs::write(&path, script).expect("写假 TODDS 脚本");
        path
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let name = match behavior {
            FakeTodds::Ok => "fake-todds-ok.sh",
            FakeTodds::Fail => "fake-todds-fail.sh",
            FakeTodds::Slow => "fake-todds-slow.sh",
            FakeTodds::Convert => "fake-todds-convert.sh",
        };
        let path = root.join(name);
        let tail = match behavior {
            FakeTodds::Ok => "echo \"Processed $last\"\nexit 0\n",
            FakeTodds::Fail => "echo \"todds failed\" >&2\nexit 7\n",
            FakeTodds::Slow => "exec sleep 5\n",
            FakeTodds::Convert => {
                "if [ -n \"$last\" ] && [ -f \"$last\" ]; then\n  while IFS= read -r line || [ -n \"$line\" ]; do\n    [ -z \"$line\" ] && continue\n    printf 'fake-dds' > \"${line%.*}.dds\"\n  done < \"$last\"\nfi\nexit 0\n"
            }
        };
        let script = format!(
            "#!/bin/sh\n\
             dir=$(dirname \"$0\")\n\
             : > \"$dir/todds-args.txt\"\n\
             last=\"\"\n\
             for arg in \"$@\"; do\n\
               printf '%s\\n' \"$arg\" >> \"$dir/todds-args.txt\"\n\
               last=\"$arg\"\n\
             done\n\
             if [ -n \"$last\" ] && [ -f \"$last\" ]; then\n\
               cp \"$last\" \"$dir/todds-paths-seen.txt\"\n\
             fi\n\
             {tail}"
        );
        std::fs::write(&path, script).expect("写假 TODDS 脚本");
        let mut permissions = std::fs::metadata(&path).expect("脚本元数据").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).expect("脚本可执行位");
        path
    }
}

fn listed_at(path: &std::path::Path, package_id: &str) -> ListedMod {
    listed(&path.display().to_string(), package_id, package_id, true)
}

#[tokio::test]
async fn todds_runs_with_active_mod_paths_and_folder_clean_mode() {
    let root = unique_root("todds-run");
    let mod_a = root.join("mods").join("ModA");
    let mod_b = root.join("mods").join("ModB");
    let missing = root.join("mods").join("Missing");
    std::fs::create_dir_all(&mod_a).expect("建模组目录");
    std::fs::create_dir_all(&mod_b).expect("建模组目录");

    write_todds_settings(&root, serde_json::json!({}));
    let fake = write_fake_todds(&root, FakeTodds::Ok);
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_todds_host_autodetect(false);
    state.set_mods(vec![
        listed_at(&mod_a, "Test.ModA"),
        listed_at(&mod_b, "Test.ModB"),
        listed_at(&missing, "Test.Missing"),
    ]);
    let app = router(state.clone());

    let (status, body) = call(app.clone(), get_with_token("/api/todds/status")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        serde_json::json!({"available": false, "managed": false, "installed_version": null})
    );

    state.set_todds(Some(fake));
    let (status, body) = call(app.clone(), get_with_token("/api/todds/status")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        serde_json::json!({"available": true, "managed": false, "installed_version": null})
    );

    let (status, response) = call(app.clone(), post_json_with_token("/api/todds/run", "{}")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["kind"], "todds", "实际：{task}");
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["progress"], 100, "实际：{task}");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(message.contains("TODDS 优化完成"), "实际：{message}");
    assert!(message.contains("2 个目录"), "实际：{message}");

    let list_path = root.join("cache").join("todds.txt");
    let list_path_text = list_path.display().to_string();
    let listed = std::fs::read_to_string(&list_path).expect("路径列表应落盘");
    let lines: Vec<&str> = listed.lines().collect();
    let expected_paths = [mod_a.display().to_string(), mod_b.display().to_string()];
    assert_eq!(
        lines,
        expected_paths
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        "只写存在的模组目录：{listed}"
    );
    let seen =
        std::fs::read_to_string(root.join("todds-paths-seen.txt")).expect("脚本应读到路径列表");
    assert_eq!(seen, listed);
    let args = std::fs::read_to_string(root.join("todds-args.txt")).expect("脚本应记录参数");
    let args: Vec<&str> = args.lines().collect();
    let mut expected_args = vec![
        "-f", "BC1", "-af", "BC7", "-o", "-vf", "-fs", "-ss", "Textures", "-t", "-p",
    ];
    expected_args.push(list_path_text.as_str());
    assert_eq!(args, expected_args);

    // 关闭 active_mods_target：改为 local_folder + workshop_folder，clean 强制 clean 预设。
    let local_dir = root.join("local_mods");
    let workshop_dir = root.join("workshop");
    std::fs::create_dir_all(&local_dir).expect("建本地目录");
    std::fs::create_dir_all(&workshop_dir).expect("建工坊目录");
    write_todds_settings(
        &root,
        serde_json::json!({
            "todds_active_mods_target": false,
            "todds_overwrite": false,
            "instances": {
                "Default": {
                    "name": "Default",
                    "local_folder": local_dir.display().to_string(),
                    "workshop_folder": workshop_dir.display().to_string()
                }
            }
        }),
    );
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/todds/run", r#"{"action":"clean"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(message.contains("TODDS 清理完成"), "实际：{message}");
    assert!(message.contains("2 个目录"), "实际：{message}");
    let listed = std::fs::read_to_string(&list_path).expect("路径列表应更新");
    let lines: Vec<&str> = listed.lines().collect();
    let expected_paths = [
        local_dir.display().to_string(),
        workshop_dir.display().to_string(),
    ];
    assert_eq!(
        lines,
        expected_paths
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
    );
    let args = std::fs::read_to_string(root.join("todds-args.txt")).expect("脚本应记录参数");
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(args.first().copied(), Some("-cl"));
    assert!(args.contains(&"-o"), "clean 预设固定 -o：{args:?}");
    assert!(!args.contains(&"-f"), "clean 预设不带优化开关：{args:?}");
    assert_eq!(args.last().copied(), Some(list_path_text.as_str()));

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn todds_run_rejects_unavailable_invalid_and_empty_preconditions() {
    let root = unique_root("todds-reject");
    write_todds_settings(&root, serde_json::json!({}));
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_todds_host_autodetect(false);
    let app = router(state.clone());

    let (status, body) = call(app.clone(), post_json_with_token("/api/todds/run", "{}")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{body}");
    assert_eq!(body["code"], "invalid_request");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("TODDS 不可用"),
        "实际：{body}"
    );

    let fake = write_fake_todds(&root, FakeTodds::Ok);
    state.set_todds(Some(fake));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/todds/run", r#"{"action":"bogus"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("未知的 TODDS 操作"),
        "实际：{body}"
    );

    let (status, body) = call(app.clone(), post_json_with_token("/api/todds/run", "{}")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("没有可处理的目录"),
        "实际：{body}"
    );

    let mod_dir = root.join("mods").join("One");
    std::fs::create_dir_all(&mod_dir).expect("建模组目录");
    state.set_mods(vec![listed_at(&mod_dir, "Test.One")]);
    write_todds_settings(
        &root,
        serde_json::json!({
            "todds_preset": "custom",
            "todds_custom_command": "-f 'BC1"
        }),
    );
    let (status, body) = call(app.clone(), post_json_with_token("/api/todds/run", "{}")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("自定义 TODDS 命令"),
        "实际：{body}"
    );

    let (_, tasks) = call(app.clone(), get_with_token("/api/tasks")).await;
    assert!(
        tasks["items"].as_array().is_some_and(Vec::is_empty),
        "前置条件失败不应起任务：{tasks}"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn todds_failure_marks_task_failed_with_exit_code_and_tail() {
    let root = unique_root("todds-fail");
    let mod_dir = root.join("mods").join("One");
    std::fs::create_dir_all(&mod_dir).expect("建模组目录");
    write_todds_settings(&root, serde_json::json!({}));
    let fake = write_fake_todds(&root, FakeTodds::Fail);
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![listed_at(&mod_dir, "Test.One")]);
    state.set_todds(Some(fake));
    let app = router(state);

    let (status, response) = call(app.clone(), post_json_with_token("/api/todds/run", "{}")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "实际：{task}");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(message.contains("TODDS 执行失败"), "实际：{message}");
    assert!(message.contains("7"), "应带退出码：{message}");
    assert!(message.contains("todds failed"), "应带输出尾部：{message}");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn todds_conflict_and_cancel_do_not_leave_task_running() {
    let root = unique_root("todds-cancel");
    let mod_dir = root.join("mods").join("One");
    std::fs::create_dir_all(&mod_dir).expect("建模组目录");
    write_todds_settings(&root, serde_json::json!({}));
    let fake = write_fake_todds(&root, FakeTodds::Slow);
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![listed_at(&mod_dir, "Test.One")]);
    state.set_todds(Some(fake));
    let app = router(state);

    let (status, response) = call(app.clone(), post_json_with_token("/api/todds/run", "{}")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task_id = response["task_id"].as_str().expect("task_id");

    let (status, body) = call(app.clone(), post_json_with_token("/api/todds/run", "{}")).await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{body}");
    assert_eq!(body["code"], "conflict");

    let (status, body) = call(
        app.clone(),
        post_with_token(&format!("/api/tasks/{task_id}/cancel")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["status"], "cancelled", "实际：{body}");

    tokio::time::sleep(Duration::from_millis(400)).await;
    let (_, tasks) = call(app.clone(), get_with_token("/api/tasks")).await;
    let task = tasks["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == task_id))
        .expect("任务应仍在列表");
    assert_eq!(task["status"], "cancelled", "迟到结果不能覆盖取消：{task}");
    assert_eq!(task["message"], "已取消");

    std::fs::remove_dir_all(&root).ok();
}

// ---------------------------------------------------------------------------
// 图片转 DDS（ADR 0023）
// ---------------------------------------------------------------------------

fn write_png_file(path: &std::path::Path, content: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("创建纹理目录");
    }
    std::fs::write(path, content.as_bytes()).expect("写 PNG fixture");
}

fn write_png_bytes(path: &std::path::Path, content: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("创建纹理目录");
    }
    std::fs::write(path, content).expect("写 PNG fixture");
}

/// 4x4 不透明纯红 RGBA PNG（rust 后端 E2E 真实输入）。
const PNG_OPAQUE_RED: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x08, 0x06, 0x00, 0x00, 0x00, 0xa9, 0xf1, 0x9e,
    0x7e, 0x00, 0x00, 0x00, 0x12, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x19, 0x33, 0x90, 0x2e, 0x00, 0x00, 0x3c, 0x40, 0x1f, 0xe1, 0x1a, 0xf3, 0xa5, 0x48, 0x00,
    0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// 4x4 半透明纯蓝 RGBA PNG（alpha = 128，触发 Auto → BC7）。
const PNG_HALF_ALPHA_BLUE: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x08, 0x06, 0x00, 0x00, 0x00, 0xa9, 0xf1, 0x9e,
    0x7e, 0x00, 0x00, 0x00, 0x11, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x60, 0x60, 0xf8, 0xdf,
    0x80, 0x8a, 0x49, 0x16, 0x00, 0x00, 0x1a, 0x59, 0x17, 0xf1, 0x28, 0x1e, 0x29, 0xc2, 0x00, 0x00,
    0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn read_task_detail_entry(value: &Value) -> (&str, &str, &str) {
    (
        value["id"].as_str().unwrap_or_default(),
        value["file"].as_str().unwrap_or_default(),
        value["reason"].as_str().unwrap_or_default(),
    )
}

#[tokio::test]
async fn texture_convert_converts_selected_mod_pngs_and_reports_detail() {
    let root = unique_root("texture-convert");
    let mod_a = root.join("mods").join("ModA");
    let mod_b = root.join("mods").join("ModB");
    write_png_file(
        &mod_a.join("Textures").join("Things").join("Wall.PNG"),
        "png-a",
    );
    write_png_file(&mod_a.join("Textures").join("icon.png"), "png-icon");
    write_png_file(&mod_a.join("About").join("Preview.png"), "preview");
    write_png_file(&mod_b.join("Textures").join("b.png"), "png-b");
    std::fs::write(mod_a.join("Textures").join("readme.txt"), b"x").expect("写非 PNG");

    write_todds_settings(&root, serde_json::json!({}));
    let fake = write_fake_todds(&root, FakeTodds::Convert);
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let item_a = listed_at(&mod_a, "Test.ModA");
    let item_b = listed_at(&mod_b, "Test.ModB");
    let id_a = item_a.path_hash.clone();
    let id_b = item_b.path_hash.clone();
    state.set_mods(vec![item_a, item_b]);
    state.set_todds(Some(fake));
    let app = router(state);

    let body = serde_json::json!({
        "ids": [id_a, id_b],
        "options": {
            "format": "auto",
            "mipmaps": false,
            "fix_size": false,
            "overwrite": "skip"
        }
    })
    .to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task_id = response["task_id"].as_str().expect("task_id").to_string();
    let task = wait_for_task(app.clone(), &task_id).await;
    assert_eq!(task["kind"], "texture_convert", "实际：{task}");
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["progress"], 100, "实际：{task}");
    assert_eq!(task["detail"]["converted"], 3, "实际：{task}");
    assert_eq!(
        task["detail"]["skipped"],
        serde_json::json!([]),
        "实际：{task}"
    );
    assert_eq!(
        task["detail"]["failed"],
        serde_json::json!([]),
        "实际：{task}"
    );
    let message = task["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("图片转 DDS 完成：3 个文件"),
        "实际：{message}"
    );
    assert!(
        !task.to_string().contains(&root.display().to_string()),
        "任务 detail / message 不能泄露绝对路径：{task}"
    );

    for path in [
        mod_a.join("Textures").join("Things").join("Wall.dds"),
        mod_a.join("Textures").join("icon.dds"),
        mod_b.join("Textures").join("b.dds"),
    ] {
        let text =
            std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("应生成 {}", path.display()));
        assert_eq!(text.trim(), "fake-dds", "输出内容异常：{path:?}");
    }
    assert!(
        !mod_a.join("About").join("Preview.dds").exists(),
        "About/Preview.png 不参与转换"
    );
    assert!(
        mod_a.join("Textures").join("readme.txt").exists(),
        "非 PNG 文件保持原样"
    );
    assert_eq!(
        std::fs::read_to_string(mod_a.join("Textures").join("icon.png")).expect("PNG 保留"),
        "png-icon",
        "源 PNG 应保留"
    );

    let args = std::fs::read_to_string(root.join("todds-args.txt")).expect("脚本应记录参数");
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(
        &args[..8],
        &["-f", "BC1", "-af", "BC7", "-o", "-vf", "-nm", "-p"],
        "实际参数：{args:?}"
    );
    assert_eq!(args.len(), 10, "实际参数：{args:?}");
    assert_eq!(args[8], "-t");
    assert!(args[9].ends_with("list.txt"), "实际参数：{args:?}");
    assert!(
        !args.contains(&"-fs"),
        "fix_size=false 不应带 -fs：{args:?}"
    );

    let seen =
        std::fs::read_to_string(root.join("todds-paths-seen.txt")).expect("脚本应读到暂存路径列表");
    let staged: Vec<&str> = seen.lines().collect();
    assert_eq!(staged.len(), 3, "只应把选中的 3 个 PNG 交给 TODDS：{seen}");
    for line in &staged {
        assert!(
            line.starts_with(
                &root
                    .join("cache")
                    .join("texture-convert")
                    .display()
                    .to_string()
            ) && line.ends_with("texture.png"),
            "应使用隔离暂存文件：{line}"
        );
        assert!(!line.contains("ModA"), "不应直接操作模组原文件：{line}");
    }
    assert!(
        !root
            .join("cache")
            .join("texture-convert")
            .join(&task_id)
            .exists(),
        "任务结束后应清理暂存目录"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn texture_convert_rust_backend_encodes_real_pngs_without_todds() {
    let root = unique_root("texture-convert-rust");
    let mod_dir = root.join("mods").join("RustMod");
    let textures = mod_dir.join("Textures");
    let opaque = textures.join("opaque.png");
    let alpha = textures.join("alpha.png");
    let broken = textures.join("broken.png");
    write_png_bytes(&opaque, PNG_OPAQUE_RED);
    write_png_bytes(&alpha, PNG_HALF_ALPHA_BLUE);
    write_png_file(&broken, "not-a-png");

    write_todds_settings(&root, serde_json::json!({}));
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_todds_host_autodetect(false);
    let item = listed_at(&mod_dir, "Test.RustMod");
    let id = item.path_hash.clone();
    state.set_mods(vec![item]);
    let app = router(state);

    let body = serde_json::json!({
        "ids": [id],
        "options": {
            "backend": "rust",
            "format": "auto",
            "mipmaps": true,
            "fix_size": true,
            "overwrite": "skip"
        }
    })
    .to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task_id = response["task_id"].as_str().expect("task_id").to_string();
    let task = wait_for_task(app.clone(), &task_id).await;
    assert_eq!(task["kind"], "texture_convert", "实际：{task}");
    assert_eq!(task["status"], "failed", "实际：{task}");
    assert_eq!(task["progress"], 100, "实际：{task}");
    assert_eq!(task["detail"]["converted"], 2, "实际：{task}");
    assert_eq!(task["detail"]["skipped"], serde_json::json!([]));
    let failed = task["detail"]["failed"].as_array().expect("failed");
    assert_eq!(failed.len(), 1, "实际：{task}");
    assert_eq!(
        read_task_detail_entry(&failed[0]),
        (id.as_str(), "Textures/broken.png", "encode_failed")
    );
    let message = task["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("图片转 DDS 失败：1 个文件未转换"),
        "实际：{message}"
    );
    assert!(
        !task.to_string().contains(&root.display().to_string()),
        "任务 detail / message 不能泄露绝对路径：{task}"
    );

    let opaque_dds = std::fs::read(textures.join("opaque.dds")).expect("不透明 PNG 应生成 DDS");
    assert_eq!(&opaque_dds[..4], b"DDS ");
    assert_eq!(&opaque_dds[84..88], b"DXT1", "Auto 不透明应输出 BC1/DXT1");
    assert_eq!(
        u32::from_le_bytes(opaque_dds[28..32].try_into().expect("mip")),
        3
    );
    let alpha_dds = std::fs::read(textures.join("alpha.dds")).expect("透明 PNG 应生成 DDS");
    assert_eq!(&alpha_dds[..4], b"DDS ");
    assert_eq!(&alpha_dds[84..88], b"DX10", "Auto 含 alpha 应输出 BC7/DX10");
    assert_eq!(
        u32::from_le_bytes(alpha_dds[128..132].try_into().expect("dxgi")),
        98,
        "DXGI_FORMAT_BC7_UNORM"
    );
    assert_eq!(
        u32::from_le_bytes(alpha_dds[28..32].try_into().expect("mip")),
        3
    );
    assert!(
        !textures.join("broken.dds").exists(),
        "坏 PNG 不应生成目标 DDS"
    );
    assert_eq!(std::fs::read(&opaque).expect("源 PNG 保留"), PNG_OPAQUE_RED);
    assert_eq!(
        std::fs::read(&alpha).expect("源 PNG 保留"),
        PNG_HALF_ALPHA_BLUE
    );
    assert!(
        !root
            .join("cache")
            .join("texture-convert")
            .join(&task_id)
            .exists(),
        "任务结束后应清理暂存目录"
    );

    // 移除坏 PNG 后再次转换（覆盖模式）：全部成功且无需 TODDS。
    std::fs::remove_file(&broken).expect("移除坏 PNG");
    let body = serde_json::json!({
        "ids": [id],
        "options": {
            "backend": "rust",
            "format": "bc1",
            "mipmaps": false,
            "fix_size": true,
            "overwrite": "overwrite"
        }
    })
    .to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["converted"], 2, "实际：{task}");
    assert_eq!(task["message"], "图片转 DDS 完成：2 个文件", "实际：{task}");
    let alpha_dds = std::fs::read(textures.join("alpha.dds")).expect("覆盖模式应重写 alpha.dds");
    assert_eq!(
        &alpha_dds[84..88],
        b"DXT1",
        "显式 BC1 应丢弃 alpha 并写 DXT1"
    );
    assert_eq!(
        u32::from_le_bytes(alpha_dds[28..32].try_into().expect("mip")),
        1,
        "关闭 mipmap 后 mip 数应为 1"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn texture_convert_skips_official_content_by_default() {
    let root = unique_root("texture-convert-official");
    let official_dir = root.join("mods").join("Official");
    write_png_file(&official_dir.join("Textures").join("core.png"), "png-core");
    let dlc_dir = root.join("mods").join("Dlc");
    write_png_file(&dlc_dir.join("Textures").join("royal.png"), "png-royal");
    let mod_dir = root.join("mods").join("Mod");
    write_png_file(&mod_dir.join("Textures").join("ok.png"), "png-ok");

    write_todds_settings(&root, serde_json::json!({}));
    let fake = write_fake_todds(&root, FakeTodds::Convert);
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));

    let mut official = listed_at(&official_dir, "Ludeon.RimWorld.Core");
    official.mod_type = ModType::Ludeon;
    // 本地副本若带 ludeon.rimworld* 包名同样按官方内容跳过。
    let dlc = listed_at(&dlc_dir, "Ludeon.RimWorld.Royalty");
    let official_id = official.path_hash.clone();
    let dlc_id = dlc.path_hash.clone();
    let item = listed_at(&mod_dir, "Test.Mod");
    let id = item.path_hash.clone();
    state.set_mods(vec![official, dlc, item]);
    state.set_todds(Some(fake));
    let app = router(state);

    let body = serde_json::json!({"ids": [official_id, dlc_id, id]}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["converted"], 1, "实际：{task}");
    assert_eq!(
        task["detail"]["failed"],
        serde_json::json!([]),
        "实际：{task}"
    );

    let skipped = task["detail"]["skipped"].as_array().expect("skipped");
    assert_eq!(skipped.len(), 2, "实际：{task}");
    for entry in skipped {
        assert_eq!(entry["file"], "", "实际：{entry}");
        assert_eq!(entry["reason"], "official_expansion", "实际：{entry}");
    }
    let skipped_ids: Vec<&str> = skipped
        .iter()
        .filter_map(|entry| entry["id"].as_str())
        .collect();
    assert_eq!(
        skipped_ids,
        vec![official_id.as_str(), dlc_id.as_str()],
        "实际：{task}"
    );
    let message = task["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("图片转 DDS 完成：1 个文件（跳过 2 个）"),
        "实际：{message}"
    );

    assert!(
        mod_dir.join("Textures").join("ok.dds").is_file(),
        "普通模组应转换"
    );
    assert!(
        !official_dir.join("Textures").join("core.dds").exists(),
        "官方本体不应转换"
    );
    assert!(
        !dlc_dir.join("Textures").join("royal.dds").exists(),
        "官方 DLC 不应转换"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn texture_convert_honours_skip_overwrite_and_rename() {
    let root = unique_root("texture-convert-policies");
    let mod_dir = root.join("mods").join("One");
    let textures = mod_dir.join("Textures");
    write_png_file(&textures.join("a.png"), "png-a");
    write_png_file(&textures.join("fresh.png"), "png-fresh");
    std::fs::write(textures.join("a.dds"), b"old-a").expect("写旧 DDS");

    write_todds_settings(&root, serde_json::json!({}));
    let fake = write_fake_todds(&root, FakeTodds::Convert);
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let item = listed_at(&mod_dir, "Test.One");
    let id = item.path_hash.clone();
    state.set_mods(vec![item]);
    state.set_todds(Some(fake));
    let app = router(state);

    let request =
        |options: Value| serde_json::json!({"ids": [id.clone()], "options": options}).to_string();
    let post = |body: String| {
        let app = app.clone();
        async move { call(app, post_json_with_token("/api/textures/convert", &body)).await }
    };

    // skip：已存在 a.dds 被跳过，fresh.png 正常转换，旧 a.dds 保持不动。
    let (status, response) = post(request(serde_json::json!({"overwrite": "skip"}))).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["converted"], 1, "实际：{task}");
    let skipped = task["detail"]["skipped"].as_array().expect("skipped");
    assert_eq!(skipped.len(), 1);
    assert_eq!(
        read_task_detail_entry(&skipped[0]),
        (id.as_str(), "Textures/a.png", "exists")
    );
    assert_eq!(
        std::fs::read(textures.join("a.dds")).expect("旧 DDS"),
        b"old-a"
    );
    assert!(textures.join("fresh.dds").is_file(), "fresh.png 应转换成功");
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("跳过 1 个")
    );

    // overwrite：覆盖 a.dds / fresh.dds。
    let (status, response) = post(request(serde_json::json!({"overwrite": "overwrite"}))).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["converted"], 2, "实际：{task}");
    assert_eq!(task["detail"]["skipped"], serde_json::json!([]));
    assert_eq!(
        std::fs::read_to_string(textures.join("a.dds"))
            .expect("新 DDS")
            .trim(),
        "fake-dds",
        "overwrite 应覆盖旧 DDS"
    );

    // rename：a.dds / a_1.dds 已存在 → 写 a_2.dds；fresh.dds 已存在 → 写 fresh_1.dds。
    std::fs::write(textures.join("a_1.dds"), b"old-a1").expect("写旧 DDS 2");
    let (status, response) = post(request(serde_json::json!({"overwrite": "rename"}))).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["converted"], 2, "实际：{task}");
    assert_eq!(task["detail"]["skipped"], serde_json::json!([]));
    assert_eq!(
        std::fs::read_to_string(textures.join("a_2.dds"))
            .expect("rename 应生成 a_2.dds")
            .trim(),
        "fake-dds"
    );
    assert_eq!(
        std::fs::read_to_string(textures.join("fresh_1.dds"))
            .expect("rename 应生成 fresh_1.dds")
            .trim(),
        "fake-dds"
    );
    assert_eq!(
        std::fs::read_to_string(textures.join("a.dds"))
            .expect("已有 a.dds 应保留")
            .trim(),
        "fake-dds",
        "rename 不应覆盖已有 a.dds"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn texture_convert_validates_requests_and_gates() {
    let root = unique_root("texture-convert-validate");
    write_todds_settings(&root, serde_json::json!({}));
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_todds_host_autodetect(false);
    let app = router(state.clone());

    for (body, reason) in [
        ("{}", "ids"),
        (r#"{"ids":[]}"#, "ids 不能为空"),
        (r#"{"ids":[1]}"#, "ids 的元素"),
        (r#"{"ids":[""]}"#, "空字符串"),
        (r#"{"ids":["x"],"extra":1}"#, "未知字段"),
        (r#"{"ids":["x"],"options":{"format":"bc3"}}"#, "BC3"),
        (r#"{"ids":["x"],"options":{"backend":"auto"}}"#, "backend"),
        (r#"{"ids":["x"],"options":{"backend":1}}"#, "backend"),
        (
            r#"{"ids":["x"],"options":{"overwrite":"bogus"}}"#,
            "overwrite",
        ),
        (r#"{"ids":["x"],"options":{"mipmaps":"yes"}}"#, "mipmaps"),
        (r#"{"ids":["x"],"options":{"unknown":1}}"#, "未知字段"),
    ] {
        let (status, response) = call(
            app.clone(),
            post_json_with_token("/api/textures/convert", body),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "body={body} 实际：{response}"
        );
        assert_eq!(response["code"], "invalid_request");
        let message = response["message"].as_str().unwrap_or_default();
        assert!(message.contains(reason), "body={body} 实际：{message}");
        assert!(!message.contains(&root.display().to_string()));
    }

    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", r#"{"ids":["x"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{response}");
    assert!(
        response["message"]
            .as_str()
            .unwrap_or_default()
            .contains("TODDS 不可用"),
        "实际：{response}"
    );

    // 显式选择内置 Rust 后端时跳过 TODDS 门控，按未知 id 返回 404。
    let (status, response) = call(
        app.clone(),
        post_json_with_token(
            "/api/textures/convert",
            r#"{"ids":["missing"],"options":{"backend":"rust"}}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "实际：{response}");
    assert_eq!(response["code"], "not_found");

    let fake = write_fake_todds(&root, FakeTodds::Convert);
    state.set_todds(Some(fake));

    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", r#"{"ids":["missing"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "实际：{response}");
    assert_eq!(response["code"], "not_found");

    let arbitrary_png = root
        .join("mods")
        .join("Existing")
        .join("Textures")
        .join("a.png");
    let arbitrary_body = serde_json::json!({"ids": [arbitrary_png.to_string_lossy()]}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &arbitrary_body),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "任意路径应被拒绝：{response}"
    );
    assert_eq!(response["code"], "not_found");
    let message = response["message"].as_str().unwrap_or_default();
    assert!(!message.contains("a.png"), "不应回显任意路径：{message}");
    assert!(
        !message.contains(&root.display().to_string()),
        "不应回显根目录：{message}"
    );

    let (_, tasks) = call(app.clone(), get_with_token("/api/tasks")).await;
    assert!(
        tasks["items"].as_array().is_some_and(Vec::is_empty),
        "前置条件失败不应起任务：{tasks}"
    );

    let no_textures = root.join("mods").join("NoTextures");
    std::fs::create_dir_all(no_textures.join("About")).expect("建目录");
    let no_tex = listed_at(&no_textures, "Test.NoTextures");
    let no_tex_id = no_tex.path_hash.clone();
    state.set_mods(vec![no_tex]);
    let body = serde_json::json!({"ids": [no_tex_id]}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::ACCEPTED,
        "没有可转换 PNG 不应报错：{response}"
    );
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["progress"], 100, "实际：{task}");
    assert_eq!(task["detail"]["converted"], 0, "实际：{task}");
    assert_eq!(task["detail"]["skipped"], serde_json::json!([]));
    assert_eq!(task["detail"]["failed"], serde_json::json!([]));
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("没有可转换"),
        "实际：{task}"
    );

    let official_dir = root.join("mods").join("Official");
    write_png_file(&official_dir.join("Textures").join("x.png"), "png");
    let mut official = listed_at(&official_dir, "Ludeon.RimWorld.Core");
    official.mod_type = ModType::Ludeon;
    let official_id = official.path_hash.clone();
    state.set_mods(vec![official]);
    let body = serde_json::json!({"ids": [official_id]}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::ACCEPTED,
        "仅官方内容不应报错：{response}"
    );
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["converted"], 0, "实际：{task}");
    assert_eq!(
        task["detail"]["skipped"],
        serde_json::json!([{ "id": official_id, "file": "", "reason": "official_expansion" }]),
        "实际：{task}"
    );
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("跳过 1 个"),
        "实际：{task}"
    );
    assert!(
        !official_dir.join("Textures").join("x.dds").exists(),
        "官方内容不应转换"
    );

    let existing_dir = root.join("mods").join("Existing");
    write_png_file(&existing_dir.join("Textures").join("a.png"), "png");
    std::fs::write(existing_dir.join("Textures").join("a.dds"), b"old").expect("写旧 DDS");
    let existing = listed_at(&existing_dir, "Test.Existing");
    let existing_id = existing.path_hash.clone();
    state.set_mods(vec![existing]);
    let body =
        serde_json::json!({"ids": [existing_id], "options": {"overwrite": "skip"}}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "全部跳过不应报错：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["converted"], 0, "实际：{task}");
    assert_eq!(
        task["detail"]["skipped"],
        serde_json::json!([{ "id": existing_id, "file": "Textures/a.png", "reason": "exists" }]),
        "实际：{task}"
    );
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("0 个文件（跳过 1 个，目标 DDS 已存在或不可覆盖，可调整覆盖策略）"),
        "实际：{task}"
    );
    assert_eq!(
        std::fs::read(existing_dir.join("Textures").join("a.dds")).expect("旧 DDS"),
        b"old",
        "skip 策略不应覆盖已有 DDS"
    );

    let readonly_root = unique_root("texture-convert-readonly");
    std::fs::write(
        readonly_root.join("settings.json"),
        r#"{"schema_version": 99}"#,
    )
    .expect("未来版本设置");
    let readonly = AppState::with_token(Paths::from_root(readonly_root.clone()), Token::new(TOKEN));
    let readonly_app = router(readonly);
    let (status, response) = call(
        readonly_app,
        post_json_with_token("/api/textures/convert", r#"{"ids":["x"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{response}");
    assert_eq!(response["code"], "conflict");

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&readonly_root).ok();
}

#[tokio::test]
async fn texture_convert_conflict_and_cancel_cleanup_staging() {
    let root = unique_root("texture-convert-cancel");
    let mod_dir = root.join("mods").join("One");
    write_png_file(&mod_dir.join("Textures").join("slow.png"), "png");
    write_todds_settings(&root, serde_json::json!({}));
    let fake = write_fake_todds(&root, FakeTodds::Slow);
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let item = listed_at(&mod_dir, "Test.One");
    let id = item.path_hash.clone();
    state.set_mods(vec![item]);
    state.set_todds(Some(fake));
    let app = router(state.clone());

    let body = serde_json::json!({"ids": [id]}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task_id = response["task_id"].as_str().expect("task_id").to_string();

    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{response}");
    assert_eq!(response["code"], "conflict");

    // 转换任务进行中时，普通 TODDS 任务也被互斥。
    let (status, response) = call(app.clone(), post_json_with_token("/api/todds/run", "{}")).await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{response}");
    assert_eq!(response["code"], "conflict");

    let (status, cancel_body) = call(
        app.clone(),
        post_with_token(&format!("/api/tasks/{task_id}/cancel")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{cancel_body}");
    assert_eq!(cancel_body["status"], "cancelled", "实际：{cancel_body}");

    tokio::time::sleep(Duration::from_millis(700)).await;
    let (_, tasks) = call(app.clone(), get_with_token("/api/tasks")).await;
    let task = tasks["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == task_id.as_str()))
        .expect("任务应仍在列表");
    assert_eq!(task["status"], "cancelled", "迟到结果不能覆盖取消：{task}");
    assert_eq!(task["message"], "已取消");
    assert!(
        !root
            .join("cache")
            .join("texture-convert")
            .join(&task_id)
            .exists(),
        "取消后应清理暂存目录"
    );
    assert!(
        !mod_dir.join("Textures").join("slow.dds").exists(),
        "取消后不应写回目标 DDS"
    );

    // 普通 TODDS 任务进行中时，转换请求也被互斥。
    let blocker = state.create_task("todds");
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{response}");
    assert_eq!(response["code"], "conflict");
    state.cancel_task(&blocker.id);

    std::fs::remove_dir_all(&root).ok();
}

// ---------------------------------------------------------------------------
// GitHub PR 写操作（ADR 0001 P3 / ADR 0006）
// ---------------------------------------------------------------------------

type GitHubStubRequests =
    std::sync::Arc<std::sync::Mutex<Vec<(String, String, serde_json::Value)>>>;

/// 本地 GitHub PR stub：记录每次请求（方法 / 路径 / JSON body），按固定流程应答。
async fn github_pr_stub() -> (String, GitHubStubRequests) {
    use axum::body::Bytes;
    use axum::extract::State;
    use axum::http::{Method, StatusCode, Uri};

    #[derive(Clone)]
    struct StubState {
        requests: GitHubStubRequests,
    }

    async fn handler(
        State(state): State<StubState>,
        method: Method,
        uri: Uri,
        body: Bytes,
    ) -> (StatusCode, axum::Json<Value>) {
        let parsed = if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).unwrap_or(Value::Null)
        };
        state.requests.lock().expect("stub 记录").push((
            method.to_string(),
            uri.path().to_string(),
            parsed,
        ));

        match (method.as_str(), uri.path()) {
            ("GET", "/repos/o/r") => (
                StatusCode::OK,
                axum::Json(serde_json::json!({
                    "full_name": "o/r",
                    "default_branch": "main",
                    "private": false
                })),
            ),
            ("GET", "/repos/o/r/branches") => (
                StatusCode::OK,
                axum::Json(serde_json::json!([
                    {"name": "main", "commit": {"sha": "base123"}}
                ])),
            ),
            ("POST", "/repos/o/r/git/refs") => (
                StatusCode::CREATED,
                axum::Json(serde_json::json!({
                    "ref": "refs/heads/riman/update-rules",
                    "object": {"sha": "base123"}
                })),
            ),
            ("GET", "/repos/o/r/contents/dbs/communityRules.json") => (
                StatusCode::OK,
                axum::Json(serde_json::json!({"sha": "oldsha", "type": "file"})),
            ),
            ("PUT", "/repos/o/r/contents/dbs/communityRules.json") => (
                StatusCode::CREATED,
                axum::Json(serde_json::json!({
                    "content": {"sha": "newsha"},
                    "commit": {"sha": "commit1"}
                })),
            ),
            ("POST", "/repos/o/r/pulls") => (
                StatusCode::CREATED,
                axum::Json(serde_json::json!({
                    "number": 42,
                    "html_url": "https://github.com/o/r/pull/42",
                    "state": "open",
                    "title": "Update rules"
                })),
            ),
            _ => (
                StatusCode::NOT_FOUND,
                axum::Json(serde_json::json!({"message": "Not Found"})),
            ),
        }
    }

    let requests: GitHubStubRequests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let app = Router::new().fallback(handler).with_state(StubState {
        requests: std::sync::Arc::clone(&requests),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 PR stub 端口");
    let addr = listener.local_addr().expect("PR stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("PR stub 服务");
    });
    (format!("http://{addr}"), requests)
}

async fn github_unauthorized_stub() -> String {
    use axum::extract::State;
    use axum::http::StatusCode;

    async fn handler(
        State((status, body)): State<(u16, Value)>,
    ) -> (StatusCode, axum::Json<Value>) {
        (
            StatusCode::from_u16(status).expect("stub 状态码"),
            axum::Json(body),
        )
    }

    let app = Router::new()
        .fallback(handler)
        .with_state((401u16, serde_json::json!({"message": "Bad credentials"})));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 401 stub 端口");
    let addr = listener.local_addr().expect("401 stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("401 stub 服务");
    });
    format!("http://{addr}")
}

fn github_pr_payload() -> Value {
    serde_json::json!({
        "owner": "o",
        "repo": "r",
        "head": "riman/update-rules",
        "title": "Update rules",
        "body": "generated by riman",
        "files": [{"path": "dbs/communityRules.json", "content": "{\"rules\":[]}"}]
    })
}

#[tokio::test]
async fn github_pull_request_rejects_missing_token_and_invalid_payload() {
    let root = unique_root("github-pr-reject");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    // 校验必须在发请求前失败；不可达端口保证有 bug 时快速失败而不是打真实网络。
    state.set_github_base("http://127.0.0.1:1");
    write_github_settings(&root, None, true, None);
    let app = router(state.clone());
    let payload = github_pr_payload().to_string();

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/github/pull-request", &payload),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{body}");
    assert_eq!(body["code"], "invalid_request");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("GitHub token"),
        "实际：{body}"
    );

    let secret = "ghp_secret_pr_1234567890abcdef";
    write_github_settings(&root, Some(secret), true, None);
    for (payload, reason) in [
        (
            {
                let mut value = github_pr_payload();
                value["files"] = serde_json::json!([]);
                value
            },
            "files",
        ),
        (
            {
                let mut value = github_pr_payload();
                value["files"][0]["path"] = Value::String("../escape.json".to_string());
                value
            },
            "文件路径",
        ),
        (
            {
                let mut value = github_pr_payload();
                value["files"] = serde_json::json!([
                    {"path": "dbs/a.json", "content": "{}"},
                    {"path": "dbs/a.json", "content": "{}"}
                ]);
                value
            },
            "重复",
        ),
        (
            {
                let mut value = github_pr_payload();
                value["head"] = Value::String("bad branch".to_string());
                value
            },
            "head",
        ),
        (
            {
                let mut value = github_pr_payload();
                value["title"] = Value::String("   ".to_string());
                value
            },
            "title",
        ),
        (
            {
                let mut value = github_pr_payload();
                value["owner"] = Value::String("bad owner".to_string());
                value
            },
            "owner",
        ),
    ] {
        let (status, body) = call(
            app.clone(),
            post_json_with_token("/api/github/pull-request", &payload.to_string()),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "payload={payload} 实际：{body}"
        );
        assert_eq!(body["code"], "invalid_request");
        let message = body["message"].as_str().unwrap_or_default();
        assert!(message.contains(reason), "实际：{message}");
        assert!(!message.contains(secret), "错误里不能回显 token：{message}");
    }

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn github_pull_request_publishes_branch_files_and_returns_pr() {
    let root = unique_root("github-pr-publish");
    let secret = "ghp_secret_pr_1234567890abcdef";
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    let (base, requests) = github_pr_stub().await;
    state.set_github_base(base);
    write_github_settings(&root, Some(secret), true, None);
    let app = router(state);

    let (status, body) = call(
        app,
        post_json_with_token("/api/github/pull-request", &github_pr_payload().to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["number"], 42);
    assert_eq!(body["html_url"], "https://github.com/o/r/pull/42");
    assert_eq!(body["state"], "open");
    assert_eq!(body["title"], "Update rules");
    assert!(
        !body.to_string().contains(secret),
        "响应不能回显 token：{body}"
    );

    let requests = requests.lock().expect("stub 记录").clone();
    let sequence: Vec<(&str, &str)> = requests
        .iter()
        .map(|(method, path, _)| (method.as_str(), path.as_str()))
        .collect();
    assert_eq!(
        sequence,
        vec![
            ("GET", "/repos/o/r"),
            ("GET", "/repos/o/r/branches"),
            ("POST", "/repos/o/r/git/refs"),
            ("GET", "/repos/o/r/contents/dbs/communityRules.json"),
            ("PUT", "/repos/o/r/contents/dbs/communityRules.json"),
            ("POST", "/repos/o/r/pulls"),
        ]
    );
    let refs_body = &requests[2].2;
    assert_eq!(refs_body["ref"], "refs/heads/riman/update-rules");
    assert_eq!(refs_body["sha"], "base123");
    let put_body = &requests[4].2;
    assert_eq!(put_body["branch"], "riman/update-rules");
    assert_eq!(put_body["sha"], "oldsha");
    assert_eq!(put_body["message"], "Update dbs/communityRules.json");
    // `{"rules":[]}` 的标准 base64。
    assert_eq!(put_body["content"], "eyJydWxlcyI6W119");
    let pr_body = &requests[5].2;
    assert_eq!(pr_body["title"], "Update rules");
    assert_eq!(pr_body["head"], "riman/update-rules");
    assert_eq!(pr_body["base"], "main");
    assert_eq!(pr_body["body"], "generated by riman");
    for (_, _, request_body) in &requests {
        assert!(
            !request_body.to_string().contains(secret),
            "请求体不能带 token：{request_body}"
        );
    }

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn github_pull_request_maps_auth_failure_to_upstream_error() {
    let root = unique_root("github-pr-upstream");
    let secret = "ghp_secret_pr_1234567890abcdef";
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    state.set_github_base(github_unauthorized_stub().await);
    write_github_settings(&root, Some(secret), true, None);
    let app = router(state);

    let (status, body) = call(
        app,
        post_json_with_token("/api/github/pull-request", &github_pr_payload().to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "实际：{body}");
    assert_eq!(body["code"], "upstream_error");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("GitHub 认证失败"), "实际：{message}");
    assert!(!message.contains(secret), "错误里不能回显 token：{message}");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn static_files_serve_index_assets_and_reject_traversal() {
    let root = unique_root("static-files");
    let ui = root.join("dist");
    std::fs::create_dir_all(ui.join("assets")).expect("建静态目录");
    let index = "<!doctype html><title>riman UI</title>";
    let script = "console.log('riman');";
    std::fs::write(ui.join("index.html"), index).expect("写 index");
    std::fs::write(ui.join("assets").join("app-abc.js"), script).expect("写 js");
    std::fs::write(root.join("secret.txt"), "top-secret").expect("写越界文件");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_static_dir(Some(ui));
    let app = router(state);

    let response = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "text/html; charset=utf-8"
    );
    assert_eq!(response.headers().get("cache-control").unwrap(), "no-cache");
    assert_eq!(
        response.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&body[..], index.as_bytes());

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/assets/app-abc.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "text/javascript; charset=utf-8"
    );
    assert!(
        response
            .headers()
            .get("cache-control")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("immutable")
    );
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&body[..], script.as_bytes());

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("HEAD")
                .uri("/")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get("content-length").unwrap(),
        index.len().to_string().as_str()
    );
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert!(body.is_empty(), "HEAD 不返回正文");

    for uri in [
        "/assets/missing.js",
        "/assets/%2e%2e/%2e%2e/secret.txt",
        "/api/unknown",
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "应 404：{uri}");
    }

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(response.headers().get("allow").unwrap(), "GET, HEAD");

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/bootstrap")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        StatusCode::UNAUTHORIZED,
        "静态托管不能绕过 API 鉴权"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn static_files_are_disabled_by_default() {
    let state = AppState::with_token(
        Paths::from_root(unique_root("static-off")),
        Token::new(TOKEN),
    );
    let response = router(state)
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------- rentry e2e

mod rentry_stub {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use axum::Router;
    use axum::body::Bytes;
    use axum::extract::State;
    use axum::http::{HeaderMap, Method, StatusCode, Uri};
    use axum::response::IntoResponse;
    use serde_json::json;

    #[derive(Debug, Clone)]
    pub struct Recorded {
        pub method: String,
        pub path: String,
        pub headers: HashMap<String, String>,
        pub body: String,
    }

    pub type Log = Arc<Mutex<Vec<Recorded>>>;

    fn record(log: &Log, method: &Method, uri: &Uri, headers: &HeaderMap, body: &[u8]) {
        let mut captured = HashMap::new();
        for (name, value) in headers {
            captured
                .entry(name.as_str().to_ascii_lowercase())
                .or_insert_with(|| value.to_str().unwrap_or_default().to_string());
        }
        log.lock().expect("记录锁").push(Recorded {
            method: method.to_string(),
            path: uri.path().to_string(),
            headers: captured,
            body: String::from_utf8_lossy(body).into_owned(),
        });
    }

    async fn spawn(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("绑定 stub 端口");
        let addr = listener.local_addr().expect("stub 地址");
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("stub 服务");
        });
        format!("http://{addr}")
    }

    /// 所有 GET/任意路径都返回给定正文，用于导入测试。
    pub async fn spawn_import(content: &str) -> (String, Log) {
        #[derive(Clone)]
        struct StubState {
            log: Log,
            content: Arc<String>,
        }

        async fn handler(
            State(state): State<StubState>,
            method: Method,
            uri: Uri,
            headers: HeaderMap,
        ) -> impl IntoResponse {
            record(&state.log, &method, &uri, &headers, &[]);
            (StatusCode::OK, (*state.content).clone())
        }

        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let state = StubState {
            log: Arc::clone(&log),
            content: Arc::new(content.to_string()),
        };
        let app = Router::new().fallback(handler).with_state(state);
        (spawn(app).await, log)
    }

    /// Rentry 上传与 Steam 公开详情共用的 stub。
    pub async fn spawn_upload(upload_url: &str) -> (String, Log) {
        #[derive(Clone)]
        struct StubState {
            log: Log,
            upload_url: Arc<String>,
        }

        async fn handler(
            State(state): State<StubState>,
            method: Method,
            uri: Uri,
            headers: HeaderMap,
            body: Bytes,
        ) -> impl IntoResponse {
            record(&state.log, &method, &uri, &headers, &body);
            match (method.as_str(), uri.path()) {
                ("GET", "/") => (
                    StatusCode::OK,
                    [("set-cookie", "csrftoken=csrf123; Path=/; SameSite=Lax")],
                    String::new(),
                )
                    .into_response(),
                ("POST", "/api/new") => {
                    let body = json!({
                        "status": "200",
                        "url": (*state.upload_url).clone(),
                        "edit_code": "edit-secret"
                    })
                    .to_string();
                    (StatusCode::OK, [("content-type", "application/json")], body).into_response()
                }
                ("POST", "/ISteamRemoteStorage/GetPublishedFileDetails/v1/") => {
                    let body = json!({
                        "response": {
                            "resultcount": 1,
                            "publishedfiledetails": [{
                                "publishedfileid": "111",
                                "result": 1,
                                "title": "Tools",
                                "preview_url": "https://img.example/bob.jpg"
                            }]
                        }
                    })
                    .to_string();
                    (StatusCode::OK, [("content-type", "application/json")], body).into_response()
                }
                _ => (StatusCode::NOT_FOUND, String::new()).into_response(),
            }
        }

        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let state = StubState {
            log: Arc::clone(&log),
            upload_url: Arc::new(upload_url.to_string()),
        };
        let app = Router::new().fallback(handler).with_state(state);
        (spawn(app).await, log)
    }
}

fn write_rentry_settings(root: &std::path::Path, auth_code: Option<&str>) {
    let mut document = serde_json::json!({ "schema_version": 1 });
    if let Some(code) = auth_code {
        document["rentry_auth_code"] = Value::String(code.to_string());
    }
    std::fs::write(root.join("settings.json"), document.to_string()).expect("写设置");
}

fn listed_full(
    path: &str,
    package_id: &str,
    name: &str,
    mod_type: ModType,
    pfid: Option<&str>,
    url: Option<&str>,
    valid: bool,
) -> ListedMod {
    let mut item = listed(path, package_id, name, valid);
    item.mod_type = mod_type;
    item.published_file_id = pfid.map(str::to_string);
    if let Some(about) = item.about.as_mut() {
        about.url = url.map(str::to_string);
    }
    item
}

#[tokio::test]
async fn rentry_import_rejects_invalid_links_before_network() {
    let root = unique_root("rentry-invalid");
    let secret = "rentry-secret-code";
    write_rentry_settings(&root, Some(secret));
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    // 不可达端口：若校验没在发请求前失败，会得到 502 而不是 400。
    state.set_rentry_base("http://127.0.0.1:1");
    let app = router(state);

    for payload in [
        r#"{"link":""}"#,
        r#"{"link":"http://rentry.co/list"}"#,
        r#"{"link":"https://example.com/list"}"#,
        r#"{"link":"https://rentry.co/.."}"#,
    ] {
        let (status, body) = call(
            app.clone(),
            post_json_with_token("/api/rentry/import", payload),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{body}");
        assert_eq!(body["code"], "invalid_request");
        assert!(!body.to_string().contains(secret), "错误消息不能泄露授权码");
    }

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn rentry_import_fetches_raw_replaces_active_and_reports_missing() {
    let root = unique_root("rentry-import-auth");
    let secret = "rentry-secret-code";
    write_rentry_settings(&root, Some(secret));
    let content = concat!(
        "# RimWorld mod list\n",
        "{packageid: Alice.Util}\n",
        "packageid: Bob.Tools\n",
        "!!! warning 3. [Dup](https://steamcommunity.com/sharedfiles/filedetails/?id=111) {packageid: Steam.Dup_steam}\n",
        "!!! warning 4. Broken {packageid: Carol.Broken}\n",
        "!!! warning 5. Missing {packageid: Missing.Mod}\n",
        "https://steamcommunity.com/sharedfiles/filedetails/?id=111\n",
        "https://steamcommunity.com/sharedfiles/filedetails/?id=999\n"
    );
    let (base, log) = rentry_stub::spawn_import(content).await;
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_rentry_base(base.clone());
    state.set_mods(vec![
        listed_full(
            "C:/mods/Alice.Util",
            "Alice.Util",
            "Util",
            ModType::Local,
            None,
            None,
            true,
        ),
        listed_full(
            "C:/mods/Bob.Tools",
            "Bob.Tools",
            "Tools",
            ModType::Local,
            None,
            None,
            true,
        ),
        listed_full(
            "C:/mods/Carol.Broken",
            "Carol.Broken",
            "Broken",
            ModType::Local,
            None,
            None,
            false,
        ),
        listed_full(
            "C:/mods/Local.Dup",
            "Steam.Dup",
            "Dup local",
            ModType::Local,
            None,
            None,
            true,
        ),
        listed_full(
            "C:/mods/Other.Steam",
            "Other.Steam",
            "Other",
            ModType::SteamWorkshop,
            Some("333"),
            None,
            true,
        ),
        listed_full(
            "C:/mods/Steam.Dup",
            "Steam.Dup",
            "Dup steam",
            ModType::SteamWorkshop,
            Some("111"),
            None,
            true,
        ),
    ]);
    let app = router(state.clone());

    let (status, body) = call(
        app,
        post_json_with_token(
            "/api/rentry/import",
            r#"{"link":"https://rentry.co/list_one"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(
        body["package_ids"],
        serde_json::json!([
            "Alice.Util",
            "Bob.Tools",
            "Steam.Dup_steam",
            "Carol.Broken",
            "Missing.Mod"
        ])
    );
    assert_eq!(
        body["published_file_ids"],
        serde_json::json!(["111", "111", "999"]),
        "同一页面里的 ?id= 按出现顺序保留（与 Python re.findall 一致）"
    );
    assert_eq!(
        body["active"],
        serde_json::json!([
            "C:-mods-Alice.Util",
            "C:-mods-Bob.Tools",
            "C:-mods-Steam.Dup"
        ]),
        "Steam 后缀应优先选 Workshop 副本"
    );
    assert_eq!(
        body["inactive"],
        serde_json::json!([
            "C:-mods-Carol.Broken",
            "C:-mods-Local.Dup",
            "C:-mods-Other.Steam"
        ])
    );
    assert_eq!(body["missing"], serde_json::json!(["Missing.Mod"]));
    assert_eq!(body["not_installed"], serde_json::json!(["999"]));
    assert_eq!(body["skipped_invalid"], serde_json::json!(["Carol.Broken"]));
    assert_eq!(body["changed"], true);
    assert!(!body.to_string().contains(secret), "响应不能回显授权码");
    assert_eq!(
        state.active_order(),
        vec![
            PathBuf::from("C:/mods/Alice.Util"),
            PathBuf::from("C:/mods/Bob.Tools"),
            PathBuf::from("C:/mods/Steam.Dup"),
        ],
        "导入应替换内存激活顺序"
    );

    let requests = log.lock().expect("记录锁").clone();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].path, "/list_one/raw");
    assert_eq!(
        requests[0].headers.get("rentry-auth").map(String::as_str),
        Some(secret)
    );
    assert_eq!(
        requests[0].headers.get("referer").map(String::as_str),
        Some(base.as_str())
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn rentry_import_without_auth_uses_edit_path_and_omits_auth_header() {
    let root = unique_root("rentry-import-noauth");
    write_rentry_settings(&root, None);
    let (base, log) = rentry_stub::spawn_import("packageid: Alice.Util").await;
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_rentry_base(base);
    state.set_mods(vec![
        listed_full(
            "C:/mods/Alice.Util",
            "Alice.Util",
            "Util",
            ModType::Local,
            None,
            None,
            true,
        ),
        listed_full(
            "C:/mods/Bob.Tools",
            "Bob.Tools",
            "Tools",
            ModType::Local,
            None,
            None,
            true,
        ),
    ]);
    let app = router(state.clone());

    let (status, body) = call(
        app,
        post_json_with_token(
            "/api/rentry/import",
            r#"{"link":"https://rentry.co/plain"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["active"], serde_json::json!(["C:-mods-Alice.Util"]));
    assert_eq!(body["inactive"], serde_json::json!(["C:-mods-Bob.Tools"]));
    assert_eq!(body["not_installed"], serde_json::json!([]));
    assert_eq!(
        state.active_order(),
        vec![PathBuf::from("C:/mods/Alice.Util")]
    );

    let requests = log.lock().expect("记录锁").clone();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/plain/edit");
    assert!(!requests[0].headers.contains_key("rentry-auth"));
    assert!(!requests[0].headers.contains_key("referer"));

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn rentry_upload_builds_report_fetches_preview_and_returns_url_without_secrets() {
    let root = unique_root("rentry-upload");
    let secret = "rentry-upload-secret";
    write_rentry_settings(&root, Some(secret));
    let config_dir = root.join("config");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    let mods_config = config_dir.join("ModsConfig.xml");
    riman_core::ModsConfig::new("1.5.4408")
        .write_to(&mods_config)
        .expect("写 ModsConfig.xml");

    let (base, log) = rentry_stub::spawn_upload("https://rentry.co/uploaded1").await;
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_rentry_base(base.clone());
    state.set_steam_base(base.clone());
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config,
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    state.set_mods(vec![
        listed_full(
            "C:/mods/Bob.Tools",
            "Bob.Tools",
            "Tools",
            ModType::SteamWorkshop,
            Some("111"),
            Some("https://example.com/bob"),
            true,
        ),
        listed_full(
            "C:/mods/Alice.Util",
            "Alice.Util",
            "Util",
            ModType::Local,
            None,
            Some("https://example.com/alice"),
            true,
        ),
        listed_full(
            "C:/mods/Dry.Local",
            "Dry.Local",
            "Dry",
            ModType::Local,
            None,
            None,
            true,
        ),
    ]);
    let app = router(state);

    let (status, body) = call(app, post_json_with_token("/api/rentry/upload", "{}")).await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["url"], "https://rentry.co/uploaded1");
    assert_eq!(body["mod_count"], 3);
    assert_eq!(body["truncated"], false);
    let raw_body = body.to_string();
    assert!(!raw_body.contains(secret), "响应不能回显授权码");
    assert!(!raw_body.contains("edit-secret"), "响应不能包含 edit_code");

    let requests = log.lock().expect("记录锁").clone();
    let post = requests
        .iter()
        .find(|item| item.method == "POST" && item.path == "/api/new")
        .expect("应 POST /api/new");
    assert_eq!(
        post.headers.get("rentry-auth").map(String::as_str),
        Some(secret)
    );
    assert_eq!(
        post.headers.get("referer").map(String::as_str),
        Some(base.as_str())
    );
    assert_eq!(
        post.headers.get("cookie").map(String::as_str),
        Some("csrftoken=csrf123")
    );
    assert!(post.body.contains("csrfmiddlewaretoken=csrf123"));
    assert!(post.body.contains("text="));
    assert!(post.body.contains("Bob.Tools"));
    assert!(post.body.contains("Alice.Util"));
    assert!(post.body.contains("Dry.Local"));
    assert!(post.body.contains("1.5.4408"));
    assert!(
        requests
            .iter()
            .any(|item| item.path == "/ISteamRemoteStorage/GetPublishedFileDetails/v1/"),
        "Steam 模组应查询预览图"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn rentry_upload_rejects_oversize_without_truncate_then_truncates() {
    let root = unique_root("rentry-upload-truncate");
    write_rentry_settings(&root, None);
    let (base, log) = rentry_stub::spawn_upload("https://rentry.co/truncated1").await;
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_rentry_base(base);
    state.set_mods(vec![
        listed_full(
            "C:/mods/Good.Mod",
            "Good.Mod",
            "Good Mod",
            ModType::Local,
            None,
            None,
            true,
        ),
        listed_full(
            "C:/mods/Huge.Mod",
            "Huge.Mod",
            &"H".repeat(200_000),
            ModType::Local,
            None,
            None,
            true,
        ),
    ]);
    let app = router(state);

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/rentry/upload", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("200,000"), "实际：{message}");
    assert!(
        log.lock().expect("记录锁").is_empty(),
        "未同意截断时不应发上传请求"
    );

    let (status, body) = call(
        app,
        post_json_with_token("/api/rentry/upload", r#"{"truncate":true}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["url"], "https://rentry.co/truncated1");
    assert_eq!(body["mod_count"], 1);
    assert_eq!(body["truncated"], true);
    let requests = log.lock().expect("记录锁").clone();
    let post = requests
        .iter()
        .find(|item| item.method == "POST" && item.path == "/api/new")
        .expect("应 POST /api/new");
    assert!(post.body.contains("Good.Mod"));
    assert!(post.body.contains("truncated"));
    assert!(
        post.body.len() < 5_000,
        "截断后报告应只剩首条模组：{}",
        post.body.len()
    );
    assert!(!post.body.contains("Huge.Mod"));

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn sort_task_detail_maps_warnings_without_paths_and_respects_check_switch() {
    let root = unique_root("sort-warnings");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let mut owner = listed("C:/mods/Owner.Mod", "Owner.Mod", "Owner", true);
    let owner_about = owner.about.as_mut().expect("构造的模组带 About");
    owner_about
        .rules
        .dependencies
        .push(riman_core::ModDependency {
            package_id: PackageId::new("Missing.Lib"),
            display_name: None,
            workshop_url: None,
            alternative_package_ids: Vec::new(),
        });
    owner_about
        .rules
        .incompatible_with
        .push(PackageId::new("Other.Mod"));
    let other = listed("C:/mods/Other.Mod", "Other.Mod", "Other", true);
    let mut broken = listed("C:/mods/Carol.Broken", "Carol.Broken", "Broken", false);
    broken.about = None;
    broken.invalid_reason = Some(riman_core::InvalidReason::MissingAbout);

    state.set_mods(vec![owner, other, broken]);
    let active_with_edges = vec![
        PathBuf::from("C:/mods/Owner.Mod"),
        PathBuf::from("C:/mods/Other.Mod"),
        PathBuf::from("C:/mods/Carol.Broken"),
        PathBuf::from("C:/mods/Ghost.Mod"),
    ];
    state.set_active_order(active_with_edges.clone());
    let app = router(state.clone());

    let (status, body) = call(app.clone(), post_with_token("/api/sort")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task_id = body["task_id"].as_str().expect("task_id 是字符串");
    let task = wait_for_task(app.clone(), task_id).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    let detail = &task["detail"];
    assert!(detail.is_object(), "排序成功必须带 detail：{task}");

    let missing = detail["missing_dependencies"]
        .as_array()
        .expect("missing_dependencies 是数组");
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0]["owner_package_id"], "Owner.Mod");
    assert_eq!(missing[0]["owner_name"], "Owner");
    assert_eq!(missing[0]["owner_id"], "C:-mods-Owner.Mod");
    assert_eq!(missing[0]["declared_package_id"], "Missing.Lib");

    let incompatibilities = detail["incompatibilities"]
        .as_array()
        .expect("incompatibilities 是数组");
    assert_eq!(incompatibilities.len(), 1);
    let pair = &incompatibilities[0];
    let pair_ids = [
        pair["left_package_id"].as_str().unwrap_or_default(),
        pair["right_package_id"].as_str().unwrap_or_default(),
    ];
    assert!(
        pair_ids.contains(&"Owner.Mod") && pair_ids.contains(&"Other.Mod"),
        "{pair}"
    );
    let pair_names = [
        pair["left_name"].as_str().unwrap_or_default(),
        pair["right_name"].as_str().unwrap_or_default(),
    ];
    assert!(
        pair_names.contains(&"Owner") && pair_names.contains(&"Other"),
        "{pair}"
    );

    let invalid = detail["invalid_mods"]
        .as_array()
        .expect("invalid_mods 是数组");
    assert_eq!(invalid.len(), 1);
    assert_eq!(invalid[0]["id"], "C:-mods-Carol.Broken");
    assert_eq!(invalid[0]["reason"], "missing.about");
    assert_eq!(detail["unknown_active_paths"], 1);
    assert_eq!(detail["ignored_inferred_edges"], 0);
    assert_eq!(
        detail["total"],
        (missing.len()
            + incompatibilities.len()
            + invalid.len()
            + detail["unknown_active_paths"].as_u64().unwrap_or(0) as usize
            + detail["ignored_inferred_edges"].as_u64().unwrap_or(0) as usize) as u64
    );
    let serialized = detail.to_string();
    assert!(
        !serialized.contains("C:/mods") && !serialized.contains("Ghost"),
        "detail 不得泄露真实路径：{serialized}"
    );

    // 关闭排序时依赖检查：缺失依赖不再出现在 detail，其余警告照常返回。
    let (status, body) = call(
        router(state.clone()),
        patch_json_with_token(r#"{"check_dependencies_on_sort":false}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["check_dependencies_on_sort"], false);
    state.set_active_order(active_with_edges);
    let (status, body) = call(app.clone(), post_with_token("/api/sort")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task_id = body["task_id"].as_str().expect("task_id 是字符串");
    let task = wait_for_task(app.clone(), task_id).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    let detail = &task["detail"];
    assert_eq!(
        detail["missing_dependencies"],
        serde_json::json!([]),
        "check_dependencies_on_sort=false 不弹缺失依赖"
    );
    assert_eq!(detail["invalid_mods"].as_array().map(Vec::len), Some(1));
    assert_eq!(detail["unknown_active_paths"], 1);
    assert_eq!(detail["total"], 3, "只剩不兼容 + 无效模组 + 未知路径");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn sort_task_reads_moddependencies_and_alternative_package_id_switches() {
    let root = unique_root("sort-switches");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let mut alpha = listed("C:/mods/Alpha.Mod", "Alpha.Mod", "Alpha", true);
    alpha
        .about
        .as_mut()
        .expect("构造的模组带 About")
        .rules
        .dependencies
        .push(riman_core::ModDependency {
            package_id: PackageId::new("Zeta.Mod"),
            display_name: None,
            workshop_url: None,
            alternative_package_ids: Vec::new(),
        });
    let mut bravo = listed("C:/mods/Bravo.Mod", "Bravo.Mod", "Bravo", true);
    bravo
        .about
        .as_mut()
        .expect("构造的模组带 About")
        .rules
        .dependencies
        .push(riman_core::ModDependency {
            package_id: PackageId::new("Missing.Lib"),
            display_name: Some("Missing".to_string()),
            workshop_url: None,
            alternative_package_ids: vec![PackageId::new("Alt.Lib")],
        });
    let alt = listed("C:/mods/Alt.Lib", "Alt.Lib", "Alt", true);
    let zeta = listed("C:/mods/Zeta.Mod", "Zeta.Mod", "Zeta", true);
    state.set_mods(vec![alpha, bravo, alt, zeta]);
    let app = router(state.clone());

    // 默认：不把 modDependencies 当加载顺序；替代 packageId 生效。
    let (status, body) = call(app.clone(), post_with_token("/api/sort")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task_id = body["task_id"].as_str().expect("task_id 是字符串");
    let task = wait_for_task(app.clone(), task_id).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(
        task["detail"]["missing_dependencies"],
        serde_json::json!([])
    );
    let (_, ordered) = call(app.clone(), get_with_token("/api/mods?list=active")).await;
    let ids = active_package_ids(&ordered);
    let pos = |id: &str| {
        ids.iter()
            .position(|item| *item == id)
            .expect("模组在激活列表里")
    };
    assert!(
        pos("Alpha.Mod") < pos("Zeta.Mod"),
        "默认不按依赖推断拉后 Alpha：{ids:?}"
    );

    let (status, body) = call(
        router(state.clone()),
        patch_json_with_token(
            r#"{"use_moddependencies_as_loadTheseBefore":true,"use_alternative_package_ids_as_satisfying_dependencies":false}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["use_moddependencies_as_loadTheseBefore"], true);
    assert_eq!(
        body["use_alternative_package_ids_as_satisfying_dependencies"],
        false
    );

    let (status, body) = call(app.clone(), post_with_token("/api/sort")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task_id = body["task_id"].as_str().expect("task_id 是字符串");
    let task = wait_for_task(app.clone(), task_id).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    let (_, ordered) = call(app.clone(), get_with_token("/api/mods?list=active")).await;
    let ids = active_package_ids(&ordered);
    let pos = |id: &str| {
        ids.iter()
            .position(|item| *item == id)
            .expect("模组在激活列表里")
    };
    assert!(
        pos("Zeta.Mod") < pos("Alpha.Mod"),
        "开启依赖推断后 Zeta 应排在 Alpha 前：{ids:?}"
    );
    let missing = task["detail"]["missing_dependencies"]
        .as_array()
        .expect("missing_dependencies 是数组");
    assert_eq!(missing.len(), 1, "{task}");
    assert_eq!(missing[0]["owner_package_id"], "Bravo.Mod");
    assert_eq!(missing[0]["declared_package_id"], "Missing.Lib");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn mod_aux_patch_updates_detail_list_and_validates() {
    let root = unique_root("mod-aux");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![listed(
        "C:/mods/Bob.Tools",
        "Bob.Tools",
        "Tools",
        true,
    )]);
    let app = router(state);

    let (status, body) = call(
        app.clone(),
        json_request(
            "PATCH",
            "/api/mods/C:-mods-Bob.Tools/aux",
            r##"{"color":"#4C9AFF","tags":[" QoL ","qol","","UI"],"notes":"note","ignore_warnings":true}"##,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["color"], "#4C9AFF");
    assert_eq!(body["tags"], serde_json::json!(["qol", "ui"]));
    assert_eq!(body["notes"], "note");
    assert_eq!(body["ignore_warnings"], true);
    assert!(body.get("path").is_none(), "aux 响应也不得下发真实路径");

    let (status, detail) = call(app.clone(), get_with_token("/api/mods/C:-mods-Bob.Tools")).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["color"], "#4C9AFF");
    assert_eq!(detail["tags"], serde_json::json!(["qol", "ui"]));
    assert_eq!(detail["notes"], "note");
    assert_eq!(detail["ignore_warnings"], true);

    let (_, list) = call(app.clone(), get_with_token("/api/mods?list=active")).await;
    assert_eq!(list["items"][0]["color"], "#4C9AFF");
    assert_eq!(list["items"][0]["tags"], serde_json::json!(["qol", "ui"]));

    // 部分更新：只清颜色与备注，标签和忽略警告保持。
    let (status, body) = call(
        app.clone(),
        json_request(
            "PATCH",
            "/api/mods/C:-mods-Bob.Tools/aux",
            r#"{"color":null,"notes":""}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["color"].is_null());
    assert_eq!(body["notes"], "");
    assert_eq!(body["tags"], serde_json::json!(["qol", "ui"]));
    assert_eq!(body["ignore_warnings"], true);

    let (status, body) = call(
        app.clone(),
        json_request("PATCH", "/api/mods/C:-mods-Bob.Tools/aux", r#"{"tags":[]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["tags"], serde_json::json!([]));

    for body in [
        r#"{"color":"red"}"#,
        r##"{"color":"#12345"}"##,
        r#"{"color":123}"#,
        r#"{"tags":"qol"}"#,
        r#"{"tags":[1]}"#,
        r#"{"notes":1}"#,
        r#"{"ignore_warnings":"yes"}"#,
        r#"{"nope":true}"#,
        r#"[]"#,
    ] {
        let (status, response) = call(
            app.clone(),
            json_request("PATCH", "/api/mods/C:-mods-Bob.Tools/aux", body),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "body={body} 响应：{response}"
        );
        assert_eq!(response["code"], "invalid_request");
    }

    let (status, body) = call(
        app.clone(),
        json_request("PATCH", "/api/mods/nope/aux", r#"{"notes":"x"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "not_found");

    let readonly_root = unique_root("mod-aux-readonly");
    std::fs::write(
        readonly_root.join("settings.json"),
        r#"{"schema_version": 99}"#,
    )
    .expect("未来版本设置");
    let readonly = AppState::with_token(Paths::from_root(readonly_root.clone()), Token::new(TOKEN));
    readonly.set_mods(vec![listed(
        "C:/mods/Bob.Tools",
        "Bob.Tools",
        "Tools",
        true,
    )]);
    let (status, body) = call(
        router(readonly),
        json_request(
            "PATCH",
            "/api/mods/C:-mods-Bob.Tools/aux",
            r#"{"notes":"x"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "conflict");

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&readonly_root).ok();
}

#[tokio::test]
async fn settings_scan_switch_rescans_instance_and_preserves_active_mods() {
    let root = unique_root("scan-switch");
    let game = fake_game_dir(&root.join("game"));
    let local = game.join("Mods");
    let config = root.join("config");
    let about = local.join("Versioned.Mod").join("About");
    std::fs::create_dir_all(&about).expect("建模组目录");
    std::fs::create_dir_all(&config).expect("建配置目录");
    std::fs::write(
        about.join("About.xml"),
        r#"<ModMetaData>
          <packageId>Versioned.Mod</packageId>
          <name>Versioned</name>
          <modDependencies>
            <li><packageId>Base.Dep</packageId><displayName>Base Dep</displayName></li>
          </modDependencies>
          <modDependenciesByVersion>
            <v1.5>
              <li><packageId>Versioned.Dep</packageId><displayName>Versioned Dep</displayName></li>
            </v1.5>
          </modDependenciesByVersion>
        </ModMetaData>"#,
    )
    .expect("写 About.xml");
    std::fs::write(
        config.join("ModsConfig.xml"),
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><ModsConfigData><version>1.6.0</version><activeMods><li>Versioned.Mod</li></activeMods><knownExpansions /></ModsConfigData>",
    )
    .expect("写 ModsConfig.xml");
    let settings = serde_json::json!({
        "schema_version": 1,
        "current_instance": "Default",
        "instances": {
            "Default": {
                "name": "Default",
                "game_folder": game.display().to_string(),
                "config_folder": config.display().to_string(),
                "local_folder": local.display().to_string(),
                "workshop_folder": ""
            }
        }
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);

    // 先按同一路径重扫，载入初始列表与激活成员。
    let body = serde_json::json!({ "local_folder": local.display().to_string() }).to_string();
    let (status, patched) = call(app.clone(), json_request("PATCH", "/api/instance", &body)).await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    let (_, list) = call(app.clone(), get_with_token("/api/mods?list=active")).await;
    assert_eq!(list["total"], 1, "{list}");
    let hash = list["items"][0]["id"]
        .as_str()
        .expect("id 是 path_hash")
        .to_string();

    let (status, detail) = call(app.clone(), get_with_token(&format!("/api/mods/{hash}"))).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["dependencies"][0]["package_id"], "Versioned.Dep");

    // 关闭 prefer_versioned_about_tags：立即重扫，详情改读基础依赖，激活成员保留。
    let (status, body) = call(
        app.clone(),
        patch_json_with_token(r#"{"prefer_versioned_about_tags":false}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["prefer_versioned_about_tags"], false);
    let (status, detail) = call(app.clone(), get_with_token(&format!("/api/mods/{hash}"))).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["dependencies"][0]["package_id"], "Base.Dep");
    let (_, list) = call(app.clone(), get_with_token("/api/mods?list=active")).await;
    assert_eq!(list["total"], 1, "重扫不得丢失当前激活成员：{list}");
    let (_, boot) = call(app.clone(), get_with_token("/api/bootstrap")).await;
    assert_eq!(boot["counts"]["active"], 1, "{boot}");

    // 再打开：重扫后恢复版本化依赖。
    let (status, body) = call(
        app.clone(),
        patch_json_with_token(r#"{"prefer_versioned_about_tags":true}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, detail) = call(app, get_with_token(&format!("/api/mods/{hash}"))).await;
    assert_eq!(detail["dependencies"][0]["package_id"], "Versioned.Dep");

    std::fs::remove_dir_all(&root).ok();
}

// ---- ADR 0012 P1：启动、备份轮转、设置扩面、导入导出 ----

fn launch_base_settings(root: &std::path::Path) -> Value {
    serde_json::json!({
        "schema_version": 1,
        "current_instance": "Default",
        "instances": {
            "Default": {
                "name": "Default",
                "game_folder": root.join("game").display().to_string(),
                "config_folder": root.join("Config").display().to_string(),
                "local_folder": "",
                "workshop_folder": "",
                "run_args": "",
                "launch_via_steam_protocol": false
            }
        }
    })
}

fn launch_app(root: &std::path::Path, settings: Value) -> AppState {
    let game = fake_game_dir(&root.join("game"));
    let config = root.join("Config");
    std::fs::create_dir_all(&config).expect("建配置目录");
    let saves = root.join("Saves");
    std::fs::create_dir_all(&saves).expect("建存档目录");
    std::fs::write(saves.join("s1.rws"), b"<savegame/>").expect("写假存档");
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写 settings.json");

    let state = AppState::with_token(Paths::from_root(root.to_path_buf()), Token::new(TOKEN));
    state.set_todds_host_autodetect(false);
    state.set_mods(vec![listed(
        "C:/mods/Bob.Tools",
        "Bob.Tools",
        "Tools",
        true,
    )]);
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config.clone(),
        mods_config: config.join("ModsConfig.xml"),
        local_folder: None,
        workshop_folder: None,
        game_folder: Some(game),
    });
    state
}

fn recording_launcher() -> (Arc<Mutex<Vec<LaunchRequest>>>, LaunchHandler) {
    let recorded: Arc<Mutex<Vec<LaunchRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let log = recorded.clone();
    let handler: LaunchHandler = Arc::new(move |request| {
        log.lock().expect("锁").push(request);
        Box::pin(async { Ok::<(), String>(()) })
    });
    (recorded, handler)
}

#[tokio::test]
async fn launch_direct_backs_up_saves_rotates_and_forwards_run_args() {
    let root = unique_root("launch-direct");
    let backup_root = root.join("backups").join("saves");
    std::fs::create_dir_all(backup_root.join("2020-01-01_00-00-00")).expect("建旧备份 1");
    std::fs::create_dir_all(backup_root.join("2020-01-02_00-00-00")).expect("建旧备份 2");

    let mut settings = launch_base_settings(&root);
    settings["backup_saves_on_launch"] = Value::Bool(true);
    settings["auto_backup_retention_count"] = Value::from(2);
    settings["instances"]["Default"]["run_args"] = Value::String("-logfile launch.log".to_string());
    settings["instances"]["Default"]["launch_via_steam_protocol"] = Value::Bool(false);
    let state = launch_app(&root, settings);
    let (recorded, handler) = recording_launcher();
    state.set_launch_handler(Some(handler));

    let app = router(state);
    let (status, body) = call(app.clone(), post_with_token("/api/launch")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task_id = body["task_id"].as_str().expect("task_id").to_string();
    let task = wait_for_task(app, &task_id).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["kind"], "launch");
    assert_eq!(task["detail"]["via_protocol"], false);
    assert_eq!(task["detail"]["todds"]["status"], "disabled");
    assert_eq!(task["detail"]["backup"]["status"], "created");
    assert_eq!(task["detail"]["backup"]["files"], 1);
    assert_eq!(task["detail"]["backup"]["removed"], 1);

    // 新备份含存档文件，旧备份按 retention 清理到 2 份。
    let entries: Vec<PathBuf> = std::fs::read_dir(&backup_root)
        .expect("列备份")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    assert_eq!(entries.len(), 2, "应保留最近 2 份：{entries:?}");
    assert!(entries.iter().any(|dir| dir.join("s1.rws").is_file()));
    assert!(!backup_root.join("2020-01-01_00-00-00").exists());

    let calls = recorded.lock().expect("锁").clone();
    assert_eq!(
        calls,
        vec![LaunchRequest::Direct {
            game_folder: root.join("game"),
            args: "-logfile launch.log".to_string(),
        }]
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn launch_protocol_runs_todds_failure_without_blocking() {
    let root = unique_root("launch-protocol");
    let mut settings = launch_base_settings(&root);
    settings["auto_run_todds_before_launch"] = Value::Bool(true);
    settings["instances"]["Default"]["run_args"] = Value::String("-quicktest".to_string());
    settings["instances"]["Default"]["launch_via_steam_protocol"] = Value::Bool(true);
    settings["instances"]["Default"]["steam_client_integration"] = Value::Bool(true);
    let state = launch_app(&root, settings);
    let (recorded, handler) = recording_launcher();
    state.set_launch_handler(Some(handler));

    let app = router(state);
    let (status, body) = call(app.clone(), post_with_token("/api/launch")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task_id = body["task_id"].as_str().expect("task_id").to_string();
    let task = wait_for_task(app, &task_id).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["detail"]["via_protocol"], true);
    assert_eq!(task["detail"]["backup"]["status"], "disabled");
    assert_eq!(task["detail"]["todds"]["status"], "failed");
    let reason = task["detail"]["todds"]["reason"]
        .as_str()
        .unwrap_or_default();
    assert!(reason.contains("TODDS"), "失败原因应记录：{task}");
    assert!(
        !reason.contains(&root.display().to_string()),
        "任务详情不得包含绝对路径：{reason}"
    );

    let calls = recorded.lock().expect("锁").clone();
    assert_eq!(
        calls,
        vec![LaunchRequest::SteamProtocol {
            app_id: 294_100,
            args: "-quicktest".to_string(),
        }]
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn launch_failure_reports_reason_in_message_and_detail() {
    let root = unique_root("launch-fail");
    let state = launch_app(&root, launch_base_settings(&root));
    let handler: LaunchHandler =
        Arc::new(|_| Box::pin(async { Err::<(), String>("模拟启动失败".to_string()) }));
    state.set_launch_handler(Some(handler));

    let app = router(state);
    let (status, body) = call(app.clone(), post_with_token("/api/launch")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task_id = body["task_id"].as_str().expect("task_id").to_string();
    let task = wait_for_task(app, &task_id).await;
    assert_eq!(task["status"], "failed", "{task}");
    assert!(
        task["message"]
            .as_str()
            .unwrap_or_default()
            .contains("模拟启动失败"),
        "{task}"
    );
    assert_eq!(task["detail"]["reason"], "模拟启动失败");
    assert_eq!(task["detail"]["via_protocol"], false);
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn launch_rejects_missing_instance_and_read_only_settings() {
    let root = unique_root("launch-precheck");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let (status, body) = call(router(state), post_with_token("/api/launch")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "invalid_request");

    std::fs::write(root.join("settings.json"), r#"{"schema_version": 99}"#).expect("未来版本设置");
    let future = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    future.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: root.clone(),
        mods_config: root.join("ModsConfig.xml"),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    let (status, body) = call(router(future), post_with_token("/api/launch")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "conflict");
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn settings_patch_persists_p1_fields_and_validates_ranges() {
    let root = unique_root("settings-p1");
    std::fs::write(
        root.join("settings.json"),
        r#"{"schema_version":1,"current_instance":"Default","instances":{"Default":{"name":"Default","game_folder":"C:/Game","config_folder":"C:/Config","local_folder":"C:/Mods","workshop_folder":"C:/Workshop"}}}"#,
    )
    .expect("预置设置");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);
    let (status, body) = call(
        app.clone(),
        patch_json_with_token(
            r#"{"run_args":"-logfile p1.log","launch_via_steam_protocol":true,"auto_run_todds_before_launch":true,"backup_saves_on_launch":true,"auto_backup_retention_count":-1,"max_backups":5,"clear_moves_dlc":true}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["run_args"], "-logfile p1.log");
    assert_eq!(body["launch_via_steam_protocol"], true);
    assert_eq!(body["auto_run_todds_before_launch"], true);
    assert_eq!(body["backup_saves_on_launch"], true);
    assert_eq!(body["auto_backup_retention_count"], -1);
    assert_eq!(body["max_backups"], 5);
    assert_eq!(body["clear_moves_dlc"], true);

    let saved: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("settings.json")).expect("读 settings.json"),
    )
    .expect("设置是 JSON");
    assert_eq!(saved["instances"]["Default"]["run_args"], "-logfile p1.log");
    assert_eq!(
        saved["instances"]["Default"]["launch_via_steam_protocol"],
        true
    );
    assert_eq!(saved["auto_run_todds_before_launch"], true);
    assert_eq!(saved["backup_saves_on_launch"], true);
    assert_eq!(saved["auto_backup_retention_count"], -1);
    assert_eq!(saved["max_backups"], 5);
    assert_eq!(saved["clear_moves_dlc"], true);

    let before = std::fs::read_to_string(root.join("settings.json")).expect("设置仍在");
    for bad in [
        r#"{"auto_backup_retention_count":-2}"#,
        r#"{"auto_backup_retention_count":1000}"#,
        r#"{"max_backups":0}"#,
        r#"{"max_backups":101}"#,
        r#"{"backup_saves_on_launch":"yes"}"#,
        r#"{"run_args":123}"#,
    ] {
        let (status, response) = call(app.clone(), patch_json_with_token(bad)).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "body={bad} 响应：{response}"
        );
        assert_eq!(response["code"], "invalid_request");
    }
    assert_eq!(
        std::fs::read_to_string(root.join("settings.json")).expect("设置仍在"),
        before,
        "非法请求不得改盘"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn apply_rotates_mods_config_backups_by_max_backups() {
    let root = unique_root("apply-rotate");
    std::fs::write(
        root.join("settings.json"),
        r#"{"schema_version":1,"max_backups":2}"#,
    )
    .expect("预置 max_backups");
    let config_dir = root.join("config");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    let mods_config = config_dir.join("ModsConfig.xml");
    std::fs::write(
        &mods_config,
        include_str!("../../core/tests/fixtures/mods_config/ModsConfig.xml"),
    )
    .expect("写 ModsConfig.xml");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![
        listed("C:/mods/Bob.Tools", "Bob.Tools", "Tools", true),
        listed("C:/mods/Carol.Core", "Carol.Core", "Core", true),
    ]);
    state.set_active_order(vec![
        PathBuf::from("C:/mods/Carol.Core"),
        PathBuf::from("C:/mods/Bob.Tools"),
    ]);
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config: mods_config.clone(),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    let app = router(state);

    for round in 0..3 {
        let (status, body) = call(app.clone(), post_with_token("/api/sort/apply")).await;
        assert_eq!(status, StatusCode::ACCEPTED, "round={round} {body}");
        let task_id = body["task_id"].as_str().expect("task_id").to_string();
        let task = wait_for_task(app.clone(), &task_id).await;
        assert_eq!(task["status"], "succeeded", "round={round} {task}");
    }

    let backups = std::fs::read_dir(root.join("backups").join("mods_config"))
        .expect("备份目录应存在")
        .count();
    assert_eq!(backups, 2, "max_backups=2 应只保留最近 2 份备份");
    let text = std::fs::read_to_string(&mods_config).expect("读回 ModsConfig.xml");
    assert!(text.find("carol.core") < text.find("bob.tools"));
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn apply_with_empty_active_fails_instead_of_writing_all_mods() {
    let root = unique_root("apply-empty");
    let config_dir = root.join("config");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    let mods_config = config_dir.join("ModsConfig.xml");
    let original = include_str!("../../core/tests/fixtures/mods_config/ModsConfig.xml");
    std::fs::write(&mods_config, original).expect("写 ModsConfig.xml");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![
        listed("C:/mods/Bob.Tools", "Bob.Tools", "Tools", true),
        listed("C:/mods/Carol.Core", "Carol.Core", "Core", true),
    ]);
    state.set_active_order(Vec::new());
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config: mods_config.clone(),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    let app = router(state);
    let (status, body) = call(app.clone(), post_with_token("/api/sort/apply")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task_id = body["task_id"].as_str().expect("task_id").to_string();
    let task = wait_for_task(app, &task_id).await;
    assert_eq!(task["status"], "failed", "{task}");
    assert_eq!(
        std::fs::read_to_string(&mods_config).expect("文件仍在"),
        original,
        "空激活列表不得把全部模组写回磁盘"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn mods_import_parses_modsconfig_and_save_without_writing_disk() {
    let root = unique_root("mods-import");
    let config_dir = root.join("config");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    let mods_config = config_dir.join("ModsConfig.xml");
    let original = r#"<ModsConfigData><version>1.5</version><activeMods><li>Bob.Tools</li></activeMods><knownExpansions/></ModsConfigData>"#;
    std::fs::write(&mods_config, original).expect("写 ModsConfig.xml");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let mut broken = listed("C:/mods/Broken.Mod", "Broken.Mod", "Broken", false);
    broken.invalid_reason = Some(riman_core::InvalidReason::MissingName);
    state.set_mods(vec![
        listed("C:/mods/Bob.Tools", "Bob.Tools", "Tools", true),
        listed("C:/mods/Carol.Core", "Carol.Core", "Core", true),
        broken,
    ]);
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config: mods_config.clone(),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    let app = router(state);

    let body = serde_json::json!({
        "format": "modsconfig",
        "content": "<ModsConfigData><version>1.5</version><activeMods><li>Bob.Tools</li><li>Broken.Mod</li><li>Missing.Mod</li></activeMods><knownExpansions/></ModsConfigData>"
    })
    .to_string();
    let (status, summary) =
        call(app.clone(), post_json_with_token("/api/mods/import", &body)).await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(summary["active"], serde_json::json!(["C:-mods-Bob.Tools"]));
    assert_eq!(
        summary["inactive"],
        serde_json::json!(["C:-mods-Carol.Core", "C:-mods-Broken.Mod"])
    );
    assert_eq!(summary["missing"], serde_json::json!(["Missing.Mod"]));
    assert_eq!(summary["skipped"], serde_json::json!(["Broken.Mod"]));
    assert_eq!(summary["changed"], true, "激活顺序变化时 changed=true");
    assert_eq!(summary["mode"], "replace");
    assert_eq!(summary["appended"], serde_json::json!([]));
    assert_eq!(summary["already_active"], serde_json::json!([]));
    assert_eq!(
        summary["missing_items"],
        serde_json::json!([{ "package_id": "Missing.Mod", "name": null, "published_file_id": null }])
    );
    assert_eq!(
        std::fs::read_to_string(&mods_config).expect("文件仍在"),
        original,
        "导入只改内存激活顺序，不写 ModsConfig.xml"
    );

    let save_body = serde_json::json!({
        "format": "save",
        "content": "<savegame><meta><modIds><li>Carol.Core</li><li>Broken.Mod</li></modIds></meta></savegame>"
    })
    .to_string();
    let (status, summary) = call(
        app.clone(),
        post_json_with_token("/api/mods/import", &save_body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(summary["active"], serde_json::json!(["C:-mods-Carol.Core"]));
    assert_eq!(summary["skipped"], serde_json::json!(["Broken.Mod"]));
    assert_eq!(summary["changed"], true);
    let (_, active) = call(app.clone(), get_with_token("/api/mods?list=active")).await;
    assert_eq!(active["items"][0]["package_id"], "Carol.Core");

    // 再次导入同一列表：不改变激活顺序，changed=false。
    let (status, summary) = call(
        app.clone(),
        post_json_with_token("/api/mods/import", &save_body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(summary["changed"], false, "{summary}");

    // 原始字节上传：跳过 JSON 文本与 64 MB 默认请求体限制，流式读取 meta/modIds，
    // 存档正文里同名的嵌套 `<modIds>` 不影响结果。
    let save_bytes = "<savegame><game><pawn><modIds><li>Fake.Mod</li></modIds></pawn></game>\
                      <meta><modIds><li>Bob.Tools</li><li>Carol.Core</li></modIds></meta></savegame>";
    let upload = Request::builder()
        .method("POST")
        .uri("/api/mods/import/upload?format=save")
        .header("x-riman-token", TOKEN)
        .header("content-type", "application/octet-stream")
        .body(Body::from(save_bytes))
        .expect("构造上传请求");
    let (status, summary) = call(app.clone(), upload).await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(
        summary["active"],
        serde_json::json!(["C:-mods-Bob.Tools", "C:-mods-Carol.Core"])
    );
    assert_eq!(summary["changed"], true);
    for path in [
        "/api/mods/import/upload",
        "/api/mods/import/upload?format=zip",
        "/api/mods/import/upload?format=save",
    ] {
        let body = if path.ends_with("format=save") {
            "<savegame><meta>"
        } else {
            "<savegame/>"
        };
        let request = Request::builder()
            .method("POST")
            .uri(path)
            .header("x-riman-token", TOKEN)
            .header("content-type", "application/octet-stream")
            .body(Body::from(body))
            .expect("构造上传请求");
        let (status, response) = call(app.clone(), request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path} 响应：{response}");
        assert_eq!(response["code"], "invalid_request");
    }

    for bad in [
        r#"{"format":"zip","content":"x"}"#,
        r#"{"format":"save","content":"<savegame><meta>"}"#,
        r#"{"format":"modsconfig"}"#,
        r#"[]"#,
    ] {
        let (status, response) =
            call(app.clone(), post_json_with_token("/api/mods/import", bad)).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "body={bad} 响应：{response}"
        );
        assert_eq!(response["code"], "invalid_request");
    }
    assert_eq!(
        std::fs::read_to_string(&mods_config).expect("文件仍在"),
        original
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn mods_import_upload_accepts_save_larger_than_default_body_limit() {
    let root = unique_root("mods-import-upload-large");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![
        listed("C:/mods/Bob.Tools", "Bob.Tools", "Tools", true),
        listed("C:/mods/Carol.Core", "Carol.Core", "Core", true),
    ]);
    let app = router(state);

    let mut save = String::with_capacity(66 * 1024 * 1024);
    save.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?><savegame><game>");
    let chunk = "<pawn><id>1</id><label>noise</label></pawn>\n";
    while save.len() < 65 * 1024 * 1024 {
        save.push_str(chunk);
    }
    save.push_str("</game><meta><modIds><li>Carol.Core</li></modIds></meta></savegame>");
    assert!(
        save.len() > 64 * 1024 * 1024,
        "用例要覆盖默认 64 MB 请求体上限"
    );

    let request = Request::builder()
        .method("POST")
        .uri("/api/mods/import/upload?format=save")
        .header("x-riman-token", TOKEN)
        .header("content-type", "application/octet-stream")
        .body(Body::from(save))
        .expect("构造上传请求");
    let (status, summary) = call(app, request).await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(summary["active"], serde_json::json!(["C:-mods-Carol.Core"]));
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn mods_export_renders_active_order_without_rewriting_file() {
    let root = unique_root("mods-export");
    let config_dir = root.join("config");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    let mods_config = config_dir.join("ModsConfig.xml");
    let original = r#"<?xml version="1.0" encoding="utf-8"?>
<ModsConfigData><version>1.5.4104 rev1105</version><activeMods><li>Old.Mod</li></activeMods><knownExpansions><li>ludeon.rimworld.royalty</li></knownExpansions></ModsConfigData>"#;
    std::fs::write(&mods_config, original).expect("写 ModsConfig.xml");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![
        listed("C:/mods/Bob.Tools", "Bob.Tools", "Tools", true),
        listed("C:/mods/Carol.Core", "Carol.Core", "Core", true),
    ]);
    state.set_active_order(vec![
        PathBuf::from("C:/mods/Carol.Core"),
        PathBuf::from("C:/mods/Bob.Tools"),
    ]);
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config: mods_config.clone(),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    let app = router(state);
    let (status, body) = call(app, get_with_token("/api/mods/export")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let content = body["content"].as_str().expect("content");
    assert!(content.contains("1.5.4104 rev1105"), "{content}");
    assert!(content.contains("ludeon.rimworld.royalty"), "{content}");
    assert!(
        content.contains("carol.core") && content.contains("bob.tools"),
        "导出应写规范小写 packageId：{content}"
    );
    assert!(
        content.find("carol.core") < content.find("bob.tools"),
        "{content}"
    );
    assert!(
        !content.contains("Carol.Core") && !content.contains("Bob.Tools"),
        "{content}"
    );
    assert!(!content.contains("Old.Mod"), "{content}");
    assert_eq!(
        std::fs::read_to_string(&mods_config).expect("文件仍在"),
        original,
        "导出不得改写实例 ModsConfig.xml"
    );

    // 无实例 / 文件时也能从当前激活顺序生成最小配置。
    let fallback_root = unique_root("mods-export-fallback");
    let fallback = AppState::with_token(Paths::from_root(fallback_root.clone()), Token::new(TOKEN));
    fallback.set_mods(vec![listed(
        "C:/mods/Bob.Tools",
        "Bob.Tools",
        "Tools",
        true,
    )]);
    let (status, body) = call(router(fallback), get_with_token("/api/mods/export")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let content = body["content"].as_str().expect("content");
    assert!(content.contains("<version>1.5</version>"), "{content}");
    assert!(content.contains("bob.tools"), "{content}");
    assert!(!content.contains("Bob.Tools"), "{content}");
    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&fallback_root).ok();
}

#[tokio::test]
async fn mods_import_append_share_and_missing_items() {
    let root = unique_root("mods-append-share");
    let config_dir = root.join("config");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    let mods_config = config_dir.join("ModsConfig.xml");
    let original = r#"<ModsConfigData><version>1.5</version><activeMods><li>Carol.Core</li></activeMods><knownExpansions/></ModsConfigData>"#;
    std::fs::write(&mods_config, original).expect("写 ModsConfig.xml");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let mut harmony = listed(
        "C:/mods/Harmony",
        "Brrainz.Harmony",
        "Harmony | Core \\ Test",
        true,
    );
    harmony.published_file_id = Some("2009463077".to_string());
    let local = listed("C:/mods/Local", "local.mod", "Local Mod", true);
    let barn = listed("C:/mods/Barn", "bob.tools", "Bob Tools", true);
    let carol = listed("C:/mods/Carol", "carol.core", "Carol Core", true);
    let mut broken = listed("C:/mods/Broken", "broken.mod", "Broken Mod", false);
    broken.invalid_reason = Some(riman_core::InvalidReason::MissingName);
    let dave = listed("C:/mods/Dave", "dave.mod", "Dave Mod", true);
    state.set_mods(vec![carol, barn, dave, harmony, local, broken]);
    state.set_active_order(vec![
        PathBuf::from("C:/mods/Carol"),
        PathBuf::from("C:/mods/Harmony"),
        PathBuf::from("C:/mods/Local"),
    ]);
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config: mods_config.clone(),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    let app = router(state);

    // 导出分享清单：保持激活顺序，带工坊链接或 `-`，名称中的竖线 / 反斜杠转义。
    let (status, body) = call(app.clone(), get_with_token("/api/mods/export?format=share")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let share_export = body["content"].as_str().expect("content");
    assert_eq!(
        share_export,
        "# riman-share-list v1\n- Carol Core | carol.core | -\n- Harmony \\| Core \\\\ Test | Brrainz.Harmony | https://steamcommunity.com/sharedfiles/filedetails/?id=2009463077\n- Local Mod | local.mod | -\n"
    );
    assert_eq!(
        std::fs::read_to_string(&mods_config).expect("文件仍在"),
        original
    );

    // 分享清单追加：保留已有顺序，已激活进 already_active，未激活按导入顺序追加。
    let append_content = "# riman-share-list v1\n- Bob Tools | bob.tools | 111\n- Carol Core | carol.core | https://steamcommunity.com/sharedfiles/filedetails/?id=222\n- Broken Mod | broken.mod | 333\n- Ghost Mod | ghost.mod | 444\n- No Id | noid.mod | -\n- Bob Tools | bob.tools | 999\n";
    let body = serde_json::json!({
        "format": "share",
        "content": append_content,
        "mode": "append"
    })
    .to_string();
    let (status, summary) =
        call(app.clone(), post_json_with_token("/api/mods/import", &body)).await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(summary["mode"], "append");
    assert_eq!(
        summary["active"],
        serde_json::json!([
            "C:-mods-Carol",
            "C:-mods-Harmony",
            "C:-mods-Local",
            "C:-mods-Barn"
        ])
    );
    assert_eq!(summary["appended"], serde_json::json!(["C:-mods-Barn"]));
    assert_eq!(
        summary["already_active"],
        serde_json::json!(["C:-mods-Carol"])
    );
    assert_eq!(
        summary["missing"],
        serde_json::json!(["ghost.mod", "noid.mod"])
    );
    assert_eq!(summary["skipped"], serde_json::json!(["broken.mod"]));
    assert_eq!(
        summary["missing_items"],
        serde_json::json!([
            { "package_id": "ghost.mod", "name": "Ghost Mod", "published_file_id": "444" },
            { "package_id": "noid.mod", "name": "No Id", "published_file_id": null }
        ])
    );
    assert_eq!(summary["changed"], true);
    assert!(
        !summary.to_string().contains("C:/mods"),
        "响应不含真实路径：{summary}"
    );
    let (_, active) = call(app.clone(), get_with_token("/api/mods?list=active")).await;
    assert_eq!(
        active["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|item| item["package_id"].as_str().unwrap_or_default())
            .collect::<Vec<_>>(),
        vec!["carol.core", "Brrainz.Harmony", "local.mod", "bob.tools"]
    );
    assert_eq!(
        std::fs::read_to_string(&mods_config).expect("文件仍在"),
        original
    );

    // 再追加同一份清单：无变化且 changed=false；已激活项去重。
    let (status, summary) =
        call(app.clone(), post_json_with_token("/api/mods/import", &body)).await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(summary["changed"], false);
    assert_eq!(summary["appended"], serde_json::json!([]));
    assert_eq!(
        summary["already_active"],
        serde_json::json!(["C:-mods-Barn", "C:-mods-Carol"])
    );

    // 上传接口同样支持 share + append。
    let upload_share =
        "# riman-share-list v1\n- Dave Mod | dave.mod | 555\n- Broken Mod | broken.mod | 333\n";
    let request = Request::builder()
        .method("POST")
        .uri("/api/mods/import/upload?format=share&mode=append")
        .header("x-riman-token", TOKEN)
        .header("content-type", "text/plain")
        .body(Body::from(upload_share))
        .expect("构造上传请求");
    let (status, summary) = call(app.clone(), request).await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(summary["appended"], serde_json::json!(["C:-mods-Dave"]));
    assert_eq!(summary["changed"], true);
    assert_eq!(summary["missing"], serde_json::json!([]));

    // 默认 replace 的分享导入：按清单顺序替换激活列表。
    let replace_body = serde_json::json!({
        "format": "share",
        "content": "# riman-share-list v1\n- Dave Mod | dave.mod | 555\n- Bob Tools | bob.tools | 111\n"
    })
    .to_string();
    let (status, summary) = call(
        app.clone(),
        post_json_with_token("/api/mods/import", &replace_body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert_eq!(summary["mode"], "replace");
    assert_eq!(summary["appended"], serde_json::json!([]));
    assert_eq!(summary["already_active"], serde_json::json!([]));
    assert_eq!(
        summary["active"],
        serde_json::json!(["C:-mods-Dave", "C:-mods-Barn"])
    );

    // 非法 mode / 空分享清单 / 非法导出格式：400，且不改激活状态。
    let bad_bodies = [
        serde_json::json!({
            "format": "share",
            "content": "# riman-share-list v1\n- Only | a.mod | -\n",
            "mode": "merge"
        })
        .to_string(),
        serde_json::json!({
            "format": "share",
            "content": "# riman-share-list v1\n- Only | a.mod | -\n",
            "mode": 1
        })
        .to_string(),
        serde_json::json!({
            "format": "share",
            "content": "# riman-share-list v1\n\nno entries"
        })
        .to_string(),
    ];
    for bad in &bad_bodies {
        let (status, response) =
            call(app.clone(), post_json_with_token("/api/mods/import", bad)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body={bad}: {response}");
        assert_eq!(response["code"], "invalid_request");
    }
    for path in [
        "/api/mods/import/upload?format=share&mode=merge",
        "/api/mods/import/upload?format=share",
    ] {
        let body = if path.ends_with("format=share") {
            ""
        } else {
            "- x | a.mod | -"
        };
        let request = Request::builder()
            .method("POST")
            .uri(path)
            .header("x-riman-token", TOKEN)
            .header("content-type", "text/plain")
            .body(Body::from(body))
            .expect("构造上传请求");
        let (status, response) = call(app.clone(), request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {response}");
        assert_eq!(response["code"], "invalid_request");
    }
    let (status, response) = call(app.clone(), get_with_token("/api/mods/export?format=zip")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
    assert_eq!(response["code"], "invalid_request");
    let (_, active) = call(app.clone(), get_with_token("/api/mods?list=active")).await;
    assert_eq!(
        active["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|item| item["package_id"].as_str().unwrap_or_default())
            .collect::<Vec<_>>(),
        vec!["dave.mod", "bob.tools"]
    );
    assert_eq!(
        std::fs::read_to_string(&mods_config).expect("文件仍在"),
        original
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn saves_list_detail_and_readonly_contract() {
    let root = unique_root("saves-view");
    let config_dir = root.join("config");
    let saves_dir = root.join("Saves");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    std::fs::create_dir_all(&saves_dir).expect("建 Saves 目录");
    let mods_config = config_dir.join("ModsConfig.xml");
    let original_config = r#"<ModsConfigData><version>1.5</version><activeMods><li>bd.Tools</li></activeMods><knownExpansions/></ModsConfigData>"#;
    std::fs::write(&mods_config, original_config).expect("写 ModsConfig.xml");

    let colony_path = saves_dir.join("Colony (Permadeath).rws");
    let colony_xml = concat!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><savegame><meta>",
        "<gameVersion>1.5.4243</gameVersion>",
        "<modIds><li>ludeon.rimworld</li><li>brrainz.harmony</li>",
        "<li>ghost.mod</li><li>broken.mod</li><li>bob.tools</li></modIds>",
        "<modNames><li>Core Save</li><li>Harmony Save</li><li>Ghost Name</li>",
        "<li>Broken Save</li><li>Tools Save</li></modNames>",
        "</meta><game><big>ignored</big></game></savegame>"
    );
    std::fs::write(&colony_path, colony_xml).expect("写 Colony 存档");
    let alpha_path = saves_dir.join("Alpha.rws");
    std::fs::write(
        &alpha_path,
        "<savegame><meta><gameVersion>1.6</gameVersion><modIds/></meta><game/></savegame>",
    )
    .expect("写 Alpha 存档");
    let broken_path = saves_dir.join("Broken.rws");
    std::fs::write(&broken_path, "<savegame><meta>").expect("写损坏存档");
    let huge_path = saves_dir.join("HugeMeta.rws");
    let mut huge = Vec::with_capacity(9 * 1024 * 1024);
    huge.extend_from_slice(b"<savegame><meta><gameVersion>1.5</gameVersion>");
    huge.resize(9 * 1024 * 1024, b' ');
    std::fs::write(&huge_path, huge).expect("写超大 meta 存档");
    std::fs::write(saves_dir.join("notes.txt"), "ignored").expect("写非 rws 文件");
    std::fs::create_dir_all(saves_dir.join("nested.rws")).expect("建同名目录");
    std::fs::write(saves_dir.join("a..b.rws"), colony_xml).expect("写非法文件名");

    let set_modified = |path: &std::path::Path, secs: u64| {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .expect("打开存档以设置时间");
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
            .expect("设置修改时间");
    };
    set_modified(&colony_path, 1_766_000_000);
    set_modified(&alpha_path, 1_766_000_100);
    set_modified(&broken_path, 1_766_000_200);
    set_modified(&huge_path, 1_766_000_300);
    let colony_bytes_before = std::fs::read(&colony_path).expect("读存档字节");
    let colony_mtime_before = std::fs::metadata(&colony_path)
        .and_then(|meta| meta.modified())
        .expect("读 mtime");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![
        listed("C:/mods/Core", "ludeon.rimworld", "Core", true),
        listed("C:/mods/Harmony", "brrainz.harmony", "Harmony", true),
        listed("C:/mods/Tools", "bob.tools", "Tools", true),
        listed("C:/mods/Extra", "extra.mod", "Extra", true),
        listed("C:/mods/Broken", "broken.mod", "Broken", false),
    ]);
    state.set_active_order(vec![
        PathBuf::from("C:/mods/Tools"),
        PathBuf::from("C:/mods/Core"),
        PathBuf::from("C:/mods/Extra"),
    ]);
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config: mods_config.clone(),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    let app = router(state);

    let (status, body) = call(app.clone(), get_with_token("/api/saves")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["available"], true);
    let text = body.to_string();
    assert!(
        !text.contains(&root.display().to_string()),
        "响应不得包含绝对路径：{text}"
    );
    let items = body["items"].as_array().expect("items");
    assert_eq!(items.len(), 2, "{body}");
    assert_eq!(items[0]["id"], "Alpha.rws");
    assert_eq!(items[0]["name"], "Alpha");
    assert_eq!(items[0]["colony"], "Alpha");
    assert_eq!(items[0]["modified_at"], 1_766_000_100);
    assert_eq!(items[0]["game_version"], "1.6");
    assert_eq!(items[0]["mod_count"], 0);
    assert_eq!(items[1]["id"], "Colony (Permadeath).rws");
    assert_eq!(items[1]["name"], "Colony (Permadeath)");
    assert_eq!(items[1]["colony"], "Colony");
    assert_eq!(items[1]["modified_at"], 1_766_000_000);
    assert_eq!(
        items[1]["size"],
        std::fs::metadata(&colony_path).expect("metadata").len()
    );
    assert_eq!(items[1]["game_version"], "1.5.4243");
    assert_eq!(items[1]["mod_count"], 5);
    assert!(items.iter().all(|item| item.get("path").is_none()));

    // 详情：四组分类、去重保序、active_order 与 extra_active_count。
    let (status, detail) = call(
        app.clone(),
        get_with_token("/api/saves/detail?id=Colony%20(Permadeath).rws"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let detail_text = detail.to_string();
    assert!(
        !detail_text.contains(&root.display().to_string()),
        "详情不得包含绝对路径：{detail_text}"
    );
    assert_eq!(detail["id"], "Colony (Permadeath).rws");
    assert_eq!(detail["name"], "Colony (Permadeath)");
    assert_eq!(detail["colony"], "Colony");
    assert_eq!(detail["modified_at"], 1_766_000_000);
    assert_eq!(detail["game_version"], "1.5.4243");
    assert_eq!(detail["mod_count"], 5);
    assert_eq!(
        detail["active_order"],
        serde_json::json!(["C:-mods-Core", "C:-mods-Harmony", "C:-mods-Tools"])
    );
    assert_eq!(detail["extra_active_count"], 1);
    let mods = detail["mods"].as_array().expect("mods");
    assert_eq!(mods.len(), 5);
    assert_eq!(mods[0]["package_id"], "ludeon.rimworld");
    assert_eq!(mods[0]["name"], "Core");
    assert_eq!(mods[0]["path_hash"], "C:-mods-Core");
    assert_eq!(mods[0]["group"], "order_changed");
    assert_eq!(mods[0]["invalid"], false);
    assert_eq!(mods[1]["package_id"], "brrainz.harmony");
    assert_eq!(mods[1]["name"], "Harmony");
    assert_eq!(mods[1]["path_hash"], "C:-mods-Harmony");
    assert_eq!(mods[1]["group"], "disabled");
    assert_eq!(mods[2]["package_id"], "ghost.mod");
    assert_eq!(mods[2]["name"], "Ghost Name");
    assert_eq!(mods[2]["path_hash"], Value::Null);
    assert_eq!(mods[2]["group"], "missing");
    assert_eq!(mods[2]["invalid"], false);
    assert_eq!(mods[3]["package_id"], "broken.mod");
    assert_eq!(mods[3]["name"], "Broken");
    assert_eq!(mods[3]["path_hash"], "C:-mods-Broken");
    assert_eq!(mods[3]["group"], "missing");
    assert_eq!(mods[3]["invalid"], true);
    assert_eq!(mods[4]["package_id"], "bob.tools");
    assert_eq!(mods[4]["name"], "Tools");
    assert_eq!(mods[4]["group"], "order_changed");

    // 只读契约：.rws 字节与 mtime、ModsConfig.xml 都不变。
    assert_eq!(
        std::fs::read(&colony_path).expect("读存档字节"),
        colony_bytes_before
    );
    assert_eq!(
        std::fs::metadata(&colony_path)
            .and_then(|meta| meta.modified())
            .expect("读 mtime"),
        colony_mtime_before
    );
    assert_eq!(
        std::fs::read_to_string(&mods_config).expect("读 ModsConfig"),
        original_config
    );

    // 前端 applySaveOrder 最终走既有 setActive：接受 active_order，只改内存。
    let body = serde_json::json!({ "active": detail["active_order"] }).to_string();
    let (status, active) = call(app.clone(), post_json_with_token("/api/mods/active", &body)).await;
    assert_eq!(status, StatusCode::OK, "{active}");
    assert_eq!(
        active["active"],
        serde_json::json!(["C:-mods-Core", "C:-mods-Harmony", "C:-mods-Tools"])
    );
    assert_eq!(
        std::fs::read_to_string(&mods_config).expect("读 ModsConfig"),
        original_config
    );

    // 非法 / 不存在 / 损坏 / 超限的错误口径。
    for bad in [
        "/api/saves/detail",
        "/api/saves/detail?id=",
        "/api/saves/detail?id=..%2Fsecret.rws",
        "/api/saves/detail?id=a%5Cb.rws",
        "/api/saves/detail?id=a..b.rws",
        "/api/saves/detail?id=notes.txt",
    ] {
        let (status, response) = call(app.clone(), get_with_token(bad)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {response}");
        assert_eq!(response["code"], "invalid_request", "{bad}: {response}");
        assert!(!response.to_string().contains(&root.display().to_string()));
    }
    let (status, response) = call(
        app.clone(),
        get_with_token("/api/saves/detail?id=Missing.rws"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{response}");
    assert_eq!(response["code"], "not_found");
    for bad in ["Broken.rws", "HugeMeta.rws"] {
        let (status, response) = call(
            app.clone(),
            get_with_token(&format!("/api/saves/detail?id={bad}")),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{bad}: {response}"
        );
        assert_eq!(response["code"], "parse_error", "{bad}: {response}");
        assert!(!response.to_string().contains(&root.display().to_string()));
    }

    // 无当前实例 / Saves 不存在：列表返回 available=false, items=[]，不 500。
    let no_instance = AppState::with_token(
        Paths::from_root(unique_root("saves-no-instance")),
        Token::new(TOKEN),
    );
    let (status, body) = call(router(no_instance), get_with_token("/api/saves")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, serde_json::json!({ "available": false, "items": [] }));

    let missing_saves_root = unique_root("saves-missing-dir");
    let missing_saves_config = missing_saves_root.join("config");
    std::fs::create_dir_all(&missing_saves_config).expect("建配置目录");
    let missing_state = AppState::with_token(
        Paths::from_root(missing_saves_root.clone()),
        Token::new(TOKEN),
    );
    missing_state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: missing_saves_config.clone(),
        mods_config: missing_saves_config.join("ModsConfig.xml"),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    let (status, body) = call(router(missing_state), get_with_token("/api/saves")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, serde_json::json!({ "available": false, "items": [] }));
    let (status, response) = call(
        router(AppState::with_token(
            Paths::from_root(missing_saves_root.clone()),
            Token::new(TOKEN),
        )),
        get_with_token("/api/saves/detail?id=Alpha.rws"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{response}");

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&missing_saves_root).ok();
}

#[tokio::test]
async fn check_reports_active_and_inactive_mod_problems_without_paths() {
    let root = unique_root("check-report");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));

    let mut owner = listed("C:/secret/Owner", "owner.mod", "Owner", true);
    {
        let about = owner.about.as_mut().expect("构造的模组带 About");
        about.rules.dependencies.push(riman_core::ModDependency {
            package_id: PackageId::new("local.mod"),
            display_name: Some("Local".to_string()),
            workshop_url: None,
            alternative_package_ids: Vec::new(),
        });
        about.rules.dependencies.push(riman_core::ModDependency {
            package_id: PackageId::new("absent.mod"),
            display_name: None,
            workshop_url: None,
            alternative_package_ids: Vec::new(),
        });
        about
            .rules
            .incompatible_with
            .push(PackageId::new("other.mod"));
    }
    let mut active_second = listed("C:/secret/Active2", "active2.mod", "Active2", true);
    active_second
        .about
        .as_mut()
        .expect("构造的模组带 About")
        .rules
        .load_after
        .push(PackageId::new("owner.mod"));
    let local = listed("C:/secret/Local", "local.mod", "Local", true);
    let other = listed("C:/secret/Other", "other.mod", "Other", true);
    let mut inactive = listed("C:/secret/Inactive", "inactive.mod", "Inactive", true);
    inactive
        .about
        .as_mut()
        .expect("构造的模组带 About")
        .rules
        .dependencies
        .push(riman_core::ModDependency {
            package_id: PackageId::new("missing.mod"),
            display_name: None,
            workshop_url: None,
            alternative_package_ids: Vec::new(),
        });
    let duplicate = listed("C:/secret/Zdup", "owner.mod", "DupOwner", true);
    let mut broken = listed("C:/secret/Broken", "broken.mod", "Broken", false);
    broken.about = None;
    broken.invalid_reason = Some(riman_core::InvalidReason::BrokenXml {
        message: "bad xml".to_string(),
    });

    state.set_mods(vec![
        owner,
        active_second,
        local,
        other,
        inactive,
        duplicate,
        broken,
    ]);
    state.set_active_order(vec![
        PathBuf::from("C:/secret/Active2"),
        PathBuf::from("C:/secret/Owner"),
        PathBuf::from("C:/secret/Ghost"),
    ]);

    let (status, body) = call(router(state), get_with_token("/api/check")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["active_mods"], 2);
    assert_eq!(body["inactive_mods"], 5);
    assert_eq!(body["unknown_active_paths"], 1);
    assert_eq!(body["cycles"], serde_json::json!([]));

    let missing = body["missing_dependencies"]
        .as_array()
        .expect("missing_dependencies 是数组");
    assert_eq!(missing.len(), 3);
    let owner_local = missing
        .iter()
        .find(|item| {
            item["owner_package_id"] == "owner.mod" && item["declared_package_id"] == "local.mod"
        })
        .expect("活动模组依赖未活动本地模组");
    assert_eq!(owner_local["kind"], "not_active");
    assert_eq!(owner_local["owner_active"], true);
    assert_eq!(owner_local["owner_id"], "C:-secret-Owner");
    assert_eq!(owner_local["resolved_package_id"], "local.mod");
    assert_eq!(owner_local["resolved_id"], "C:-secret-Local");
    assert_eq!(owner_local["declared_name"], "Local");

    let owner_absent = missing
        .iter()
        .find(|item| {
            item["owner_package_id"] == "owner.mod" && item["declared_package_id"] == "absent.mod"
        })
        .expect("活动模组缺失依赖");
    assert_eq!(owner_absent["kind"], "not_installed");
    assert_eq!(owner_absent["owner_active"], true);
    assert!(owner_absent["resolved_id"].is_null());

    let inactive_missing = missing
        .iter()
        .find(|item| item["owner_package_id"] == "inactive.mod")
        .expect("未活动模组依赖缺失也应报告");
    assert_eq!(inactive_missing["kind"], "not_installed");
    assert_eq!(inactive_missing["owner_active"], false);
    assert_eq!(inactive_missing["owner_id"], "C:-secret-Inactive");

    let incompatibilities = body["incompatibilities"]
        .as_array()
        .expect("incompatibilities 是数组");
    assert_eq!(incompatibilities.len(), 1);
    assert_eq!(incompatibilities[0]["both_active"], false);
    let pair = [
        incompatibilities[0]["left_package_id"]
            .as_str()
            .unwrap_or_default(),
        incompatibilities[0]["right_package_id"]
            .as_str()
            .unwrap_or_default(),
    ];
    assert!(pair.contains(&"owner.mod") && pair.contains(&"other.mod"));

    let order = body["load_order_violations"]
        .as_array()
        .expect("load_order_violations 是数组");
    assert_eq!(order.len(), 1);
    assert_eq!(order[0]["owner_package_id"], "active2.mod");
    assert_eq!(order[0]["target_package_id"], "owner.mod");
    assert_eq!(order[0]["kind"], "load_after");

    let invalid = body["invalid_mods"]
        .as_array()
        .expect("invalid_mods 是数组");
    assert_eq!(invalid.len(), 1);
    assert_eq!(invalid[0]["id"], "C:-secret-Broken");
    assert_eq!(invalid[0]["reason"], "broken.xml");
    assert_eq!(invalid[0]["active"], false);

    let duplicates = body["duplicate_packages"]
        .as_array()
        .expect("duplicate_packages 是数组");
    assert_eq!(duplicates.len(), 1);
    assert_eq!(duplicates[0]["package_id"], "owner.mod");
    assert_eq!(duplicates[0]["kept_id"], "C:-secret-Owner");
    assert_eq!(duplicates[0]["duplicate_id"], "C:-secret-Zdup");
    assert_eq!(duplicates[0]["kept_active"], true);
    assert_eq!(duplicates[0]["duplicate_active"], false);

    assert_eq!(body["error_count"], 3);
    assert_eq!(body["warning_count"], 5);
    assert_eq!(body["info_count"], 1);
    assert_eq!(body["total_issues"], 9);
    assert!(body["game_version"].is_null());
    assert_eq!(body["version_issues"], serde_json::json!([]));
    assert_eq!(body["config_issues"].as_array().map(Vec::len), Some(1));
    assert_eq!(body["config_issues"][0]["code"], "game_version_unknown");
    assert_eq!(body["config_issues"][0]["severity"], "info");

    let serialized = body.to_string();
    assert!(
        !serialized.contains("C:/secret") && !serialized.contains("Ghost"),
        "检查结果不得泄露真实路径：{serialized}"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn check_reports_version_and_config_issues_classified_without_paths() {
    let root = unique_root("check-classified");
    let dbs = root.join("dbs");
    std::fs::create_dir_all(dbs.join("UseThisInstead")).expect("建替换库目录");
    std::fs::write(
        dbs.join("ModIdsToFix.xml"),
        "<modIds><li>Beta.Exempt</li></modIds>",
    )
    .expect("写免版本警告");
    std::fs::write(
        dbs.join("UseThisInstead").join("replacements.json.gz"),
        serde_json::json!({
            "version": "1",
            "rules": [{
                "oldWorkshopId": "111",
                "newName": "Alpha Fixed",
                "newAuthor": "fixer",
                "newPackageId": "Alpha.Fixed",
                "newWorkshopId": "900",
                "newVersions": ["1.6"]
            }]
        })
        .to_string(),
    )
    .expect("写替换库");

    let config_dir = root.join("config");
    let local_dir = root.join("local");
    let game_dir = root.join("game");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    std::fs::create_dir_all(&local_dir).expect("建本地目录");
    std::fs::create_dir_all(&game_dir).expect("建游戏目录");
    std::fs::write(game_dir.join("Version.txt"), "1.5.4104 rev435").expect("写 Version.txt");
    let mods_config = config_dir.join("ModsConfig.xml");
    std::fs::write(
        &mods_config,
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><ModsConfigData><version>1.6.0</version><activeMods><li>Alpha.Old</li><li>alpha.old</li><li>Ghost.Missing</li><li>Beta.Exempt</li><li>Gamma.Ok</li><li>Delta.Old</li></activeMods><knownExpansions /></ModsConfigData>",
    )
    .expect("写 ModsConfig.xml");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config,
        local_folder: Some(local_dir),
        workshop_folder: None,
        game_folder: Some(game_dir),
    });
    state.set_mods(vec![
        mod_with_versions(
            "C:/secret/Alpha.Old",
            "Alpha.Old",
            "Alpha",
            Some("111"),
            &["1.4"],
        ),
        mod_with_versions(
            "C:/secret/Beta.Exempt",
            "Beta.Exempt",
            "Beta",
            Some("333"),
            &["1.4"],
        ),
        mod_with_versions(
            "C:/secret/Gamma.Ok",
            "Gamma.Ok",
            "Gamma",
            Some("444"),
            &["1.5"],
        ),
        mod_with_versions(
            "C:/secret/Delta.Old",
            "Delta.Old",
            "Delta",
            Some("222"),
            &["1.6"],
        ),
        mod_with_versions(
            "C:/secret/Epsilon.Ignored",
            "Epsilon.Ignored",
            "Epsilon",
            Some("111"),
            &["1.4"],
        ),
    ]);
    state.set_active_order(vec![
        PathBuf::from("C:/secret/Alpha.Old"),
        PathBuf::from("C:/secret/Gamma.Ok"),
        PathBuf::from("C:/secret/Delta.Old"),
    ]);
    let app = router(state);

    let (status, patched) = call(
        app.clone(),
        patch_path_with_token(
            "/api/mods/C:-secret-Epsilon.Ignored/aux",
            r#"{"ignore_warnings":true}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{patched}");

    let (status, body) = call(app, get_with_token("/api/check")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["game_version"], "1.5", "Version.txt 优先于 ModsConfig");
    assert_eq!(body["error_count"], 0);
    assert_eq!(body["warning_count"], 5);
    assert_eq!(body["info_count"], 1);
    assert_eq!(body["total_issues"], 6);

    let version_issues = body["version_issues"]
        .as_array()
        .expect("version_issues 是数组");
    assert_eq!(version_issues.len(), 3);
    let alpha_mismatch = version_issues
        .iter()
        .find(|item| item["package_id"] == "Alpha.Old" && item["code"] == "version_mismatch")
        .expect("Alpha 版本不匹配");
    assert_eq!(alpha_mismatch["active"], true);
    assert_eq!(
        alpha_mismatch["supported_versions"],
        serde_json::json!(["1.4"])
    );
    assert!(alpha_mismatch.get("replacement").is_none());
    let alpha_replace = version_issues
        .iter()
        .find(|item| item["package_id"] == "Alpha.Old" && item["code"] == "use_this_instead")
        .expect("Alpha 替换建议");
    assert_eq!(
        alpha_replace["replacement"],
        serde_json::json!({
            "name": "Alpha Fixed",
            "author": "fixer",
            "package_id": "Alpha.Fixed",
            "workshop_id": "900",
            "versions": ["1.6"]
        })
    );
    let delta = version_issues
        .iter()
        .find(|item| item["package_id"] == "Delta.Old")
        .expect("Delta 版本不匹配");
    assert_eq!(delta["code"], "version_mismatch");
    assert!(
        !version_issues
            .iter()
            .any(|item| item["package_id"] == "Beta.Exempt"),
        "ModIdsToFix 抑制 version_mismatch"
    );
    assert!(
        !version_issues
            .iter()
            .any(|item| item["package_id"] == "Epsilon.Ignored"),
        "aux.ignore_warnings 抑制该模组的版本提示"
    );

    let config_issues = body["config_issues"]
        .as_array()
        .expect("config_issues 是数组");
    assert_eq!(config_issues.len(), 3);
    assert_eq!(config_issues[0]["code"], "duplicate_active_entry");
    assert_eq!(config_issues[0]["severity"], "warning");
    assert_eq!(config_issues[0]["package_id"], "Alpha.Old");
    assert_eq!(config_issues[0]["count"], 2);
    assert_eq!(config_issues[1]["code"], "unknown_active_package");
    assert_eq!(config_issues[1]["severity"], "warning");
    assert_eq!(config_issues[1]["package_id"], "Ghost.Missing");
    assert_eq!(config_issues[1]["count"], 1);
    assert_eq!(config_issues[2]["code"], "path_missing");
    assert_eq!(config_issues[2]["severity"], "info");
    assert_eq!(config_issues[2]["field"], "workshop_folder");
    assert!(
        config_issues[2].get("package_id").is_none(),
        "path_missing 只回字段角色：{config_issues:?}"
    );

    let serialized = body.to_string();
    assert!(
        !serialized.contains("C:/secret") && !serialized.contains("Version.txt"),
        "检查结果不得泄露真实路径：{serialized}"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn check_fix_plan_is_readonly_applies_and_hides_paths() {
    let root = unique_root("check-fix-plan");
    let config_dir = root.join("config");
    let local_dir = root.join("local");
    let workshop_dir = root.join("workshop");
    let game_dir = root.join("game");
    for dir in [&config_dir, &local_dir, &workshop_dir, &game_dir] {
        std::fs::create_dir_all(dir).expect("建实例目录");
    }
    std::fs::write(game_dir.join("Version.txt"), "1.5.4104 rev435").expect("写 Version.txt");
    let mods_config = config_dir.join("ModsConfig.xml");
    let config_before = "<?xml version=\"1.0\" encoding=\"utf-8\"?><ModsConfigData><version>1.5.4104</version><activeMods><li>author.a</li></activeMods><knownExpansions /></ModsConfigData>";
    std::fs::write(&mods_config, config_before).expect("写 ModsConfig.xml");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config: mods_config.clone(),
        local_folder: Some(local_dir),
        workshop_folder: Some(workshop_dir),
        game_folder: Some(game_dir),
    });

    let mut a = listed("C:/secret/A", "author.a", "A", true);
    {
        let about = a.about.as_mut().expect("构造的模组带 About");
        about.rules.dependencies.push(riman_core::ModDependency {
            package_id: PackageId::new("author.b"),
            display_name: Some("B".to_string()),
            workshop_url: None,
            alternative_package_ids: Vec::new(),
        });
        about.rules.load_after.push(PackageId::new("author.b"));
        about.rules.dependencies.push(riman_core::ModDependency {
            package_id: PackageId::new("author.absent"),
            display_name: None,
            workshop_url: None,
            alternative_package_ids: Vec::new(),
        });
    }
    let mut b = listed("C:/secret/B", "author.b", "B", true);
    b.about
        .as_mut()
        .expect("构造的模组带 About")
        .rules
        .dependencies
        .push(riman_core::ModDependency {
            package_id: PackageId::new("author.c"),
            display_name: None,
            workshop_url: None,
            alternative_package_ids: Vec::new(),
        });
    let c = listed("C:/secret/C", "author.c", "C", true);
    state.set_mods(vec![a, b, c]);
    state.set_active_order(vec![PathBuf::from("C:/secret/A")]);
    let active_before = state.active_order();

    let app = router(state.clone());
    let (status, original) = call(app.clone(), get_with_token("/api/check")).await;
    assert_eq!(status, StatusCode::OK, "{original}");
    let original_total = original["total_issues"].as_u64().expect("total_issues");

    let (status, plan) = call(app.clone(), post_with_token("/api/check/fix-plan")).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(
        state.active_order(),
        active_before,
        "fix-plan 不得改内存激活顺序"
    );
    assert_eq!(
        std::fs::read_to_string(&mods_config).expect("读 ModsConfig.xml"),
        config_before,
        "fix-plan 不得写盘"
    );

    let actions = plan["actions"].as_array().expect("actions 是数组");
    assert_eq!(actions.len(), 3, "{plan}");
    assert_eq!(actions[0]["kind"], "enable");
    assert_eq!(actions[0]["package_id"], "author.b");
    assert_eq!(actions[0]["reason"], "missing_dependency");
    assert_eq!(actions[0]["owner_id"], "C:-secret-A");
    assert_eq!(actions[0]["owner_package_id"], "author.a");
    assert_eq!(actions[1]["kind"], "enable");
    assert_eq!(actions[1]["package_id"], "author.c");
    assert_eq!(actions[1]["owner_id"], "C:-secret-B");
    assert_eq!(actions[2]["kind"], "reorder");
    assert_eq!(actions[2]["reason"], "load_order");

    let active = plan["active"]
        .as_array()
        .expect("active 是数组")
        .iter()
        .map(|value| value.as_str().expect("path_hash").to_string())
        .collect::<Vec<_>>();
    assert_eq!(active.len(), 3);
    assert!(active.contains(&"C:-secret-A".to_string()));
    assert!(active.contains(&"C:-secret-B".to_string()));
    assert!(active.contains(&"C:-secret-C".to_string()));

    let after = &plan["after"];
    assert_eq!(after["active_mods"], 3);
    assert_eq!(
        after["total_issues"].as_u64().unwrap_or(u64::MAX),
        original_total - 1
    );
    assert!(
        after["missing_dependencies"]
            .as_array()
            .expect("missing_dependencies 是数组")
            .iter()
            .all(|item| item["kind"] == "not_installed"),
        "启用依赖后不应再有 not_active：{after}"
    );

    let serialized = plan.to_string();
    assert!(
        !serialized.contains("C:/secret") && !serialized.contains("ModsConfig.xml"),
        "修复方案不得泄露真实路径：{serialized}"
    );

    // 应用：沿用现有 POST /api/mods/active，内存顺序变化且可复查。
    let apply_body = serde_json::json!({ "active": active }).to_string();
    let (status, applied) = call(
        app.clone(),
        post_json_with_token("/api/mods/active", &apply_body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(applied["active"], serde_json::json!(active));
    let (status, checked) = call(app, get_with_token("/api/check")).await;
    assert_eq!(status, StatusCode::OK, "{checked}");
    assert!(
        checked["total_issues"].as_u64().unwrap_or(u64::MAX) <= original_total,
        "应用后问题数不应增加：{checked}"
    );
    assert!(
        checked["missing_dependencies"]
            .as_array()
            .expect("missing_dependencies 是数组")
            .iter()
            .all(|item| item["kind"] == "not_installed"),
        "应用后目标问题应消失：{checked}"
    );
    assert_eq!(
        std::fs::read_to_string(&mods_config).expect("读 ModsConfig.xml"),
        config_before,
        "应用计划只改内存，不自动写盘"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn check_fix_plan_returns_empty_actions_for_clean_or_empty_state() {
    let root = unique_root("check-fix-plan-empty");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);

    let (status, empty_plan) = call(app.clone(), post_with_token("/api/check/fix-plan")).await;
    assert_eq!(status, StatusCode::OK, "{empty_plan}");
    assert_eq!(empty_plan["active"], serde_json::json!([]));
    assert_eq!(empty_plan["actions"], serde_json::json!([]));
    assert_eq!(empty_plan["after"]["active_mods"], 0);

    let state2 = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state2.set_mods(vec![listed("C:/mods/Clean", "author.clean", "Clean", true)]);
    state2.set_active_order(vec![PathBuf::from("C:/mods/Clean")]);
    let app2 = router(state2);
    let (status, clean_plan) = call(
        app2.clone(),
        post_json_with_token("/api/check/fix-plan", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{clean_plan}");
    assert_eq!(clean_plan["active"], serde_json::json!(["C:-mods-Clean"]));
    assert_eq!(clean_plan["actions"], serde_json::json!([]));
    let (_, report) = call(app2, get_with_token("/api/check")).await;
    assert_eq!(
        clean_plan["after"], report,
        "无动作时 after 等于当前检查结果"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn check_fix_plan_scoped_selection_recomputes_partial_plan() {
    let root = unique_root("check-fix-plan-scoped");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let mut a = listed("C:/mods/A", "author.a", "A", true);
    {
        let about = a.about.as_mut().expect("构造的模组带 About");
        about.rules.dependencies.push(riman_core::ModDependency {
            package_id: PackageId::new("author.b"),
            display_name: Some("B".to_string()),
            workshop_url: None,
            alternative_package_ids: Vec::new(),
        });
        about.rules.load_after.push(PackageId::new("author.b"));
    }
    let mut b = listed("C:/mods/B", "author.b", "B", true);
    b.about
        .as_mut()
        .expect("构造的模组带 About")
        .rules
        .dependencies
        .push(riman_core::ModDependency {
            package_id: PackageId::new("author.c"),
            display_name: None,
            workshop_url: None,
            alternative_package_ids: Vec::new(),
        });
    let c = listed("C:/mods/C", "author.c", "C", true);
    state.set_mods(vec![a, b, c]);
    state.set_active_order(vec![PathBuf::from("C:/mods/A")]);
    let app = router(state);

    // 只保留重复副本类别：不启用依赖、不排序，动作列表为空且保持原顺序。
    let (status, only_dup) = call(
        app.clone(),
        post_json_with_token("/api/check/fix-plan", r#"{"categories":["duplicate"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{only_dup}");
    assert_eq!(only_dup["actions"], serde_json::json!([]), "{only_dup}");
    assert_eq!(only_dup["active"], serde_json::json!(["C:-mods-A"]));

    // 排除中间依赖 B：B 与它需要的 C 都不启用，动作列表为空。
    let (status, exclude_b) = call(
        app.clone(),
        post_json_with_token("/api/check/fix-plan", r#"{"exclude":["enable:author.b"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{exclude_b}");
    assert_eq!(exclude_b["actions"], serde_json::json!([]), "{exclude_b}");
    assert_eq!(exclude_b["active"], serde_json::json!(["C:-mods-A"]));

    // 只排除末级依赖 C：仅启用 B，且因 A load_after B 触发排序（enable + reorder）得到 [B, A]。
    let (status, partial) = call(
        app.clone(),
        post_json_with_token("/api/check/fix-plan", r#"{"exclude":["enable:author.c"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{partial}");
    let actions = partial["actions"].as_array().expect("actions");
    assert_eq!(actions.len(), 2, "{partial}");
    assert_eq!(actions[0]["kind"], "enable");
    assert_eq!(actions[0]["package_id"], "author.b");
    assert_eq!(actions[1]["kind"], "reorder");
    assert_eq!(
        partial["active"],
        serde_json::json!(["C:-mods-B", "C:-mods-A"])
    );
    assert_eq!(partial["after"]["active_mods"], 2);

    // 排除 reorder：启用 B、C 但保持组合顺序（原激活 + 追加启用，不运行 Sorter）。
    let (status, no_reorder) = call(
        app.clone(),
        post_json_with_token("/api/check/fix-plan", r#"{"exclude":["reorder"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{no_reorder}");
    let kinds: Vec<&str> = no_reorder["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .filter_map(|action| action["kind"].as_str())
        .collect();
    assert_eq!(kinds, ["enable", "enable"], "{no_reorder}");
    assert_eq!(
        no_reorder["active"],
        serde_json::json!(["C:-mods-A", "C:-mods-B", "C:-mods-C"])
    );

    // 非法筛选参数：400 invalid_request。
    for body in [
        r#"{"categories":["bogus"]}"#,
        r#"{"categories":"dependency"}"#,
        r#"{"exclude":["bogus:1"]}"#,
        r#"{"exclude":["enable:"]}"#,
        r#"{"exclude":["noprefix"]}"#,
        r#"{"extra":true}"#,
        "not json",
    ] {
        let (status, reply) = call(
            app.clone(),
            post_json_with_token("/api/check/fix-plan", body),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body={body} 响应：{reply}");
        assert_eq!(reply["code"], "invalid_request", "body={body}");
    }

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn sort_task_warnings_only_cover_active_mods() {
    let root = unique_root("sort-active-only");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let mut owner = listed("C:/mods/Owner", "owner.mod", "Owner", true);
    owner
        .about
        .as_mut()
        .expect("构造的模组带 About")
        .rules
        .dependencies
        .push(riman_core::ModDependency {
            package_id: PackageId::new("inactive.mod"),
            display_name: None,
            workshop_url: None,
            alternative_package_ids: Vec::new(),
        });
    let inactive = listed("C:/mods/Inactive", "inactive.mod", "Inactive", true);
    let mut broken = listed("C:/mods/Broken", "broken.mod", "Broken", false);
    broken.about = None;
    broken.invalid_reason = Some(riman_core::InvalidReason::MissingAbout);
    state.set_mods(vec![owner, inactive, broken]);
    state.set_active_order(vec![PathBuf::from("C:/mods/Owner")]);

    let app = router(state);
    let (status, body) = call(app.clone(), post_with_token("/api/sort")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task_id = body["task_id"].as_str().expect("task_id 是字符串");
    let task = wait_for_task(app, task_id).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    let detail = &task["detail"];
    // 活动模组依赖已安装但未活动的模组：排序警告按激活集合判定为缺失。
    let missing = detail["missing_dependencies"]
        .as_array()
        .expect("missing_dependencies 是数组");
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0]["owner_package_id"], "owner.mod");
    assert_eq!(missing[0]["declared_package_id"], "inactive.mod");
    // 未活动的无效模组 / 未活动规则不产生排序警告。
    assert_eq!(detail["incompatibilities"], serde_json::json!([]));
    assert_eq!(detail["invalid_mods"], serde_json::json!([]));
    assert_eq!(detail["unknown_active_paths"], 0);
    assert_eq!(detail["total"], 1);
    std::fs::remove_dir_all(&root).ok();
}

// ---- ADR 0014：用户数据根迁移态、HTTP 迁移与初始化 ----

struct MigrationFixture {
    base: PathBuf,
    legacy: PathBuf,
    target: PathBuf,
}

impl MigrationFixture {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("系统时间应晚于 UNIX_EPOCH")
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "riman-api-migration-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let legacy = base.join("legacy");
        let target = base.join(".riman");
        std::fs::create_dir_all(&legacy).expect("建旧根");
        Self {
            base,
            legacy,
            target,
        }
    }

    fn state(&self) -> AppState {
        let paths = Paths::from_root(&self.target).with_legacy_roots(vec![self.legacy.clone()]);
        let state = AppState::with_token(paths, Token::new(TOKEN));
        state.set_autodetect_probe(|| None);
        state
    }

    fn seed(&self) {
        let game = self.base.join("rimworld").join("game");
        let config = self.base.join("rimworld").join("config");
        let local = self.base.join("rimworld").join("Mods");
        let workshop = self.base.join("rimworld").join("workshop");
        for dir in [&game, &config, &local, &workshop] {
            std::fs::create_dir_all(dir).expect("建 RimWorld 目录");
        }
        let mod_dir = local.join("TestMod").join("About");
        std::fs::create_dir_all(&mod_dir).expect("建模目录");
        std::fs::write(
            mod_dir.join("About.xml"),
            "<ModMetaData><packageId>test.mod</packageId><name>Test Mod</name><supportedVersions><li>1.5</li></supportedVersions></ModMetaData>",
        )
        .expect("写 About.xml");
        let settings = serde_json::json!({
            "schema_version": 1,
            "current_instance": "Default",
            "current_instance_path": self.legacy.join("instances").join("Default").display().to_string(),
            "instances": {
                "Default": {
                    "name": "Default",
                    "steamcmd_install_path": self.legacy.join("instances").join("Default").display().to_string(),
                    "game_folder": game.display().to_string(),
                    "config_folder": config.display().to_string(),
                    "local_folder": local.display().to_string(),
                    "workshop_folder": workshop.display().to_string()
                }
            }
        });
        write_test_file(
            &self.legacy.join("settings.json"),
            serde_json::to_string_pretty(&settings)
                .expect("序列化 settings")
                .as_bytes(),
        );
        write_test_file(
            &self.legacy.join("ui-prefs.json"),
            b"{\"theme\":\"dark\"}\n",
        );
        write_test_file(&self.legacy.join("modlists").join("default.json"), b"[]\n");
        write_test_file(
            &self
                .legacy
                .join("instances")
                .join("Default")
                .join("instances.json"),
            b"{\"instances\":[]}\n",
        );
        write_test_file(&self.legacy.join("cache").join("cache.bin"), b"cache");
        write_test_file(&self.legacy.join("Logs").join("old.log"), b"log");
        write_test_file(&self.legacy.join("instances.lock"), b"pid=1\n");
    }

    fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        collect_files(&self.legacy, &self.legacy, &mut out);
        out
    }
}

impl Drop for MigrationFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
        let _ = std::fs::remove_dir_all(self.base.join(".riman.migrating"));
        let _ = std::fs::remove_file(self.base.join(".riman.migrate.lock"));
    }
}

fn write_test_file(path: &std::path::Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("建父目录");
    }
    std::fs::write(path, bytes).expect("写文件");
}

fn collect_files(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
    for entry in std::fs::read_dir(dir).expect("读目录") {
        let entry = entry.expect("目录项");
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path).expect("元数据");
        if meta.is_dir() {
            collect_files(root, &path, out);
        } else if meta.is_file() {
            out.push((
                path.strip_prefix(root).expect("相对路径").to_path_buf(),
                std::fs::read(&path).expect("读文件"),
            ));
        }
    }
    out.sort();
}

fn post_without_token(path: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("构造请求")
}

#[tokio::test]
async fn settings_health_reports_migration_required_and_health_gate() {
    let fixture = MigrationFixture::new("health");
    fixture.seed();
    let before = fixture.snapshot();
    let state = fixture.state();

    assert!(
        !fixture.target.exists(),
        "迁移态启动不得创建目标根（ADR 0014 D3）"
    );
    let (status, body) = call(
        router(state.clone()),
        get_with_token("/api/settings/health"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "migration_required");
    assert_eq!(body["schema_version"], 0);
    assert_eq!(body["read_only"], true);
    assert_eq!(body["migration_required"], true);
    assert_eq!(body["root_source"], "default");
    assert_eq!(
        body["data_root"].as_str(),
        Some(fixture.target.display().to_string().as_str())
    );
    assert_eq!(
        body["pending_legacy"].as_str(),
        Some(fixture.legacy.display().to_string().as_str())
    );
    assert_eq!(
        body["legacy_roots"],
        serde_json::json!([fixture.legacy.display().to_string()])
    );
    assert_eq!(body["legacy_stats"]["files"], 4);
    assert!(
        body["legacy_stats"]["bytes"]
            .as_u64()
            .is_some_and(|bytes| bytes > 0)
    );
    assert!(!fixture.target.exists(), "health 探测不得写盘");

    // 迁移态除健康 / 事件 / 迁移 / 初始化外的受保护端点返回 409。
    let (status, body) = call(router(state.clone()), get_with_token("/api/bootstrap")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "conflict");
    assert_eq!(body["details"]["migration_required"], true);
    let (status, body) = call(router(state.clone()), get_with_token("/api/settings")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    // 无 token 仍是 401（鉴权先于门禁）。
    let (status, _) = call(
        router(state.clone()),
        post_without_token("/api/data/migrate", "{\"mode\":\"full\"}"),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 全新开始：写默认设置并进入常规模式，旧根保持不动。
    let (status, body) = call(
        router(state.clone()),
        post_with_token("/api/data/initialize"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["initialized"], true);
    assert!(fixture.target.join("settings.json").is_file());
    assert_eq!(fixture.snapshot(), before, "初始化不得修改旧根");

    let (status, body) = call(
        router(state.clone()),
        get_with_token("/api/settings/health"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["migration_required"], false);
    assert_eq!(body["read_only"], false);
    assert_ne!(body["status"], "migration_required");
    assert_eq!(
        body["data_root"].as_str(),
        Some(fixture.target.display().to_string().as_str())
    );

    let (status, body) = call(router(state.clone()), get_with_token("/api/bootstrap")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["read_only"], false);

    let (status, body) = call(
        router(state.clone()),
        post_with_token("/api/data/initialize"),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, body) = call(
        router(state),
        post_json_with_token("/api/data/migrate", "{\"mode\":\"full\"}"),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

#[tokio::test]
async fn data_migrate_http_success_updates_health_bootstrap_and_events() {
    let fixture = MigrationFixture::new("http-migrate");
    fixture.seed();
    let before = fixture.snapshot();
    let state = fixture.state();
    let mut events = state.subscribe();

    // 非法 mode / 多余字段都是 400，且不触发迁移。
    for invalid in [
        "{\"mode\":\"bad\"}",
        "{\"mode\":\"full\",\"extra\":1}",
        "{}",
        "{\"mode\":1}",
    ] {
        let (status, body) = call(
            router(state.clone()),
            post_json_with_token("/api/data/migrate", invalid),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid} → {body}");
        assert_eq!(body["code"], "invalid_request");
    }
    assert!(!fixture.target.exists());

    let (status, body) = call(
        router(state.clone()),
        post_json_with_token("/api/data/migrate", "{\"mode\":\"full\"}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["schema_version"], 1);
    assert_eq!(body["mode"], "full");
    assert_eq!(
        body["source_root"].as_str(),
        Some(fixture.legacy.display().to_string().as_str())
    );
    assert_eq!(
        body["target_root"].as_str(),
        Some(fixture.target.display().to_string().as_str())
    );
    assert_eq!(body["files"], 4);
    assert!(
        body["rewritten"].as_array().is_some_and(|items| items
            .iter()
            .any(|item| item["field"] == "current_instance_path")),
        "{body}"
    );
    assert!(fixture.target.join("settings.json").is_file());
    assert!(fixture.target.join("migration.json").is_file());
    assert!(!fixture.target.join("cache").join("cache.bin").exists());
    assert!(!fixture.target.join("logs").join("old.log").exists());
    assert!(!fixture.target.join("instances.lock").exists());
    assert_eq!(fixture.snapshot(), before, "旧根逐字节未变");

    let settings: Value = serde_json::from_str(
        &std::fs::read_to_string(fixture.target.join("settings.json")).expect("读新设置"),
    )
    .expect("解析新设置");
    assert_eq!(
        settings["current_instance_path"],
        serde_json::json!(
            fixture
                .target
                .join("instances")
                .join("Default")
                .display()
                .to_string()
        )
    );
    assert_eq!(
        settings["instances"]["Default"]["steamcmd_install_path"],
        serde_json::json!(
            fixture
                .target
                .join("instances")
                .join("Default")
                .display()
                .to_string()
        )
    );
    assert_eq!(
        settings["instances"]["Default"]["game_folder"],
        serde_json::json!(
            fixture
                .base
                .join("rimworld")
                .join("game")
                .display()
                .to_string()
        ),
        "游戏目录不在旧根下，不改写"
    );

    let (status, body) = call(
        router(state.clone()),
        get_with_token("/api/settings/health"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["migration_required"], false);
    assert_eq!(body["read_only"], false);
    assert_ne!(body["status"], "migration_required");

    let (status, body) = call(router(state.clone()), get_with_token("/api/bootstrap")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["read_only"], false);
    assert_eq!(body["instance"]["name"], "Default");
    assert_eq!(body["counts"]["total"], 1, "迁移后应扫描到本地模组：{body}");

    // 迁移完成事件已推到总线，且包含终止事件。
    let mut phases = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let ServerEvent::MigrationProgress { phase, .. } = event {
            phases.push(phase.to_string());
        }
    }
    assert!(phases.contains(&"done".to_string()), "phases: {phases:?}");
    assert!(
        phases
            .iter()
            .any(|phase| phase == "copying" || phase == "verifying"),
        "phases: {phases:?}"
    );

    let (status, body) = call(
        router(state),
        post_json_with_token("/api/data/migrate", "{\"mode\":\"full\"}"),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "conflict");
}

#[tokio::test]
async fn data_migrate_reports_parse_error_for_broken_legacy_settings_without_writes() {
    let fixture = MigrationFixture::new("broken-legacy");
    write_test_file(&fixture.legacy.join("settings.json"), b"{ not json");
    write_test_file(&fixture.legacy.join("ui-prefs.json"), b"{}\n");
    let state = fixture.state();

    let (status, body) = call(
        router(state.clone()),
        post_json_with_token("/api/data/migrate", "{\"mode\":\"full\"}"),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["code"], "parse_error");
    assert!(!fixture.target.exists());
    assert!(!fixture.base.join(".riman.migrating").exists());

    // 失败后状态仍是迁移态，可以重试或选择全新开始。
    let (status, body) = call(router(state), get_with_token("/api/settings/health")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["migration_required"], true);
}

// ---------------------------------------------------------------------------
// ADR 0016：规则 / 辅助库 / DB 工具 / 外部元数据来源
// ---------------------------------------------------------------------------

fn patch_path_with_token(path: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("PATCH")
        .uri(path)
        .header("x-riman-token", TOKEN)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("构造请求")
}

#[tokio::test]
async fn rules_put_roundtrips_incompatible_with_and_comments() {
    let root = unique_root("rules-compat");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);
    let payload = serde_json::json!({
        "timestamp": 0,
        "rules": {
            "Top.Mod": {
                "loadTop": {"value": true, "comment": ["开头说明", "第二行"]},
                "incompatibleWith": {
                    "Rival.Mod": {"name": "对手", "comment": "冲突原因", "future": 1}
                },
                "customField": {"a": 1}
            }
        },
        "futureTop": true
    });
    let (status, saved) = call(
        app.clone(),
        put_json_with_token("/api/rules/user", &payload.to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(
        saved["timestamp"].as_i64().unwrap_or(0) > 1_700_000_000,
        "timestamp 应换成服务端当前时间：{saved}"
    );
    let rule = &saved["rules"]["Top.Mod"];
    assert_eq!(rule["loadTop"]["comment"][0], "开头说明");
    assert_eq!(rule["incompatibleWith"]["Rival.Mod"]["name"], "对手");
    assert_eq!(rule["incompatibleWith"]["Rival.Mod"]["comment"], "冲突原因");
    assert_eq!(rule["incompatibleWith"]["Rival.Mod"]["future"], 1);
    assert_eq!(rule["customField"]["a"], 1, "未知字段要保留");
    assert_eq!(saved["futureTop"], true, "未知顶层字段要保留");

    let (status, fetched) = call(app, get_with_token("/api/rules/user")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        fetched["rules"]["Top.Mod"]["incompatibleWith"]["Rival.Mod"]["comment"],
        "冲突原因"
    );
    assert_eq!(fetched["timestamp"], saved["timestamp"]);
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn verify_db_covers_auxiliary_libraries() {
    let root = unique_root("verify-aux");
    let dbs = root.join("dbs");
    std::fs::create_dir_all(dbs.join("UseThisInstead")).expect("建替换库目录");
    std::fs::create_dir_all(dbs.join("rimworld-versions")).expect("建版本库目录");
    std::fs::write(
        dbs.join("ModIdsToFix.xml"),
        "<modIds><li>Author.Mod</li><li>author.mod</li><li></li></modIds>",
    )
    .expect("写免版本警告");
    std::fs::write(
        dbs.join("UseThisInstead").join("replacements.json.gz"),
        r#"{"version":"1","rules":[
            {"oldWorkshopId":"111","newPackageId":""},
            {"oldWorkshopId":"222","newPackageId":"A.New"},
            {"oldWorkshopId":"222","newPackageId":"A.New2"}
        ]}"#,
    )
    .expect("写替换库");
    std::fs::write(
        dbs.join("rimworld-versions").join("rimworld_versions.json"),
        r#"{"1.5":["a.b"],"1.6":["a.b","c.d"]}"#,
    )
    .expect("写版本库");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);

    let (status, noversion) = call(
        app.clone(),
        get_with_token("/api/dbs/no_version_warning/verify"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{noversion}");
    assert_eq!(noversion["key"], "no_version_warning");
    assert_eq!(noversion["exists"], true);
    assert_eq!(noversion["report"]["entries"], 2);
    assert_eq!(noversion["report"]["empty_package_id"], 1);
    assert_eq!(noversion["report"]["duplicate_keys"][0], "author.mod");
    assert_eq!(noversion["report"]["has_issues"], true);

    let (status, replace) = call(
        app.clone(),
        get_with_token("/api/dbs/use_this_instead/verify"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replace}");
    assert_eq!(replace["key"], "use_this_instead");
    assert_eq!(replace["label"], "Use This Instead");
    assert_eq!(replace["report"]["entries"], 2);
    assert_eq!(replace["report"]["empty_package_id"], 1);
    assert_eq!(replace["report"]["duplicate_keys"][0], "222");

    let (status, versions) = call(
        app.clone(),
        get_with_token("/api/dbs/rimworld_versions/verify"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{versions}");
    assert_eq!(versions["key"], "rimworld_versions");
    assert_eq!(versions["report"]["entries"], 2);
    assert_eq!(versions["report"]["has_issues"], false);

    let (status, missing) = call(app, get_with_token("/api/dbs/bogus/verify")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{missing}");
    assert!(
        missing["message"]
            .as_str()
            .unwrap_or_default()
            .contains("use_this_instead"),
        "错误消息应列出可用库：{missing}"
    );
    std::fs::remove_dir_all(&root).ok();
}

fn mod_with_versions(
    path: &str,
    package_id: &str,
    name: &str,
    pfid: Option<&str>,
    versions: &[&str],
) -> ListedMod {
    let mut item = listed_full(
        path,
        package_id,
        name,
        ModType::SteamWorkshop,
        pfid,
        None,
        true,
    );
    if let Some(about) = item.about.as_mut() {
        about.supported_versions = versions.iter().map(|value| value.to_string()).collect();
    }
    item
}

fn summary_for<'a>(list: &'a Value, package_id: &str) -> &'a Value {
    list["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["package_id"] == package_id))
        .unwrap_or_else(|| panic!("列表里找不到 {package_id}：{list}"))
}

#[tokio::test]
async fn mods_list_and_detail_include_auxiliary_hints() {
    let root = unique_root("mods-hints");
    let dbs = root.join("dbs");
    std::fs::create_dir_all(dbs.join("UseThisInstead")).expect("建替换库目录");
    std::fs::write(
        dbs.join("ModIdsToFix.xml"),
        "<modIds><li>Beta.Exempt</li></modIds>",
    )
    .expect("写免版本警告");
    std::fs::write(
        dbs.join("UseThisInstead").join("replacements.json.gz"),
        serde_json::json!({
            "version": "1",
            "rules": [
                {
                    "oldWorkshopId": "111",
                    "newName": "Alpha Fixed",
                    "newAuthor": "fixer",
                    "newPackageId": "Alpha.Fixed",
                    "newWorkshopId": "900",
                    "newVersions": ["1.6"]
                },
                {
                    "oldWorkshopId": "222",
                    "newName": "Delta Fixed",
                    "newAuthor": "fixer",
                    "newPackageId": "Delta.Fixed",
                    "newWorkshopId": "901",
                    "newVersions": ["1.5", "1.6"]
                }
            ]
        })
        .to_string(),
    )
    .expect("写替换库");
    let config_dir = root.join("config");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    let mods_config = config_dir.join("ModsConfig.xml");
    riman_core::ModsConfig::new("1.6.0")
        .write_to(&mods_config)
        .expect("写 ModsConfig.xml");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config,
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    state.set_mods(vec![
        mod_with_versions(
            "C:/mods/Alpha.Old",
            "Alpha.Old",
            "Alpha",
            Some("111"),
            &["1.5"],
        ),
        mod_with_versions(
            "C:/mods/Beta.Exempt",
            "Beta.Exempt",
            "Beta",
            Some("333"),
            &["1.5"],
        ),
        mod_with_versions(
            "C:/mods/Gamma.Ok",
            "Gamma.Ok",
            "Gamma",
            Some("444"),
            &["1.6"],
        ),
        mod_with_versions(
            "C:/mods/Delta.Replaced",
            "Delta.Replaced",
            "Delta",
            Some("222"),
            &["1.6"],
        ),
    ]);
    let app = router(state);

    let (status, list) = call(app.clone(), get_with_token("/api/mods")).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(
        summary_for(&list, "Alpha.Old")["warnings"],
        serde_json::json!(["version_mismatch", "use_this_instead"])
    );
    assert_eq!(
        summary_for(&list, "Beta.Exempt")["warnings"],
        serde_json::json!([])
    );
    assert_eq!(
        summary_for(&list, "Gamma.Ok")["warnings"],
        serde_json::json!([])
    );
    assert_eq!(
        summary_for(&list, "Delta.Replaced")["warnings"],
        serde_json::json!(["use_this_instead"])
    );

    let alpha_hash = summary_for(&list, "Alpha.Old")["id"]
        .as_str()
        .expect("alpha id")
        .to_string();
    let (status, detail) = call(
        app.clone(),
        get_with_token(&format!("/api/mods/{alpha_hash}")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(
        detail["warnings"],
        serde_json::json!(["version_mismatch", "use_this_instead"])
    );
    assert_eq!(
        detail["replacement"],
        serde_json::json!({
            "name": "Alpha Fixed",
            "author": "fixer",
            "package_id": "Alpha.Fixed",
            "workshop_id": "900",
            "versions": ["1.6"]
        })
    );

    let (status, patched) = call(
        app.clone(),
        patch_path_with_token(
            &format!("/api/mods/{alpha_hash}/aux"),
            r#"{"ignore_warnings":true}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    assert_eq!(patched["ignore_warnings"], true);
    assert_eq!(patched["warnings"], serde_json::json!([]));
    assert!(
        patched.get("replacement").is_none(),
        "忽略警告后详情不应返回 replacement：{patched}"
    );

    let (_, list) = call(app.clone(), get_with_token("/api/mods")).await;
    assert_eq!(
        summary_for(&list, "Alpha.Old")["warnings"],
        serde_json::json!([])
    );
    assert_eq!(
        summary_for(&list, "Delta.Replaced")["warnings"],
        serde_json::json!(["use_this_instead"])
    );

    // 关闭两个辅助来源后，未忽略的模组也不再有相应提示。
    let (status, patched) = call(
        app.clone(),
        patch_json_with_token(
            r#"{
                "external_no_version_warning_metadata_source": "Disabled",
                "external_use_this_instead_metadata_source": "Disabled"
            }"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    assert_eq!(
        patched["external_no_version_warning_metadata_source"],
        "Disabled"
    );
    assert_eq!(
        patched["external_use_this_instead_metadata_source"],
        "Disabled"
    );
    let (_, list) = call(app.clone(), get_with_token("/api/mods")).await;
    assert_eq!(
        summary_for(&list, "Delta.Replaced")["warnings"],
        serde_json::json!([])
    );

    // 重新启用替换库但把文件写坏：请求仍 200，只是降级为无提示（ADR 0016 I2）。
    let (status, _) = call(
        app.clone(),
        patch_json_with_token(r#"{"external_use_this_instead_metadata_source":"Configured URL"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    std::fs::write(
        dbs.join("UseThisInstead").join("replacements.json.gz"),
        "{ broken",
    )
    .expect("写坏替换库");
    let (status, list) = call(app, get_with_token("/api/mods")).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(
        summary_for(&list, "Delta.Replaced")["warnings"],
        serde_json::json!([]),
        "损坏的辅助库按空集降级"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn settings_exposes_and_validates_external_sources() {
    let root = unique_root("settings-external");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);

    let (status, body) = call(app.clone(), get_with_token("/api/settings")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["external_steam_metadata_source"], "Configured URL");
    assert_eq!(
        body["external_community_rules_metadata_source"],
        "Configured URL"
    );
    assert!(
        body["external_no_version_warning_file_path"]
            .as_str()
            .unwrap_or_default()
            .ends_with("ModIdsToFix.xml"),
        "默认文件路径指向数据根下的规范文件：{}",
        body["external_no_version_warning_file_path"]
    );
    assert!(body.get("steam_apikey").is_none(), "摘要不得暴露 API key");

    let (status, patched) = call(
        app.clone(),
        patch_json_with_token(
            r#"{
                "external_community_rules_metadata_source": "Configured file path",
                "external_community_rules_file_path": "/tmp/communityRules.json",
                "external_use_this_instead_metadata_source": "Disabled",
                "external_rimworld_versions_metadata_source": "Configured git repository",
                "external_rimworld_versions_repo_path": "https://example.com/versions.git",
                "external_steam_metadata_repo": "file:///tmp/steam-db"
            }"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    assert_eq!(
        patched["external_community_rules_metadata_source"],
        "Configured file path"
    );
    assert_eq!(
        patched["external_community_rules_file_path"],
        "/tmp/communityRules.json"
    );
    assert_eq!(
        patched["external_use_this_instead_metadata_source"],
        "Disabled"
    );

    // 重读共享目录的新状态，确认已落盘。
    let restarted = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let (status, reloaded) = call(router(restarted), get_with_token("/api/settings")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        reloaded["external_community_rules_file_path"],
        "/tmp/communityRules.json"
    );
    assert_eq!(
        reloaded["external_use_this_instead_metadata_source"],
        "Disabled"
    );
    assert_eq!(
        reloaded["external_steam_metadata_repo"],
        "file:///tmp/steam-db"
    );

    let invalid_payloads = [
        serde_json::json!({"external_steam_metadata_source": "Bogus"}),
        serde_json::json!({
            "external_steam_metadata_source": "Configured URL",
            "external_steam_metadata_url": ""
        }),
        serde_json::json!({
            "external_steam_metadata_source": "Configured URL",
            "external_steam_metadata_url": "ftp://example.com/db.zip"
        }),
        serde_json::json!({
            "external_community_rules_metadata_source": "Configured git repository",
            "external_community_rules_repo": ""
        }),
        serde_json::json!({
            "external_community_rules_metadata_source": "Configured git repository",
            "external_community_rules_repo": "ssh://example.com/repo.git"
        }),
        serde_json::json!({
            "external_community_rules_metadata_source": "Configured file path",
            "external_community_rules_file_path": "   "
        }),
        serde_json::json!({"external_unknown_field": "x"}),
        serde_json::json!({"external_steam_metadata_url": "https://example.com/a\nb"}),
    ];
    for payload in invalid_payloads {
        let (status, reply) = call(app.clone(), patch_json_with_token(&payload.to_string())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "应拒绝 {payload}：{reply}");
    }

    // 只读设置（未来 schema）下拒绝写入。
    let readonly_root = unique_root("settings-external-ro");
    std::fs::write(
        readonly_root.join("settings.json"),
        r#"{"schema_version": 99}"#,
    )
    .expect("预置未来版本设置");
    let readonly = AppState::with_token(Paths::from_root(readonly_root.clone()), Token::new(TOKEN));
    let (status, reply) = call(
        router(readonly),
        patch_json_with_token(r#"{"external_use_this_instead_metadata_source":"Disabled"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{reply}");
    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&readonly_root).ok();
}

#[tokio::test]
async fn db_build_validates_options_and_key_before_task() {
    let root = unique_root("db-build-invalid");
    std::fs::write(
        root.join("settings.json"),
        r#"{"schema_version":1,"steam_apikey":"short-key"}"#,
    )
    .expect("写设置");
    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));

    let (status, body) = call(app.clone(), post_json_with_token("/api/dbs/build", "{}")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("无效"), "实际：{message}");
    assert!(!message.contains("short-key"), "不能回显 key：{message}");

    let root_ok = unique_root("db-build-invalid-ok");
    std::fs::write(
        root_ok.join("settings.json"),
        r#"{"schema_version":1,"steam_apikey":"0123456789abcdef0123456789abcdef"}"#,
    )
    .expect("写设置");
    let app_ok = router(AppState::with_token(
        Paths::from_root(root_ok.clone()),
        Token::new(TOKEN),
    ));
    let (status, body) = call(
        app_ok.clone(),
        post_json_with_token("/api/dbs/build", r#"{"unknown":1}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = call(
        app_ok.clone(),
        post_json_with_token("/api/dbs/build", r#"{"include_dlc_deps":"yes"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (_, tasks) = call(app_ok, get_with_token("/api/tasks")).await;
    assert!(
        tasks["items"].as_array().is_some_and(Vec::is_empty),
        "校验失败不应创建任务：{tasks}"
    );
    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&root_ok).ok();
}

#[tokio::test]
async fn db_build_overwrites_with_backup_and_update_merges_existing() {
    const KEY: &str = "0123456789abcdef0123456789abcdef";
    let root = unique_root("db-build");
    std::fs::create_dir_all(root.join("dbs")).expect("建 dbs");
    let seeded = serde_json::json!({
        "version": 1,
        "database": {
            "777": {"packageId": "Old.Mod"},
            "101": {"packageId": "Alpha.Mod", "steamName": "old alpha"}
        }
    });
    std::fs::write(root.join("dbs").join("steamDB.json"), seeded.to_string()).expect("写种子库");
    std::fs::write(
        root.join("settings.json"),
        serde_json::json!({
            "schema_version": 1,
            "external_steam_metadata_source": "Configured URL",
            "steam_apikey": KEY,
            "build_steam_database_dlc_data": false
        })
        .to_string(),
    )
    .expect("写设置");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_base(steam_full_stub().await);
    let app = router(state);

    // 全量覆盖：旧库先备份，再被新构建结果替换（旧条目 777 消失），消息不含 key。
    let (status, body) = call(
        app.clone(),
        post_json_with_token(
            "/api/dbs/build",
            r#"{"include_dlc_deps":false,"update_existing":false}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["kind"], "db");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(message.contains("Steam 库已构建："), "实际：{message}");
    assert!(!message.contains(KEY), "消息不能泄露 API key：{message}");

    let saved: Value = serde_json::from_slice(
        &std::fs::read(root.join("dbs").join("steamDB.json")).expect("读回库"),
    )
    .expect("库是 JSON");
    assert_eq!(saved["database"]["101"]["steamName"], "Alpha Title");
    assert!(
        saved["database"].get("777").is_none(),
        "覆盖构建不应保留旧库条目：{saved}"
    );
    let backups: Vec<String> = std::fs::read_dir(root.join("backups").join("db"))
        .expect("备份目录应存在")
        .map(|entry| {
            entry
                .expect("目录项")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(backups.len(), 1, "备份文件：{backups:?}");
    let backup_text =
        std::fs::read_to_string(root.join("backups").join("db").join(&backups[0])).expect("读备份");
    let backup_json: Value = serde_json::from_str(&backup_text).expect("备份是 JSON");
    assert_eq!(backup_json["database"]["777"]["packageId"], "Old.Mod");

    let (_, dbs) = call(app.clone(), get_with_token("/api/dbs")).await;
    let steam = dbs["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["key"] == "steam"))
        .expect("steam 状态");
    assert_eq!(steam["backups"], serde_json::json!(backups));

    // 合并更新：保留旧库的本地字段与 777，同时写入新构造的 101。
    std::fs::write(root.join("dbs").join("steamDB.json"), seeded.to_string()).expect("重置种子库");
    let (status, body) = call(
        app.clone(),
        post_json_with_token(
            "/api/dbs/build",
            r#"{"include_dlc_deps":false,"update_existing":true}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(message.contains("Steam 库已更新："), "实际：{message}");
    let saved: Value = serde_json::from_slice(
        &std::fs::read(root.join("dbs").join("steamDB.json")).expect("读回库"),
    )
    .expect("库是 JSON");
    assert_eq!(saved["database"]["101"]["packageId"], "Alpha.Mod");
    assert_eq!(saved["database"]["101"]["steamName"], "Alpha Title");
    assert_eq!(saved["database"]["777"]["packageId"], "Old.Mod");
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn db_build_cancel_keeps_existing_db() {
    const KEY: &str = "0123456789abcdef0123456789abcdef";
    let root = unique_root("db-build-cancel");
    std::fs::create_dir_all(root.join("dbs")).expect("建 dbs");
    let seeded = r#"{"version":1,"database":{"101":{"packageId":"Alpha.Mod"}}}"#;
    std::fs::write(root.join("dbs").join("steamDB.json"), seeded).expect("写种子库");
    std::fs::write(
        root.join("settings.json"),
        serde_json::json!({
            "schema_version": 1,
            "external_steam_metadata_source": "Configured URL",
            "steam_apikey": KEY,
            "build_steam_database_dlc_data": false
        })
        .to_string(),
    )
    .expect("写设置");

    let app_stub = Router::new().route(
        "/IPublishedFileService/QueryFiles/v1/",
        axum::routing::get(|| async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            StatusCode::OK
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 stub 端口");
    let addr = listener.local_addr().expect("stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, app_stub).await.expect("stub 服务");
    });

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_steam_base(format!("http://{addr}"));
    let app = router(state);
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/dbs/build", r#"{"include_dlc_deps":false}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task_id = body["task_id"].as_str().expect("task_id").to_string();
    tokio::time::sleep(Duration::from_millis(30)).await;
    let (status, cancelled) = call(
        app.clone(),
        post_with_token(&format!("/api/tasks/{task_id}/cancel")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cancelled}");
    let task = wait_for_task(app, &task_id).await;
    assert_eq!(task["status"], "cancelled", "实际：{task}");
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        std::fs::read_to_string(root.join("dbs").join("steamDB.json")).expect("旧库仍在"),
        seeded,
        "取消的构建不能改写旧库"
    );
    let backups = std::fs::read_dir(root.join("backups").join("db"))
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert_eq!(backups, 0, "取消前不应产生备份");
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn db_compare_reports_discrepancies_and_validates_refs() {
    let root = unique_root("db-compare");
    std::fs::create_dir_all(root.join("dbs")).expect("建 dbs");
    std::fs::create_dir_all(root.join("backups").join("db")).expect("建备份目录");
    let current = serde_json::json!({
        "version": 1,
        "database": {
            "101": {"packageId": "Alpha.Mod", "dependencies": {"102": ["Beta"]}},
            "102": {"packageId": "Beta.Mod", "dependencies": []},
            "103": {"packageId": "Gamma.Mod", "unpublished": true}
        }
    });
    let backup = serde_json::json!({
        "version": 1,
        "database": {
            "101": {"packageId": "Alpha.Mod", "dependencies": ["102", "999"]},
            "102": {"packageId": "Beta.Mod"},
            "104": {"packageId": "Delta.Mod", "dependencies": []}
        }
    });
    std::fs::write(root.join("dbs").join("steamDB.json"), current.to_string()).expect("写当前库");
    std::fs::write(
        root.join("backups").join("db").join("steamDB-100.json"),
        backup.to_string(),
    )
    .expect("写备份");

    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));
    let (status, report) = call(
        app.clone(),
        post_json_with_token(
            "/api/dbs/compare",
            r#"{"a":{"kind":"current"},"b":{"kind":"backup","name":"steamDB-100.json"}}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["total_a"], 3, "total 是 database 条目数：{report}");
    assert_eq!(report["total_b"], 3);
    let discrepancies = report["discrepancies"].as_array().expect("discrepancies");
    assert_eq!(discrepancies.len(), 1, "{report}");
    assert_eq!(discrepancies[0]["mod_id"], "101");
    assert_eq!(discrepancies[0]["deps_a"], serde_json::json!(["102"]));
    assert_eq!(
        discrepancies[0]["deps_b"],
        serde_json::json!(["102", "999"])
    );

    for (payload, expected) in [
        (
            r#"{"a":{"kind":"backup","name":"../steamDB-1.json"},"b":{"kind":"current"}}"#,
            StatusCode::BAD_REQUEST,
        ),
        (
            r#"{"a":{"kind":"backup","name":"steamDB-404.json"},"b":{"kind":"current"}}"#,
            StatusCode::NOT_FOUND,
        ),
        (
            r#"{"a":{"kind":"current"},"b":{"kind":"current"},"extra":1}"#,
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let (status, body) = call(
            app.clone(),
            post_json_with_token("/api/dbs/compare", payload),
        )
        .await;
        assert_eq!(status, expected, "{payload} → {body}");
    }
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn db_merge_writes_current_with_backup_and_respects_read_only() {
    let root = unique_root("db-merge");
    std::fs::create_dir_all(root.join("dbs")).expect("建 dbs");
    std::fs::create_dir_all(root.join("backups").join("db")).expect("建备份目录");
    let current = serde_json::json!({
        "version": 1,
        "database": {
            "111": {"packageId": "Base.Mod", "steamName": "Base", "localNote": "keep"}
        }
    });
    let source = serde_json::json!({
        "version": 1,
        "database": {
            "111": {"packageId": "Base.Mod", "steamName": "Merged", "dependencies": {"222": ["Other"]}},
            "222": {"packageId": "Other.Mod", "steamName": "Other"}
        }
    });
    std::fs::write(root.join("dbs").join("steamDB.json"), current.to_string()).expect("写当前库");
    std::fs::write(
        root.join("backups").join("db").join("steamDB-123.json"),
        source.to_string(),
    )
    .expect("写备份");

    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));
    let (status, merged) = call(
        app.clone(),
        post_json_with_token(
            "/api/dbs/merge",
            r#"{"base":{"kind":"current"},"source":{"kind":"backup","name":"steamDB-123.json"}}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{merged}");
    assert_eq!(merged["entries"], 2);
    assert_eq!(merged["message"], "Steam 库已合并：2 条");

    let saved: Value = serde_json::from_slice(
        &std::fs::read(root.join("dbs").join("steamDB.json")).expect("读回当前库"),
    )
    .expect("JSON");
    assert_eq!(saved["database"]["111"]["localNote"], "keep");
    assert_eq!(saved["database"]["111"]["steamName"], "Merged");
    assert_eq!(saved["database"]["111"]["dependencies"]["222"][0], "Other");
    assert_eq!(saved["database"]["222"]["packageId"], "Other.Mod");

    let backups: Vec<String> = std::fs::read_dir(root.join("backups").join("db"))
        .expect("备份目录")
        .map(|entry| {
            entry
                .expect("目录项")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert!(backups.len() >= 2, "合并前应新增备份：{backups:?}");
    let mut backup_contents = Vec::new();
    for name in &backups {
        backup_contents.push(
            std::fs::read_to_string(root.join("backups").join("db").join(name)).expect("读备份"),
        );
    }
    assert!(
        backup_contents
            .iter()
            .any(|text| text.contains("localNote")),
        "新备份应包含合并前的当前库：{backups:?}"
    );

    let (_, dbs) = call(app.clone(), get_with_token("/api/dbs")).await;
    let steam = dbs["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["key"] == "steam"))
        .expect("steam 状态");
    assert_eq!(
        steam["backups"].as_array().map(Vec::len),
        Some(backups.len())
    );

    let readonly_root = unique_root("db-merge-ro");
    std::fs::write(
        readonly_root.join("settings.json"),
        r#"{"schema_version":99}"#,
    )
    .expect("写只读设置");
    let readonly = router(AppState::with_token(
        Paths::from_root(readonly_root.clone()),
        Token::new(TOKEN),
    ));
    let (status, body) = call(
        readonly,
        post_json_with_token(
            "/api/dbs/merge",
            r#"{"base":{"kind":"current"},"source":{"kind":"current"}}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&readonly_root).ok();
}

fn write_log_tools_settings(
    root: &std::path::Path,
    steamcmd_install: &std::path::Path,
    workshop_content: &std::path::Path,
    config_folder: &std::path::Path,
) {
    let document = serde_json::json!({
        "schema_version": 1,
        "current_instance": "Default",
        "instances": {
            "Default": {
                "name": "Default",
                "steamcmd_install_path": steamcmd_install.display().to_string(),
                "workshop_folder": workshop_content.display().to_string(),
                "config_folder": config_folder.display().to_string(),
                "local_folder": ""
            }
        }
    });
    std::fs::write(root.join("settings.json"), document.to_string()).expect("写设置");
}

fn write_workshop_acf(path: &std::path::Path, body: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("建 ACF 目录");
    }
    std::fs::write(path, body).expect("写 ACF");
}

fn settings_backup_names(root: &std::path::Path) -> Vec<String> {
    let dir = Paths::from_root(root.to_path_buf()).settings_backups_dir();
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[tokio::test]
async fn acf_log_merges_sources_matches_mods_and_hides_paths() {
    let root = unique_root("acf-log");
    let steamcmd_dir = root.join("steamcmd");
    let workshop_content = root
        .join("steam")
        .join("steamapps")
        .join("workshop")
        .join("content")
        .join("294100");
    let config_dir = root.join("Config");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    write_log_tools_settings(&root, &steamcmd_dir, &workshop_content, &config_dir);

    let steamcmd_acf = steamcmd_dir
        .join("steamapps")
        .join("workshop")
        .join("appworkshop_294100.acf");
    write_workshop_acf(
        &steamcmd_acf,
        r#"
"AppWorkshop"
{
    "appid" "294100"
    "WorkshopItemsInstalled"
    {
        "1001"
        {
            "manifestid" "111"
            "size" "2048"
            "timeupdated" "1700000001"
        }
        "2002"
        {
            "manifestid" "222"
            "size" "4096"
            "timeupdated" "1700000002"
        }
    }
}
"#,
    );
    let steam_acf = root
        .join("steam")
        .join("steamapps")
        .join("workshop")
        .join("appworkshop_294100.acf");
    write_workshop_acf(
        &steam_acf,
        r#"
"AppWorkshop"
{
    "appid" "294100"
    "WorkshopItemsInstalled"
    {
        "1001"
        {
            "manifestid" "111-steam"
            "size" "3000"
            "timeupdated" "1700000009"
        }
    }
}
"#,
    );

    let mod_dir = root.join("mods").join("1001");
    std::fs::create_dir_all(&mod_dir).expect("建模组目录");
    let mut matched = listed(&mod_dir.display().to_string(), "Bob.Tools", "Tools", true);
    matched.path_hash = "mod-1001".to_string();
    matched.published_file_id = Some("1001".to_string());
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![matched]);
    let app = router(state.clone());

    let (status, body) = call(app.clone(), get_with_token("/api/logs/acf")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sources = body["sources"].as_array().expect("sources");
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0]["key"], "steamcmd");
    assert_eq!(sources[0]["available"], true);
    assert_eq!(sources[0]["count"], 2);
    assert_eq!(sources[1]["key"], "steam");
    assert_eq!(sources[1]["available"], true);
    assert_eq!(sources[1]["count"], 1);

    let items = body["items"].as_array().expect("items");
    assert_eq!(items.len(), 2, "{body}");
    let merged = items
        .iter()
        .find(|item| item["pfid"] == "1001")
        .expect("合并条目 1001");
    assert_eq!(merged["sources"], serde_json::json!(["steamcmd", "steam"]));
    assert_eq!(merged["name"], "Tools");
    assert_eq!(merged["package_id"], "Bob.Tools");
    assert_eq!(merged["mod_id"], "mod-1001");
    assert_eq!(merged["active"], true);
    assert_eq!(merged["time_updated"], 1_700_000_009);
    assert_eq!(merged["size"], 3000);
    assert_eq!(merged["manifest_id"], "111");
    assert!(
        merged["folder_token"].as_str().is_some(),
        "匹配到的模组应签发目录 token"
    );
    assert_eq!(
        merged["workshop_url"],
        "https://steamcommunity.com/sharedfiles/filedetails/?id=1001"
    );

    let unmatched = items
        .iter()
        .find(|item| item["pfid"] == "2002")
        .expect("未安装条目 2002");
    assert!(unmatched["name"].is_null());
    assert!(unmatched["folder_token"].is_null());
    assert_eq!(unmatched["active"], false);
    assert_eq!(unmatched["sources"], serde_json::json!(["steamcmd"]));

    let raw = body.to_string();
    assert!(
        !raw.contains(&root.display().to_string()),
        "ACF 响应不应包含真实路径：{raw}"
    );

    // 损坏的 ACF 只回固定错误，不泄露路径。
    let broken_root = unique_root("acf-broken");
    let broken_dir = broken_root.join("steamcmd");
    let broken_config = broken_root.join("Config");
    std::fs::create_dir_all(&broken_config).expect("建配置目录");
    write_log_tools_settings(&broken_root, &broken_dir, &workshop_content, &broken_config);
    write_workshop_acf(
        &broken_dir
            .join("steamapps")
            .join("workshop")
            .join("appworkshop_294100.acf"),
        "\"AppWorkshop\" { \"WorkshopItemsInstalled\" {\n",
    );
    let broken_state =
        AppState::with_token(Paths::from_root(broken_root.clone()), Token::new(TOKEN));
    let (status, broken_body) = call(router(broken_state), get_with_token("/api/logs/acf")).await;
    assert_eq!(status, StatusCode::OK, "{broken_body}");
    let broken_sources = broken_body["sources"].as_array().expect("sources");
    let steamcmd_source = broken_sources
        .iter()
        .find(|source| source["key"] == "steamcmd")
        .expect("steamcmd source");
    assert_eq!(steamcmd_source["available"], false);
    assert_eq!(steamcmd_source["error"], "ACF 解析失败");
    assert!(!broken_body.to_string().contains("appworkshop"));

    let (status, _) = call(router(state.clone()), get("/api/logs/acf")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&broken_root).ok();
}

#[tokio::test]
async fn file_search_respects_scope_regex_and_issues_openable_tokens() {
    let root = unique_root("file-search");
    let mods_root = root.join("mods");
    let alpha_dir = mods_root.join("Alpha");
    let beta_dir = mods_root.join("Beta");
    let config_dir = root.join("Config");
    std::fs::create_dir_all(alpha_dir.join("About")).expect("建 Alpha/About");
    std::fs::create_dir_all(alpha_dir.join("Languages").join("English")).expect("建翻译目录");
    std::fs::create_dir_all(beta_dir.join("About")).expect("建 Beta/About");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    std::fs::write(
        alpha_dir.join("About").join("About.xml"),
        "<About><name>Vanilla Tools</name><load>load C:\\Users\\zhou\\mod.xml Vanilla Tools</load></About>",
    )
    .expect("写 Alpha About");
    std::fs::write(
        alpha_dir.join("Languages").join("English").join("Keys.xml"),
        "key=Vanilla Tools",
    )
    .expect("写翻译");
    std::fs::write(
        beta_dir.join("About").join("About.xml"),
        "<About><name>Beta</name><note>Vanilla Tools beta</note></About>",
    )
    .expect("写 Beta About");
    std::fs::write(
        config_dir.join("ModsConfig.xml"),
        "<ModsConfigData><activeMods><li>Bob.Tools</li></activeMods></ModsConfigData>",
    )
    .expect("写 ModsConfig");
    write_log_tools_settings(
        &root,
        &root.join("steamcmd"),
        &root.join("no-workshop"),
        &config_dir,
    );

    let mut alpha = listed(&alpha_dir.display().to_string(), "Bob.Tools", "Tools", true);
    alpha.path_hash = "alpha-hash".to_string();
    let mut beta = listed(&beta_dir.display().to_string(), "Carol.Beta", "Beta", true);
    beta.path_hash = "beta-hash".to_string();
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir.clone(),
        mods_config: config_dir.join("ModsConfig.xml"),
        local_folder: Some(mods_root.clone()),
        workshop_folder: None,
        game_folder: None,
    });
    state.set_mods(vec![alpha, beta]);
    state.set_active_order(vec![alpha_dir.clone()]);
    let opened: Arc<Mutex<Vec<(PathBuf, bool)>>> = Arc::new(Mutex::new(Vec::new()));
    let captured = opened.clone();
    state.set_open_path_handler(move |path, reveal| {
        captured
            .lock()
            .expect("锁捕获器")
            .push((path.to_path_buf(), reveal));
        Ok(())
    });
    let app = router(state.clone());

    // 默认 scope=all、xml_only=true、跳过翻译目录；非正则匹配。
    let (status, body) = call(
        app.clone(),
        post_json_with_token(
            "/api/search/files",
            r#"{"query":"Vanilla Tools","scope":"active"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let results = body["results"].as_array().expect("results");
    assert_eq!(results.len(), 1, "{body}");
    let hit = &results[0];
    assert_eq!(hit["root_id"], "alpha-hash");
    assert_eq!(hit["root_name"], "Tools");
    assert_eq!(hit["relative_path"], "About/About.xml");
    assert_eq!(hit["file_name"], "About.xml");
    assert_eq!(hit["line_number"], 1);
    assert!(
        !hit["preview"].as_str().unwrap_or_default().contains("zhou"),
        "预览应脱敏：{hit}"
    );
    assert!(
        hit["preview"]
            .as_str()
            .unwrap_or_default()
            .contains("<path>")
    );
    let file_token = hit["file_token"].as_str().expect("file_token").to_string();
    let folder_token = hit["folder_token"]
        .as_str()
        .expect("folder_token")
        .to_string();
    assert!(!body.to_string().contains(&root.display().to_string()));

    // inactive 只搜未激活的 Beta。
    let (status, inactive) = call(
        app.clone(),
        post_json_with_token(
            "/api/search/files",
            r#"{"query":"Vanilla Tools","scope":"inactive"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{inactive}");
    let inactive_results = inactive["results"].as_array().expect("results");
    assert_eq!(inactive_results.len(), 1);
    assert_eq!(inactive_results[0]["root_id"], "beta-hash");

    // configs 范围根 ID 为 configs。
    let (status, configs) = call(
        app.clone(),
        post_json_with_token(
            "/api/search/files",
            r#"{"query":"Bob.Tools","scope":"configs"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{configs}");
    let config_hits = configs["results"].as_array().expect("results");
    assert_eq!(config_hits.len(), 1);
    assert_eq!(config_hits[0]["root_id"], "configs");
    assert_eq!(config_hits[0]["relative_path"], "ModsConfig.xml");

    // 正则子集搜索 + 非法正则 400 + limit 越界 400。
    let (status, regex_body) = call(
        app.clone(),
        post_json_with_token(
            "/api/search/files",
            r#"{"query":"<name>[^<]+</name>","scope":"all","use_regex":true}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{regex_body}");
    assert_eq!(regex_body["results"].as_array().map(Vec::len), Some(2));

    let (status, invalid) = call(
        app.clone(),
        post_json_with_token("/api/search/files", r#"{"query":"(","use_regex":true}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
    assert_eq!(invalid["code"], "invalid_request");

    let (status, bad_limit) = call(
        app.clone(),
        post_json_with_token("/api/search/files", r#"{"query":"Vanilla","limit":501}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad_limit}");

    let (status, unknown_field) = call(
        app.clone(),
        post_json_with_token(
            "/api/search/files",
            r#"{"query":"Vanilla","path":"C:/secret"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{unknown_field}");

    // token 打开：文件 / 目录，测试注入捕获器，不真正拉系统程序。
    let (status, opened_body) = call(
        app.clone(),
        post_json_with_token("/api/files/open", &format!(r#"{{"token":"{file_token}"}}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{opened_body}");
    assert_eq!(opened_body["opened"], true);
    let (status, reveal_body) = call(
        app.clone(),
        post_json_with_token(
            "/api/files/open",
            &format!(r#"{{"token":"{folder_token}","reveal":true}}"#),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reveal_body}");
    {
        let captured = opened.lock().expect("锁捕获器");
        assert_eq!(captured.len(), 2);
        assert_eq!(captured[0].0, alpha_dir.join("About").join("About.xml"));
        assert!(!captured[0].1);
        assert_eq!(captured[1].0, alpha_dir.join("About"));
        assert!(captured[1].1);
    }

    // 未知 token 404；重新扫描后旧 token 失效。
    let (status, unknown) = call(
        app.clone(),
        post_json_with_token("/api/files/open", r#"{"token":"not-a-token"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{unknown}");
    state.set_mods(vec![]);
    let (status, stale) = call(
        app.clone(),
        post_json_with_token("/api/files/open", &format!(r#"{{"token":"{file_token}"}}"#)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{stale}");

    let (status, _) = call(
        router(state),
        Request::builder()
            .method("POST")
            .uri("/api/search/files")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"query":"Vanilla"}"#))
            .expect("构造未鉴权请求"),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn troubleshoot_audit_reports_checks_without_leaking_paths() {
    let root = unique_root("troubleshoot-audit");
    let steamcmd_dir = root.join("steamcmd");
    let config_dir = root.join("Config");
    let game_dir = root.join("Game");
    let local_mods = game_dir.join("Mods");
    let workshop_content = steamcmd_dir
        .join("steamapps")
        .join("workshop")
        .join("content")
        .join("294100");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    std::fs::create_dir_all(&local_mods).expect("建 Mods 目录");
    std::fs::create_dir_all(workshop_content.join("1001")).expect("建工坊内容目录");
    let depotcache = steamcmd_dir.join("depotcache");
    std::fs::create_dir_all(&depotcache).expect("建 depotcache");
    std::fs::write(depotcache.join("294100_111.manifest"), b"manifest").expect("写缓存文件");
    std::fs::write(
        config_dir.join("ModsConfig.xml"),
        r#"<?xml version="1.0" encoding="utf-8"?>
<ModsConfigData>
  <version>1.4</version>
  <activeMods>
    <li>ludeon.rimworld</li>
    <li>example.mod</li>
  </activeMods>
  <knownExpansions />
</ModsConfigData>
"#,
    )
    .expect("写 ModsConfig");
    let steamcmd_acf = steamcmd_dir
        .join("steamapps")
        .join("workshop")
        .join("appworkshop_294100.acf");
    write_workshop_acf(
        &steamcmd_acf,
        r#"
"AppWorkshop"
{
    "appid" "294100"
    "WorkshopItemsInstalled"
    {
        "1001"
        {
            "manifestid" "111"
            "size" "2048"
            "timeupdated" "1700000001"
        }
        "2002"
        {
            "manifestid" "222"
            "size" "4096"
            "timeupdated" "1700000002"
        }
    }
    "WorkshopItemDetails"
    {
        "1001"
        {
            "manifestid" "111"
        }
        "2002"
        {
            "manifestid" "222"
        }
    }
}
"#,
    );
    let document = serde_json::json!({
        "schema_version": 1,
        "current_instance": "Default",
        "instances": {
            "Default": {
                "name": "Default",
                "game_folder": game_dir.display().to_string(),
                "config_folder": config_dir.display().to_string(),
                "local_folder": local_mods.display().to_string(),
                "workshop_folder": "",
                "steamcmd_install_path": steamcmd_dir.display().to_string()
            }
        }
    });
    std::fs::write(root.join("settings.json"), document.to_string()).expect("写设置");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);
    let acf_before = std::fs::read(&steamcmd_acf).expect("读 ACF");

    let (status, body) = call(app.clone(), get_with_token("/api/troubleshoot/audit")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let checks = body["checks"].as_array().expect("checks 数组");
    let by_key = |key: &str| {
        checks
            .iter()
            .find(|item| item["key"] == key)
            .unwrap_or_else(|| panic!("缺少检查项 {key}: {body}"))
    };
    assert_eq!(checks.len(), 5, "{body}");
    assert_eq!(by_key("instance_paths")["status"], "ok", "{body}");
    assert_eq!(by_key("mods_config")["status"], "ok", "{body}");
    assert_eq!(by_key("mods_config")["count"], 2, "{body}");
    assert_eq!(by_key("steamcmd_depotcache")["status"], "ok", "{body}");
    assert_eq!(by_key("steamcmd_depotcache")["count"], 1, "{body}");
    assert_eq!(by_key("workshop_orphans")["status"], "warning", "{body}");
    assert_eq!(by_key("workshop_orphans")["count"], 1, "{body}");
    assert_eq!(by_key("acf_readable")["status"], "ok", "{body}");
    assert_eq!(by_key("acf_readable")["count"], 1, "{body}");
    assert!(
        !body.to_string().contains(root.to_string_lossy().as_ref()),
        "审计响应不应回显路径：{body}"
    );
    assert_eq!(std::fs::read(&steamcmd_acf).expect("再读 ACF"), acf_before);
    assert!(
        !root.join("backups").join("troubleshoot").exists(),
        "审计不应写备份"
    );

    let (status, _) = call(
        router(AppState::with_token(
            Paths::from_root(root.clone()),
            Token::new(TOKEN),
        )),
        Request::builder()
            .method("GET")
            .uri("/api/troubleshoot/audit")
            .body(Body::empty())
            .expect("构造未鉴权请求"),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn troubleshoot_apply_requires_confirm_and_creates_recoverable_backups() {
    let root = unique_root("troubleshoot-apply");
    let steamcmd_dir = root.join("steamcmd");
    let config_dir = root.join("Config");
    let game_dir = root.join("Game");
    let local_mods = game_dir.join("Mods");
    let old_mod = local_mods.join("OldMod").join("About");
    std::fs::create_dir_all(&old_mod).expect("建本地模组目录");
    std::fs::write(old_mod.join("About.xml"), b"<ModMetaData />").expect("写本地模组");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    std::fs::write(
        config_dir.join("ModsConfig.xml"),
        r#"<?xml version="1.0" encoding="utf-8"?>
<ModsConfigData>
  <version>1.4</version>
  <activeMods>
    <li>ludeon.rimworld</li>
    <li>example.mod</li>
  </activeMods>
  <knownExpansions>
    <li>ludeon.rimworld.royalty</li>
  </knownExpansions>
</ModsConfigData>
"#,
    )
    .expect("写 ModsConfig");
    let depotcache = steamcmd_dir.join("depotcache");
    std::fs::create_dir_all(&depotcache).expect("建 depotcache");
    std::fs::write(depotcache.join("294100_111.manifest"), b"cached").expect("写缓存文件");
    let workshop_content = steamcmd_dir
        .join("steamapps")
        .join("workshop")
        .join("content")
        .join("294100");
    std::fs::create_dir_all(workshop_content.join("1001")).expect("建工坊内容目录");
    let steamcmd_acf = steamcmd_dir
        .join("steamapps")
        .join("workshop")
        .join("appworkshop_294100.acf");
    write_workshop_acf(
        &steamcmd_acf,
        r#"
"AppWorkshop"
{
    "appid" "294100"
    "WorkshopItemsInstalled"
    {
        "1001"
        {
            "manifestid" "111"
            "size" "2048"
            "timeupdated" "1700000001"
        }
        "2002"
        {
            "manifestid" "222"
            "size" "4096"
            "timeupdated" "1700000002"
        }
    }
    "WorkshopItemDetails"
    {
        "1001"
        {
            "manifestid" "111"
        }
        "2002"
        {
            "manifestid" "222"
        }
    }
}
"#,
    );
    let settings = serde_json::json!({
        "schema_version": 1,
        "current_instance": "Default",
        "instances": {
            "Default": {
                "name": "Default",
                "game_folder": game_dir.display().to_string(),
                "config_folder": config_dir.display().to_string(),
                "local_folder": local_mods.display().to_string(),
                "workshop_folder": "",
                "steamcmd_install_path": steamcmd_dir.display().to_string()
            }
        }
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);

    for body in [
        r#"{"action":"clear_depotcache","confirm":false}"#,
        r#"{"action":"clear_depotcache"}"#,
        r#"{"action":"clear_depotcache","confirm":true,"extra":1}"#,
        r#"{"action":"unknown","confirm":true}"#,
    ] {
        let (status, response) = call(
            app.clone(),
            post_json_with_token("/api/troubleshoot/apply", body),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body} -> {response}");
        assert_eq!(response["code"], "invalid_request");
    }
    assert!(depotcache.is_dir(), "拒绝请求时不应执行动作");

    let (status, cleared) = call(
        app.clone(),
        post_json_with_token(
            "/api/troubleshoot/apply",
            r#"{"action":"clear_depotcache","confirm":true}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cleared}");
    assert_eq!(cleared["action"], "clear_depotcache");
    assert!(!depotcache.exists(), "depotcache 应被移除");
    let backup_root = root.join("backups").join("troubleshoot");
    let backup_dirs = |action: &str| -> Vec<std::path::PathBuf> {
        std::fs::read_dir(&backup_root)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| entry.file_name().to_string_lossy().contains(action))
                    .map(|entry| entry.path())
                    .collect()
            })
            .unwrap_or_default()
    };
    let depot_backups = backup_dirs("clear_depotcache");
    assert_eq!(depot_backups.len(), 1, "应有 depotcache 备份");
    assert!(
        depot_backups[0]
            .join("depotcache")
            .join("294100_111.manifest")
            .is_file(),
        "清理前应备份缓存文件"
    );

    let (status, reset) = call(
        app.clone(),
        post_json_with_token(
            "/api/troubleshoot/apply",
            r#"{"action":"reset_mods_config","confirm":true}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reset}");
    let config_text = std::fs::read_to_string(config_dir.join("ModsConfig.xml")).expect("读配置");
    assert!(config_text.contains("ludeon.rimworld"), "{config_text}");
    assert!(!config_text.contains("example.mod"), "{config_text}");
    assert!(
        config_text.contains("ludeon.rimworld.royalty"),
        "{config_text}"
    );
    let reset_backups = backup_dirs("reset_mods_config");
    assert_eq!(reset_backups.len(), 1, "应有 ModsConfig 备份");
    let reset_backup =
        std::fs::read_to_string(reset_backups[0].join("ModsConfig.xml")).expect("读配置备份");
    assert!(reset_backup.contains("example.mod"), "备份应保留原激活列表");

    let (status, cleared_mods) = call(
        app.clone(),
        post_json_with_token(
            "/api/troubleshoot/apply",
            r#"{"action":"clear_mods","confirm":true}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cleared_mods}");
    assert!(local_mods.is_dir(), "应保留空的 Mods 目录");
    assert_eq!(
        std::fs::read_dir(&local_mods)
            .expect("读 Mods 目录")
            .count(),
        0,
        "本地 Mods 目录应被清空"
    );
    let mod_backups = backup_dirs("clear_mods");
    assert_eq!(mod_backups.len(), 1, "应有本地模组备份");
    assert!(
        mod_backups[0]
            .join("Mods")
            .join("OldMod")
            .join("About")
            .join("About.xml")
            .is_file(),
        "清理前应备份本地模组"
    );
    assert!(mod_backups[0].join("ModsConfig.xml").is_file());

    let (status, cleaned_orphans) = call(
        app.clone(),
        post_json_with_token(
            "/api/troubleshoot/apply",
            r#"{"action":"cleanup_orphans","confirm":true}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cleaned_orphans}");
    let acf_after = std::fs::read_to_string(&steamcmd_acf).expect("读 ACF");
    assert!(!acf_after.contains("2002"), "孤儿条目应被移除：{acf_after}");
    assert!(acf_after.contains("1001"), "已安装条目应保留：{acf_after}");
    let orphan_backups = backup_dirs("cleanup_orphans");
    assert_eq!(orphan_backups.len(), 1, "应有 ACF 备份");
    assert!(orphan_backups[0].join("appworkshop_0.acf").is_file());
    for response in [&cleared, &reset, &cleared_mods, &cleaned_orphans] {
        assert!(
            !response
                .to_string()
                .contains(root.to_string_lossy().as_ref()),
            "动作响应不应回显路径：{response}"
        );
    }

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn troubleshoot_apply_is_rejected_in_read_only_mode() {
    let root = unique_root("troubleshoot-readonly");
    std::fs::write(root.join("settings.json"), r#"{"schema_version": 99}"#).expect("未来版本设置");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let (status, body) = call(
        router(state),
        post_json_with_token(
            "/api/troubleshoot/apply",
            r#"{"action":"clear_depotcache","confirm":true}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "conflict");
    assert!(
        !root.join("backups").join("troubleshoot").exists(),
        "只读模式不应创建排查备份"
    );
    std::fs::remove_dir_all(&root).ok();
}

/// 写一份当前实例带本地 / 工坊 / SteamCMD 目录的设置（`POST /api/mods/delete` 用例）。
fn write_delete_settings(
    root: &std::path::Path,
    local: &std::path::Path,
    workshop: &std::path::Path,
    steamcmd: &std::path::Path,
    aux_limit: i64,
    steam_client_integration: bool,
) {
    let document = serde_json::json!({
        "schema_version": 1,
        "current_instance": "Default",
        "aux_db_time_limit": aux_limit,
        "instances": {
            "Default": {
                "name": "Default",
                "local_folder": local.display().to_string(),
                "workshop_folder": workshop.display().to_string(),
                "steamcmd_install_path": steamcmd.display().to_string(),
                "steamcmd_auto_clear_depot_cache": true,
                "steam_client_integration": steam_client_integration
            }
        }
    });
    std::fs::write(root.join("settings.json"), document.to_string()).expect("写设置");
}

fn write_test_mod(dir: &std::path::Path, package_id: &str, pfid: Option<&str>) {
    std::fs::create_dir_all(dir.join("About")).expect("建 About");
    std::fs::write(
        dir.join("About").join("About.xml"),
        format!(
            "<ModMetaData><packageId>{package_id}</packageId><name>{package_id}</name></ModMetaData>"
        ),
    )
    .expect("写 About.xml");
    if let Some(pfid) = pfid {
        std::fs::write(dir.join("About").join("PublishedFileId.txt"), pfid).expect("写 pfid");
    }
}

fn boot_delete_state(root: &std::path::Path) -> (AppState, Vec<ListedMod>) {
    let paths = Paths::from_root(root.to_path_buf());
    let boot = riman_server::instance::bootstrap_with(&paths, || None);
    let state = AppState::with_token(paths, Token::new(TOKEN));
    state.set_mods(boot.mods.clone());
    state.set_active_order(boot.active);
    if let Some(runtime) = boot.instance {
        state.set_instance(runtime);
    }
    (state, boot.mods)
}

fn id_by_package<'a>(mods: &'a [ListedMod], package_id: &str) -> &'a str {
    mods.iter()
        .find(|item| {
            item.package_id()
                .is_some_and(|id| id.as_str().eq_ignore_ascii_case(package_id))
        })
        .map(|item| item.path_hash.as_str())
        .unwrap_or_else(|| panic!("找不到模组 {package_id}"))
}

#[tokio::test]
async fn mods_delete_validates_gates_and_protects_official_content() {
    let root = unique_root("mods-delete-guard");
    let local = root.join("local");
    let workshop = root.join("workshop");
    let steamcmd = root.join("steamcmd");
    write_test_mod(&local.join("KeepA"), "Test.KeepA", None);
    write_test_mod(&local.join("LudeonFake"), "Ludeon.RimWorld.Fake", None);
    write_test_mod(&workshop.join("222"), "Test.Work222", Some("222"));
    write_test_mod(&root.join("outside").join("Outside"), "Test.Outside", None);
    write_delete_settings(&root, &local, &workshop, &steamcmd, -1, false);
    let (state, mut mods) = boot_delete_state(&root);
    let outside = root.join("outside").join("Outside");
    mods.push(ListedMod {
        path: outside.clone(),
        path_hash: riman_core::hash::path_hash(&outside),
        mod_type: ModType::Local,
        published_file_id: None,
        about: Some(AboutXml {
            package_id: PackageId::new("Test.Outside"),
            name: "Outside".to_string(),
            authors: Vec::new(),
            mod_version: None,
            supported_versions: Vec::new(),
            url: None,
            description: None,
            mod_icon_path: None,
            rules: Rules::default(),
        }),
        valid: true,
        invalid_reason: None,
    });
    let outside_id = mods.last().expect("outside").path_hash.clone();
    state.set_mods(mods.clone());
    let app = router(state.clone());
    let keep_id = id_by_package(&mods, "Test.KeepA").to_string();
    let official_id = id_by_package(&mods, "Ludeon.RimWorld.Fake").to_string();
    let work_id = id_by_package(&mods, "Test.Work222").to_string();

    // 请求体校验：全部在删文件之前拒绝。
    for body in [
        serde_json::json!({"action": "delete", "ids": []}).to_string(),
        serde_json::json!({"action": "explode", "ids": [keep_id]}).to_string(),
        serde_json::json!({"action": "delete", "ids": [123]}).to_string(),
        serde_json::json!({"action": "delete", "ids": [keep_id], "extra": true}).to_string(),
        serde_json::json!({"ids": [keep_id]}).to_string(),
        serde_json::json!({"action": "delete"}).to_string(),
        "[]".to_string(),
    ] {
        let (status, error) =
            call(app.clone(), post_json_with_token("/api/mods/delete", &body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body} -> {error}");
        assert_eq!(error["code"], "invalid_request");
    }
    let (status, error) = call(
        app.clone(),
        post_json_with_token("/api/mods/delete", r#"{"action":"delete","ids":["nope"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    assert!(local.join("KeepA").is_dir(), "未知 id 不应删除任何模组");

    // 官方内容跳过，不删目录。
    let body = serde_json::json!({"action": "delete", "ids": [official_id]}).to_string();
    let (status, reply) = call(app.clone(), post_json_with_token("/api/mods/delete", &body)).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["deleted"], serde_json::json!([]));
    assert_eq!(reply["skipped"][0]["id"], official_id);
    assert_eq!(reply["skipped"][0]["reason"], "official_expansion");
    assert!(
        local
            .join("LudeonFake")
            .join("About")
            .join("About.xml")
            .is_file()
    );

    // 不在允许根目录直接子目录的路径：not_allowed，外部文件保留。
    let body = serde_json::json!({"action": "delete", "ids": [outside_id]}).to_string();
    let (status, reply) = call(app.clone(), post_json_with_token("/api/mods/delete", &body)).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["deleted"], serde_json::json!([]));
    assert_eq!(reply["failed"][0]["id"], outside_id);
    assert_eq!(reply["failed"][0]["reason"], "not_allowed");
    assert!(outside.join("About").join("About.xml").is_file());

    // Steam 联动但所选模组没有 Workshop 编号 → 400，不删文件。
    let body = serde_json::json!({"action": "delete_unsubscribe", "ids": [keep_id]}).to_string();
    let (status, error) = call(app.clone(), post_json_with_token("/api/mods/delete", &body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap_or_default()
            .contains("Workshop 编号"),
        "{error}"
    );
    assert!(local.join("KeepA").is_dir());

    // 有 Workshop 编号但未开启 Steam 客户端集成 → 400，不删文件、不建任务。
    let body = serde_json::json!({"action": "delete_unsubscribe", "ids": [work_id]}).to_string();
    let (status, error) = call(app.clone(), post_json_with_token("/api/mods/delete", &body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap_or_default()
            .contains("steam_client_integration"),
        "{error}"
    );
    assert!(workshop.join("222").is_dir());
    assert!(state.tasks().is_empty());

    // 响应不回显绝对路径。
    assert!(!error.to_string().contains(root.to_string_lossy().as_ref()));

    // 设置只读 → 409。
    let readonly_root = unique_root("mods-delete-readonly");
    std::fs::write(
        readonly_root.join("settings.json"),
        r#"{"schema_version": 99}"#,
    )
    .expect("未来版本设置");
    let readonly = AppState::with_token(Paths::from_root(readonly_root.clone()), Token::new(TOKEN));
    let (status, error) = call(
        router(readonly),
        post_json_with_token("/api/mods/delete", r#"{"action":"delete","ids":["x"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["code"], "conflict");
    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&readonly_root).ok();
}

#[tokio::test]
async fn mods_delete_actions_remove_files_update_aux_purge_and_broadcast() {
    let root = unique_root("mods-delete-actions");
    let local = root.join("local");
    let workshop = root.join("workshop");
    let steamcmd = root.join("steamcmd");
    let paths = Paths::from_root(root.clone());

    // ModAll：整目录删除 + aux 行删除（aux_db_time_limit = 0）。
    let mod_all = local.join("ModAll");
    write_test_mod(&mod_all, "Test.All", None);
    std::fs::create_dir_all(mod_all.join("Textures")).expect("建 Textures");
    std::fs::write(mod_all.join("Textures").join("A.dds"), b"dds").expect("写 dds");
    std::fs::write(mod_all.join("Textures").join("B.png"), b"png").expect("写 png");
    // ModSteamCmd：本地目录带 PublishedFileId → 扫描为 SteamCmd，触发 ACF purge。
    let mod_steamcmd = local.join("ModSteamCmd");
    write_test_mod(&mod_steamcmd, "Test.SteamCmd", Some("111"));
    let acf_dir = steamcmd.join("steamapps").join("workshop");
    std::fs::create_dir_all(&acf_dir).expect("建 ACF 目录");
    let acf_path = acf_dir.join("appworkshop_294100.acf");
    std::fs::write(
        &acf_path,
        "\"AppWorkshop\"\n{\n\t\"appid\"\t\t\"294100\"\n\t\"WorkshopItemsInstalled\"\n\t{\n\t\t\"111\"\n\t\t{\n\t\t\t\"manifestid\"\t\t\"111\"\n\t\t\t\"timeupdated\"\t\t\"1\"\n\t\t}\n\t}\n\t\"WorkshopItemDetails\"\n\t{\n\t\t\"111\"\n\t\t{\n\t\t\t\"manifest\"\t\t\"111\"\n\t\t\t\"timeupdated\"\t\t\"1\"\n\t\t}\n\t}\n}\n",
    )
    .expect("写 ACF");
    let depotcache = steamcmd.join("depotcache");
    std::fs::create_dir_all(&depotcache).expect("建 depotcache");
    let manifest = depotcache.join("294100_111.manifest");
    std::fs::write(&manifest, b"manifest").expect("写 manifest");
    // ModKeepDds / ModDdsOnly / Work333。
    let mod_keep = local.join("ModKeepDds");
    write_test_mod(&mod_keep, "Test.KeepDds", None);
    std::fs::write(mod_keep.join("A.dds"), b"dds").expect("写 dds");
    std::fs::write(mod_keep.join("B.txt"), b"txt").expect("写 txt");
    let mod_dds = local.join("ModDdsOnly");
    write_test_mod(&mod_dds, "Test.DdsOnly", None);
    std::fs::write(mod_dds.join("A.dds"), b"dds").expect("写 dds");
    std::fs::write(mod_dds.join("B.txt"), b"txt").expect("写 txt");
    write_test_mod(&workshop.join("333"), "Test.Work333", Some("333"));

    write_delete_settings(&root, &local, &workshop, &steamcmd, 0, false);
    let (state, mods) = boot_delete_state(&root);
    let app = router(state.clone());
    let all_id = id_by_package(&mods, "Test.All").to_string();
    let steamcmd_id = id_by_package(&mods, "Test.SteamCmd").to_string();
    let keep_id = id_by_package(&mods, "Test.KeepDds").to_string();
    let dds_id = id_by_package(&mods, "Test.DdsOnly").to_string();
    let work_id = id_by_package(&mods, "Test.Work333").to_string();

    // 预置 aux 记录与标签。
    let aux_store = riman_core::AuxStore::open(paths.dbs_dir().join("aux.db")).expect("开 aux");
    aux_store
        .set_notes(&mod_all.to_string_lossy(), "keep me")
        .expect("写备注");
    aux_store
        .replace_tags(&mod_all.to_string_lossy(), &["tag-a".to_string()])
        .expect("写标签");
    aux_store
        .set_notes(&mod_dds.to_string_lossy(), "dds only")
        .expect("写备注");

    let mut events = state.subscribe();

    // delete：整目录删除 + aux 行删除 + 事件。
    let body = serde_json::json!({"action": "delete", "ids": [all_id]}).to_string();
    let (status, reply) = call(app.clone(), post_json_with_token("/api/mods/delete", &body)).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["deleted"], serde_json::json!([all_id]));
    assert_eq!(reply["failed"], serde_json::json!([]));
    assert_eq!(reply["skipped"], serde_json::json!([]));
    assert!(reply["subscription_task_id"].is_null());
    assert!(reply["warning"].is_null());
    assert!(!mod_all.exists(), "delete 应移除整个目录");
    assert!(
        aux_store
            .get(&mod_all.to_string_lossy())
            .expect("读 aux")
            .is_none(),
        "aux_db_time_limit=0 时应删除 aux 行"
    );
    let event = events.try_recv().expect("应广播 mods_changed");
    assert!(
        matches!(event, ServerEvent::ModsChanged { .. }),
        "事件应为 mods_changed：{event:?}"
    );

    // delete_keep_dds：保留 .dds，其余删除。
    let body = serde_json::json!({"action": "delete_keep_dds", "ids": [keep_id]}).to_string();
    let (status, reply) = call(app.clone(), post_json_with_token("/api/mods/delete", &body)).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["deleted"], serde_json::json!([keep_id]));
    assert!(mod_keep.join("A.dds").is_file());
    assert!(!mod_keep.join("B.txt").exists());
    assert!(!mod_keep.join("About").exists());

    // delete_dds_only：只删 .dds，不更新 aux 记录。
    let body = serde_json::json!({"action": "delete_dds_only", "ids": [dds_id]}).to_string();
    let (status, reply) = call(app.clone(), post_json_with_token("/api/mods/delete", &body)).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["deleted"], serde_json::json!([dds_id]));
    assert!(!mod_dds.join("A.dds").exists());
    assert!(mod_dds.join("B.txt").is_file());
    assert!(
        aux_store
            .get(&mod_dds.to_string_lossy())
            .expect("读 aux")
            .is_some(),
        "delete_dds_only 不应改动 aux 记录"
    );

    // delete SteamCmd 模组：目录删除 + ACF / depotcache 清理。
    let body = serde_json::json!({"action": "delete", "ids": [steamcmd_id]}).to_string();
    let (status, reply) = call(app.clone(), post_json_with_token("/api/mods/delete", &body)).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["deleted"], serde_json::json!([steamcmd_id]));
    assert!(reply["warning"].is_null(), "{reply}");
    assert!(!mod_steamcmd.exists());
    let acf_after = std::fs::read_to_string(&acf_path).expect("读 ACF");
    assert!(
        !acf_after.contains("\"111\""),
        "ACF 条目应被清理：{acf_after}"
    );
    assert!(!manifest.exists(), "depotcache manifest 应被清理");

    // 列表已按磁盘重扫：剩余工坊模组还在，被删模组消失。
    let (status, list) = call(app.clone(), get_with_token("/api/mods?list=inactive")).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let ids: Vec<&str> = list["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    assert!(ids.contains(&work_id.as_str()), "{list}");
    // 整目录删除的模组从列表消失；keep_dds / dds_only 留下的目录仍会被扫描到。
    for removed in [&all_id, &steamcmd_id] {
        assert!(!ids.contains(&removed.as_str()), "{list}");
    }

    // aux_db_time_limit > 0：删除后把已有 aux 行标记为 outdated。
    let mut settings: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("settings.json")).expect("读设置"))
            .expect("解析设置");
    settings["aux_db_time_limit"] = Value::from(5);
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");
    let mod_outdated = local.join("ModOutdated");
    write_test_mod(&mod_outdated, "Test.Outdated", None);
    let (state2, mods2) = boot_delete_state(&root);
    let outdated_id = id_by_package(&mods2, "Test.Outdated").to_string();
    aux_store
        .set_notes(&mod_outdated.to_string_lossy(), "mark me")
        .expect("写备注");
    let app2 = router(state2);
    let body = serde_json::json!({"action": "delete", "ids": [outdated_id]}).to_string();
    let (status, reply) = call(app2, post_json_with_token("/api/mods/delete", &body)).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert!(!mod_outdated.exists());
    let entry = aux_store
        .get(&mod_outdated.to_string_lossy())
        .expect("读 aux")
        .expect("aux 行应保留");
    assert!(entry.outdated, "aux_db_time_limit>0 时应标记 outdated");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
#[allow(clippy::permissions_set_readonly_false)] // 测试结束需把临时设置文件恢复可写，便于清理
async fn workshop_updates_lists_readonly_and_degrades() {
    let root = unique_root("workshop-updates");
    let steamcmd_dir = root.join("steamcmd");
    let workshop_content = root
        .join("steam")
        .join("steamapps")
        .join("workshop")
        .join("content")
        .join("294100");
    let config_dir = root.join("Config");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    write_log_tools_settings(&root, &steamcmd_dir, &workshop_content, &config_dir);

    // ACF：111 与 555 有记录；555 无 aux，只有 ACF 时间时已最新应被排除。
    write_workshop_acf(
        &steamcmd_dir
            .join("steamapps")
            .join("workshop")
            .join("appworkshop_294100.acf"),
        r#"
"AppWorkshop"
{
    "appid" "294100"
    "WorkshopItemsInstalled"
    {
        "111" { "timeupdated" "1600000000" }
        "555" { "timeupdated" "1700000555" }
    }
}
"#,
    );
    write_workshop_acf(
        &root
            .join("steam")
            .join("steamapps")
            .join("workshop")
            .join("appworkshop_294100.acf"),
        r#"
"AppWorkshop"
{
    "appid" "294100"
    "WorkshopItemsInstalled"
    {
        "111" { "timeupdated" "1700000000" }
    }
}
"#,
    );

    let a_dir = root.join("mods").join("Alpha");
    std::fs::create_dir_all(&a_dir).expect("建 Alpha 目录");
    let a_path = a_dir.to_string_lossy().into_owned();
    let dbs = Paths::from_root(root.clone()).dbs_dir();
    std::fs::create_dir_all(&dbs).expect("建 dbs");
    {
        let store = riman_core::AuxStore::open(dbs.join("aux.db")).expect("开 aux");
        let mut alpha = riman_core::AuxEntry::new(&a_path);
        alpha.acf_time_updated = 1_700_000_111;
        alpha.external_time_updated = 2_000_000_000;
        store.upsert(&alpha).expect("写 Alpha aux");
        let mut beta = riman_core::AuxEntry::new("missing-b");
        beta.external_time_updated = 1_900_000_000;
        store.upsert(&beta).expect("写 Beta aux");
    }

    let mut alpha = listed_with_pfid(&a_path, "Alpha.Mod", "Alpha", true, "111");
    alpha.mod_type = ModType::SteamWorkshop;
    let mut beta = listed_with_pfid("missing-b", "Beta.Mod", "Beta", false, "222");
    beta.valid = true;
    beta.mod_type = ModType::SteamCmd;
    let mut gamma = listed_with_pfid("missing-c", "Gamma.Mod", "Gamma", true, "333");
    gamma.mod_type = ModType::SteamWorkshop;
    let local = listed("missing-d", "Local.Mod", "Local", true);
    let invalid = listed_with_pfid("missing-e", "Bad.Mod", "Bad", false, "444");
    let non_numeric = listed_with_pfid("missing-f", "Text.Mod", "Text", true, "abc");
    let acf_only = listed_with_pfid("missing-g", "Acf.Mod", "Acf", true, "555");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![
        alpha,
        beta,
        gamma,
        local,
        invalid,
        non_numeric,
        acf_only,
    ]);
    let app = router(state);

    let settings_path = root.join("settings.json");
    let settings_before = std::fs::read(&settings_path).expect("读设置");
    let backups_before = settings_backup_names(&root);
    let settings_files_before = std::fs::read_dir(&root)
        .expect("读根目录")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();

    let mut perms = std::fs::metadata(&settings_path)
        .expect("设置元数据")
        .permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&settings_path, perms).expect("设置只读");

    let (status, body) = call(app.clone(), get_with_token("/api/steam/workshop/updates")).await;
    let mut perms = std::fs::metadata(&settings_path)
        .expect("设置元数据")
        .permissions();
    perms.set_readonly(false);
    std::fs::set_permissions(&settings_path, perms).expect("恢复设置权限");

    assert_eq!(status, StatusCode::OK, "{body}");
    let items = body["items"].as_array().expect("items");
    assert_eq!(items.len(), 3, "{body}");
    assert_eq!(items[0]["id"], a_path.replace(['/', '\\'], "-"));
    assert_eq!(items[0]["state"], "update_available");
    assert_eq!(items[0]["source"], "workshop");
    assert_eq!(items[0]["external_time"], 2_000_000_000i64);
    assert!(items[0]["internal_time"].as_i64().unwrap_or(0) >= 1_700_000_111);
    assert_eq!(items[0]["package_id"], "Alpha.Mod");
    assert_eq!(items[1]["id"], "missing-b");
    assert_eq!(items[1]["state"], "needs_download");
    assert_eq!(items[1]["source"], "steamcmd");
    assert_eq!(items[1]["internal_time"], 0);
    assert_eq!(items[1]["external_time"], 1_900_000_000i64);
    assert_eq!(items[2]["id"], "missing-c");
    assert_eq!(items[2]["state"], "needs_check");
    assert_eq!(items[2]["external_time"], 0);

    let text = body.to_string();
    assert!(!text.contains(&root.to_string_lossy().to_string()));
    assert!(!text.contains("appworkshop"));
    assert!(!text.contains("aux.db"));
    assert_eq!(
        std::fs::read(&settings_path).expect("再读设置"),
        settings_before
    );
    assert_eq!(settings_backup_names(&root), backups_before);
    let mut settings_files_after = std::fs::read_dir(&root)
        .expect("再读根目录")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    settings_files_after.sort();
    let mut expected_files = settings_files_before;
    expected_files.sort();
    assert_eq!(settings_files_after, expected_files);

    let (status, _) = call(app, get("/api/steam/workshop/updates")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 缺失 aux / ACF / 目录时降级为 needs_check，仍返回 200。
    let empty_root = unique_root("workshop-updates-empty");
    let empty_config = empty_root.join("Config");
    std::fs::create_dir_all(&empty_config).expect("建配置目录");
    write_log_tools_settings(
        &empty_root,
        &empty_root.join("no-steamcmd"),
        &empty_root.join("no-steam").join("content"),
        &empty_config,
    );
    let mut lonely = listed_with_pfid("missing-x", "Lonely.Mod", "Lonely", true, "123");
    lonely.mod_type = ModType::SteamWorkshop;
    let empty_state = AppState::with_token(Paths::from_root(empty_root.clone()), Token::new(TOKEN));
    empty_state.set_mods(vec![lonely]);
    let empty_backups_before = settings_backup_names(&empty_root);
    let (status, body) = call(
        router(empty_state),
        get_with_token("/api/steam/workshop/updates"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"][0]["state"], "needs_check");
    assert_eq!(settings_backup_names(&empty_root), empty_backups_before);

    // 当前实例不存在时返回 400。
    let ghost_root = unique_root("workshop-updates-ghost");
    let ghost_config = ghost_root.join("Config");
    std::fs::create_dir_all(&ghost_config).expect("建配置目录");
    write_log_tools_settings(
        &ghost_root,
        &ghost_root.join("steamcmd"),
        &ghost_root.join("steam").join("content"),
        &ghost_config,
    );
    let ghost_state = AppState::with_token(Paths::from_root(ghost_root.clone()), Token::new(TOKEN));
    // 状态启动快照已固定，之后写入不支持 schema 的设置，模拟读取阶段无法确定活动实例。
    let ghost_settings = serde_json::json!({
        "schema_version": 99,
        "current_instance": "Ghost",
        "instances": {
            "Default": { "name": "Default", "steamcmd_install_path": "", "workshop_folder": "", "config_folder": "", "local_folder": "" }
        }
    });
    std::fs::write(ghost_root.join("settings.json"), ghost_settings.to_string()).expect("写设置");
    let (status, body) = call(
        router(ghost_state),
        get_with_token("/api/steam/workshop/updates"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "invalid_request");

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&empty_root).ok();
    std::fs::remove_dir_all(&ghost_root).ok();
}

fn todds_exe_name_for_test() -> &'static str {
    if cfg!(windows) { "todds.exe" } else { "todds" }
}

fn todds_test_zip() -> Vec<u8> {
    use std::io::Write as _;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in [
            (todds_exe_name_for_test(), b"fake-todds".as_slice()),
            ("LICENSE", b"MIT".as_slice()),
        ] {
            writer.start_file(name, options).expect("写 ZIP 条目");
            writer.write_all(bytes).expect("写 ZIP 内容");
        }
        writer.finish().expect("完成 ZIP");
    }
    cursor.into_inner()
}

fn todds_platform_asset(tag: &str) -> String {
    riman_integrations::todds_install::select_asset_name(
        tag,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
    .expect("测试平台应有 TODDS 发布资产")
}

struct ToddsStub {
    base: String,
    tag: Arc<Mutex<String>>,
    bad_zip: Arc<std::sync::atomic::AtomicBool>,
}

async fn spawn_todds_release_stub(tag: &str, zip_bytes: Vec<u8>) -> ToddsStub {
    use axum::response::IntoResponse as _;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 TODDS stub 端口");
    let addr = listener.local_addr().expect("stub 地址");
    let base = format!("http://{addr}");
    let tag_state = Arc::new(Mutex::new(tag.to_string()));
    let bad_zip = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let release_tag = tag_state.clone();
    let release_base = base.clone();
    let assets_fail = bad_zip.clone();
    let assets_bytes = zip_bytes.clone();
    let asset_zip = zip_bytes;
    let app = Router::new()
        .route(
            "/repos/todds-encoder/todds/releases/latest",
            axum::routing::get(move || {
                let tag = release_tag.lock().expect("读取 stub tag").clone();
                let asset_name = todds_platform_asset(&tag);
                let url = format!("{release_base}/assets/{asset_name}");
                async move {
                    axum::Json(serde_json::json!({
                        "tag_name": tag,
                        "assets": [{
                            "name": asset_name,
                            "browser_download_url": url
                        }]
                    }))
                }
            }),
        )
        .route(
            "/assets/{name}",
            axum::routing::get(move || {
                let fail = assets_fail.clone();
                let bytes = assets_bytes.clone();
                async move {
                    if fail.load(std::sync::atomic::Ordering::SeqCst) {
                        return (
                            [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
                            b"not a zip".to_vec(),
                        )
                            .into_response();
                    }
                    (
                        [(axum::http::header::CONTENT_TYPE, "application/zip")],
                        bytes,
                    )
                        .into_response()
                }
            }),
        );
    let _ = asset_zip;
    tokio::spawn(async move {
        axum::serve(listener, app)
            .await
            .expect("TODDS stub 服务运行");
    });
    ToddsStub {
        base,
        tag: tag_state,
        bad_zip,
    }
}

#[tokio::test]
async fn todds_open_folder_resolves_configured_exe_and_falls_back_to_managed_dir() {
    let root = unique_root("todds-open-folder");
    let custom_dir = root.join("custom-todds");
    std::fs::create_dir_all(&custom_dir).expect("建自定义 TODDS 目录");
    let custom_exe = custom_dir.join(todds_exe_name_for_test());
    std::fs::write(&custom_exe, b"todds").expect("写自定义 TODDS");

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_todds_host_autodetect(false);
    let opened: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
    let seen = opened.clone();
    state.set_open_path_handler(move |path, reveal| {
        assert!(!reveal, "打开文件夹不应带 reveal");
        seen.lock().expect("记录打开目录").push(path.to_path_buf());
        Ok(())
    });
    let app = router(state.clone());

    let path_text = custom_exe.display().to_string();
    let (status, body) = call(
        app.clone(),
        patch_json_with_token(&serde_json::json!({ "todds_path": path_text }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(app.clone(), post_with_token("/api/todds/open-folder")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, serde_json::json!({ "opened": true }));
    assert_eq!(
        opened.lock().expect("读取打开目录").last(),
        Some(&custom_dir),
        "配置为可执行文件时打开其所在目录"
    );

    // 配置的路径不存在：400，且错误不包含本机路径。
    let missing = root.join("missing-todds");
    let missing_text = missing.display().to_string();
    let (status, body) = call(
        app.clone(),
        patch_json_with_token(&serde_json::json!({ "todds_path": missing_text }).to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(app.clone(), post_with_token("/api/todds/open-folder")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "invalid_request", "{body}");
    assert!(
        !body.to_string().contains("missing-todds"),
        "错误不应回显本机路径：{body}"
    );

    // 清空路径：无任何可解析 TODDS 时回退托管目录，并创建该目录。
    let (status, body) = call(app.clone(), patch_json_with_token(r#"{"todds_path":""}"#)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let managed_dir = root.join("todds");
    assert!(!managed_dir.exists());
    let (status, body) = call(app.clone(), post_with_token("/api/todds/open-folder")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(managed_dir.is_dir(), "应先创建托管目录");
    assert_eq!(
        opened.lock().expect("读取打开目录").last(),
        Some(&managed_dir)
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn todds_install_update_check_and_failure_from_stub_release() {
    let root = unique_root("todds-install");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_todds_host_autodetect(false);
    let stub = spawn_todds_release_stub("0.4.1", todds_test_zip()).await;
    state.set_github_base(stub.base.clone());
    let app = router(state.clone());

    let (status, body) = call(app.clone(), get_with_token("/api/todds/status")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        serde_json::json!({"available": false, "managed": false, "installed_version": null})
    );

    let (status, body) = call(app.clone(), post_with_token("/api/todds/update/check")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        serde_json::json!({
            "managed": false,
            "installed_version": null,
            "latest_version": "0.4.1",
            "update_available": false
        })
    );

    for payload in [r#"{"extra":1}"#, r#"{"reinstall":"yes"}"#] {
        let (status, body) = call(
            app.clone(),
            post_json_with_token("/api/todds/install", payload),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{payload} -> {body}");
        assert_eq!(body["code"], "invalid_request", "{body}");
    }

    // 与正在运行的 TODDS 任务互斥：已有 texture_convert 任务时返回 409。
    let blocker = state
        .try_create_exclusive_task("texture_convert", &[])
        .expect("占位任务");
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/todds/install", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    state.cancel_task(&blocker.id);

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/todds/install", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["kind"], "todds_install", "{task}");
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["progress"], 100, "{task}");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(message.contains("TODDS 安装完成"), "{message}");
    assert!(message.contains("0.4.1"), "{message}");
    let managed_exe = root.join("todds").join(todds_exe_name_for_test());
    assert!(managed_exe.is_file(), "托管目录应包含 TODDS 可执行文件");

    let (status, body) = call(app.clone(), get_with_token("/api/todds/status")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        serde_json::json!({"available": true, "managed": true, "installed_version": "0.4.1"})
    );
    let (_, tools_body) = call(app.clone(), get_with_token("/api/tools/status")).await;
    assert_eq!(tools_body["todds"]["available"], true, "{tools_body}");

    // 已安装但未传 reinstall：400。
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/todds/install", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (_, body) = call(app.clone(), post_with_token("/api/todds/update/check")).await;
    assert_eq!(body["update_available"], false, "{body}");
    assert_eq!(body["managed"], true, "{body}");
    assert_eq!(body["installed_version"], "0.4.1", "{body}");

    // stub 发布新版本：检查发现更新，reinstall=true 更新并清掉旧文件。
    *stub.tag.lock().expect("改 stub tag") = "0.4.2".to_string();
    let (status, body) = call(app.clone(), post_with_token("/api/todds/update/check")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        serde_json::json!({
            "managed": true,
            "installed_version": "0.4.1",
            "latest_version": "0.4.2",
            "update_available": true
        })
    );
    std::fs::write(root.join("todds").join("stale.txt"), b"old").expect("写旧文件");
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/todds/install", r#"{"reinstall":true}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(message.contains("0.4.2"), "{message}");
    assert!(
        !root.join("todds").join("stale.txt").exists(),
        "替换应清除旧文件"
    );
    let (_, body) = call(app.clone(), get_with_token("/api/todds/status")).await;
    assert_eq!(body["installed_version"], "0.4.2", "{body}");

    // 资产不是有效 ZIP：任务失败，旧安装与版本保留。
    stub.bad_zip
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/todds/install", r#"{"reinstall":true}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "{task}");
    let message = task["message"].as_str().unwrap_or_default();
    assert!(message.contains("TODDS 安装失败"), "{message}");
    assert!(managed_exe.is_file(), "失败时旧可执行文件应保留");
    let (_, body) = call(app.clone(), get_with_token("/api/todds/status")).await;
    assert_eq!(body["installed_version"], "0.4.2", "{body}");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn steam_apikey_import_legacy_copies_valid_key_and_refreshes_metadata() {
    let root = unique_root("steam-legacy-key");
    write_test_file(&root.join("settings.json"), b"{\"schema_version\":1}\n");
    let legacy = root.join("legacy");
    let instance_dir = legacy.join("instances").join("Alt");
    std::fs::create_dir_all(&instance_dir).expect("建旧版实例目录");
    write_test_file(&legacy.join("settings.json"), br#"{"steam_apikey":""}"#);
    write_test_file(
        &instance_dir.join("settings.json"),
        br#"{"steam_apikey":" 0123456789abcdef0123456789abcdef "}"#,
    );
    let paths = Paths::from_root(&root).with_legacy_roots(vec![legacy]);
    let state = AppState::with_token(paths, Token::new(TOKEN));
    let app = router(state);

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steam/apikey/import-legacy", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["imported"], true);

    let (_, steam) = call(app.clone(), get_with_token("/api/steam/status")).await;
    assert_eq!(steam["metadata"], true, "{steam}");

    let saved = std::fs::read_to_string(root.join("settings.json")).expect("读取当前设置");
    let saved: Value = serde_json::from_str(&saved).expect("解析当前设置");
    assert_eq!(saved["steam_apikey"], "0123456789abcdef0123456789abcdef");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn steam_apikey_import_legacy_reports_false_when_key_missing_or_invalid() {
    let root = unique_root("steam-legacy-key-none");
    write_test_file(&root.join("settings.json"), b"{\"schema_version\":1}\n");
    let legacy = root.join("legacy");
    std::fs::create_dir_all(&legacy).expect("建旧版根");
    write_test_file(
        &legacy.join("settings.json"),
        br#"{"steam_apikey":"too-short"}"#,
    );
    let paths = Paths::from_root(&root).with_legacy_roots(vec![legacy]);
    let state = AppState::with_token(paths, Token::new(TOKEN));
    let app = router(state);

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steam/apikey/import-legacy", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["imported"], false);

    let (_, steam) = call(app, get_with_token("/api/steam/status")).await;
    assert_eq!(steam["metadata"], false, "{steam}");

    std::fs::remove_dir_all(&root).ok();
}

// ---------------------------------------------------------------------------
// TODDS 已转换标签（ADR 0025）
// ---------------------------------------------------------------------------

#[tokio::test]
async fn texture_convert_marks_todds_converted_and_persists_until_mod_changes() {
    let root = unique_root("todds-tag-convert");
    let mod_a = root.join("mods").join("ModA");
    let mod_b = root.join("mods").join("ModB");
    write_png_file(&mod_a.join("Textures").join("a.png"), "png-a");
    write_png_file(&mod_b.join("Textures").join("b.png"), "png-b");
    write_todds_settings(&root, serde_json::json!({}));
    let fake = write_fake_todds(&root, FakeTodds::Convert);

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let mut item_a = listed_at(&mod_a, "Test.ModA");
    item_a.path_hash = riman_core::hash::path_hash(&mod_a);
    let mut item_b = listed_at(&mod_b, "Test.ModB");
    item_b.path_hash = riman_core::hash::path_hash(&mod_b);
    let official_dir = root.join("mods").join("Official");
    let mut official = listed_at(&official_dir, "Ludeon.RimWorld.Core");
    official.path_hash = riman_core::hash::path_hash(&official_dir);
    official.mod_type = ModType::Ludeon;
    state.set_mods(vec![item_a.clone(), item_b.clone(), official.clone()]);
    state.set_todds(Some(fake.clone()));
    let app = router(state.clone());

    let body = serde_json::json!({
        "ids": [item_a.path_hash, item_b.path_hash, official.path_hash]
    })
    .to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["converted"], 2, "实际：{task}");

    for item in [&item_a, &item_b] {
        let (status, detail) = call(
            app.clone(),
            get_with_token(&format!("/api/mods/{}", item.path_hash)),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "实际：{detail}");
        assert_eq!(detail["todds_converted"], true, "实际：{detail}");
        assert_eq!(
            detail["todds_converted_source"], "texture_convert",
            "实际：{detail}"
        );
        assert!(
            detail["todds_converted_at"].as_i64().is_some(),
            "应记录转换时间：{detail}"
        );
    }
    let (_, detail_official) = call(
        app.clone(),
        get_with_token(&format!("/api/mods/{}", official.path_hash)),
    )
    .await;
    assert_eq!(detail_official["todds_converted"], false);
    let (_, list) = call(app.clone(), get_with_token("/api/mods?limit=50")).await;
    let listed_a = list["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == item_a.path_hash)
        .expect("列表应包含 ModA");
    assert_eq!(listed_a["todds_converted"], true, "实际：{list}");
    assert_eq!(
        listed_a["todds_converted_source"], "texture_convert",
        "实际：{list}"
    );
    assert!(
        listed_a["todds_converted_at"].as_i64().is_some(),
        "列表应带转换时间：{list}"
    );
    let (_, converted_only) = call(
        app.clone(),
        get_with_token("/api/mods?todds=converted&limit=50"),
    )
    .await;
    assert_eq!(converted_only["total"], 2, "实际：{converted_only}");
    let (_, unconverted_only) = call(
        app.clone(),
        get_with_token("/api/mods?todds=unconverted&limit=50"),
    )
    .await;
    assert_eq!(unconverted_only["total"], 1, "实际：{unconverted_only}");
    assert_eq!(unconverted_only["items"][0]["id"], official.path_hash);
    let (_, sorted_desc) = call(
        app.clone(),
        get_with_token("/api/mods?sort=todds_converted&desc=true&limit=50"),
    )
    .await;
    let sorted_desc_items = sorted_desc["items"].as_array().expect("items");
    assert_eq!(
        sorted_desc_items.last().map(|item| item["id"].clone()),
        Some(Value::from(official.path_hash.clone())),
        "已转换排前：{sorted_desc}"
    );
    let (_, sorted_asc) = call(
        app.clone(),
        get_with_token("/api/mods?sort=todds_converted&desc=false&limit=50"),
    )
    .await;
    assert_eq!(
        sorted_asc["items"][0]["id"],
        Value::from(official.path_hash.clone()),
        "未转换排前：{sorted_asc}"
    );
    let (status, invalid) = call(app.clone(), get_with_token("/api/mods?todds=invalid")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{invalid}");

    let state_path = root.join("todds-converted.json");
    let raw = std::fs::read_to_string(&state_path).expect("状态文件应落盘");
    assert!(
        !raw.contains(root.to_string_lossy().as_ref()),
        "不能落绝对路径"
    );
    let parsed: Value = serde_json::from_str(&raw).expect("状态文件应是 JSON");
    assert_eq!(parsed["schema_version"], 1);
    assert!(parsed["mods"].get(&item_a.path_hash).is_some());
    assert!(parsed["mods"].get(&official.path_hash).is_none());

    // 重启后仍保留标签。
    let mod_c = root.join("mods").join("ModC");
    write_png_file(&mod_c.join("Textures").join("c.png"), "png-c");
    let mut item_c = listed_at(&mod_c, "Test.ModC");
    item_c.path_hash = riman_core::hash::path_hash(&mod_c);
    let restarted = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    restarted.set_mods(vec![
        item_a.clone(),
        item_b.clone(),
        official.clone(),
        item_c.clone(),
    ]);
    restarted.set_todds(Some(fake));
    let app2 = router(restarted.clone());
    let (_, detail_restart) = call(
        app2.clone(),
        get_with_token(&format!("/api/mods/{}", item_a.path_hash)),
    )
    .await;
    assert_eq!(detail_restart["todds_converted"], true);

    // 本次 converted == 0（全部 skipped）不改已有记录。
    let skip_body =
        serde_json::json!({"ids": [item_a.path_hash], "options": {"overwrite": "skip"}})
            .to_string();
    let (status, response) = call(
        app2.clone(),
        post_json_with_token("/api/textures/convert", &skip_body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let skip_task =
        wait_for_task(app2.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(skip_task["status"], "succeeded", "实际：{skip_task}");
    assert_eq!(skip_task["detail"]["converted"], 0, "实际：{skip_task}");
    let (_, detail_after_skip) = call(
        app2.clone(),
        get_with_token(&format!("/api/mods/{}", item_a.path_hash)),
    )
    .await;
    assert_eq!(detail_after_skip["todds_converted"], true);

    // 模组更新（About.xml 变化）→ 指纹失配，标签失效。
    write_test_mod(&mod_a, "Test.ModA", None);
    let (_, detail_changed) = call(
        app2.clone(),
        get_with_token(&format!("/api/mods/{}", item_a.path_hash)),
    )
    .await;
    assert_eq!(
        detail_changed["todds_converted"], false,
        "实际：{detail_changed}"
    );

    // 失败不标记：FakeTodds::Ok 不产出 DDS，写回失败。
    restarted.set_todds(Some(write_fake_todds(&root, FakeTodds::Ok)));
    let fail_body = serde_json::json!({"ids": [item_c.path_hash]}).to_string();
    let (status, response) = call(
        app2.clone(),
        post_json_with_token("/api/textures/convert", &fail_body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let fail_task =
        wait_for_task(app2.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(fail_task["status"], "failed", "实际：{fail_task}");
    let (_, detail_c) = call(
        app2.clone(),
        get_with_token(&format!("/api/mods/{}", item_c.path_hash)),
    )
    .await;
    assert_eq!(detail_c["todds_converted"], false, "实际：{detail_c}");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn corrupted_todds_state_file_degrades_without_breaking_mods() {
    let root = unique_root("todds-tag-corrupt");
    std::fs::write(root.join("todds-converted.json"), b"{not-json").expect("写坏状态文件");
    let mod_dir = root.join("mods").join("Mod");
    write_png_file(&mod_dir.join("Textures").join("a.png"), "png-a");
    write_todds_settings(&root, serde_json::json!({}));
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let mut item = listed_at(&mod_dir, "Test.Mod");
    item.path_hash = riman_core::hash::path_hash(&mod_dir);
    state.set_mods(vec![item.clone()]);
    state.set_todds(Some(write_fake_todds(&root, FakeTodds::Convert)));
    let app = router(state);

    let (status, list) = call(app.clone(), get_with_token("/api/mods")).await;
    assert_eq!(status, StatusCode::OK, "坏状态文件不应阻断列表：{list}");
    let (status, detail) = call(
        app.clone(),
        get_with_token(&format!("/api/mods/{}", item.path_hash)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["todds_converted"], false);

    let body = serde_json::json!({"ids": [item.path_hash]}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    let parsed: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("todds-converted.json")).expect("状态文件应重建"),
    )
    .expect("状态文件应是合法 JSON");
    assert_eq!(parsed["schema_version"], 1);
    assert!(parsed["mods"].get(&item.path_hash).is_some());

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn todds_optimize_and_clean_update_todds_converted_state() {
    let root = unique_root("todds-tag-run");
    let local_dir = root.join("local");
    let mod_a = local_dir.join("ModA");
    write_png_file(&mod_a.join("Textures").join("a.png"), "png-a");
    let mod_no_png = local_dir.join("NoPng");
    std::fs::create_dir_all(&mod_no_png).expect("建模组目录");
    let official_dir = local_dir.join("Official");
    write_png_file(&official_dir.join("Textures").join("core.png"), "png-core");

    let folder_settings = |dry_run: bool| {
        serde_json::json!({
            "todds_active_mods_target": false,
            "todds_dry_run": dry_run,
            "instances": {
                "Default": {
                    "name": "Default",
                    "local_folder": local_dir.display().to_string()
                }
            }
        })
    };
    write_todds_settings(&root, folder_settings(false));
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let mut item_a = listed_at(&mod_a, "Test.ModA");
    item_a.path_hash = riman_core::hash::path_hash(&mod_a);
    let mut item_no = listed_at(&mod_no_png, "Test.NoPng");
    item_no.path_hash = riman_core::hash::path_hash(&mod_no_png);
    let mut official = listed_at(&official_dir, "Ludeon.RimWorld.Core");
    official.path_hash = riman_core::hash::path_hash(&official_dir);
    official.mod_type = ModType::Ludeon;
    state.set_mods(vec![item_a.clone(), item_no.clone(), official.clone()]);
    state.set_todds(Some(write_fake_todds(&root, FakeTodds::Ok)));
    let app = router(state.clone());

    let detail = |id: String| {
        let app = app.clone();
        async move {
            let (status, body) = call(app, get_with_token(&format!("/api/mods/{id}"))).await;
            assert_eq!(status, StatusCode::OK, "实际：{body}");
            body["todds_converted"].clone()
        }
    };

    // 目录目标：只在有 PNG 且非官方的模组上打标签。
    let (status, response) = call(app.clone(), post_json_with_token("/api/todds/run", "{}")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(detail(item_a.path_hash.clone()).await, true);
    let (_, optimized) = call(
        app.clone(),
        get_with_token(&format!("/api/mods/{}", item_a.path_hash)),
    )
    .await;
    assert_eq!(
        optimized["todds_converted_source"], "todds_optimize",
        "实际：{optimized}"
    );
    assert!(
        optimized["todds_converted_at"].as_i64().is_some(),
        "实际：{optimized}"
    );
    assert_eq!(detail(item_no.path_hash.clone()).await, false);
    assert_eq!(detail(official.path_hash.clone()).await, false);

    // 试运行 clean / optimize 不改状态。
    write_todds_settings(&root, folder_settings(true));
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/todds/run", r#"{"action":"clean"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(detail(item_a.path_hash.clone()).await, true);

    // 真正 clean 清除标签。
    write_todds_settings(&root, folder_settings(false));
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/todds/run", r#"{"action":"clean"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(detail(item_a.path_hash.clone()).await, false);

    // 试运行 optimize 不标记。
    write_todds_settings(&root, folder_settings(true));
    let (status, response) = call(app.clone(), post_json_with_token("/api/todds/run", "{}")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(detail(item_a.path_hash.clone()).await, false);

    // 激活列表目标：只命中激活的模组。
    write_todds_settings(&root, serde_json::json!({"todds_active_mods_target": true}));
    state.set_active_order(vec![item_a.path.clone()]);
    let (status, response) = call(app.clone(), post_json_with_token("/api/todds/run", "{}")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(detail(item_a.path_hash.clone()).await, true);
    let (_, optimized) = call(
        app.clone(),
        get_with_token(&format!("/api/mods/{}", item_a.path_hash)),
    )
    .await;
    assert_eq!(
        optimized["todds_converted_source"], "todds_optimize",
        "实际：{optimized}"
    );
    assert!(
        optimized["todds_converted_at"].as_i64().is_some(),
        "实际：{optimized}"
    );
    assert_eq!(detail(item_no.path_hash.clone()).await, false);

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn mods_delete_actions_clear_todds_converted_state() {
    let root = unique_root("todds-tag-delete");
    let local = root.join("local");
    let workshop = root.join("workshop");
    let steamcmd = root.join("steamcmd");
    let mod_all = local.join("ModAll");
    write_test_mod(&mod_all, "Test.All", None);
    let mod_keep = local.join("ModKeepDds");
    write_test_mod(&mod_keep, "Test.KeepDds", None);
    std::fs::write(mod_keep.join("A.dds"), b"dds").expect("写 dds");
    std::fs::write(mod_keep.join("B.txt"), b"txt").expect("写 txt");
    let mod_dds = local.join("ModDdsOnly");
    write_test_mod(&mod_dds, "Test.DdsOnly", None);
    std::fs::write(mod_dds.join("A.dds"), b"dds").expect("写 dds");
    std::fs::write(mod_dds.join("B.txt"), b"txt").expect("写 txt");
    write_delete_settings(&root, &local, &workshop, &steamcmd, -1, false);
    let (state, mods) = boot_delete_state(&root);
    let all = mods
        .iter()
        .find(|item| {
            item.package_id()
                .is_some_and(|id| id.as_str() == "Test.All")
        })
        .cloned()
        .expect("ModAll");
    let keep = mods
        .iter()
        .find(|item| {
            item.package_id()
                .is_some_and(|id| id.as_str() == "Test.KeepDds")
        })
        .cloned()
        .expect("ModKeepDds");
    let dds = mods
        .iter()
        .find(|item| {
            item.package_id()
                .is_some_and(|id| id.as_str() == "Test.DdsOnly")
        })
        .cloned()
        .expect("ModDdsOnly");
    state.mark_todds_converted(
        &[all.clone(), keep.clone(), dds.clone()],
        riman_core::ToddsConvertedSource::ToddsOptimize,
    );
    assert!(state.is_todds_converted(&all));
    assert!(state.is_todds_converted(&keep));
    assert!(state.is_todds_converted(&dds));
    let app = router(state.clone());

    for (action, id) in [
        ("delete", all.path_hash.clone()),
        ("delete_keep_dds", keep.path_hash.clone()),
        ("delete_dds_only", dds.path_hash.clone()),
    ] {
        let body = serde_json::json!({"action": action, "ids": [id]}).to_string();
        let (status, reply) =
            call(app.clone(), post_json_with_token("/api/mods/delete", &body)).await;
        assert_eq!(status, StatusCode::OK, "{action} -> {reply}");
        assert_eq!(
            reply["deleted"],
            serde_json::json!([id]),
            "{action} -> {reply}"
        );
    }
    if let Some(after) = state.find_mod(&dds.path_hash) {
        assert!(!state.is_todds_converted(&after));
    }
    let parsed: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("todds-converted.json")).expect("状态文件"),
    )
    .expect("状态文件 JSON");
    for id in [&all.path_hash, &keep.path_hash, &dds.path_hash] {
        assert!(parsed["mods"].get(id).is_none(), "{id} 应从状态文件中清除");
    }

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn zip_overwrite_clears_todds_converted_and_abort_keeps_it() {
    let root = unique_root("todds-tag-zip");
    let local = root.join("game").join("Mods");
    std::fs::create_dir_all(&local).expect("建本地模组目录");
    write_test_mod(&local.join("BareZip"), "Test.Zip", None);
    write_github_settings(&root, None, true, Some(&local));
    let (state, mods) = boot_delete_state(&root);
    let item = mods
        .iter()
        .find(|item| {
            item.package_id()
                .is_some_and(|id| id.as_str() == "Test.Zip")
        })
        .cloned()
        .expect("BareZip");
    state.mark_todds_converted(
        std::slice::from_ref(&item),
        riman_core::ToddsConvertedSource::ToddsOptimize,
    );
    assert!(state.is_todds_converted(&item));
    let app = router(state.clone());

    let zip_v2 = zip_test_bytes(&[("About/About.xml", "<ModMetaData/>"), ("Defs/a.xml", "v2")]);
    let (status, response) = call(
        app.clone(),
        post_zip_upload("BareZip.zip", None, zip_v2.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "实际：{task}");
    assert!(state.is_todds_converted(&item), "冲突中止不应清除标签");

    let (status, response) = call(
        app.clone(),
        post_zip_upload("BareZip.zip", Some("overwrite"), zip_v2),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    let parsed: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("todds-converted.json")).expect("状态文件"),
    )
    .expect("状态文件 JSON");
    assert!(
        parsed["mods"].get(&item.path_hash).is_none(),
        "重装应清除记录"
    );
    if let Some(after) = state.find_mod(&item.path_hash) {
        assert!(!state.is_todds_converted(&after));
    }

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn git_update_clears_todds_converted_only_when_updated() {
    let root = unique_root("todds-tag-git");
    let local = root.join("game").join("Mods");
    std::fs::create_dir_all(&local).expect("建本地模组目录");
    write_github_settings(&root, None, true, Some(&local));
    let source = root.join("source-mod");
    create_git_repo(&source, "Test.GitMod", "Git Mod", true);

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    let app = router(state.clone());
    let body = serde_json::json!({"url": file_url(&source)}).to_string();
    let (status, response) =
        call(app.clone(), post_json_with_token("/api/git/install", &body)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    let item = state
        .mods()
        .into_iter()
        .find(|item| {
            item.package_id()
                .is_some_and(|id| id.as_str() == "Test.GitMod")
        })
        .expect("Git 模组应已扫描");
    state.mark_todds_converted(
        std::slice::from_ref(&item),
        riman_core::ToddsConvertedSource::ToddsOptimize,
    );
    assert!(state.is_todds_converted(&item));

    std::fs::write(source.join("README.md"), b"upstream-v2").expect("改上游文件");
    commit_git_repo(&source, "upstream v2");
    let update_body = serde_json::json!({"ids": [item.path_hash]}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/git/update", &update_body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["detail"]["updated"], 1, "实际：{task}");
    let updated = state
        .mods()
        .into_iter()
        .find(|candidate| candidate.path_hash == item.path_hash)
        .expect("更新后仍应存在");
    assert!(!state.is_todds_converted(&updated));

    // UpToDate 不清除：重新标记后再更新一次（无新提交）。
    state.mark_todds_converted(
        std::slice::from_ref(&updated),
        riman_core::ToddsConvertedSource::ToddsOptimize,
    );
    assert!(state.is_todds_converted(&updated));
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/git/update", &update_body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["detail"]["updated"], 0, "实际：{task}");
    let unchanged = state
        .mods()
        .into_iter()
        .find(|candidate| candidate.path_hash == updated.path_hash)
        .expect("模组仍应存在");
    assert!(state.is_todds_converted(&unchanged), "无需更新不应清除标签");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn steam_download_clears_todds_converted_by_completed_pfid() {
    let root = unique_root("todds-tag-steam");
    let install = root.join("steam-content");
    write_steam_settings(&root, Some(&install), None);
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let mut a = listed_with_pfid("C:/mods/WorkshopA", "Test.A", "A", true, "111");
    a.path_hash = riman_core::hash::path_hash(&a.path);
    let mut b = listed_with_pfid("C:/mods/WorkshopB", "Test.B", "B", true, "222");
    b.path_hash = riman_core::hash::path_hash(&b.path);
    state.set_mods(vec![a.clone(), b.clone()]);
    state.mark_todds_converted(
        &[a.clone(), b.clone()],
        riman_core::ToddsConvertedSource::ToddsOptimize,
    );
    assert!(state.is_todds_converted(&a));
    state.set_steamcmd(Some(write_fake_steamcmd(&root, false)));
    let app = router(state.clone());

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/steam/download", r#"{"pfids":["111"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert!(!state.is_todds_converted(&a));
    assert!(state.is_todds_converted(&b), "其他 pfid 的记录不应被清除");
    let parsed: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("todds-converted.json")).expect("状态文件"),
    )
    .expect("状态文件 JSON");
    assert!(parsed["mods"].get(&a.path_hash).is_none());
    assert!(parsed["mods"].get(&b.path_hash).is_some());

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn launch_todds_hook_marks_target_mods_converted() {
    let root = unique_root("todds-tag-launch");
    let mut settings = launch_base_settings(&root);
    settings["auto_run_todds_before_launch"] = Value::Bool(true);
    settings["instances"]["Default"]["launch_via_steam_protocol"] = Value::Bool(false);
    let state = launch_app(&root, settings);
    let mod_dir = root.join("local").join("HookMod");
    write_png_file(&mod_dir.join("Textures").join("a.png"), "png-a");
    let mut item = listed_at(&mod_dir, "Test.HookMod");
    item.path_hash = riman_core::hash::path_hash(&mod_dir);
    state.set_mods(vec![item.clone()]);
    state.set_todds(Some(write_fake_todds(&root, FakeTodds::Ok)));
    let (_, handler) = recording_launcher();
    state.set_launch_handler(Some(handler));

    let app = router(state.clone());
    let (status, body) = call(app.clone(), post_with_token("/api/launch")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let task = wait_for_task(app, body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["detail"]["todds"]["status"], "succeeded", "{task}");
    assert!(
        state.is_todds_converted(&item),
        "启动前 TODDS optimize 成功应写入已转换状态"
    );
    assert_eq!(
        state
            .todds_converted_entry(&item)
            .and_then(|entry| entry.source),
        Some(riman_core::ToddsConvertedSource::LaunchHook)
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn settings_availability_checks_paths_sources_and_persists_snapshot() {
    let root = unique_root("availability-main");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_availability_probe(|target| async move {
        match target {
            ProbeTarget::Http(url) if url.ends_with("/ok.zip") => ProbeOutcome::ok(),
            ProbeTarget::Http(url) if url.ends_with("/missing.zip") => {
                ProbeOutcome::failed("not_found")
            }
            ProbeTarget::GitRepo(repo) if repo.ends_with("/reachable.git") => ProbeOutcome::ok(),
            _ => ProbeOutcome::failed("unreachable"),
        }
    });
    let app = router(state.clone());

    // 还没有快照：所有条目都是 unknown，提示前端触发检测。
    let (status, body) = call(app.clone(), get_with_token("/api/settings/availability")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["stale"], true, "{body}");
    assert!(body["checked_at"].is_null(), "{body}");
    for key in [
        "game_folder",
        "config_folder",
        "local_folder",
        "workshop_folder",
    ] {
        assert_eq!(body["paths"][key]["state"], "unknown", "{key}: {body}");
        assert!(body["paths"][key]["checked_at"].is_null(), "{key}: {body}");
    }
    for key in [
        "steam",
        "community_rules",
        "no_version_warning",
        "use_this_instead",
        "rimworld_versions",
    ] {
        assert_eq!(body["sources"][key]["state"], "unknown", "{key}: {body}");
    }

    // 准备可用的 RimWorld 路径与来源配置。
    let game_folder = fake_game_dir(&root.join("game"));
    let local_folder = game_folder.join("Mods");
    std::fs::create_dir_all(&local_folder).expect("建 Mods 目录");
    let config_folder = root.join("config");
    std::fs::create_dir_all(&config_folder).expect("建配置目录");
    std::fs::write(config_folder.join("ModsConfig.xml"), "<ModsConfigData/>")
        .expect("写 ModsConfig.xml");
    let workshop_folder = root.join("workshop");
    std::fs::create_dir_all(&workshop_folder).expect("建创意工坊目录");
    let instance_body = serde_json::json!({
        "game_folder": game_folder.display().to_string(),
        "config_folder": config_folder.display().to_string(),
        "local_folder": local_folder.display().to_string(),
        "workshop_folder": workshop_folder.display().to_string(),
    })
    .to_string();
    let (status, patched) = call(
        app.clone(),
        json_request("PATCH", "/api/instance", &instance_body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{patched}");

    let steam_file = root.join("steam-metadata.json");
    std::fs::write(&steam_file, b"{}").expect("写本地元数据");
    let settings_body = serde_json::json!({
        "external_steam_metadata_source": "Configured file path",
        "external_steam_metadata_file_path": steam_file.display().to_string(),
        "external_community_rules_metadata_source": "Configured file path",
        "external_community_rules_file_path": root.join("missing.json").display().to_string(),
        "external_no_version_warning_metadata_source": "Disabled",
        "external_use_this_instead_metadata_source": "Configured URL",
        "external_use_this_instead_url": "https://probe.invalid/ok.zip",
        "external_use_this_instead_repo_path": "https://github.com/example/UseThisInstead",
        "external_rimworld_versions_metadata_source": "Configured git repository",
        "external_rimworld_versions_repo_path": "https://github.com/example/reachable.git",
    })
    .to_string();
    let (status, patched) = call(
        app.clone(),
        json_request("PATCH", "/api/settings", &settings_body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{patched}");

    // 重新检测并落盘。
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/settings/availability/check", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["stale"], false, "{body}");
    assert!(body["checked_at"].as_u64().is_some(), "{body}");
    for key in [
        "game_folder",
        "config_folder",
        "local_folder",
        "workshop_folder",
    ] {
        assert_eq!(body["paths"][key]["state"], "available", "{key}: {body}");
        assert!(body["paths"][key]["reason"].is_null(), "{key}: {body}");
        assert!(
            body["paths"][key]["checked_at"].as_u64().is_some(),
            "{key}: {body}"
        );
    }
    assert_eq!(body["sources"]["steam"]["state"], "available", "{body}");
    assert_eq!(
        body["sources"]["community_rules"]["state"], "unavailable",
        "{body}"
    );
    assert_eq!(
        body["sources"]["community_rules"]["reason"], "missing_file",
        "{body}"
    );
    assert_eq!(
        body["sources"]["no_version_warning"]["state"], "disabled",
        "{body}"
    );
    assert_eq!(
        body["sources"]["use_this_instead"]["state"], "available",
        "{body}"
    );
    assert_eq!(
        body["sources"]["rimworld_versions"]["state"], "available",
        "{body}"
    );

    // 状态文件已持久化，且不落路径 / URL / 仓库地址（H12 / I1）。
    let raw = std::fs::read_to_string(root.join("availability.json")).expect("读状态文件");
    assert!(!raw.contains(&game_folder.display().to_string()), "{raw}");
    assert!(!raw.contains("probe.invalid"), "{raw}");
    assert!(!raw.contains("github.com"), "{raw}");
    assert!(!raw.contains("steam-metadata.json"), "{raw}");

    // 重启后 GET 直接读持久化快照，不重新探测。
    let restarted = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    restarted.set_availability_probe(|_| async { ProbeOutcome::failed("unreachable") });
    let (status, persisted) = call(
        router(restarted),
        get_with_token("/api/settings/availability"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{persisted}");
    assert_eq!(persisted["stale"], false, "{persisted}");
    assert_eq!(
        persisted["paths"]["game_folder"]["state"], "available",
        "{persisted}"
    );
    assert_eq!(
        persisted["sources"]["steam"]["state"], "available",
        "{persisted}"
    );
    assert_eq!(
        persisted["sources"]["use_this_instead"]["state"], "available",
        "{persisted}"
    );

    // 改配置后指纹失配：只有改动的条目变 unknown，其余仍用快照。
    let change_body = serde_json::json!({
        "external_use_this_instead_url": "https://probe.invalid/other.zip",
    })
    .to_string();
    let (status, _) = call(
        app.clone(),
        json_request("PATCH", "/api/settings", &change_body),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, after_change) = call(app.clone(), get_with_token("/api/settings/availability")).await;
    assert_eq!(after_change["stale"], true, "{after_change}");
    assert_eq!(
        after_change["sources"]["use_this_instead"]["state"], "unknown",
        "{after_change}"
    );
    assert_eq!(
        after_change["sources"]["steam"]["state"], "available",
        "{after_change}"
    );

    // 目录被删后重新检测：路径标签变为不可用并给出原因。
    std::fs::remove_dir_all(&workshop_folder).expect("删创意工坊目录");
    let (status, refreshed) = call(
        app.clone(),
        post_json_with_token("/api/settings/availability/check", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{refreshed}");
    assert_eq!(
        refreshed["paths"]["workshop_folder"]["state"], "unavailable",
        "{refreshed}"
    );
    assert_eq!(
        refreshed["paths"]["workshop_folder"]["reason"], "dir_missing",
        "{refreshed}"
    );
    assert_eq!(
        refreshed["sources"]["use_this_instead"]["state"], "unavailable",
        "{refreshed}"
    );
    assert_eq!(
        refreshed["sources"]["use_this_instead"]["reason"], "unreachable",
        "{refreshed}"
    );

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn settings_availability_reports_unavailable_path_reasons_and_unset() {
    let root = unique_root("availability-reasons");
    let empty_game = root.join("empty-game");
    let empty_config = root.join("empty-config");
    let stray_local = root.join("stray-mods");
    std::fs::create_dir_all(&empty_game).expect("建空游戏目录");
    std::fs::create_dir_all(&empty_config).expect("建空配置目录");
    std::fs::create_dir_all(&stray_local).expect("建无关目录");
    let missing_workshop = root.join("no-workshop");
    let settings = serde_json::json!({
        "schema_version": 1,
        "current_instance": "Default",
        "instances": {
            "Default": {
                "name": "Default",
                "game_folder": empty_game.display().to_string(),
                "config_folder": empty_config.display().to_string(),
                "local_folder": stray_local.display().to_string(),
                "workshop_folder": missing_workshop.display().to_string(),
            }
        }
    });
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("预置设置");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_availability_probe(|_| async { ProbeOutcome::failed("unreachable") });
    let app = router(state);

    let (status, body) = call(
        app,
        post_json_with_token("/api/settings/availability/check", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["paths"]["game_folder"]["state"], "unavailable",
        "{body}"
    );
    assert_eq!(
        body["paths"]["game_folder"]["reason"], "no_executable",
        "{body}"
    );
    assert_eq!(
        body["paths"]["config_folder"]["state"], "unavailable",
        "{body}"
    );
    assert_eq!(
        body["paths"]["config_folder"]["reason"], "no_mods_config",
        "{body}"
    );
    assert_eq!(
        body["paths"]["local_folder"]["state"], "unavailable",
        "{body}"
    );
    assert_eq!(
        body["paths"]["local_folder"]["reason"], "not_mods_subdir",
        "{body}"
    );
    assert_eq!(
        body["paths"]["workshop_folder"]["state"], "unavailable",
        "{body}"
    );
    assert_eq!(
        body["paths"]["workshop_folder"]["reason"], "dir_missing",
        "{body}"
    );
    // 默认设置五个来源都是 Configured URL，探测失败 → 不可访问。
    assert_eq!(body["sources"]["steam"]["state"], "unavailable", "{body}");
    assert_eq!(body["sources"]["steam"]["reason"], "unreachable", "{body}");
    // 响应的错误原因不含路径 / URL。
    let serialized = body.to_string();
    assert!(
        !serialized.contains(&empty_game.display().to_string()),
        "{serialized}"
    );
    assert!(!serialized.contains("github.com"), "{serialized}");

    // 空路径 → unset。
    let empty_root = unique_root("availability-unset");
    let empty_state = AppState::with_token(Paths::from_root(empty_root.clone()), Token::new(TOKEN));
    empty_state.set_availability_probe(|_| async { ProbeOutcome::ok() });
    let (status, empty_body) = call(
        router(empty_state),
        post_json_with_token("/api/settings/availability/check", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{empty_body}");
    for key in [
        "game_folder",
        "config_folder",
        "local_folder",
        "workshop_folder",
    ] {
        assert_eq!(
            empty_body["paths"][key]["state"], "unset",
            "{key}: {empty_body}"
        );
    }

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&empty_root).ok();
}

#[tokio::test]
async fn settings_availability_probes_configured_url_over_loopback() {
    let stub = Router::new()
        .route(
            "/ok.zip",
            axum::routing::get(|| async { (StatusCode::OK, "zip") }),
        )
        .route(
            "/missing.zip",
            axum::routing::get(|| async { StatusCode::NOT_FOUND }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定可用性 stub 端口");
    let addr = listener.local_addr().expect("stub 地址");
    tokio::spawn(async move {
        axum::serve(listener, stub).await.expect("stub 服务运行");
    });

    let root = unique_root("availability-loopback");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let app = router(state);
    // 关掉其余来源的探测，只留两条配置 URL 指向回环 stub。
    let body = serde_json::json!({
        "external_steam_metadata_source": "Disabled",
        "external_community_rules_metadata_source": "Configured URL",
        "external_community_rules_url": format!("http://{addr}/ok.zip"),
        "external_no_version_warning_metadata_source": "Disabled",
        "external_use_this_instead_metadata_source": "Configured URL",
        "external_use_this_instead_url": format!("http://{addr}/missing.zip"),
        "external_rimworld_versions_metadata_source": "Disabled",
    })
    .to_string();
    let (status, patched) = call(app.clone(), json_request("PATCH", "/api/settings", &body)).await;
    assert_eq!(status, StatusCode::OK, "{patched}");

    let (status, report) = call(
        app,
        post_json_with_token("/api/settings/availability/check", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["sources"]["steam"]["state"], "disabled", "{report}");
    assert_eq!(
        report["sources"]["community_rules"]["state"], "available",
        "{report}"
    );
    assert_eq!(
        report["sources"]["use_this_instead"]["state"], "unavailable",
        "{report}"
    );
    assert_eq!(
        report["sources"]["use_this_instead"]["reason"], "not_found",
        "{report}"
    );
    assert_eq!(
        report["sources"]["rimworld_versions"]["state"], "disabled",
        "{report}"
    );

    std::fs::remove_dir_all(&root).ok();
}

// ---- GitHub Release 模组生命周期（ADR 0028）----

#[derive(Clone)]
struct GitHubModsStubState {
    repos: Arc<std::collections::HashMap<String, (StatusCode, Value)>>,
    files: Arc<std::collections::HashMap<String, Vec<u8>>>,
    delay: Duration,
}

fn github_mod_release(
    base: &str,
    tag: &str,
    published_at: &str,
    zip_name: &str,
    zip_size: usize,
) -> Value {
    serde_json::json!({
        "tag_name": tag,
        "name": format!("Repo {tag}"),
        "body": format!("notes {tag}"),
        "prerelease": false,
        "draft": false,
        "published_at": published_at,
        "assets": [
            {
                "name": "Source code (zip)",
                "browser_download_url": format!("{base}/download/source-{tag}.zip"),
                "size": 12
            },
            {
                "name": zip_name,
                "browser_download_url": format!("{base}/download/{zip_name}"),
                "size": zip_size
            }
        ]
    })
}

fn patch_path_json_with_token(path: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("PATCH")
        .uri(path)
        .header("x-riman-token", TOKEN)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("构造 PATCH 请求")
}

#[tokio::test]
async fn github_mods_install_check_switch_patch_and_delete() {
    let root = unique_root("github-mods-flow");
    let local = root.join("game").join("Mods");
    std::fs::create_dir_all(&local).expect("建本地模组目录");
    write_github_settings(&root, None, true, Some(&local));

    let zip_v1 = repo_zip(
        "Repo-1.0.0",
        &[
            (
                "About/About.xml",
                b"<ModMetaData><packageId>Test.GitHubMod</packageId><name>GitHub Mod</name></ModMetaData>",
            ),
            ("README.md", b"v1"),
        ],
    );
    let zip_v2 = repo_zip(
        "Repo-2.0.0",
        &[
            (
                "About/About.xml",
                b"<ModMetaData><packageId>Test.GitHubMod</packageId><name>GitHub Mod</name></ModMetaData>",
            ),
            ("README.md", b"v2"),
            ("v2-only.txt", b"only v2"),
        ],
    );
    let mut files = std::collections::HashMap::new();
    files.insert("Repo-1.0.0.zip".to_string(), zip_v1.clone());
    files.insert("Repo-2.0.0.zip".to_string(), zip_v2.clone());
    let zip_sizes = (zip_v1.len(), zip_v2.len());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 stub");
    let addr = listener.local_addr().expect("stub 地址");
    let base = format!("http://{addr}");
    let releases = serde_json::json!([
        github_mod_release(
            &base,
            "v2.0.0",
            "2026-02-01T00:00:00Z",
            "Repo-2.0.0.zip",
            zip_sizes.1
        ),
        github_mod_release(
            &base,
            "v1.0.0",
            "2026-01-01T00:00:00Z",
            "Repo-1.0.0.zip",
            zip_sizes.0
        ),
    ]);
    let mut repos = std::collections::HashMap::new();
    repos.insert("Owner/Repo".to_string(), (StatusCode::OK, releases));
    let stub_state = GitHubModsStubState {
        repos: Arc::new(repos),
        files: Arc::new(files),
        delay: Duration::ZERO,
    };
    {
        use axum::extract::{Path as StubPath, State as StubState};
        use axum::response::IntoResponse;
        use axum::routing::get;
        async fn releases_handler(
            StubState(stub): StubState<GitHubModsStubState>,
            StubPath((owner, repo)): StubPath<(String, String)>,
        ) -> axum::response::Response {
            let key = format!("{owner}/{repo}");
            match stub.repos.get(&key) {
                Some((status, body)) => (*status, axum::Json(body.clone())).into_response(),
                None => (
                    StatusCode::NOT_FOUND,
                    axum::Json(serde_json::json!({"message": "Not Found"})),
                )
                    .into_response(),
            }
        }
        async fn download_handler(
            StubState(stub): StubState<GitHubModsStubState>,
            StubPath(name): StubPath<String>,
        ) -> axum::response::Response {
            match stub.files.get(&name) {
                Some(bytes) => (StatusCode::OK, bytes.clone()).into_response(),
                None => (StatusCode::NOT_FOUND, "missing").into_response(),
            }
        }
        let app = Router::new()
            .route("/repos/{owner}/{repo}/releases", get(releases_handler))
            .route("/download/{name}", get(download_handler))
            .with_state(stub_state);
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("stub 服务");
        });
    }

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    state.set_github_base(base.clone());
    let app = router(state.clone());

    // 安装最新稳定版 Release ZIP。
    let install_body = serde_json::json!({"url": "https://github.com/Owner/Repo"}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/github/mods/install", &install_body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["kind"], "github-mod", "实际：{task}");
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["progress"], 100, "实际：{task}");
    assert_eq!(task["detail"]["version"], "v2.0.0", "实际：{task}");
    assert_eq!(
        task["detail"]["asset_name"], "Repo-2.0.0.zip",
        "实际：{task}"
    );
    assert_eq!(task["detail"]["owner_repo"], "Owner/Repo", "实际：{task}");
    assert!(
        !task.to_string().contains(&local.display().to_string()),
        "任务响应不能包含本机路径：{task}"
    );
    assert_eq!(
        std::fs::read_to_string(local.join("Repo").join("README.md")).expect("README"),
        "v2"
    );
    assert!(local.join("Repo").join("v2-only.txt").is_file());
    assert!(!local.join("Repo.riman_backup").exists());

    let (status, mods) = call(app.clone(), get_with_token("/api/mods")).await;
    assert_eq!(status, StatusCode::OK, "{mods}");
    let mod_id = mods["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["package_id"] == "Test.GitHubMod")
        .and_then(|item| item["id"].as_str())
        .expect("安装的 GitHub 模组应在列表")
        .to_string();
    assert_eq!(task["detail"]["id"], mod_id);

    let (status, list) = call(app.clone(), get_with_token("/api/github/mods")).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"][0]["id"], mod_id);
    assert_eq!(list["items"][0]["owner_repo"], "Owner/Repo");
    assert_eq!(list["items"][0]["installed_version"], "v2.0.0");
    assert_eq!(list["items"][0]["latest_version"], "v2.0.0");
    assert_eq!(list["items"][0]["has_update"], false);
    assert_eq!(list["items"][0]["installed"], true);
    assert_eq!(list["items"][0]["auto_update"], false);
    assert_eq!(
        list["items"][0]["releases"]
            .as_array()
            .expect("releases")
            .len(),
        2
    );
    assert!(list["items"][0].get("mod_path").is_none());
    assert!(!list.to_string().contains(&local.display().to_string()));

    // 重复安装：无 overwrite 冲突；显式 overwrite 替换并保持跟踪行唯一。
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/github/mods/install", &install_body),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{response}");
    let overwrite_body =
        serde_json::json!({"url": "https://github.com/Owner/Repo", "overwrite": true}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/github/mods/install", &overwrite_body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    let (_, list) = call(app.clone(), get_with_token("/api/github/mods")).await;
    assert_eq!(list["items"].as_array().expect("items").len(), 1);

    // 自动更新开关持久化。
    let id = mod_id.clone();
    let (status, patched) = call(
        app.clone(),
        patch_path_json_with_token(&format!("/api/github/mods/{id}"), r#"{"auto_update":true}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{patched}");
    assert_eq!(patched["item"]["auto_update"], true);
    assert_eq!(patched["item"]["id"], id);

    // 版本切换：切到 v1 后应移除 v2 独有文件，保留 auto_update。
    let switch_body = serde_json::json!({"version": "v1.0.0"}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token(&format!("/api/github/mods/{id}/switch"), &switch_body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["version"], "v1.0.0");
    assert_eq!(task["detail"]["asset_name"], "Repo-1.0.0.zip");
    assert_eq!(
        std::fs::read_to_string(local.join("Repo").join("README.md")).expect("README"),
        "v1"
    );
    assert!(!local.join("Repo").join("v2-only.txt").exists());
    assert!(!local.join("Repo.riman_backup").exists());
    let (_, list) = call(app.clone(), get_with_token("/api/github/mods")).await;
    assert_eq!(list["items"][0]["installed_version"], "v1.0.0");
    assert_eq!(list["items"][0]["auto_update"], true);
    assert_eq!(list["items"][0]["has_update"], true);
    assert_eq!(list["items"][0]["latest_version"], "v2.0.0");

    // 标签不存在：任务失败且原目录保持不变。
    let missing_body = serde_json::json!({"version": "v9.9.9"}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token(&format!("/api/github/mods/{id}/switch"), &missing_body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "实际：{task}");
    assert_eq!(task["detail"]["code"], "github_mod.release_not_found");
    assert_eq!(
        std::fs::read_to_string(local.join("Repo").join("README.md")).expect("README"),
        "v1"
    );

    // 检查更新：v1 已装，检测到 v2；未知 id 拒绝。
    let (status, checked) = call(
        app.clone(),
        post_json_with_token("/api/github/mods/check", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{checked}");
    assert_eq!(checked["items"][0]["has_update"], true);
    assert_eq!(checked["items"][0]["latest_version"], "v2.0.0");
    assert!(checked["items"][0].get("check_error").is_none());
    let (status, bad) = call(
        app.clone(),
        post_json_with_token("/api/github/mods/check", r#"{"ids":["missing"]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{bad}");

    // Release 列表持久化缓存：新 AppState（模拟进程重启）不发起请求即可读取缓存。
    let cache_path = root.join("cache").join("github-releases.json");
    let cache_text = std::fs::read_to_string(&cache_path).expect("应写入 Release 缓存");
    assert!(
        cache_text.contains("Owner/Repo"),
        "缓存应包含仓库：{cache_text}"
    );
    assert!(
        !cache_text.contains(&local.display().to_string()),
        "缓存不应包含本机模组路径"
    );
    let reloaded = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    reloaded.set_github_env_token(None);
    reloaded.set_github_base(base.clone());
    let reloaded_app = router(reloaded);
    let (status, cached_list) = call(reloaded_app, get_with_token("/api/github/mods")).await;
    assert_eq!(status, StatusCode::OK, "实际：{cached_list}");
    assert_eq!(cached_list["items"][0]["latest_version"], "v2.0.0");
    assert_eq!(
        cached_list["items"][0]["releases"]
            .as_array()
            .expect("releases")
            .len(),
        2
    );
    assert_eq!(
        cached_list["items"][0]["has_update"], true,
        "重启后仍按缓存判断当前 v1 有更新：{cached_list}"
    );

    // 删除模组（aux_db_time_limit = 0）联动清理跟踪行。
    let mut settings: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("settings.json")).expect("读设置"))
            .expect("解析设置");
    settings["aux_db_time_limit"] = serde_json::json!(0);
    std::fs::write(root.join("settings.json"), settings.to_string()).expect("写设置");
    let delete_body = serde_json::json!({"action": "delete", "ids": [id]}).to_string();
    let (status, deleted) = call(
        app.clone(),
        post_json_with_token("/api/mods/delete", &delete_body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{deleted}");
    let (_, list) = call(app.clone(), get_with_token("/api/github/mods")).await;
    assert!(list["items"].as_array().expect("items").is_empty());

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn github_mods_convert_to_git_removes_tracking_row_without_reclone_for_head() {
    let root = unique_root("github-mods-convert");
    let local = root.join("game").join("Mods");
    std::fs::create_dir_all(&local).expect("建本地模组目录");
    write_github_settings(&root, None, true, Some(&local));

    let target = local.join("Repo");
    std::fs::create_dir_all(&target).expect("建模组目录");
    std::fs::write(target.join("README.md"), b"keep").expect("写 README");
    let store = AuxStore::open(root.join("dbs").join("aux.db")).expect("aux");
    store
        .upsert_github_mod(
            "Owner/Repo",
            &target.to_string_lossy(),
            "HEAD",
            None,
            Some("deadbeef"),
        )
        .expect("预置 HEAD 跟踪行");
    drop(store);

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    let app = router(state.clone());
    let (status, list) = call(app.clone(), get_with_token("/api/github/mods")).await;
    assert_eq!(status, StatusCode::OK, "实际：{list}");
    let id = list["items"][0]["id"].as_str().expect("id").to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token(&format!("/api/github/mods/{id}/convert-to-git"), "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["kind"], "github-mod");
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["id"], id);
    assert_eq!(task["detail"]["owner_repo"], "Owner/Repo");
    assert_eq!(task["detail"]["version"], "HEAD");
    assert_eq!(task["detail"]["asset_name"], Value::Null);
    assert!(
        !task.to_string().contains(&local.display().to_string()),
        "任务响应不能包含本机路径：{task}"
    );
    assert_eq!(
        std::fs::read_to_string(target.join("README.md")).expect("README"),
        "keep"
    );
    let (_, after) = call(app.clone(), get_with_token("/api/github/mods")).await;
    assert!(after["items"].as_array().expect("items").is_empty());

    let (status, missing) = call(
        app.clone(),
        post_json_with_token("/api/github/mods/missing/convert-to-git", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "实际：{missing}");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn github_mods_error_cases_degrade_check_and_task_mutex() {
    let root = unique_root("github-mods-errors");
    let local = root.join("game").join("Mods");
    std::fs::create_dir_all(&local).expect("建本地模组目录");
    write_github_settings(&root, None, true, Some(&local));

    let zip_a = repo_zip(
        "Multi-A",
        &[(
            "About/About.xml",
            b"<ModMetaData><packageId>Test.MultiA</packageId><name>Multi A</name></ModMetaData>",
        )],
    );
    let zip_b = repo_zip(
        "Multi-B",
        &[(
            "About/About.xml",
            b"<ModMetaData><packageId>Test.MultiB</packageId><name>Multi B</name></ModMetaData>",
        )],
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定 stub");
    let addr = listener.local_addr().expect("stub 地址");
    let base = format!("http://{addr}");
    let mut files = std::collections::HashMap::new();
    files.insert("Multi-A.zip".to_string(), zip_a.clone());
    files.insert("Multi-B.zip".to_string(), zip_b.clone());
    let mut repos = std::collections::HashMap::new();
    repos.insert(
        "Owner/NoAsset".to_string(),
        (
            StatusCode::OK,
            serde_json::json!([{
                "tag_name": "v1.0.0",
                "name": "No asset",
                "body": "no custom zip",
                "prerelease": false,
                "draft": false,
                "published_at": "2026-01-01T00:00:00Z",
                "assets": [{
                    "name": "Source code (zip)",
                    "browser_download_url": format!("{base}/download/source.zip"),
                    "size": 10
                }]
            }]),
        ),
    );
    repos.insert(
        "Owner/Multi".to_string(),
        (
            StatusCode::OK,
            serde_json::json!([{
                "tag_name": "v1.0.0",
                "name": "Multi",
                "body": "two zips",
                "prerelease": false,
                "draft": false,
                "published_at": "2026-01-01T00:00:00Z",
                "assets": [
                    {
                        "name": "Multi-A.zip",
                        "browser_download_url": format!("{base}/download/Multi-A.zip"),
                        "size": zip_a.len()
                    },
                    {
                        "name": "Multi-B.zip",
                        "browser_download_url": format!("{base}/download/Multi-B.zip"),
                        "size": zip_b.len()
                    }
                ]
            }]),
        ),
    );
    repos.insert(
        "Owner/Broken".to_string(),
        (
            StatusCode::NOT_FOUND,
            serde_json::json!({"message": "Not Found"}),
        ),
    );
    let stub_state = GitHubModsStubState {
        repos: Arc::new(repos),
        files: Arc::new(files),
        delay: Duration::ZERO,
    };
    {
        use axum::extract::{Path as StubPath, State as StubState};
        use axum::response::IntoResponse;
        use axum::routing::get;
        async fn releases_handler(
            StubState(stub): StubState<GitHubModsStubState>,
            StubPath((owner, repo)): StubPath<(String, String)>,
        ) -> axum::response::Response {
            let key = format!("{owner}/{repo}");
            match stub.repos.get(&key) {
                Some((status, body)) => (*status, axum::Json(body.clone())).into_response(),
                None => (
                    StatusCode::NOT_FOUND,
                    axum::Json(serde_json::json!({"message": "Not Found"})),
                )
                    .into_response(),
            }
        }
        async fn download_handler(
            StubState(stub): StubState<GitHubModsStubState>,
            StubPath(name): StubPath<String>,
        ) -> axum::response::Response {
            match stub.files.get(&name) {
                Some(bytes) => (StatusCode::OK, bytes.clone()).into_response(),
                None => (StatusCode::NOT_FOUND, "missing").into_response(),
            }
        }
        let app = Router::new()
            .route("/repos/{owner}/{repo}/releases", get(releases_handler))
            .route("/download/{name}", get(download_handler))
            .with_state(stub_state);
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("stub 服务");
        });
    }

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_github_env_token(None);
    state.set_github_base(base.clone());
    let app = router(state.clone());

    // 没有自定义 ZIP 资产：任务失败且不留目录。
    let body = serde_json::json!({"url": "https://github.com/Owner/NoAsset"}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/github/mods/install", &body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "实际：{task}");
    assert_eq!(task["detail"]["code"], "github_mod.no_asset");
    assert!(!local.join("NoAsset").exists());

    // 多 ZIP 未指定资产：失败；指定资产后可安装。
    let multi_body = serde_json::json!({"url": "https://github.com/Owner/Multi"}).to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/github/mods/install", &multi_body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "failed", "实际：{task}");
    assert_eq!(task["detail"]["code"], "github_mod.ambiguous_asset");
    let chosen_body =
        serde_json::json!({"url": "https://github.com/Owner/Multi", "asset": "Multi-B.zip"})
            .to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/github/mods/install", &chosen_body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert!(
        local
            .join("Multi")
            .join("About")
            .join("About.xml")
            .is_file()
    );

    // 另一个仓库返回 404：检查时单项降级为 check_error，不影响 Multi。
    let store = riman_core::AuxStore::open(root.join("dbs").join("aux.db")).expect("aux db");
    store
        .upsert_github_mod(
            "Owner/Broken",
            &local.join("Broken").to_string_lossy(),
            "v1.0.0",
            Some("Broken.zip"),
            None,
        )
        .expect("种子跟踪行");
    let (status, checked) = call(
        app.clone(),
        post_json_with_token("/api/github/mods/check", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{checked}");
    let items = checked["items"].as_array().expect("items");
    let broken = items
        .iter()
        .find(|item| item["owner_repo"] == "Owner/Broken")
        .expect("Broken 项");
    assert_eq!(broken["check_error"], "github.not_found", "实际：{broken}");
    let multi = items
        .iter()
        .find(|item| item["owner_repo"] == "Owner/Multi")
        .expect("Multi 项");
    assert!(multi.get("check_error").is_none(), "实际：{multi}");
    assert_eq!(multi["latest_version"], "v1.0.0");
    assert!(!checked.to_string().contains(&local.display().to_string()));

    // 并发安装被任务互斥拒绝（慢下载期间第二个请求 409）。
    let slow_root = unique_root("github-mods-slow");
    let slow_local = slow_root.join("game").join("Mods");
    std::fs::create_dir_all(&slow_local).expect("建本地模组目录");
    write_github_settings(&slow_root, None, true, Some(&slow_local));
    let slow_zip = repo_zip(
        "Slow-1.0.0",
        &[(
            "About/About.xml",
            b"<ModMetaData><packageId>Test.Slow</packageId><name>Slow</name></ModMetaData>",
        )],
    );
    let slow_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("绑定慢 stub");
    let slow_addr = slow_listener.local_addr().expect("慢 stub 地址");
    let slow_base = format!("http://{slow_addr}");
    let mut slow_files = std::collections::HashMap::new();
    slow_files.insert("Slow-1.0.0.zip".to_string(), slow_zip.clone());
    let mut slow_repos = std::collections::HashMap::new();
    slow_repos.insert(
        "Owner/Slow".to_string(),
        (
            StatusCode::OK,
            serde_json::json!([github_mod_release(
                &slow_base,
                "v1.0.0",
                "2026-01-01T00:00:00Z",
                "Slow-1.0.0.zip",
                slow_zip.len()
            )]),
        ),
    );
    let slow_state = GitHubModsStubState {
        repos: Arc::new(slow_repos),
        files: Arc::new(slow_files),
        delay: Duration::from_millis(350),
    };
    {
        use axum::extract::{Path as StubPath, State as StubState};
        use axum::response::IntoResponse;
        use axum::routing::get;
        async fn releases_handler(
            StubState(stub): StubState<GitHubModsStubState>,
            StubPath((_owner, _repo)): StubPath<(String, String)>,
        ) -> axum::response::Response {
            let body = stub.repos.values().next().expect("releases").1.clone();
            (StatusCode::OK, axum::Json(body)).into_response()
        }
        async fn download_handler(
            StubState(stub): StubState<GitHubModsStubState>,
            StubPath(_name): StubPath<String>,
        ) -> axum::response::Response {
            tokio::time::sleep(stub.delay).await;
            let bytes = stub.files.values().next().expect("file").clone();
            (StatusCode::OK, bytes).into_response()
        }
        let app = Router::new()
            .route("/repos/{owner}/{repo}/releases", get(releases_handler))
            .route("/download/{name}", get(download_handler))
            .with_state(slow_state);
        tokio::spawn(async move {
            axum::serve(slow_listener, app).await.expect("慢 stub 服务");
        });
    }
    let slow_worker = AppState::with_token(Paths::from_root(slow_root.clone()), Token::new(TOKEN));
    slow_worker.set_github_env_token(None);
    slow_worker.set_github_base(slow_base);
    let slow_app = router(slow_worker);
    let slow_body = serde_json::json!({"url": "https://github.com/Owner/Slow"}).to_string();
    let (status, first) = call(
        slow_app.clone(),
        post_json_with_token("/api/github/mods/install", &slow_body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{first}");
    let (status, second) = call(
        slow_app.clone(),
        post_json_with_token("/api/github/mods/install", &slow_body),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{second}");
    let task = wait_for_task(
        slow_app.clone(),
        first["task_id"].as_str().expect("task_id"),
    )
    .await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&slow_root).ok();
}

#[tokio::test]
async fn p1_settings_fields_persist_and_control_list_insights() {
    let root = unique_root("p1-settings-list");
    let mods_dir = root.join("mods");
    let alpha_dir = mods_dir.join("Alpha.Core");
    let beta_dir = mods_dir.join("Beta.Notes");
    std::fs::create_dir_all(
        alpha_dir
            .join("Languages")
            .join("ChineseSimplified (简体中文)"),
    )
    .expect("建中文翻译目录");
    std::fs::create_dir_all(&beta_dir).expect("建 Beta 目录");
    let config_dir = root.join("Config");
    let saves_dir = root.join("Saves");
    std::fs::create_dir_all(&config_dir).expect("建 Config");
    std::fs::create_dir_all(&saves_dir).expect("建 Saves");
    std::fs::write(
        saves_dir.join("latest.rws"),
        "<savegame><meta><modIds><li>Beta.Notes</li><li>Alpha.Core</li><li>Ghost.Mod</li></modIds></meta></savegame>",
    )
    .expect("写最新存档");
    {
        let aux = riman_core::AuxStore::open(root.join("dbs").join("aux.db")).expect("开 aux");
        aux.set_notes(&beta_dir.to_string_lossy(), "hidden keyword")
            .expect("写备注");
    }

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![
        listed_at(&alpha_dir, "Alpha.Core"),
        listed_at(&beta_dir, "Beta.Notes"),
    ]);
    state.set_active_order(vec![alpha_dir.clone(), beta_dir.clone()]);
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config: root.join("ModsConfig.xml"),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    let app = router(state.clone());

    let (status, patched) = call(
        app.clone(),
        patch_json_with_token(
            r#"{"locale":"zh","color_background_instead_of_text_toggle":false,"include_mod_notes_in_mod_name_filter":true,"enable_backup_before_update":false,"enable_themes":false}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    assert_eq!(patched["color_background_instead_of_text_toggle"], false);
    assert_eq!(patched["include_mod_notes_in_mod_name_filter"], true);
    assert!(patched.get("show_save_comparison_indicators").is_none());
    assert_eq!(patched["enable_backup_before_update"], false);
    assert_eq!(patched["enable_themes"], false);

    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("settings.json")).expect("读设置"))
            .expect("JSON");
    assert_eq!(saved["color_background_instead_of_text_toggle"], false);
    assert_eq!(saved["include_mod_notes_in_mod_name_filter"], true);
    assert_eq!(saved["enable_backup_before_update"], false);
    assert_eq!(saved["enable_themes"], false);

    // 名称搜索：开启备注匹配后命中备注关键词；关闭时名称不命中。
    let (status, hits) = call(
        app.clone(),
        get_with_token("/api/mods?query=hidden%20keyword&field=name"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{hits}");
    assert_eq!(hits["total"], 1, "开启备注搜索应命中：{hits}");
    assert_eq!(hits["items"][0]["package_id"], "Beta.Notes");

    let (status, off) = call(
        app.clone(),
        patch_json_with_token(r#"{"include_mod_notes_in_mod_name_filter":false}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{off}");
    let (_, none) = call(
        app,
        get_with_token("/api/mods?query=hidden%20keyword&field=name"),
    )
    .await;
    assert_eq!(none["total"], 0, "关闭备注搜索不应命中：{none}");

    // 翻译缺失：中文下有无 ChineseSimplified 目录只读区分。
    let app = router(state.clone());
    let (_, list) = call(app.clone(), get_with_token("/api/mods?list=active")).await;
    let items = list["items"].as_array().expect("items");
    let alpha = items
        .iter()
        .find(|item| item["package_id"] == "Alpha.Core")
        .expect("Alpha");
    let beta = items
        .iter()
        .find(|item| item["package_id"] == "Beta.Notes")
        .expect("Beta");
    assert_eq!(alpha["translation_missing"], false, "{alpha}");
    assert_eq!(beta["translation_missing"], true, "{beta}");
    assert!(list.get("path").is_none(), "响应不回显绝对路径");

    let beta_id = beta["id"].as_str().expect("beta id");
    let (status, detail) = call(app.clone(), get_with_token(&format!("/api/mods/{beta_id}"))).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["translation_missing"], true);

    // 存档对比：只读提示缺失 / 多出 / 顺序不同。
    let compare = &list["save_comparison"];
    assert_eq!(compare["has_save"], true, "{list}");
    assert_eq!(compare["missing_in_active"], 1, "{list}");
    assert_eq!(compare["extra_in_active"], 0, "{list}");
    assert_eq!(compare["order_changed"], true, "{list}");
    assert_eq!(compare["differs"], true, "{list}");
    assert_eq!(compare["save_mod_count"], 3);
    assert_eq!(compare["active_mod_count"], 2);
    assert!(
        !compare
            .to_string()
            .contains(root.to_string_lossy().as_ref()),
        "对比响应不得含绝对路径"
    );

    // 不在 4 字段白名单内的 show_save_comparison_indicators 被 PATCH 拒绝。
    let (status, rejected) = call(
        app.clone(),
        patch_json_with_token(r#"{"show_save_comparison_indicators":false}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{rejected}");

    // 既有 settings.json 字段为 false 时（直接改盘）重启后不再下发 save_comparison。
    let mut on_disk: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("settings.json")).expect("读设置"))
            .expect("JSON");
    on_disk["show_save_comparison_indicators"] = Value::Bool(false);
    std::fs::write(
        root.join("settings.json"),
        serde_json::to_string_pretty(&on_disk).expect("序列化"),
    )
    .expect("写设置");
    let restarted = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    restarted.set_mods(vec![
        listed_at(&alpha_dir, "Alpha.Core"),
        listed_at(&beta_dir, "Beta.Notes"),
    ]);
    restarted.set_active_order(vec![alpha_dir.clone(), beta_dir.clone()]);
    restarted.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: root.join("Config"),
        mods_config: root.join("ModsConfig.xml"),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    let (_, hidden) = call(
        router(restarted.clone()),
        get_with_token("/api/mods?list=active"),
    )
    .await;
    assert!(hidden.get("save_comparison").is_none(), "{hidden}");

    // 重启后设置仍在。
    let (_, summary) = call(router(restarted), get_with_token("/api/settings")).await;
    assert_eq!(summary["color_background_instead_of_text_toggle"], false);
    assert_eq!(summary["include_mod_notes_in_mod_name_filter"], false);
    assert_eq!(summary["enable_backup_before_update"], false);
    assert_eq!(summary["enable_themes"], false);

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn p1_dividers_endpoint_validates_and_persists_without_touching_modsconfig() {
    let root = unique_root("p1-dividers");
    std::fs::write(
        root.join("settings.json"),
        r#"{"schema_version":1,"my_future_field":"keep-me"}"#,
    )
    .expect("预置设置");
    let mods_dir = root.join("mods");
    let alpha_dir = mods_dir.join("Alpha.Core");
    let beta_dir = mods_dir.join("Beta.Notes");
    std::fs::create_dir_all(&alpha_dir).expect("建 Alpha");
    std::fs::create_dir_all(&beta_dir).expect("建 Beta");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![
        listed_at(&alpha_dir, "Alpha.Core"),
        listed_at(&beta_dir, "Beta.Notes"),
    ]);
    state.set_active_order(vec![alpha_dir.clone(), beta_dir.clone()]);
    let app = router(state);

    let (status, empty) = call(app.clone(), get_with_token("/api/mods/dividers")).await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(empty["items"], serde_json::json!([]));

    let (_, active) = call(app.clone(), get_with_token("/api/mods?list=active")).await;
    let alpha_id = active["items"][0]["id"]
        .as_str()
        .expect("alpha path hash")
        .to_string();
    for bad in [
        r#"{"items":[{"id":"d1","label":"x","after":"missing"}]}"#.to_string(),
        r#"{"items":[{"id":"d1","label":"a","after":null},{"id":"d1","label":"b","after":null}]}"#
            .to_string(),
        format!(
            r#"{{"items":[{{"id":"d1","label":"{}","after":null}}]}}"#,
            "x".repeat(81)
        ),
        r#"{"items":[{"id":"d1","label":"x","after":null,"extra":1}]}"#.to_string(),
    ] {
        let (status, body) =
            call(app.clone(), put_json_with_token("/api/mods/dividers", &bad)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad} => {body}");
        assert_eq!(body["code"], "invalid_request");
    }

    let body = serde_json::json!({
        "items": [
            {"id": "top", "label": "开始", "after": null},
            {"id": "d1", "label": "核心之后", "after": alpha_id}
        ]
    })
    .to_string();
    let (status, saved) = call(
        app.clone(),
        put_json_with_token("/api/mods/dividers", &body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["items"][1]["label"], "核心之后");
    assert_eq!(saved["items"][1]["after"], alpha_id);

    let on_disk: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("settings.json")).expect("读设置"))
            .expect("JSON");
    assert_eq!(on_disk["my_future_field"], "keep-me", "未知字段保留");
    assert_eq!(on_disk["active_mods_dividers"][1]["id"], "d1");
    assert!(
        !root.join("ModsConfig.xml").exists(),
        "分隔线不写 ModsConfig.xml"
    );

    // 重启后 GET 仍返回已保存分隔线（只读不依赖内存）。
    let restarted = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let (status, reloaded) = call(router(restarted), get_with_token("/api/mods/dividers")).await;
    assert_eq!(status, StatusCode::OK, "{reloaded}");
    assert_eq!(reloaded, saved);

    // 只读模式拒绝更新。
    let readonly_root = unique_root("p1-dividers-readonly");
    std::fs::write(
        readonly_root.join("settings.json"),
        r#"{"schema_version":99}"#,
    )
    .expect("未来版本设置");
    let readonly = AppState::with_token(Paths::from_root(readonly_root.clone()), Token::new(TOKEN));
    let (status, conflict) = call(
        router(readonly),
        put_json_with_token("/api/mods/dividers", r#"{"items":[]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["code"], "conflict");
    std::fs::remove_dir_all(&readonly_root).ok();
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn mod_diagnostics_and_relations_are_readonly_and_sanitized() {
    let root = unique_root("mod-insights");
    let config_dir = root.join("config");
    let game_dir = root.join("game");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    std::fs::create_dir_all(&game_dir).expect("建游戏目录");
    std::fs::write(game_dir.join("Version.txt"), "1.5.4104 rev435").expect("写 Version.txt");
    let mods_config = config_dir.join("ModsConfig.xml");
    let original_config = r#"<ModsConfigData><version>1.5</version><activeMods><li>owner.mod</li><li>ordered.mod</li><li>author.lib</li><li>author.base</li><li>old.mod</li></activeMods><knownExpansions/></ModsConfigData>"#;
    std::fs::write(&mods_config, original_config).expect("写 ModsConfig.xml");

    let mut base = listed("C:/secret/Base", "author.base", "Base", true);
    base.about
        .as_mut()
        .expect("About")
        .rules
        .dependencies
        .push(riman_core::ModDependency {
            package_id: PackageId::new("author.lib"),
            display_name: None,
            workshop_url: None,
            alternative_package_ids: Vec::new(),
        });
    let lib = listed("C:/secret/Lib", "author.lib", "Lib", true);
    let mut dependent = listed("C:/secret/Dependent", "other.dependent", "Dependent", true);
    dependent
        .about
        .as_mut()
        .expect("About")
        .rules
        .dependencies
        .push(riman_core::ModDependency {
            package_id: PackageId::new("some.dep"),
            display_name: None,
            workshop_url: None,
            alternative_package_ids: vec![PackageId::new("author.base")],
        });
    let translation = listed(
        "C:/secret/Translate",
        "community.basehan",
        "Base 汉化",
        true,
    );
    let sibling = listed("C:/secret/Sibling", "author.sibling", "Sibling", true);
    let duplicate = listed("C:/secret/Dup", "author.base", "Base Dup", true);
    let mut owner = listed("C:/secret/Owner", "owner.mod", "Owner", true);
    owner
        .about
        .as_mut()
        .expect("About")
        .rules
        .dependencies
        .push(riman_core::ModDependency {
            package_id: PackageId::new("missing.mod"),
            display_name: None,
            workshop_url: None,
            alternative_package_ids: Vec::new(),
        });
    let mut ordered = listed("C:/secret/Ordered", "ordered.mod", "Ordered", true);
    ordered
        .about
        .as_mut()
        .expect("About")
        .rules
        .load_after
        .push(PackageId::new("author.lib"));
    let old = mod_with_versions("C:/secret/Old", "old.mod", "Old", Some("111"), &["1.4"]);

    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config: mods_config.clone(),
        local_folder: None,
        workshop_folder: None,
        game_folder: Some(game_dir),
    });
    state.set_mods(vec![
        base,
        lib,
        dependent,
        translation,
        sibling,
        duplicate,
        owner,
        ordered,
        old,
    ]);
    state.set_active_order(vec![
        PathBuf::from("C:/secret/Owner"),
        PathBuf::from("C:/secret/Ordered"),
        PathBuf::from("C:/secret/Lib"),
        PathBuf::from("C:/secret/Base"),
        PathBuf::from("C:/secret/Old"),
    ]);
    let app = router(state);

    // 通过现有联动端点写入 aux.db（测试前置数据）；随后只读调用不应改动任何文件。
    let (status, linked) = call(
        app.clone(),
        post_json_with_token(
            "/api/mod-links",
            r#"{"ids":["C:-secret-Base","C:-secret-Sibling"]}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{linked}");
    let aux_path = root.join("dbs").join("aux.db");
    let aux_before = std::fs::read(&aux_path).expect("读 aux.db");

    let (status, diagnostics) = call(app.clone(), get_with_token("/api/mods/diagnostics")).await;
    assert_eq!(status, StatusCode::OK, "{diagnostics}");
    let items = diagnostics["items"].as_array().expect("items");
    let ids: Vec<&str> = items
        .iter()
        .map(|item| item["id"].as_str().unwrap_or_default())
        .collect();
    let mut sorted_ids = ids.clone();
    sorted_ids.sort_unstable();
    assert_eq!(ids, sorted_ids, "诊断应按 id 升序：{diagnostics}");
    let kinds_of = |id: &str| -> Vec<&str> {
        items
            .iter()
            .find(|item| item["id"] == id)
            .and_then(|item| item["kinds"].as_array())
            .map(|kinds| {
                kinds
                    .iter()
                    .filter_map(|kind| kind.as_str())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    assert_eq!(kinds_of("C:-secret-Base"), vec!["duplicate"]);
    assert_eq!(kinds_of("C:-secret-Dup"), vec!["duplicate"]);
    assert_eq!(kinds_of("C:-secret-Owner"), vec!["missing_dependency"]);
    assert_eq!(kinds_of("C:-secret-Ordered"), vec!["load_order"]);
    assert_eq!(kinds_of("C:-secret-Old"), vec!["version_mismatch"]);
    let diag_text = diagnostics.to_string();
    assert!(
        !diag_text.contains("C:/secret")
            && !diag_text.contains("C:\\secret")
            && !diag_text.contains(&root.display().to_string())
            && !diag_text.contains("author.base")
            && !diag_text.contains("Base 汉化"),
        "诊断响应不得含绝对路径、packageId 或模组名：{diag_text}"
    );

    let (status, relations) = call(
        app.clone(),
        get_with_token("/api/mods/relations?id=C:-secret-Base"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{relations}");
    assert_eq!(relations["id"], "C:-secret-Base");
    assert_eq!(
        relations["dependencies"],
        serde_json::json!(["C:-secret-Lib"])
    );
    assert_eq!(
        relations["dependents"],
        serde_json::json!(["C:-secret-Dependent"])
    );
    assert_eq!(
        relations["linked"],
        serde_json::json!(["C:-secret-Sibling"])
    );
    assert_eq!(
        relations["translations"],
        serde_json::json!(["C:-secret-Translate"])
    );
    let rel_text = relations.to_string();
    assert!(
        !rel_text.contains("C:/secret")
            && !rel_text.contains("C:\\secret")
            && !rel_text.contains(&root.display().to_string())
            && !rel_text.contains("author.base")
            && !rel_text.contains("Base 汉化"),
        "关系响应不得含绝对路径、packageId 或模组名：{rel_text}"
    );

    for path in [
        "/api/mods/relations",
        "/api/mods/relations?id=",
        "/api/mods/relations?id=bad%2Fid",
        "/api/mods/relations?id=has%20space",
    ] {
        let (status, body) = call(app.clone(), get_with_token(path)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {body}");
        assert_eq!(body["code"], "invalid_request");
    }
    let (status, body) = call(
        app.clone(),
        get_with_token("/api/mods/relations?id=deadbeefdeadbeef"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["code"], "not_found");
    let (status, body) = call(app.clone(), get("/api/mods/diagnostics")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

    assert_eq!(
        std::fs::read_to_string(&mods_config).expect("ModsConfig 仍在"),
        original_config
    );
    assert_eq!(std::fs::read(&aux_path).expect("aux 仍在"), aux_before);

    // 只读设置（未来 schema 触发只读模式）下两个只读端点仍可用。
    let readonly_root = unique_root("mod-insights-readonly");
    std::fs::write(
        readonly_root.join("settings.json"),
        r#"{"schema_version":99}"#,
    )
    .expect("未来版本设置");
    let readonly = AppState::with_token(Paths::from_root(readonly_root.clone()), Token::new(TOKEN));
    readonly.set_mods(vec![
        listed("C:/secret/Base", "author.base", "Base", true),
        listed("C:/secret/Lib", "author.lib", "Lib", true),
    ]);
    let readonly_app = router(readonly);
    let (status, body) = call(
        readonly_app.clone(),
        get_with_token("/api/mods/diagnostics"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "只读模式诊断应可用：{body}");
    let (status, body) = call(
        readonly_app,
        get_with_token("/api/mods/relations?id=C:-secret-Base"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "只读模式关系应可用：{body}");

    std::fs::remove_dir_all(&readonly_root).ok();
    std::fs::remove_dir_all(&root).ok();
}

// ---------------------------------------------------------------------------
// 纹理缩放、显存估算、转换清单与回滚（ADR 0041）
// ---------------------------------------------------------------------------

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = if crc & 1 != 0 { 0xEDB8_8320 } else { 0 };
            crc = (crc >> 1) ^ mask;
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn push_png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

fn make_png_rgba(width: u32, height: u32, pixel: [u8; 4]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(((width * 4 + 1) * height) as usize);
    for _ in 0..height {
        raw.extend_from_slice(&[0]);
        for _ in 0..width {
            raw.extend_from_slice(&pixel);
        }
    }
    let mut zlib = vec![0x78, 0x01];
    let mut offset = 0usize;
    while offset < raw.len() {
        let chunk = (raw.len() - offset).min(65_535);
        let is_last = offset + chunk == raw.len();
        zlib.push(u8::from(is_last));
        let len = chunk as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(&raw[offset..offset + chunk]);
        offset += chunk;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut out = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    push_png_chunk(&mut out, b"IHDR", &ihdr);
    push_png_chunk(&mut out, b"IDAT", &zlib);
    push_png_chunk(&mut out, b"IEND", &[]);
    out
}

fn make_png_header(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
    bytes
}

fn make_dds_header(width: u32, height: u32, fourcc: &[u8; 4]) -> Vec<u8> {
    let mut bytes = vec![0u8; 128];
    bytes[..4].copy_from_slice(b"DDS ");
    bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
    bytes[12..16].copy_from_slice(&height.to_le_bytes());
    bytes[16..20].copy_from_slice(&width.to_le_bytes());
    bytes[76..80].copy_from_slice(&32u32.to_le_bytes());
    bytes[80..84].copy_from_slice(&4u32.to_le_bytes());
    bytes[84..88].copy_from_slice(fourcc);
    bytes
}

fn write_manifest_fixture(root: &std::path::Path, id: &str, manifest: Value) {
    let dir = root.join("backups").join("textures").join(id);
    std::fs::create_dir_all(&dir).expect("建清单目录");
    std::fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).expect("manifest json"),
    )
    .expect("写清单");
}

#[tokio::test]
async fn texture_convert_rust_max_edge_scales_and_records_manifest() {
    let root = unique_root("texture-adr41-scale");
    let mod_dir = root.join("mods").join("ScaleMod");
    let textures = mod_dir.join("Textures");
    let source_png = textures.join("big.png");
    let original_png = make_png_rgba(520, 260, [255, 0, 0, 255]);
    write_png_bytes(&source_png, &original_png);
    write_todds_settings(&root, serde_json::json!({}));
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_todds_host_autodetect(false);
    let item = listed_at(&mod_dir, "Test.Scale");
    let probe = item.clone();
    let id = item.path_hash.clone();
    state.set_mods(vec![item]);
    let app = router(state.clone());

    let body = serde_json::json!({
        "ids": [id.clone()],
        "options": {
            "backend": "rust",
            "format": "bc1",
            "mipmaps": true,
            "fix_size": true,
            "overwrite": "skip",
            "max_edge": 512
        }
    })
    .to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["converted"], 1, "实际：{task}");
    assert!(state.is_todds_converted(&probe));

    let dds_path = textures.join("big.dds");
    let dds = std::fs::read(&dds_path).expect("应生成缩放后的 DDS");
    assert_eq!(&dds[..4], b"DDS ");
    assert_eq!(u32::from_le_bytes(dds[12..16].try_into().expect("h")), 256);
    assert_eq!(u32::from_le_bytes(dds[16..20].try_into().expect("w")), 512);
    assert_eq!(&dds[84..88], b"DXT1");
    assert_eq!(u32::from_le_bytes(dds[28..32].try_into().expect("mip")), 10);
    assert_eq!(
        std::fs::read(&source_png).expect("源 PNG 应保留"),
        original_png,
        "源 PNG 字节不得变化"
    );

    let (status, list) = call(app.clone(), get_with_token("/api/textures/manifests")).await;
    assert_eq!(status, StatusCode::OK, "实际：{list}");
    let items = list["items"].as_array().expect("items");
    assert_eq!(items.len(), 1, "实际：{list}");
    let summary = &items[0];
    let manifest_id = summary["id"].as_str().expect("id").to_string();
    assert_eq!(summary["source"], "texture_convert");
    assert_eq!(summary["backend"], "rust");
    assert_eq!(summary["format"], "bc1");
    assert_eq!(summary["max_edge"], 512);
    assert_eq!(summary["file_count"], 1);
    assert_eq!(summary["total_bytes"], dds.len());
    assert!(summary["rolled_back_at"].is_null());
    assert!(!list.to_string().contains(&root.display().to_string()));
    assert!(!summary.to_string().contains("big.png"));

    let (status, detail) = call(
        app.clone(),
        get_with_token(&format!("/api/textures/manifests/{manifest_id}")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{detail}");
    assert_eq!(detail["id"], manifest_id);
    let entry = &detail["entries"][0];
    assert_eq!(entry["mod_id"], id);
    assert_eq!(entry["source_file"], "Textures/big.png");
    assert_eq!(entry["target_file"], "Textures/big.dds");
    assert_eq!(entry["mode"], "created");
    assert_eq!(entry["sha256"], riman_core::sha256_bytes(&dds));
    assert_eq!(entry["size"], dds.len());
    assert_eq!(entry["width"], 512);
    assert_eq!(entry["height"], 256);
    assert!(!detail.to_string().contains(&root.display().to_string()));

    let (status, response) = call(
        app.clone(),
        post_json_with_token(
            "/api/textures/rollback",
            &serde_json::json!({"id": manifest_id}).to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let rollback = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(rollback["kind"], "texture_rollback", "实际：{rollback}");
    assert_eq!(rollback["status"], "succeeded", "实际：{rollback}");
    assert_eq!(rollback["detail"]["removed"], 1, "实际：{rollback}");
    assert_eq!(rollback["detail"]["restored"], 0, "实际：{rollback}");
    assert_eq!(rollback["detail"]["skipped"], serde_json::json!([]));
    assert_eq!(rollback["detail"]["failed"], serde_json::json!([]));
    assert!(!dds_path.exists(), "回滚应删除本工具新建的 DDS");
    assert_eq!(
        std::fs::read(&source_png).expect("源 PNG 保留"),
        original_png
    );
    assert!(!state.is_todds_converted(&probe), "回滚后应清除已转换标记");

    let (_, detail) = call(
        app.clone(),
        get_with_token(&format!("/api/textures/manifests/{manifest_id}")),
    )
    .await;
    assert!(!detail["rolled_back_at"].is_null(), "实际：{detail}");
    let (status, body) = call(
        app.clone(),
        post_json_with_token(
            "/api/textures/rollback",
            &serde_json::json!({"id": manifest_id}).to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "已回滚清单应 409：{body}");
    assert_eq!(body["code"], "conflict");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn texture_convert_overwrite_backup_and_rollback_restores() {
    let root = unique_root("texture-adr41-overwrite");
    let mod_dir = root.join("mods").join("OverwriteMod");
    let textures = mod_dir.join("Textures");
    write_png_bytes(&textures.join("a.png"), PNG_OPAQUE_RED);
    std::fs::create_dir_all(&textures).expect("建 Textures");
    std::fs::write(textures.join("a.dds"), b"old-dds-content").expect("写旧 DDS");
    write_todds_settings(&root, serde_json::json!({}));
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_todds_host_autodetect(false);
    let item = listed_at(&mod_dir, "Test.Overwrite");
    let id = item.path_hash.clone();
    state.set_mods(vec![item]);
    let app = router(state.clone());

    let body = serde_json::json!({
        "ids": [id],
        "options": {
            "backend": "rust",
            "format": "bc1",
            "mipmaps": false,
            "fix_size": true,
            "overwrite": "overwrite"
        }
    })
    .to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(
        &std::fs::read(textures.join("a.dds")).expect("新 DDS")[..4],
        b"DDS "
    );

    let (_, list) = call(app.clone(), get_with_token("/api/textures/manifests")).await;
    let manifest_id = list["items"][0]["id"].as_str().expect("id").to_string();
    let (_, detail) = call(
        app.clone(),
        get_with_token(&format!("/api/textures/manifests/{manifest_id}")),
    )
    .await;
    let entry = &detail["entries"][0];
    assert_eq!(entry["mode"], "overwritten");
    assert_eq!(
        entry["previous_sha256"],
        riman_core::sha256_bytes(b"old-dds-content")
    );
    assert_eq!(entry["backup_file"], "prior-0.bin");
    let backup = root
        .join("backups")
        .join("textures")
        .join(&manifest_id)
        .join("prior-0.bin");
    assert_eq!(
        std::fs::read(&backup).expect("覆盖前应备份旧 DDS"),
        b"old-dds-content"
    );

    let (status, response) = call(
        app.clone(),
        post_json_with_token(
            "/api/textures/rollback",
            &serde_json::json!({"id": manifest_id}).to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let rollback = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(rollback["status"], "succeeded", "实际：{rollback}");
    assert_eq!(rollback["detail"]["restored"], 1, "实际：{rollback}");
    assert_eq!(rollback["detail"]["removed"], 0, "实际：{rollback}");
    assert_eq!(
        std::fs::read(textures.join("a.dds")).expect("应恢复旧 DDS"),
        b"old-dds-content"
    );
    assert_eq!(
        std::fs::read(textures.join("a.png")).expect("源 PNG 保留"),
        PNG_OPAQUE_RED
    );
    assert!(!backup.exists(), "回滚完成后应清理备份文件");

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn texture_rollback_skips_modified_missing_and_unsafe_paths() {
    let root = unique_root("texture-adr41-rollback-skip");
    let mod_dir = root.join("mods").join("SkipMod");
    let textures = mod_dir.join("Textures");
    std::fs::create_dir_all(&textures).expect("建 Textures");
    write_png_bytes(&textures.join("a.png"), PNG_OPAQUE_RED);
    std::fs::write(textures.join("a.dds"), b"user-changed").expect("写目标");
    write_todds_settings(&root, serde_json::json!({}));
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let item = listed_at(&mod_dir, "Test.Skip");
    let id = item.path_hash.clone();
    state.set_mods(vec![item]);
    let app = router(state);

    let manifest_id = "m-100-task-000001";
    write_manifest_fixture(
        &root,
        manifest_id,
        serde_json::json!({
            "schema_version": 1,
            "id": manifest_id,
            "created_at": 100,
            "source": "texture_convert",
            "backend": "rust",
            "format": "auto",
            "max_edge": null,
            "entries": [
                {
                    "mod_id": id,
                    "source_file": "Textures/a.png",
                    "target_file": "Textures/a.dds",
                    "sha256": riman_core::sha256_bytes(b"different-output"),
                    "size": 16,
                    "width": 4,
                    "height": 4,
                    "mode": "created"
                },
                {
                    "mod_id": "no-such-mod",
                    "source_file": "Textures/b.png",
                    "target_file": "Textures/b.dds",
                    "sha256": "aa",
                    "size": 1,
                    "width": 1,
                    "height": 1,
                    "mode": "created"
                },
                {
                    "mod_id": id,
                    "source_file": "Textures/a.png",
                    "target_file": "Textures/../escape.dds",
                    "sha256": "aa",
                    "size": 1,
                    "width": 1,
                    "height": 1,
                    "mode": "created"
                }
            ]
        }),
    );

    let (status, response) = call(
        app.clone(),
        post_json_with_token(
            "/api/textures/rollback",
            &serde_json::json!({"id": manifest_id}).to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");
    assert_eq!(task["detail"]["removed"], 0);
    assert_eq!(task["detail"]["restored"], 0);
    let skipped = task["detail"]["skipped"].as_array().expect("skipped");
    let reasons: Vec<&str> = skipped
        .iter()
        .filter_map(|item| item["reason"].as_str())
        .collect();
    assert!(reasons.contains(&"modified"), "实际：{skipped:?}");
    assert!(reasons.contains(&"mod_missing"), "实际：{skipped:?}");
    assert!(reasons.contains(&"not_allowed"), "实际：{skipped:?}");
    assert_eq!(
        std::fs::read(textures.join("a.dds")).expect("被改动的 DDS 应保留"),
        b"user-changed"
    );
    assert!(!mod_dir.join("escape.dds").exists());
    let (_, detail) = call(
        app.clone(),
        get_with_token(&format!("/api/textures/manifests/{manifest_id}")),
    )
    .await;
    assert!(!detail["rolled_back_at"].is_null());

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn texture_estimate_only_counts_active_non_official_and_readonly_mode() {
    let root = unique_root("texture-adr41-estimate");
    let active_dir = root.join("mods").join("Active");
    let active_textures = active_dir.join("Textures");
    std::fs::create_dir_all(active_textures.join("Sub")).expect("建活动纹理");
    std::fs::write(active_textures.join("a.png"), make_png_header(100, 50)).expect("png");
    std::fs::write(
        active_textures.join("a.dds"),
        make_dds_header(10, 10, b"DXT1"),
    )
    .expect("dds");
    std::fs::write(
        active_textures.join("Sub").join("b.PNG"),
        make_png_header(20, 10),
    )
    .expect("png");
    std::fs::write(active_textures.join("broken.dds"), b"DDS broken").expect("broken");
    let inactive_dir = root.join("mods").join("Inactive");
    std::fs::create_dir_all(inactive_dir.join("Textures")).expect("建非活动");
    std::fs::write(
        inactive_dir.join("Textures").join("x.png"),
        make_png_header(8, 8),
    )
    .expect("png");
    let official_dir = root.join("mods").join("Official");
    std::fs::create_dir_all(official_dir.join("Textures")).expect("建官方");
    std::fs::write(
        official_dir.join("Textures").join("o.png"),
        make_png_header(16, 16),
    )
    .expect("png");
    write_todds_settings(&root, serde_json::json!({}));
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    let active = listed_at(&active_dir, "Test.Active");
    let active_id = active.path_hash.clone();
    let inactive = listed_at(&inactive_dir, "Test.Inactive");
    let official = listed_at(&official_dir, "Ludeon.RimWorld.Royalty");
    let mut invalid = listed_at(&root.join("mods").join("Invalid"), "Test.Invalid");
    invalid.valid = false;
    state.set_mods(vec![active, inactive, official, invalid]);
    state.set_active_order(vec![
        active_dir.clone(),
        official_dir.clone(),
        root.join("mods").join("Invalid"),
    ]);
    let app = router(state);

    let (status, unauthorized) = call(app.clone(), get("/api/textures/estimate")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "实际：{unauthorized}");
    let (status, body) = call(app.clone(), get_with_token("/api/textures/estimate")).await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    let expected = riman_core::estimate_texture_bytes(10, 10, 4)
        + riman_core::estimate_texture_bytes(20, 10, 32);
    assert_eq!(body["total_bytes"], expected, "实际：{body}");
    assert_eq!(body["texture_count"], 2, "实际：{body}");
    assert_eq!(body["skipped_count"], 1, "实际：{body}");
    let items = body["items"].as_array().expect("items");
    assert_eq!(items.len(), 1, "只应返回活动非官方模组：{body}");
    assert_eq!(items[0]["id"], active_id);
    assert_eq!(items[0]["name"], "Test.Active");
    assert_eq!(items[0]["bytes"], expected);
    assert_eq!(items[0]["texture_count"], 2);
    let text = body.to_string();
    assert!(!text.contains(&root.display().to_string()));
    assert!(!text.contains("a.png"));
    assert!(!text.contains("b.PNG"));

    // 只读模式：估算 / 清单只读可用，回滚 409。
    let readonly_root = unique_root("texture-adr41-readonly");
    let readonly_mod = readonly_root.join("mods").join("One");
    std::fs::create_dir_all(readonly_mod.join("Textures")).expect("建只读模组");
    std::fs::write(
        readonly_mod.join("Textures").join("a.png"),
        make_png_header(10, 10),
    )
    .expect("png");
    std::fs::write(
        readonly_root.join("settings.json"),
        r#"{"schema_version":99}"#,
    )
    .expect("写未来设置");
    let readonly = AppState::with_token(Paths::from_root(readonly_root.clone()), Token::new(TOKEN));
    let item = listed_at(&readonly_mod, "Test.One");
    readonly.set_mods(vec![item]);
    readonly.set_active_order(vec![readonly_mod.clone()]);
    let readonly_app = router(readonly);
    let (status, body) = call(
        readonly_app.clone(),
        get_with_token("/api/textures/estimate"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "只读估算应可用：{body}");
    assert_eq!(body["items"][0]["texture_count"], 1);
    let (status, body) = call(
        readonly_app.clone(),
        get_with_token("/api/textures/manifests"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "只读清单应可用：{body}");
    write_manifest_fixture(
        &readonly_root,
        "m-1-task-000001",
        serde_json::json!({
            "schema_version": 1,
            "id": "m-1-task-000001",
            "created_at": 1,
            "source": "texture_convert",
            "backend": "rust",
            "format": "auto",
            "max_edge": null,
            "entries": []
        }),
    );
    let (status, body) = call(
        readonly_app.clone(),
        get_with_token("/api/textures/manifests/m-1-task-000001"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "只读详情应可用：{body}");
    let (status, body) = call(
        readonly_app,
        post_json_with_token(
            "/api/textures/rollback",
            &serde_json::json!({"id": "m-1-task-000001"}).to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "只读回滚应 409：{body}");

    std::fs::remove_dir_all(&readonly_root).ok();
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn texture_max_edge_and_manifest_endpoints_validate_and_gate() {
    let root = unique_root("texture-adr41-validate");
    let mod_dir = root.join("mods").join("One");
    let textures = mod_dir.join("Textures");
    write_png_bytes(&textures.join("a.png"), PNG_OPAQUE_RED);
    write_todds_settings(&root, serde_json::json!({}));
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_todds_host_autodetect(false);
    let item = listed_at(&mod_dir, "Test.One");
    let id = item.path_hash.clone();
    state.set_mods(vec![item]);
    let app = router(state.clone());

    for (options, expected) in [
        (
            serde_json::json!({"backend": "rust", "max_edge": 4096}),
            "max_edge",
        ),
        (
            serde_json::json!({"backend": "rust", "max_edge": "1024"}),
            "max_edge",
        ),
        (
            serde_json::json!({"backend": "todds", "max_edge": 1024}),
            "TODDS 后端不支持最大边长缩放",
        ),
        (
            serde_json::json!({"max_edge": 512}),
            "TODDS 后端不支持最大边长缩放",
        ),
    ] {
        let body = serde_json::json!({"ids": [id], "options": options}).to_string();
        let (status, response) = call(
            app.clone(),
            post_json_with_token("/api/textures/convert", &body),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{response}");
        assert_eq!(response["code"], "invalid_request");
        assert!(
            response["message"]
                .as_str()
                .unwrap_or_default()
                .contains(expected),
            "实际：{response}"
        );
    }

    // 合法 max_edge=null：不缩放，清单记录 null。
    let body = serde_json::json!({
        "ids": [id],
        "options": {"backend": "rust", "overwrite": "overwrite", "max_edge": null}
    })
    .to_string();
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let task = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded", "实际：{task}");

    let (status, body) = call(
        app.clone(),
        get_with_token("/api/textures/manifests/Bad_ID"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{body}");
    let (status, body) = call(
        app.clone(),
        get_with_token("/api/textures/manifests/m-1-task-000001"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "实际：{body}");

    for raw in [
        "{}",
        r#"{"id":"m-1-task-000001","extra":1}"#,
        r#"{"id":"Bad_ID"}"#,
    ] {
        let (status, body) = call(
            app.clone(),
            post_json_with_token("/api/textures/rollback", raw),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{body}");
    }
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/textures/rollback", r#"{"id":"m-1-task-000001"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "实际：{body}");

    // 互斥：已有 todds / texture_rollback 任务时转换与回滚返回 409。
    write_manifest_fixture(
        &root,
        "m-1-task-000001",
        serde_json::json!({
            "schema_version": 1,
            "id": "m-1-task-000001",
            "created_at": 1,
            "source": "texture_convert",
            "backend": "rust",
            "format": "auto",
            "max_edge": null,
            "entries": []
        }),
    );
    let held = state
        .try_create_exclusive_task("todds", &["todds"])
        .expect("创建占位任务");
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/textures/rollback", r#"{"id":"m-1-task-000001"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{body}");
    state.cancel_task(&held.id);
    let held = state
        .try_create_exclusive_task("texture_rollback", &[])
        .expect("创建回滚占位任务");
    let body = serde_json::json!({
        "ids": [id],
        "options": {"backend": "rust"}
    })
    .to_string();
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/textures/convert", &body),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "实际：{body}");
    state.cancel_task(&held.id);

    // 空清单回滚：成功标记 rolled_back_at，再次回滚 409。
    let (status, response) = call(
        app.clone(),
        post_json_with_token("/api/textures/rollback", r#"{"id":"m-1-task-000001"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{response}");
    let rollback = wait_for_task(app.clone(), response["task_id"].as_str().expect("task_id")).await;
    assert_eq!(rollback["status"], "succeeded", "实际：{rollback}");
    assert_eq!(rollback["detail"]["removed"], 0);
    let (status, body) = call(
        app,
        post_json_with_token("/api/textures/rollback", r#"{"id":"m-1-task-000001"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "已回滚清单应 409：{body}");

    std::fs::remove_dir_all(&root).ok();
}

// ============================================================================
// ADR 0042：二分排查（F8）与加载耗时历史（F9）
// ============================================================================

fn bisect_fixture(tag: &str, candidates: &[&str]) -> (AppState, PathBuf, PathBuf) {
    let root = unique_root(tag);
    let config_dir = root.join("config");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    let mods_config = config_dir.join("ModsConfig.xml");
    std::fs::write(
        &mods_config,
        include_str!("../../core/tests/fixtures/mods_config/ModsConfig.xml"),
    )
    .expect("写 ModsConfig.xml");
    let mut mods = vec![listed(
        "C:/mods/Official.Core",
        "Ludeon.RimWorld",
        "Core",
        true,
    )];
    let mut active = vec![PathBuf::from("C:/mods/Official.Core")];
    for name in candidates {
        let path = format!("C:/mods/{name}");
        mods.push(listed(&path, &format!("Author.{name}"), name, true));
        active.push(PathBuf::from(path));
    }
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(mods);
    state.set_active_order(active);
    state.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: config_dir,
        mods_config: mods_config.clone(),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    (state, root, mods_config)
}

#[tokio::test]
async fn bisect_lifecycle_splits_guards_restores_and_removes_session_file() {
    let (state, root, mods_config) = bisect_fixture(
        "bisect-lifecycle",
        &[
            "Alice.Mod",
            "Bob.Mod",
            "Carol.Mod",
            "Dave.Mod",
            "Eve.Mod",
            "Frank.Mod",
        ],
    );
    let original_active = state.active_order();
    let app = router(state.clone());
    let session_file = root.join("sessions").join("bisect.json");

    let (status, body) = call(app.clone(), get_with_token("/api/bisect")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["active"], false);
    assert!(body["session"].is_null());

    let (status, body) = call(app.clone(), post_json_with_token("/api/bisect/start", "{}")).await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["round_number"], 1);
    assert_eq!(body["total_candidates"], 6);
    assert_eq!(body["remaining_count"], 6);
    assert_eq!(body["disabled"].as_array().expect("disabled").len(), 3);
    assert_eq!(body["remaining"].as_array().expect("remaining").len(), 6);
    assert_eq!(
        body["test_active"].as_array().expect("test_active").len(),
        4
    );
    assert!(
        body["disabled"]
            .as_array()
            .expect("disabled")
            .iter()
            .all(|item| item["name"] != "Core")
    );
    assert!(
        body["test_active"]
            .as_array()
            .expect("test_active")
            .iter()
            .any(|item| item["name"] == "Core")
    );
    assert_eq!(state.active_order().len(), 4, "内存激活列表应切到测试列表");
    assert!(session_file.is_file());
    let raw_session = std::fs::read_to_string(&session_file).expect("读会话文件");
    assert!(!raw_session.contains("C:/mods"));
    assert!(!raw_session.contains(&root.to_string_lossy().to_string()));
    let session_json: Value = serde_json::from_str(&raw_session).expect("会话 JSON");
    assert_eq!(session_json["schema_version"], 1);
    assert!(session_json.get("path").is_none());

    // 会话期间禁止修改 active / 排序 / 导入；显式保存允许。
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/mods/active", r#"{"active":[]}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "bisect_active");
    let (status, body) = call(app.clone(), post_with_token("/api/sort")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "bisect_active");
    let (status, body) = call(
        app.clone(),
        post_json_with_token(
            "/api/mods/import",
            r#"{"format":"modsconfig","content":"<ModsConfigData/>","mode":"replace"}"#,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "bisect_active");

    let (status, body) = call(app.clone(), post_with_token("/api/sort/apply")).await;
    assert_eq!(status, StatusCode::ACCEPTED, "实际：{body}");
    let task = wait_for_task(app.clone(), body["task_id"].as_str().expect("task_id")).await;
    assert_eq!(task["status"], "succeeded");
    let written = std::fs::read_to_string(&mods_config).expect("读 ModsConfig");
    for item in body["test_active"].as_array().into_iter().flatten() {
        let id = item["package_id"]
            .as_str()
            .expect("package_id")
            .to_ascii_lowercase();
        assert!(
            written.contains(&id),
            "保存文件缺少测试列表模组 {id}:\n{written}"
        );
    }

    // 非法 answer 400。
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/bisect/answer", r#"{"answer":"maybe"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "实际：{body}");

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/bisect/answer", r#"{"answer":"persists"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["active"], true);
    assert_eq!(body["session"]["round_number"], 2);
    assert_eq!(body["session"]["remaining_count"], 3);

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/bisect/answer", r#"{"answer":"persists"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["active"], false);
    assert_eq!(body["result"]["kind"], "pair");
    assert_eq!(body["result"]["mods"].as_array().expect("mods").len(), 2);
    assert_eq!(
        state.active_order(),
        original_active,
        "结束后应恢复精确原序"
    );
    assert!(!session_file.exists(), "结束后应删除会话文件");
    let (status, body) = call(app.clone(), get_with_token("/api/bisect")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["active"], false);

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/bisect/cancel", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["restored"], false);

    // 再次开始后取消：恢复原序并删文件。
    let (status, _) = call(app.clone(), post_json_with_token("/api/bisect/start", "{}")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(session_file.is_file());
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/bisect/cancel", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["active"], false);
    assert_eq!(body["restored"], true);
    assert_eq!(state.active_order(), original_active);
    assert!(!session_file.exists());

    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn bisect_single_candidate_and_single_result() {
    let (one_state, one_root, _) = bisect_fixture("bisect-one", &["Solo.Mod"]);
    let one_active = one_state.active_order();
    let one_app = router(one_state.clone());
    let (status, body) = call(
        one_app.clone(),
        post_json_with_token("/api/bisect/start", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["result"]["kind"], "single");
    assert_eq!(body["result"]["mods"].as_array().expect("mods").len(), 1);
    assert_eq!(body["disabled"].as_array().expect("disabled").len(), 0);
    assert_eq!(one_state.active_order(), one_active, "单候选不应改激活列表");
    assert!(!one_root.join("sessions").join("bisect.json").exists());
    let (_, get_body) = call(one_app, get_with_token("/api/bisect")).await;
    assert_eq!(get_body["active"], false);
    std::fs::remove_dir_all(&one_root).ok();

    let (state, root, _) = bisect_fixture("bisect-three", &["A.Mod", "B.Mod", "C.Mod"]);
    let original = state.active_order();
    let app = router(state.clone());
    let (status, body) = call(app.clone(), post_json_with_token("/api/bisect/start", "{}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["disabled"].as_array().expect("disabled").len(), 1);
    assert!(body["result"].is_null());
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/bisect/answer", r#"{"answer":"gone"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["active"], false);
    assert_eq!(body["result"]["kind"], "single");
    assert_eq!(state.active_order(), original);
    assert!(!root.join("sessions").join("bisect.json").exists());
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn bisect_recovery_on_startup_restores_existing_and_keeps_corrupt_file() {
    let (state, root, _) = bisect_fixture(
        "bisect-recover",
        &["A.Mod", "B.Mod", "C.Mod", "D.Mod", "E.Mod"],
    );
    let original_active_paths = state.active_order();
    let app = router(state.clone());
    let (status, body) = call(app, post_json_with_token("/api/bisect/start", "{}")).await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    let session_file = root.join("sessions").join("bisect.json");
    assert!(session_file.is_file());
    let session: Value =
        serde_json::from_str(&std::fs::read_to_string(&session_file).expect("会话")).expect("JSON");
    let original_hashes: Vec<String> = session["original_active"]
        .as_array()
        .expect("original_active")
        .iter()
        .map(|value| value.as_str().expect("hash").to_string())
        .collect();
    // 模拟重启：重建状态时少扫描到一个模组，缺失项应跳过。
    let removed_hash = original_hashes.last().cloned().expect("hash");
    let mut mods = state.mods();
    mods.retain(|item| item.path_hash != removed_hash);
    let restarted = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    restarted.set_mods(mods);
    restarted.set_instance(InstanceRuntime {
        name: "Default".to_string(),
        config_folder: root.join("config"),
        mods_config: root.join("config").join("ModsConfig.xml"),
        local_folder: None,
        workshop_folder: None,
        game_folder: None,
    });
    riman_server::recover_bisect_on_startup(&restarted);
    let expected: Vec<PathBuf> = original_active_paths
        .into_iter()
        .filter(|path| !path.to_string_lossy().contains("E.Mod"))
        .collect();
    assert_eq!(restarted.active_order(), expected);
    assert!(!session_file.exists(), "恢复后应删除会话文件");
    let (_, body) = call(router(restarted.clone()), get_with_token("/api/bisect")).await;
    assert_eq!(body["active"], false);

    // 损坏文件：视为无会话并保持原样。
    std::fs::write(&session_file, b"{not-json").expect("写坏文件");
    let corrupt_state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    corrupt_state.set_mods(restarted.mods());
    riman_server::recover_bisect_on_startup(&corrupt_state);
    assert_eq!(std::fs::read(&session_file).expect("仍在"), b"{not-json");
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn bisect_readonly_allows_get_and_rejects_mutations() {
    let root = unique_root("bisect-readonly");
    std::fs::write(
        root.join("settings.json"),
        r#"{"schema_version": 99, "unknown": true}"#,
    )
    .expect("预置未来版本");
    let app = router(AppState::with_token(
        Paths::from_root(root.clone()),
        Token::new(TOKEN),
    ));
    let (status, body) = call(app.clone(), get_with_token("/api/bisect")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["active"], false);
    for path in ["/api/bisect/start", "/api/bisect/cancel"] {
        let (status, _) = call(app.clone(), post_json_with_token(path, "{}")).await;
        assert_eq!(status, StatusCode::CONFLICT, "{path}");
    }
    let (status, _) = call(
        app,
        post_json_with_token("/api/bisect/answer", r#"{"answer":"gone"}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn bisect_concurrent_answer_and_cancel_do_not_half_write() {
    let (state, root, _) =
        bisect_fixture("bisect-concurrent", &["A.Mod", "B.Mod", "C.Mod", "D.Mod"]);
    let original = state.active_order();
    let app = router(state.clone());
    let (status, _) = call(app.clone(), post_json_with_token("/api/bisect/start", "{}")).await;
    assert_eq!(status, StatusCode::OK);
    let answer_req = post_json_with_token("/api/bisect/answer", r#"{"answer":"gone"}"#);
    let cancel_req = post_json_with_token("/api/bisect/cancel", "{}");
    let (first, second) =
        tokio::join!(call(app.clone(), answer_req), call(app.clone(), cancel_req));
    assert!(matches!(first.0, StatusCode::OK | StatusCode::CONFLICT));
    assert!(matches!(second.0, StatusCode::OK | StatusCode::CONFLICT));
    let session_file = root.join("sessions").join("bisect.json");
    let (_, view) = call(app, get_with_token("/api/bisect")).await;
    if view["active"] == true {
        assert!(session_file.is_file());
        let raw = std::fs::read_to_string(&session_file).expect("会话文件可读");
        let parsed: Value = serde_json::from_str(&raw).expect("会话文件无半写");
        assert_eq!(parsed["schema_version"], 1);
        assert_ne!(state.active_order(), original);
    } else {
        assert!(!session_file.exists());
        assert_eq!(state.active_order(), original);
    }
    std::fs::remove_dir_all(&root).ok();
}

fn write_log(root: &std::path::Path, body: &str) -> PathBuf {
    let path = root.join("Player.log");
    std::fs::write(&path, body).expect("写日志");
    path
}

#[tokio::test]
async fn load_history_sync_dedupes_and_estimates_single_addition() {
    let root = unique_root("load-history-sync");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![
        listed("C:/mods/A", "Author.A", "Mod A", true),
        listed("C:/mods/B", "Author.B", "Mod B", true),
        listed("C:/mods/New", "Author.New", "New Mod", true),
        listed("C:/mods/Official", "Ludeon.RimWorld", "Core", true),
    ]);
    state.set_active_order(vec![
        PathBuf::from("C:/mods/Official"),
        PathBuf::from("C:/mods/A"),
        PathBuf::from("C:/mods/B"),
    ]);
    let log = write_log(
        &root,
        "[2026-12-18 10:00:00.000] Initialize engine version: 2022.3\n\
         [2026-12-18 10:00:10.000] Main menu loaded\n",
    );
    state.set_player_log(Some(log.clone()));
    let app = router(state.clone());
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/load-history/sync", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["recorded"], true);
    assert_eq!(body["entry"]["duration_ms"], 10_000);
    assert_eq!(body["entry"]["mod_count"], 3);
    let text = body.to_string();
    assert!(!text.contains(&root.to_string_lossy().to_string()));
    assert!(!text.contains("Author.A"), "sync 响应不应包含模组名称");

    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/load-history/sync", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["recorded"], false);
    assert_eq!(body["reason"], "duplicate");

    state.set_active_order(vec![
        PathBuf::from("C:/mods/Official"),
        PathBuf::from("C:/mods/A"),
        PathBuf::from("C:/mods/B"),
        PathBuf::from("C:/mods/New"),
    ]);
    let log2 = write_log(
        &root,
        "[2026-12-18 11:00:00.000] Initialize engine version: 2022.3\n\
         [2026-12-18 11:00:13.500] Main menu loaded\n",
    );
    state.set_player_log(Some(log2));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/load-history/sync", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["recorded"], true);
    assert_eq!(body["entry"]["duration_ms"], 13_500);

    let (status, body) = call(app.clone(), get_with_token("/api/load-history?limit=50")).await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["available"], true);
    assert_eq!(body["total"], 2);
    let entries = body["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1]["added_count"], 1);
    assert_eq!(entries[1]["removed_count"], 0);
    assert_eq!(entries[1]["added"][0]["package_id"], "Author.New");
    assert_eq!(entries[1]["added"][0]["name"], "New Mod");
    let estimates = body["mod_estimates"].as_array().expect("mod_estimates");
    assert_eq!(estimates.len(), 1);
    assert_eq!(estimates[0]["package_id"], "Author.New");
    assert_eq!(estimates[0]["name"], "New Mod");
    assert_eq!(estimates[0]["installed"], true);
    assert_eq!(estimates[0]["sample_count"], 1);
    assert_eq!(estimates[0]["median_delta_ms"], 3500);
    assert!(
        !body
            .to_string()
            .contains(&root.to_string_lossy().to_string())
    );

    // limit clamp 1..200
    let (status, body) = call(app.clone(), get_with_token("/api/load-history?limit=0")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["entries"].as_array().expect("entries").len(), 1);
    let (status, body) = call(app.clone(), get_with_token("/api/load-history?limit=999")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["entries"].as_array().expect("entries").len(), 2);

    // 库中只存 package_id，不含路径 / 名称。
    let store = AuxStore::open_read_only(root.join("dbs").join("aux.db")).expect("只读库");
    let rows = store.load_time_history(10).expect("记录");
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[1].mod_ids,
        vec!["Ludeon.RimWorld", "Author.A", "Author.B", "Author.New"]
    );
    assert!(
        rows[1]
            .mod_ids
            .iter()
            .all(|id| !id.contains('/') && !id.contains('\\'))
    );
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test]
async fn load_history_skips_bad_logs_and_readonly_get_works() {
    let root = unique_root("load-history-bad");
    let state = AppState::with_token(Paths::from_root(root.clone()), Token::new(TOKEN));
    state.set_mods(vec![listed("C:/mods/A", "Author.A", "Mod A", true)]);
    state.set_active_order(vec![PathBuf::from("C:/mods/A")]);
    let app = router(state.clone());

    let missing_log = root.join("does-not-exist.log");
    state.set_player_log(Some(missing_log));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/load-history/sync", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["recorded"], false);
    assert_eq!(body["reason"], "log_unavailable");

    let log = write_log(
        &root,
        "12:00:00 Initialize engine version: 2022.3\n12:00:01 nothing\n",
    );
    state.set_player_log(Some(log));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/load-history/sync", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["reason"], "missing_end");
    let log = write_log(
        &root,
        "Initialize engine version: 2022.3\n12:00:01 Main menu loaded\n",
    );
    state.set_player_log(Some(log));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/load-history/sync", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["reason"], "missing_timestamp");
    let log = write_log(
        &root,
        "12:00:00 Initialize engine version: 2022.3\n12:40:00 Main menu loaded\n",
    );
    state.set_player_log(Some(log));
    let (status, body) = call(
        app.clone(),
        post_json_with_token("/api/load-history/sync", "{}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["reason"], "too_long");
    let (_, body) = call(app.clone(), get_with_token("/api/load-history")).await;
    assert_eq!(body["total"], 0);
    assert_eq!(body["entries"].as_array().expect("entries").len(), 0);

    // 只读设置：GET 200，sync 409；旧 aux 数据保持完好。
    let ro_root = unique_root("load-history-readonly");
    std::fs::write(
        ro_root.join("settings.json"),
        r#"{"schema_version": 99, "unknown": true}"#,
    )
    .expect("预置未来版本");
    let db_path = ro_root.join("dbs").join("aux.db");
    {
        let store = AuxStore::open(&db_path).expect("建库");
        store
            .set_notes("/mods/legacy", "保留的旧备注")
            .expect("旧数据");
        store
            .insert_load_time(&riman_core::load_time::LoadTimeInsert {
                launch_id: "b".repeat(64),
                captured_at: 1_700_000_000,
                duration_ms: 9_000,
                mod_count: 1,
                mod_ids: vec!["Author.A".to_string()],
            })
            .expect("预置记录");
    }
    let ro_state = AppState::with_token(Paths::from_root(ro_root.clone()), Token::new(TOKEN));
    ro_state.set_player_log(Some(ro_root.join("Player.log")));
    let ro_app = router(ro_state);
    let (status, body) = call(ro_app.clone(), get_with_token("/api/load-history")).await;
    assert_eq!(status, StatusCode::OK, "实际：{body}");
    assert_eq!(body["available"], true);
    assert_eq!(body["total"], 1);
    let (status, _) = call(ro_app, post_json_with_token("/api/load-history/sync", "{}")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let store = AuxStore::open_read_only(&db_path).expect("只读旧库");
    let legacy = store.get("/mods/legacy").expect("旧数据").expect("旧行");
    assert_eq!(legacy.user_notes, "保留的旧备注");
    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&ro_root).ok();
}
