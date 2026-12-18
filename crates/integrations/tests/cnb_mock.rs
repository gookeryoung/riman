//! CNB 发布页适配测试（ADR 0034）：全部走本地 mock server（H14：测试不联网）。
//!
//! 覆盖：latest 307 → 发布详情页解析、404 / 非详情页降级、预发布与版本比较、
//! 下载 302 跟随后 sha256 校验、5xx 退避重试、请求不带凭据。

use std::time::Duration;

use riman_integrations::cnb::{CnbConfig, CnbError, CnbReleaseClient};
use riman_integrations::github::ReleaseAsset;
use riman_integrations::update::{UpdateError, check_for_app_update, download_and_prepare};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client(server: &MockServer) -> CnbReleaseClient {
    let config = CnbConfig::new()
        .with_base_url_str(&format!("{}/", server.uri()))
        .expect("测试地址应合法");
    let config = CnbConfig {
        min_request_interval: Duration::ZERO,
        retry_base_delay: Duration::from_millis(1),
        ..config
    };
    CnbReleaseClient::new(config).expect("应可建客户端")
}

fn page_html(tag: &str, title: &str, prerelease: bool, assets: Value) -> String {
    let next = json!({
        "props": { "pageProps": {
            "tagName": tag,
            "releasesDetailData": { "release": {
                "tagRef": format!("refs/tags/{tag}"),
                "title": title,
                "body": "release notes",
                "publishedAt": "2026-12-17T00:00:00Z",
                "isPrerelease": prerelease,
                "isDraft": false,
                "isLatest": true,
                "assets": assets
            }}
        }}
    });
    format!(
        "<!doctype html><html><body><script id=\"__NEXT_DATA__\" type=\"application/json\">{next}</script></body></html>"
    )
}

async fn mount_latest(server: &MockServer, tag: &str, html: String) {
    Mock::given(method("GET"))
        .and(path("/gkzhou/riman/-/releases/latest"))
        .respond_with(
            ResponseTemplate::new(307)
                .insert_header("location", format!("/gkzhou/riman/-/releases/tag/{tag}")),
        )
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/gkzhou/riman/-/releases/tag/{tag}")))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/html")
                .set_body_string(html),
        )
        .mount(server)
        .await;
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[tokio::test]
async fn latest_release_follows_redirect_and_parses_assets() {
    let server = MockServer::start().await;
    let html = page_html(
        "v0.2.0",
        "riman 0.2.0",
        false,
        json!([
            {
                "name": "riman-0.2.0-windows-x64-setup.exe",
                "path": "/gkzhou/riman/-/releases/download/v0.2.0/riman-0.2.0-windows-x64-setup.exe",
                "sizeInByte": 1234,
                "hashAlgo": "sha256",
                "hashValue": "AABBCC"
            },
            {
                "name": "riman-0.2.0-linux-x64.AppImage",
                "path": "/gkzhou/riman/-/releases/download/v0.2.0/riman-0.2.0-linux-x64.AppImage",
                "sizeInByte": 4321,
                "hashAlgo": "sha256",
                "hashValue": "ddeeff"
            }
        ]),
    );
    mount_latest(&server, "v0.2.0", html).await;

    let release = client(&server)
        .latest_release("gkzhou", "riman")
        .await
        .expect("查询应成功")
        .expect("应有发布");
    assert_eq!(release.tag_name, "v0.2.0");
    assert_eq!(release.name.as_deref(), Some("riman 0.2.0"));
    assert_eq!(release.body.as_deref(), Some("release notes"));
    assert!(!release.prerelease);
    assert!(!release.draft);
    assert_eq!(release.assets.len(), 2);
    assert_eq!(
        release.assets[0].browser_download_url,
        format!(
            "{}/gkzhou/riman/-/releases/download/v0.2.0/riman-0.2.0-windows-x64-setup.exe",
            server.uri()
        )
    );
    assert_eq!(release.assets[0].size, Some(1234));
    assert_eq!(release.assets[0].digest.as_deref(), Some("sha256:aabbcc"));

    let requests = server.received_requests().await.expect("应能读取请求记录");
    assert!(
        requests
            .iter()
            .all(|request| request.headers.get("authorization").is_none())
    );
}

#[tokio::test]
async fn latest_release_missing_returns_none() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/gkzhou/riman/-/releases/latest"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let release = client(&server)
        .latest_release("gkzhou", "riman")
        .await
        .expect("404 应降级为无发布");
    assert!(release.is_none());
}

#[tokio::test]
async fn latest_release_without_release_page_returns_none() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/gkzhou/riman/-/releases/latest"))
        .respond_with(
            ResponseTemplate::new(307).insert_header("location", "/gkzhou/riman/-/releases"),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/gkzhou/riman/-/releases"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/html")
                .set_body_string("<html><body>releases list</body></html>"),
        )
        .mount(&server)
        .await;

    let release = client(&server)
        .latest_release("gkzhou", "riman")
        .await
        .expect("非详情页应降级为无发布");
    assert!(release.is_none());
}

