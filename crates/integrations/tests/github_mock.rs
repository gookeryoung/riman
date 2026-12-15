//! P1 / P2：GitHub REST、限速退避、凭据边界、PR 流程与更新校验。
//!
//! 全部走本地 mock server（H14：测试不联网）。断言里同时检查「返回什么」和
//! 「请求长什么样」——凭据不泄露、限速生效、PR 负载正确，都只能从请求侧证明。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use rimsort_integrations::github::{
    FileChange, GitHubClient, GitHubConfig, GitHubError, PullRequestRequest, ReleaseAsset,
};
use rimsort_integrations::secret::SecretToken;
use rimsort_integrations::update::{UpdateError, check_for_app_update, download_and_prepare};
use sha2::{Digest, Sha256};
use url::Url;

// ---------------------------------------------------------------- mock server

#[derive(Debug, Clone)]
struct Route {
    method: String,
    path: String,
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    /// 0 = 不限次数；>0 表示匹配后剩余次数。
    times: usize,
}

fn route(method: &str, path: &str, status: u16, body: &str) -> Route {
    Route {
        method: method.to_string(),
        path: path.to_string(),
        status,
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
        times: 0,
    }
}

impl Route {
    fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    fn times(mut self, times: usize) -> Self {
        self.times = times;
        self
    }
}

#[derive(Debug, Clone)]
struct Recorded {
    method: String,
    path: String,
    query: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

struct MockServer {
    base: Url,
    requests: Arc<Mutex<Vec<Recorded>>>,
}

impl MockServer {
    fn start(routes: Vec<Route>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("绑定端口");
        let address = listener.local_addr().expect("地址");
        let routes = Arc::new(Mutex::new(routes));
        let requests = Arc::new(Mutex::new(Vec::new()));

        let routes_for_thread = Arc::clone(&routes);
        let requests_for_thread = Arc::clone(&requests);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let routes = Arc::clone(&routes_for_thread);
                let requests = Arc::clone(&requests_for_thread);
                thread::spawn(move || serve(stream, &routes, &requests));
            }
        });

        Self {
            base: Url::parse(&format!("http://{address}/")).expect("mock base url"),
            requests,
        }
    }

    fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().expect("requests").clone()
    }

    fn count(&self) -> usize {
        self.requests.lock().expect("requests").len()
    }

    fn clear(&self) {
        self.requests.lock().expect("requests").clear();
    }
}

fn serve(mut stream: TcpStream, routes: &Mutex<Vec<Route>>, requests: &Mutex<Vec<Recorded>>) {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];

    loop {
        match stream.read(&mut chunk) {
            Ok(0) => return,
            Ok(read) => {
                buffer.extend_from_slice(&chunk[..read]);
                if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => return,
        }
    }

    let Some(header_end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") else {
        return;
    };
    let head = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or_default().to_string();
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_string(), query.to_string()),
        None => (target, String::new()),
    };

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }

    let length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buffer[header_end + 4..].to_vec();
    while body.len() < length {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => body.extend_from_slice(&chunk[..read]),
            Err(_) => break,
        }
    }
    body.truncate(length);

    requests.lock().expect("requests").push(Recorded {
        method: method.clone(),
        path: path.clone(),
        query,
        headers,
        body: body.clone(),
    });

    let selected = {
        let mut routes = routes.lock().expect("routes");
        routes
            .iter()
            .position(|route| route.method == method && route.path == path)
            .map(|index| {
                if routes[index].times == 1 {
                    routes.remove(index)
                } else {
                    if routes[index].times > 1 {
                        routes[index].times -= 1;
                    }
                    routes[index].clone()
                }
            })
    };

    let (status, extra_headers, response_body) = match selected {
        Some(route) => (route.status, route.headers, route.body),
        None => (404, Vec::new(), br#"{"message":"Not Found"}"#.to_vec()),
    };

    let reason = match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        _ => "Error",
    };
    let mut response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        response_body.len()
    );
    for (name, value) in extra_headers {
        response.push_str(&format!("{name}: {value}\r\n"));
    }
    response.push_str("\r\n");

    let _ = stream.write_all(response.as_bytes());
    let _ = stream.write_all(&response_body);
    let _ = stream.flush();
}

fn client(server: &MockServer, token: Option<&str>, allow_loopback: bool) -> GitHubClient {
    let mut config = GitHubConfig::new().with_base_url(server.base.clone());
    config.min_request_interval = Duration::ZERO;
    config.max_retries = 0;
    config.retry_base_delay = Duration::from_millis(1);
    config.allow_loopback_credentials = allow_loopback;
    if let Some(token) = token {
        config.token = Some(SecretToken::new(token));
    }
    GitHubClient::new(config).expect("client")
}

fn release_json(tag: &str) -> String {
    format!(
        r#"{{"tag_name":"{tag}","name":"{tag}","prerelease":false,"draft":false,"published_at":"2026-12-01T00:00:00Z","body":"notes","assets":[]}}"#
    )
}

// ---------------------------------------------------------------- 测试

