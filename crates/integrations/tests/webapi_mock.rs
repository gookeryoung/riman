//! WebAPI 契约测试：用 wiremock 模拟 Steam，覆盖 200 / 429 / 500 / 超时 / 取消。
//!
//! 这些测试只连本机回环端口，不访问真实 Steam（H14）。

use std::time::Duration;

use rimsort_integrations::http::HttpClientConfig;
use rimsort_integrations::http::limit::{RateLimit, RetryPolicy};
use rimsort_integrations::steam::ApiKey;
use rimsort_integrations::steam::client::{SteamClient, SteamClientConfig};
use rimsort_integrations::steam::collection::expand_collection;
use rimsort_integrations::steam::webapi::{SteamWebApi, WebApiConfig};
use rimsort_integrations::{CancelToken, Error};
use serde_json::json;
use wiremock::matchers::{body_string_contains, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "0123456789abcdef0123456789abcdef";
const QUERY_PATH: &str = "/IPublishedFileService/QueryFiles/v1/";
const DETAILS_PATH: &str = "/IPublishedFileService/GetDetails/v1/";
const COLLECTION_PATH: &str = "/ISteamRemoteStorage/GetCollectionDetails/v1/";

fn http_config(timeout: Duration) -> HttpClientConfig {
    HttpClientConfig {
        rate_limit: RateLimit::new(1_000.0, 1_000.0),
        retry: RetryPolicy {
            max_attempts: 3,
            base_delay: Duration::from_millis(1),
            max_delay: Duration::from_millis(5),
        },
        request_timeout: timeout,
        task_deadline: Duration::from_secs(10),
        proxy: None,
    }
}

fn api(server: &MockServer) -> SteamWebApi {
    let key = ApiKey::parse(KEY).expect("key 合法");
    let config = WebApiConfig::new(key)
        .with_base_url(server.uri())
        .with_http(http_config(Duration::from_millis(200)));
    SteamWebApi::new(config, CancelToken::new()).expect("客户端可构造")
}

fn detail(pfid: &str, title: &str) -> serde_json::Value {
    json!({
        "publishedfileid": pfid,
        "result": 1,
        "title": title,
        "tags": [{"tag": "Framework"}],
        "children": [],
        "time_updated": 1_700_000_000,
        "file_size": 1024,
        "creator": "76561198000000000"
    })
}

#[tokio::test]
async fn query_files_paginates_and_dedupes() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(QUERY_PATH))
        .and(query_param("page", "1"))
        .and(query_param("cursor", "*"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "response": {
                "total": 3,
                "next_cursor": "c2",
                "publishedfiledetails": [
                    {"publishedfileid": "1"},
                    {"publishedfileid": "2"}
                ]
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(QUERY_PATH))
        .and(query_param("cursor", "c2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "response": {
                "total": 3,
                "next_cursor": "",
                "publishedfiledetails": [
                    {"publishedfileid": "2"},
                    {"publishedfileid": "3"}
                ]
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let ids = api(&server).query_all_pfids(|_| {}).await.expect("应成功");
    assert_eq!(ids, vec!["1", "2", "3"]);
}

#[tokio::test]
async fn get_details_splits_into_chunks_of_200() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(DETAILS_PATH))
        .and(query_param("key", KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "response": {"publishedfiledetails": []}
        })))
        .expect(3)
        .mount(&server)
        .await;

    let ids: Vec<String> = (0..450).map(|value| value.to_string()).collect();
    let details = api(&server).get_details(&ids).await.expect("应成功");
    assert!(details.is_empty());
}

#[tokio::test]
async fn retries_429_then_succeeds() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(DETAILS_PATH))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("Retry-After", "0")
                .set_body_string("slow down"),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(DETAILS_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "response": {"publishedfiledetails": [detail("1", "ok")]}
        })))
        .mount(&server)
        .await;

    let details = api(&server)
        .get_details(&["1".to_string()])
        .await
        .expect("429 后应重试成功");
    assert_eq!(details.len(), 1);
    assert_eq!(details[0].title, "ok");
}

#[tokio::test]
async fn server_errors_exhaust_retries_and_redact_key() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(DETAILS_PATH))
        .respond_with(
            ResponseTemplate::new(500)
                .set_body_string(format!("upstream exploded while using key {KEY}")),
        )
        .expect(3)
        .mount(&server)
        .await;

    let error = api(&server)
        .get_details(&["1".to_string()])
        .await
        .expect_err("应失败");
    assert!(matches!(error, Error::Upstream { status: 500, .. }));
    let text = format!("{error}");
    assert!(!text.contains(KEY), "错误里不能出现 key：{text}");
    assert!(text.contains("***"), "应替换为掩码：{text}");
}

#[tokio::test]
async fn unauthorized_is_not_retried() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(DETAILS_PATH))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;

    let error = api(&server)
        .get_details(&["1".to_string()])
        .await
        .expect_err("应失败");
    assert!(matches!(error, Error::Unauthorized { status: 401 }));
}

