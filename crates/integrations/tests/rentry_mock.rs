//! Rentry 适配的本地 mock 测试（H14：不联网）。

use rimsort_integrations::rentry::{RentryClient, RentryConfig, RentryError, validate_link};
use rimsort_integrations::secret::SecretToken;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client(server: &MockServer, auth: Option<&str>) -> RentryClient {
    let mut config = RentryConfig::new()
        .with_base_url_str(&server.uri())
        .expect("测试根地址应合法");
    if let Some(code) = auth {
        config = config.with_auth_code(SecretToken::new(code));
    }
    RentryClient::new(config).expect("建 Rentry 客户端")
}

fn request_header<'a>(
    requests: &'a [wiremock::Request],
    index: usize,
    name: &str,
) -> Option<&'a str> {
    requests.get(index)?.headers.get(name)?.to_str().ok()
}

#[tokio::test]
async fn import_with_auth_requests_raw_and_parses_ids_in_order() {
    let server = MockServer::start().await;
    let content = concat!(
        "# RimWorld mod list\n",
        "{packageid: Bob.Tools}\n",
        "packageId: Alice.Util\n",
        "!!! warning 3. [Dup](https://steamcommunity.com/sharedfiles/filedetails/?id=111) {packageid: Steam.Dup_steam}\n",
        "https://steamcommunity.com/sharedfiles/filedetails/?id=222\n"
    );
    Mock::given(method("GET"))
        .and(path("/abc_1/raw"))
        .and(header("referer", server.uri().as_str()))
        .and(header("rentry-auth", "rentry-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_string(content))
        .expect(1)
        .mount(&server)
        .await;

    let parsed = client(&server, Some("rentry-secret"))
        .import("https://rentry.co/abc_1/raw")
        .await
        .expect("导入应成功");
    assert_eq!(
        parsed.package_ids,
        vec!["Bob.Tools", "Alice.Util", "Steam.Dup_steam"]
    );
    assert_eq!(parsed.published_file_ids, vec!["111", "222"]);
}

#[tokio::test]
async fn import_without_auth_requests_edit_and_omits_auth_header() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/plain/edit"))
        .respond_with(ResponseTemplate::new(200).set_body_string("packageid: Bob.Tools"))
        .expect(1)
        .mount(&server)
        .await;

    let parsed = client(&server, None)
        .import("https://rentry.co/plain")
        .await
        .expect("导入应成功");
    assert_eq!(parsed.package_ids, vec!["Bob.Tools"]);
    let requests = server.received_requests().await.expect("应能读取请求记录");
    assert!(
        request_header(&requests, 0, "rentry-auth").is_none(),
        "未配置授权码时不能带 rentry-auth"
    );
    assert!(
        request_header(&requests, 0, "referer").is_none(),
        "未配置授权码时请求头与 Python 版一致，不带 Referer"
    );
}

#[tokio::test]
async fn import_maps_non_200_to_http_status() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/gone/raw"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let error = client(&server, Some("rentry-secret"))
        .import("https://rentry.co/gone")
        .await
        .expect_err("404 应失败");
    assert!(matches!(error, RentryError::HttpStatus { status: 404 }));
    assert!(!error.to_string().contains("rentry-secret"));
}

#[tokio::test]
async fn upload_fetches_csrf_and_posts_form_with_auth() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("set-cookie", "csrftoken=csrf123; Path=/; SameSite=Lax"),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/new"))
        .and(header("referer", server.uri().as_str()))
        .and(header("rentry-auth", "rentry-secret"))
        .and(header("cookie", "csrftoken=csrf123"))
        .and(body_string_contains("csrfmiddlewaretoken=csrf123"))
        .and(body_string_contains("text=hello+world"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": "200",
            "url": "https://rentry.co/new1",
            "edit_code": "edit-secret"
        })))
        .expect(1)
        .mount(&server)
        .await;

    let url = client(&server, Some("rentry-secret"))
        .upload("hello world")
        .await
        .expect("上传应成功");
    assert_eq!(url, "https://rentry.co/new1");
}

#[tokio::test]
async fn upload_rejects_api_error_and_redacts_auth_code() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/"))
        .respond_with(
            ResponseTemplate::new(200).insert_header("set-cookie", "csrftoken=c1; Path=/"),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/new"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "status": "400",
            "content": "bad auth rentry-secret",
            "errors": "try again"
        })))
        .mount(&server)
        .await;

    let error = client(&server, Some("rentry-secret"))
        .upload("hello")
        .await
        .expect_err("status=400 应失败");
    assert!(matches!(error, RentryError::UploadRejected { .. }));
    let message = error.to_string();
    assert!(message.contains("bad auth ***"), "实际：{message}");
    assert!(!message.contains("rentry-secret"));
}

#[tokio::test]
async fn upload_fails_when_csrf_cookie_missing() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;

    let error = client(&server, None)
        .upload("hello")
        .await
        .expect_err("缺少 csrftoken 应失败");
    assert!(matches!(error, RentryError::Decode { .. }));
}

#[test]
fn validate_link_is_strict() {
    assert_eq!(
        validate_link("https://rentry.co/list_1/raw").unwrap(),
        "list_1"
    );
    assert!(validate_link("http://rentry.co/list_1").is_err());
    assert!(validate_link("https://example.com/list_1").is_err());
}