#[tokio::test]
async fn latest_release_parses_without_credentials() {
    let server = MockServer::start(vec![route(
        "GET",
        "/repos/o/r/releases/latest",
        200,
        &release_json("v1.2.3"),
    )]);
    let client = client(&server, None, false);

    let release = client
        .latest_release("o", "r")
        .await
        .expect("请求")
        .expect("应有 release");
    assert_eq!(release.tag_name, "v1.2.3");
    assert!(release.is_stable());

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert!(!requests[0].headers.contains_key("authorization"));
    assert_eq!(requests[0].path, "/repos/o/r/releases/latest");
}

#[tokio::test]
async fn release_list_sends_pagination_query() {
    let server = MockServer::start(vec![route("GET", "/repos/o/r/releases", 200, "[]")]);
    let client = client(&server, None, false);

    let releases = client.releases("o", "r", 50).await.expect("请求");
    assert!(releases.is_empty());

    let requests = server.requests();
    assert_eq!(requests[0].path, "/repos/o/r/releases");
    assert_eq!(requests[0].query, "per_page=50");
}

#[tokio::test]
async fn bearer_is_sent_only_when_loopback_is_explicitly_allowed() {
    let server = MockServer::start(vec![route(
        "GET",
        "/repos/o/r/releases/latest",
        200,
        &release_json("v1.0.0"),
    )]);

    let allowed = client(&server, Some("test-token"), true);
    allowed.latest_release("o", "r").await.expect("请求");
    let requests = server.requests();
    assert_eq!(
        requests[0].headers.get("authorization").map(String::as_str),
        Some("Bearer test-token")
    );

    server.clear();
    let denied = client(&server, Some("test-token"), false);
    denied.latest_release("o", "r").await.expect("请求");
    let requests = server.requests();
    assert!(
        !requests[0].headers.contains_key("authorization"),
        "默认不允许把 token 发往回环之外/未显式放行的地址"
    );
}

#[tokio::test]
async fn maps_authentication_and_not_found() {
    let server = MockServer::start(vec![
        route(
            "GET",
            "/repos/o/r/releases/latest",
            401,
            r#"{"message":"Bad credentials"}"#,
        ),
        route("GET", "/repos/o/missing", 404, r#"{"message":"Not Found"}"#),
    ]);
    let client = client(&server, None, false);

    let err = client.latest_release("o", "r").await.expect_err("401");
    assert!(matches!(err, GitHubError::Unauthorized));
    assert_eq!(err.code(), "github.unauthorized");

    let repo_err = client.repository("o", "missing").await.expect_err("404");
    assert!(matches!(repo_err, GitHubError::NotFound));
    assert_eq!(repo_err.code(), "github.not_found");
}

#[tokio::test]
async fn latest_release_returns_none_when_repository_has_no_release() {
    let server = MockServer::start(vec![route(
        "GET",
        "/repos/o/r/releases/latest",
        404,
        r#"{"message":"Not Found"}"#,
    )]);
    let client = client(&server, None, false);
    assert!(
        client
            .latest_release("o", "r")
            .await
            .expect("请求")
            .is_none()
    );
}

#[tokio::test]
async fn rate_limit_fails_fast_instead_of_sleeping_for_half_an_hour() {
    let reset = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("时间")
        .as_secs()
        + 120;
    let server = MockServer::start(vec![
        route(
            "GET",
            "/repos/o/r/releases/latest",
            403,
            r#"{"message":"API rate limit exceeded"}"#,
        )
        .header("x-ratelimit-remaining", "0")
        .header("x-ratelimit-reset", &reset.to_string()),
    ]);
    let client = client(&server, None, false);

    let started = Instant::now();
    let err = client.latest_release("o", "r").await.expect_err("限速");
    assert!(matches!(err, GitHubError::RateLimited { .. }));
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "不应真的睡到 reset"
    );

    // 第二次调用在本地直接失败，不再打服务端。
    let again = client.latest_release("o", "r").await.expect_err("限速");
    assert!(matches!(again, GitHubError::RateLimited { .. }));
    assert_eq!(server.count(), 1, "被限速后应本地短路");
}

#[tokio::test]
async fn retries_429_then_succeeds() {
    let server = MockServer::start(vec![
        route(
            "GET",
            "/repos/o/r/releases/latest",
            429,
            r#"{"message":"slow down"}"#,
        )
        .header("retry-after", "0")
        .times(1),
        route(
            "GET",
            "/repos/o/r/releases/latest",
            200,
            &release_json("v2.0.0"),
        ),
    ]);
    let mut config = GitHubConfig::new().with_base_url(server.base.clone());
    config.min_request_interval = Duration::ZERO;
    config.max_retries = 2;
    config.retry_base_delay = Duration::from_millis(1);
    let client = GitHubClient::new(config).expect("client");

    let release = client
        .latest_release("o", "r")
        .await
        .expect("应重试成功")
        .expect("release");
    assert_eq!(release.tag_name, "v2.0.0");
    assert_eq!(server.count(), 2);
}