#[tokio::test]
async fn timeouts_are_retried() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(DETAILS_PATH))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(500)))
        .expect(3)
        .mount(&server)
        .await;

    let key = ApiKey::parse(KEY).expect("key 合法");
    let config = WebApiConfig::new(key)
        .with_base_url(server.uri())
        .with_http(http_config(Duration::from_millis(50)));
    let client = SteamWebApi::new(config, CancelToken::new()).expect("客户端可构造");

    let error = client
        .get_details(&["1".to_string()])
        .await
        .expect_err("应超时");
    assert!(matches!(error, Error::Network { .. }), "实际：{error:?}");
}

#[tokio::test]
async fn cancel_interrupts_in_flight_request() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(DETAILS_PATH))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(5)))
        .mount(&server)
        .await;

    let cancel = CancelToken::new();
    let key = ApiKey::parse(KEY).expect("key 合法");
    let config = WebApiConfig::new(key).with_base_url(server.uri());
    let client = SteamWebApi::new(config, cancel.clone()).expect("客户端可构造");

    let canceller = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        canceller.cancel();
    });

    let error = client
        .get_details(&["1".to_string()])
        .await
        .expect_err("应被取消");
    assert!(matches!(error, Error::Cancelled));
}

#[tokio::test]
async fn cache_hit_avoids_second_request() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(DETAILS_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "response": {"publishedfiledetails": [detail("1", "cached")]}
        })))
        .expect(1)
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().expect("临时目录");
    let config = SteamClientConfig {
        api_key: KEY.to_string(),
        base_url: Some(server.uri()),
        cache_dir: Some(dir.path().to_path_buf()),
        ..SteamClientConfig::default()
    };
    let client = SteamClient::new(config, CancelToken::new()).expect("客户端可构造");

    let first = client
        .fetch_details(&["1".to_string()])
        .await
        .expect("第一次应成功");
    assert_eq!(first.cached, 0);
    assert_eq!(first.details[0].title, "cached");

    let second = client
        .fetch_details(&["1".to_string()])
        .await
        .expect("第二次应命中缓存");
    assert_eq!(second.cached, 1);
    assert_eq!(second.stale, 0);
    assert_eq!(second.details[0].title, "cached");
}

#[tokio::test]
async fn network_failure_falls_back_to_stale_cache() {
    let first_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(DETAILS_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "response": {"publishedfiledetails": [detail("1", "v1")]}
        })))
        .mount(&first_server)
        .await;

    let dir = tempfile::tempdir().expect("临时目录");
    let config = SteamClientConfig {
        api_key: KEY.to_string(),
        base_url: Some(first_server.uri()),
        cache_dir: Some(dir.path().to_path_buf()),
        cache_ttl: Some(Duration::from_secs(0)),
        ..SteamClientConfig::default()
    };
    let client = SteamClient::new(config.clone(), CancelToken::new()).expect("客户端可构造");
    client
        .fetch_details(&["1".to_string()])
        .await
        .expect("预热缓存");

    let failing_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(DETAILS_PATH))
        .respond_with(ResponseTemplate::new(500).set_body_string("boom"))
        .mount(&failing_server)
        .await;

    let offline = SteamClient::new(
        SteamClientConfig {
            base_url: Some(failing_server.uri()),
            ..config
        },
        CancelToken::new(),
    )
    .expect("客户端可构造");

    let batch = offline
        .fetch_details(&["1".to_string()])
        .await
        .expect("应回退到过期缓存");
    assert_eq!(batch.details[0].title, "v1");
    assert_eq!(batch.stale, 1);
    assert_eq!(batch.cached, 1);
}

#[tokio::test]
async fn collection_expands_nested_levels() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(COLLECTION_PATH))
        .and(body_string_contains("publishedfileids%5B0%5D=100"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "response": {
                "result": 1,
                "resultcount": 1,
                "collectiondetails": [{
                    "publishedfileid": "100",
                    "result": 1,
                    "children": [
                        {"publishedfileid": "101", "sortorder": 0, "filetype": 0},
                        {"publishedfileid": "102", "sortorder": 1, "filetype": 2}
                    ]
                }]
            }
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(COLLECTION_PATH))
        .and(body_string_contains("publishedfileids%5B0%5D=102"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "response": {
                "result": 1,
                "resultcount": 1,
                "collectiondetails": [{
                    "publishedfileid": "102",
                    "result": 1,
                    "children": [
                        {"publishedfileid": "103", "sortorder": 0, "filetype": 0}
                    ]
                }]
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let expansion = expand_collection(&api(&server), "100")
        .await
        .expect("应展开成功");
    assert_eq!(expansion.collections, vec!["100", "102"]);
    assert_eq!(expansion.members, vec!["101", "103"]);
}

#[tokio::test]
async fn collection_rejects_non_collection() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(COLLECTION_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "response": {
                "result": 1,
                "resultcount": 1,
                "collectiondetails": [{"publishedfileid": "100", "result": 9}]
            }
        })))
        .mount(&server)
        .await;

    let error = expand_collection(&api(&server), "100")
        .await
        .expect_err("非合集应报错");
    assert!(matches!(error, Error::NotACollection(_)));
}
