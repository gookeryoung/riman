//! 设置页「数据库来源」可访问性探测（ADR 0026）。
//!
//! 只做轻量可达性判断，不下载内容：HTTP(S) 发 GET 后立刻丢弃响应体，本地 Git
//! 仓库用 `git2::Repository::open` 验证。所有请求共用令牌桶限速，并对 429 / 5xx
//! 做一次短退避（H19）；结果只返回分类原因码，不含 URL / 路径 / 响应体（H12）。

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use crate::http::limit::{RateLimit, TokenBucket};

/// 单次探测结果：`reason` 是稳定原因码（如 `timeout` / `not_found`），由 UI 翻译。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOutcome {
    pub reachable: bool,
    pub reason: Option<&'static str>,
}

impl ProbeOutcome {
    pub fn ok() -> Self {
        Self {
            reachable: true,
            reason: None,
        }
    }

    pub fn failed(reason: &'static str) -> Self {
        Self {
            reachable: false,
            reason: Some(reason),
        }
    }
}

/// 探测客户端：5 秒超时、4 req/s（突发 4）限速，429 / 5xx 最多短退避重试一次。
pub struct ProbeClient {
    client: reqwest::Client,
    limiter: Mutex<TokenBucket>,
    timeout: Duration,
}

impl ProbeClient {
    pub fn new() -> Result<Self> {
        Self::with_timeout(Duration::from_secs(5))
    }

    pub fn with_timeout(timeout: Duration) -> Result<Self> {
        let client = reqwest::Client::builder()
            .user_agent(crate::http::user_agent())
            .timeout(timeout)
            .connect_timeout(timeout.min(Duration::from_secs(3)))
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .map_err(|error| Error::Network {
                message: format!("初始化探测客户端失败：{}", error.without_url()),
            })?;
        Ok(Self {
            client,
            limiter: Mutex::new(TokenBucket::new(RateLimit::new(4.0, 4.0))),
            timeout,
        })
    }

    /// 探测 HTTP(S) 地址是否可访问：2xx / 3xx 视为可达。
    pub async fn probe_http(&self, url: &str) -> ProbeOutcome {
        for attempt in 0..2 {
            self.wait_token().await;
            match self.client.get(url).send().await {
                Ok(response) => {
                    let status = response.status();
                    let retry_after = response
                        .headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|value| value.to_str().ok())
                        .and_then(crate::http::retry_after);
                    // 不读取响应体：拿到状态码就够了，避免把大文件拉下来。
                    drop(response);
                    if status.is_success() || status.is_redirection() {
                        return ProbeOutcome::ok();
                    }
                    if (status == reqwest::StatusCode::TOO_MANY_REQUESTS
                        || status.is_server_error())
                        && attempt == 0
                    {
                        let wait = retry_after
                            .unwrap_or(Duration::from_millis(200))
                            .min(Duration::from_secs(2))
                            .min(self.timeout);
                        tokio::time::sleep(wait).await;
                        continue;
                    }
                    return ProbeOutcome::failed(match status.as_u16() {
                        404 | 410 => "not_found",
                        401 | 403 => "forbidden",
                        429 => "rate_limited",
                        _ => "http_error",
                    });
                }
                Err(error) => {
                    if error.is_timeout() {
                        return ProbeOutcome::failed("timeout");
                    }
                    return ProbeOutcome::failed("unreachable");
                }
            }
        }
        ProbeOutcome::failed("http_error")
    }

    /// 探测 Git 仓库是否可访问：本地仓库校验能否打开，远端仓库做 HTTP 可达性探测。
    pub async fn probe_git_repo(&self, repo: &str) -> ProbeOutcome {
        let trimmed = repo.trim();
        if trimmed.is_empty() {
            return ProbeOutcome::failed("invalid_repo");
        }
        if let Some(path) = local_git_path(trimmed) {
            return tokio::task::spawn_blocking(move || match git2::Repository::open(&path) {
                Ok(_) => ProbeOutcome::ok(),
                Err(_) => ProbeOutcome::failed("not_found"),
            })
            .await
            .unwrap_or_else(|_| ProbeOutcome::failed("unreachable"));
        }
        if let Some(url) = remote_https_url(trimmed) {
            return self.probe_http(&url).await;
        }
        ProbeOutcome::failed("invalid_repo")
    }

    async fn wait_token(&self) {
        let wait = match self.limiter.lock() {
            Ok(mut bucket) => bucket.reserve(Instant::now()),
            Err(_) => Duration::ZERO,
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait.min(self.timeout)).await;
        }
    }
}