#[tokio::test]
async fn publish_pull_request_creates_branch_writes_files_and_opens_pr() {
    let server = MockServer::start(vec![
        route(
            "GET",
            "/repos/o/r",
            200,
            r#"{"full_name":"o/r","default_branch":"main","private":false}"#,
        ),
        route(
            "GET",
            "/repos/o/r/branches",
            200,
            r#"[{"name":"main","commit":{"sha":"base123"}}]"#,
        ),
        route(
            "POST",
            "/repos/o/r/git/refs",
            201,
            r#"{"ref":"refs/heads/db-update","object":{"sha":"base123"}}"#,
        ),
        route(
            "GET",
            "/repos/o/r/contents/dbs/communityRules.json",
            404,
            r#"{"message":"Not Found"}"#,
        ),
        route(
            "PUT",
            "/repos/o/r/contents/dbs/communityRules.json",
            201,
            r#"{"content":{"sha":"blob1"},"commit":{"sha":"commit1"}}"#,
        ),
        route(
            "POST",
            "/repos/o/r/pulls",
            201,
            r#"{"number":7,"html_url":"https://github.com/o/r/pull/7","state":"open","title":"Update DB"}"#,
        ),
    ]);
    let client = client(&server, None, false);

    let request = PullRequestRequest {
        owner: "o".to_string(),
        repo: "r".to_string(),
        base: None,
        head: "db-update".to_string(),
        title: "Update DB".to_string(),
        body: Some("generated by RimSort".to_string()),
        files: vec![FileChange {
            path: "dbs/communityRules.json".to_string(),
            content: br#"{"rules":[]}"#.to_vec(),
        }],
    };

    let pull = client.publish_pull_request(&request).await.expect("PR");
    assert_eq!(pull.number, 7);

    let requests = server.requests();
    let put = requests
        .iter()
        .find(|request| request.method == "PUT")
        .expect("应有 PUT");
    let body: serde_json::Value = serde_json::from_slice(&put.body).expect("JSON");
    assert_eq!(body["branch"], "db-update");
    assert_eq!(body["message"], "Update dbs/communityRules.json");
    let decoded = BASE64
        .decode(body["content"].as_str().expect("content"))
        .expect("base64");
    assert_eq!(decoded, br#"{"rules":[]}"#);

    let pr = requests
        .iter()
        .find(|request| request.method == "POST" && request.path == "/repos/o/r/pulls")
        .expect("应有建 PR 请求");
    let body: serde_json::Value = serde_json::from_slice(&pr.body).expect("JSON");
    assert_eq!(body["base"], "main");
    assert_eq!(body["head"], "db-update");

    let branches = requests
        .iter()
        .find(|request| request.path == "/repos/o/r/branches")
        .expect("应有分支列表请求");
    assert_eq!(branches.query, "per_page=100");
}

#[tokio::test]
async fn downloads_and_verifies_sha256() {
    let payload = b"hello update".to_vec();
    let digest = sha256_hex(&payload);
    let server = MockServer::start(vec![route(
        "GET",
        "/assets/RimSort-windows-x64.exe",
        200,
        std::str::from_utf8(&payload).expect("utf8"),
    )]);
    let client = client(&server, None, false);
    let directory = tempfile::tempdir().expect("tempdir");

    let asset = ReleaseAsset {
        name: "RimSort-windows-x64.exe".to_string(),
        browser_download_url: server
            .base
            .join("assets/RimSort-windows-x64.exe")
            .expect("url")
            .to_string(),
        size: Some(payload.len() as u64),
        digest: Some(format!("sha256:{digest}")),
    };

    let prepared = download_and_prepare(&client, &asset, directory.path(), None, None)
        .await
        .expect("下载校验");
    assert_eq!(prepared.sha256, digest);
    assert_eq!(
        std::fs::read(&prepared.path).expect("读文件"),
        payload,
        "文件内容应与响应一致"
    );

    let bad = ReleaseAsset {
        digest: Some(format!("sha256:{}", "0".repeat(64))),
        ..asset.clone()
    };
    let err = download_and_prepare(&client, &bad, directory.path(), None, None)
        .await
        .expect_err("校验应失败");
    assert!(matches!(err, UpdateError::ChecksumMismatch { .. }));
    assert!(
        !directory.path().join(&asset.name).exists(),
        "校验失败应删掉坏文件"
    );

    let missing = ReleaseAsset {
        digest: None,
        ..asset
    };
    let err = download_and_prepare(&client, &missing, directory.path(), None, None)
        .await
        .expect_err("缺摘要");
    assert!(matches!(err, UpdateError::MissingDigest));
}

#[tokio::test]
async fn update_check_only_reports_newer_tags() {
    let server = MockServer::start(vec![route(
        "GET",
        "/repos/RimSort/RimSort/releases/latest",
        200,
        &release_json("v0.2.0"),
    )]);
    let client = client(&server, None, false);

    let newer = check_for_app_update(&client, "RimSort", "RimSort", "0.1.0")
        .await
        .expect("检查");
    assert!(newer.is_some());

    let none = check_for_app_update(&client, "RimSort", "RimSort", "0.3.0")
        .await
        .expect("检查");
    assert!(none.is_none());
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