#[tokio::test]
async fn latest_release_decode_error_is_reported() {
    let server = MockServer::start().await;
    mount_latest(
        &server,
        "v0.2.0",
        "<html><body>changed template</body></html>".to_string(),
    )
    .await;

    let err = client(&server)
        .latest_release("gkzhou", "riman")
        .await
        .expect_err("详情页缺 __NEXT_DATA__ 应报错");
    assert!(matches!(err, CnbError::Decode { .. }));
    assert_eq!(err.code(), "cnb.decode");
}

#[tokio::test]
async fn check_only_reports_newer_stable_tags() {
    let server = MockServer::start().await;
    let html = page_html("v0.2.0", "riman 0.2.0", false, json!([]));
    mount_latest(&server, "v0.2.0", html).await;
    let cnb = client(&server);

    let newer = check_for_app_update(&cnb, "gkzhou", "riman", "0.1.0")
        .await
        .expect("检查应成功")
        .expect("应发现新版本");
    assert_eq!(newer.tag_name, "v0.2.0");
    let none = check_for_app_update(&cnb, "gkzhou", "riman", "0.2.0")
        .await
        .expect("检查应成功");
    assert!(none.is_none());

    let prerelease_server = MockServer::start().await;
    let html = page_html("v0.3.0-beta.1", "riman 0.3.0 beta", true, json!([]));
    mount_latest(&prerelease_server, "v0.3.0-beta.1", html).await;
    let prerelease_client = client(&prerelease_server);
    let none = check_for_app_update(&prerelease_client, "gkzhou", "riman", "0.2.0")
        .await
        .expect("检查应成功");
    assert!(none.is_none(), "预发布版本不应提示更新");
}

#[tokio::test]
async fn latest_release_retries_server_error_then_succeeds() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/gkzhou/riman/-/releases/latest"))
        .respond_with(ResponseTemplate::new(500))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    let html = page_html("v0.2.0", "riman 0.2.0", false, json!([]));
    mount_latest(&server, "v0.2.0", html).await;

    let release = client(&server)
        .latest_release("gkzhou", "riman")
        .await
        .expect("5xx 后应退避重试成功")
        .expect("应有发布");
    assert_eq!(release.tag_name, "v0.2.0");
    let requests = server.received_requests().await.expect("请求记录");
    assert!(
        requests.len() >= 3,
        "应有 1 次 500 + 1 次 latest + 1 次详情页"
    );
}

#[tokio::test]
async fn download_follows_redirect_and_verifies_sha256() {
    let server = MockServer::start().await;
    let payload = b"hello cnb update".to_vec();
    let digest = sha256_hex(&payload);
    Mock::given(method("GET"))
        .and(path(
            "/gkzhou/riman/-/releases/download/v0.2.0/riman-windows-x64.exe",
        ))
        .respond_with(ResponseTemplate::new(307).insert_header("location", "/assets/riman.exe"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/assets/riman.exe"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.clone()))
        .mount(&server)
        .await;

    let cnb = client(&server);
    let directory = tempfile::tempdir().expect("tempdir");
    let asset = ReleaseAsset {
        name: "riman-windows-x64.exe".to_string(),
        browser_download_url: format!(
            "{}/gkzhou/riman/-/releases/download/v0.2.0/riman-windows-x64.exe",
            server.uri()
        ),
        size: Some(payload.len() as u64),
        digest: Some(format!("sha256:{digest}")),
    };

    let prepared = download_and_prepare(&cnb, &asset, directory.path(), None, None)
        .await
        .expect("下载校验应成功");
    assert_eq!(prepared.sha256, digest);
    assert_eq!(std::fs::read(&prepared.path).expect("读文件"), payload);

    let bad = ReleaseAsset {
        digest: Some(format!("sha256:{}", "0".repeat(64))),
        ..asset.clone()
    };
    let err = download_and_prepare(&cnb, &bad, directory.path(), None, None)
        .await
        .expect_err("摘要不符应失败");
    assert!(matches!(err, UpdateError::ChecksumMismatch { .. }));
    assert!(
        !directory.path().join(&asset.name).exists(),
        "失败应清理坏文件"
    );

    let missing = ReleaseAsset {
        digest: None,
        ..asset
    };
    let err = download_and_prepare(&cnb, &missing, directory.path(), None, None)
        .await
        .expect_err("缺摘要应拒绝");
    assert!(matches!(err, UpdateError::MissingDigest));
    assert_eq!(err.code(), "update.missing_digest");
}