/// 本地路径或 `file://` 地址转为文件系统路径；远端地址（含 `git@host:path`）返回 `None`。
fn local_git_path(repo: &str) -> Option<PathBuf> {
    if let Ok(url) = url::Url::parse(repo) {
        match url.scheme() {
            "file" => return url.to_file_path().ok(),
            "http" | "https" | "ssh" | "git" => return None,
            _ => {}
        }
    }
    if repo.contains("://") || repo.starts_with("git@") {
        return None;
    }
    Some(PathBuf::from(repo))
}

/// 把 HTTP(S) 或 `git@host:path` 形式统一成可探测的 HTTP(S) 地址。
fn remote_https_url(repo: &str) -> Option<String> {
    if repo.starts_with("http://") || repo.starts_with("https://") {
        return Some(repo.to_string());
    }
    let rest = repo.strip_prefix("git@")?;
    let (host, path) = rest.split_once(':')?;
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some(format!("https://{host}/{}", path.trim_start_matches('/')))
}

#[cfg(test)]
mod tests {
    use super::*;

    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn probe_http_maps_status_and_errors() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/ok.zip"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/moved.zip"))
            .respond_with(ResponseTemplate::new(302).insert_header("location", "/ok.zip"))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/missing.zip"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/forbidden.zip"))
            .respond_with(ResponseTemplate::new(403))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/broken.zip"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;

        let client = ProbeClient::with_timeout(Duration::from_secs(2)).expect("probe client");
        assert_eq!(
            client.probe_http(&format!("{}/ok.zip", server.uri())).await,
            ProbeOutcome::ok()
        );
        assert_eq!(
            client
                .probe_http(&format!("{}/moved.zip", server.uri()))
                .await,
            ProbeOutcome::ok()
        );
        assert_eq!(
            client
                .probe_http(&format!("{}/missing.zip", server.uri()))
                .await,
            ProbeOutcome::failed("not_found")
        );
        assert_eq!(
            client
                .probe_http(&format!("{}/forbidden.zip", server.uri()))
                .await,
            ProbeOutcome::failed("forbidden")
        );
        assert_eq!(
            client
                .probe_http(&format!("{}/broken.zip", server.uri()))
                .await,
            ProbeOutcome::failed("http_error")
        );
        // 500 会退避重试一次：共 2 次请求。
        let hits = server
            .received_requests()
            .await
            .expect("requests")
            .into_iter()
            .filter(|request| request.url.path() == "/broken.zip")
            .count();
        assert_eq!(hits, 2);
    }

    #[tokio::test]
    async fn probe_http_reports_timeout() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/slow.zip"))
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_millis(300)))
            .mount(&server)
            .await;
        let client = ProbeClient::with_timeout(Duration::from_millis(60)).expect("probe client");
        assert_eq!(
            client
                .probe_http(&format!("{}/slow.zip", server.uri()))
                .await,
            ProbeOutcome::failed("timeout")
        );
    }

    #[tokio::test]
    async fn probe_git_repo_accepts_local_repo_and_rejects_missing() {
        let dir = tempfile::tempdir().expect("temp dir");
        git2::Repository::init(dir.path()).expect("init repo");
        let client = ProbeClient::new().expect("probe client");
        assert_eq!(
            client.probe_git_repo(&dir.path().to_string_lossy()).await,
            ProbeOutcome::ok()
        );
        let missing = dir.path().join("nope");
        assert_eq!(
            client.probe_git_repo(&missing.to_string_lossy()).await,
            ProbeOutcome::failed("not_found")
        );
        // 普通目录不是 Git 仓库。
        let plain = dir.path().join("plain");
        std::fs::create_dir_all(&plain).expect("plain dir");
        assert_eq!(
            client.probe_git_repo(&plain.to_string_lossy()).await,
            ProbeOutcome::failed("not_found")
        );
    }

    #[test]
    fn remote_and_local_git_url_helpers() {
        assert_eq!(
            remote_https_url("git@github.com:owner/repo.git").as_deref(),
            Some("https://github.com/owner/repo.git")
        );
        assert_eq!(
            remote_https_url("https://github.com/owner/repo.git").as_deref(),
            Some("https://github.com/owner/repo.git")
        );
        assert_eq!(remote_https_url("not a repo"), None);
        assert!(local_git_path("C:/Repos/ModDb").is_some());
        assert!(local_git_path("https://github.com/owner/repo").is_none());
    }
}
