//! GitHub REST 客户端（ADR 0006 D2 / D7 / D8）。
//!
//! 只封装实际用到的端点，不引入完整 SDK：
//! release（latest / 列表）、仓库信息、分支、提交、建分支、写文件、建 PR。
//!
//! 约束（H12 / H19）：
//! - token 只以 `Authorization` 头发给 github.com（或显式打开的回环 mock）；
//! - 所有请求先过本地限速器，429 / 403-rate / 5xx / 网络错误按退避重试；
//! - 日志与错误里不出现 token，错误体只保留截断后的响应文本。

pub mod auth;
pub mod mods;

pub use auth::{
    ResolvedToken, TokenSource, credentials_allowed, env_token, mask_token, resolve_token,
};

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use reqwest::header::HeaderMap;
use reqwest::{Method, StatusCode, Url};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::cancel::{CancelToken, sleep_or_cancel};
use crate::secret::SecretToken;

pub const DEFAULT_BASE_URL: &str = "https://api.github.com/";
pub const GITHUB_API_VERSION: &str = "2022-11-28";

/// 单次请求最多等这么久的速率限制；再长就让调用方告诉用户，而不是静默挂住。
const MAX_RATE_LIMIT_WAIT: Duration = Duration::from_secs(5);
/// 网络错误的退避上限。
const MAX_NETWORK_BACKOFF: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkKind {
    Dns,
    Tls,
    Timeout,
    Connect,
    Other,
}

#[derive(Debug, thiserror::Error)]
pub enum GitHubError {
    #[error("GitHub 认证失败：token 无效或权限不足")]
    Unauthorized,
    #[error("GitHub 拒绝访问：{message}")]
    Forbidden { message: String },
    #[error("请求的资源不存在")]
    NotFound,
    #[error("GitHub 速率限制：需等待 {retry_after:?}")]
    RateLimited { retry_after: Option<Duration> },
    #[error("GitHub 服务异常：HTTP {status}")]
    Server { status: u16 },
    #[error("网络请求失败（{kind:?}）：{message}")]
    Network { kind: NetworkKind, message: String },
    #[error("响应解析失败：{message}")]
    Decode { message: String },
    #[error("请求参数无效：{message}")]
    Validation { message: String },
    #[error("文件写入失败：{message}")]
    Io { message: String },
    #[error("下载内容超过大小上限（{limit} 字节）")]
    TooLarge { limit: u64 },
    #[error("请求已取消")]
    Cancelled,
    #[error("HTTP {status}：{message}")]
    Unexpected { status: u16, message: String },
}

impl GitHubError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unauthorized => "github.unauthorized",
            Self::Forbidden { .. } => "github.forbidden",
            Self::NotFound => "github.not_found",
            Self::RateLimited { .. } => "github.rate_limited",
            Self::Server { .. } => "github.server",
            Self::Network { .. } => "github.network",
            Self::Decode { .. } => "github.decode",
            Self::Validation { .. } => "github.validation",
            Self::Io { .. } => "github.io",
            Self::TooLarge { .. } => "github.too_large",
            Self::Cancelled => "github.cancelled",
            Self::Unexpected { .. } => "github.unexpected",
        }
    }

    fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::RateLimited { .. } | Self::Server { .. } | Self::Network { .. }
        )
    }
}

/// 客户端配置。测试用 `base_url` 指向本地 mock。
#[derive(Debug, Clone)]
pub struct GitHubConfig {
    pub base_url: Url,
    pub token: Option<SecretToken>,
    pub user_agent: String,
    pub request_timeout: Duration,
    pub download_timeout: Duration,
    /// 两次请求之间的最小间隔（H19 的本地限速）。
    pub min_request_interval: Duration,
    pub max_retries: u32,
    pub retry_base_delay: Duration,
    /// 只给本地 mock 用：允许把 token 发往回环地址。
    pub allow_loopback_credentials: bool,
    /// 显式下载代理（`http://` / `https://`）；`None` 跟随系统 / 环境变量。
    pub proxy: Option<String>,
}

impl Default for GitHubConfig {
    fn default() -> Self {
        Self {
            base_url: Url::parse(DEFAULT_BASE_URL).expect("默认 GitHub API URL 应合法"),
            token: None,
            user_agent: crate::http::user_agent(),
            request_timeout: Duration::from_secs(30),
            download_timeout: Duration::from_secs(300),
            min_request_interval: Duration::from_millis(250),
            max_retries: 3,
            retry_base_delay: Duration::from_secs(1),
            allow_loopback_credentials: false,
            proxy: None,
        }
    }
}

impl GitHubConfig {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_base_url(mut self, base_url: Url) -> Self {
        self.base_url = base_url;
        self
    }

    /// 从字符串解析 API 根地址（server 装配用，避免把 `url` 类型泄露到上层）。
    pub fn with_base_url_str(mut self, base: &str) -> Result<Self, GitHubError> {
        let url = Url::parse(base.trim()).map_err(|err| GitHubError::Validation {
            message: format!("GitHub API 地址无效：{err}"),
        })?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(GitHubError::Validation {
                message: "GitHub API 地址必须是 http(s)".to_string(),
            });
        }
        self.base_url = url;
        Ok(self)
    }

    pub fn with_token(mut self, token: SecretToken) -> Self {
        self.token = Some(token);
        self
    }
}

/// 线程安全的 GitHub 客户端；克隆只共享内部的 `reqwest::Client` 与限速状态。
pub struct GitHubClient {
    http: reqwest::Client,
    config: GitHubConfig,
    next_slot: Mutex<Instant>,
    blocked_until: Mutex<Option<Instant>>,
}

impl std::fmt::Debug for GitHubClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitHubClient")
            .field("base_url", &self.config.base_url)
            .field("token", &self.config.token)
            .finish()
    }
}

impl GitHubClient {
    pub fn new(config: GitHubConfig) -> Result<Self, GitHubError> {
        if config.base_url.scheme() != "https" && config.base_url.scheme() != "http" {
            return Err(GitHubError::Validation {
                message: "base_url 必须是 http(s)".to_string(),
            });
        }
        let mut builder = reqwest::Client::builder()
            .user_agent(&config.user_agent)
            .timeout(config.request_timeout)
            .redirect(reqwest::redirect::Policy::limited(10));
        if let Some(proxy) = config
            .proxy
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            let proxy = reqwest::Proxy::all(proxy).map_err(|_| GitHubError::Validation {
                message: "下载代理地址无效".to_string(),
            })?;
            builder = builder.proxy(proxy);
        }
        let http = builder.build().map_err(|err| GitHubError::Network {
            kind: network_kind(&err),
            message: error_chain(&err),
        })?;
        Ok(Self {
            http,
            config,
            next_slot: Mutex::new(Instant::now()),
            blocked_until: Mutex::new(None),
        })
    }

    pub fn config(&self) -> &GitHubConfig {
        &self.config
    }

    // ---------------------------------------------------------------- 端点

    /// `GET /repos/{owner}/{repo}/releases/latest`；没有 release 时返回 `Ok(None)`。
    pub async fn latest_release(
        &self,
        owner: &str,
        repo: &str,
    ) -> Result<Option<Release>, GitHubError> {
        let url = self.api_url(&format!("{}/releases/latest", self.repo_base(owner, repo)?))?;
        match self
            .send_json::<Release>(Method::GET, url, None, None, None)
            .await
        {
            Ok(release) => Ok(Some(release)),
            Err(GitHubError::NotFound) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// `GET /repos/{owner}/{repo}/releases`
    pub async fn releases(
        &self,
        owner: &str,
        repo: &str,
        per_page: u8,
    ) -> Result<Vec<Release>, GitHubError> {
        let mut url = self.api_url(&format!("{}/releases", self.repo_base(owner, repo)?))?;
        url.query_pairs_mut()
            .append_pair("per_page", &per_page.to_string());
        self.send_json(Method::GET, url, None, None, None).await
    }

    /// `GET /repos/{owner}/{repo}`
    pub async fn repository(&self, owner: &str, repo: &str) -> Result<RepositoryInfo, GitHubError> {
        let url = self.api_url(&self.repo_base(owner, repo)?)?;
        self.send_json(Method::GET, url, None, None, None).await
    }

    /// `GET /repos/{owner}/{repo}/branches`
    pub async fn branches(&self, owner: &str, repo: &str) -> Result<Vec<Branch>, GitHubError> {
        let mut url = self.api_url(&format!("{}/branches", self.repo_base(owner, repo)?))?;
        // PR 流程要靠这份列表找 base 分支；默认每页 30 条，仓库分支多时会误判「不存在」。
        url.query_pairs_mut().append_pair("per_page", "100");
        self.send_json(Method::GET, url, None, None, None).await
    }

    /// `GET /repos/{owner}/{repo}/commits`
    pub async fn commits(
        &self,
        owner: &str,
        repo: &str,
        branch: Option<&str>,
        per_page: u8,
    ) -> Result<Vec<CommitSummary>, GitHubError> {
        let mut url = self.api_url(&format!("{}/commits", self.repo_base(owner, repo)?))?;
        {
            let mut query = url.query_pairs_mut();
            if let Some(branch) = branch {
                query.append_pair("sha", branch);
            }
            query.append_pair("per_page", &per_page.to_string());
        }
        self.send_json(Method::GET, url, None, None, None).await
    }

    /// `POST /repos/{owner}/{repo}/git/refs`
    pub async fn create_branch(
        &self,
        owner: &str,
        repo: &str,
        branch: &str,
        from_sha: &str,
    ) -> Result<String, GitHubError> {
        let url = self.api_url(&format!("{}/git/refs", self.repo_base(owner, repo)?))?;
        let body = serde_json::json!({
            "ref": format!("refs/heads/{branch}"),
            "sha": from_sha,
        });
        let created: GitRef = self
            .send_json(Method::POST, url, Some(body), None, None)
            .await?;
        Ok(created.object.sha)
    }

    /// `GET /repos/{owner}/{repo}/contents/{path}`：返回已有文件的 blob sha（不存在 → `None`）。
    pub async fn file_sha(
        &self,
        owner: &str,
        repo: &str,
        path: &str,
        branch: &str,
    ) -> Result<Option<String>, GitHubError> {
        let mut url = self.api_url(&format!(
            "{}/contents/{}",
            self.repo_base(owner, repo)?,
            encode_path(path)
        ))?;
        url.query_pairs_mut().append_pair("ref", branch);
        match self
            .send_json::<ContentMeta>(Method::GET, url, None, None, None)
            .await
        {
            Ok(meta) => Ok(Some(meta.sha)),
            Err(GitHubError::NotFound) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// `PUT /repos/{owner}/{repo}/contents/{path}`：写入（或更新）一个文件。
    #[allow(clippy::too_many_arguments)]
    pub async fn put_file(
        &self,
        owner: &str,
        repo: &str,
        path: &str,
        branch: &str,
        content: &[u8],
        message: &str,
        sha: Option<&str>,
    ) -> Result<FileCommit, GitHubError> {
        let url = self.api_url(&format!(
            "{}/contents/{}",
            self.repo_base(owner, repo)?,
            encode_path(path)
        ))?;
        let mut body = serde_json::json!({
            "message": message,
            "content": BASE64.encode(content),
            "branch": branch,
        });
        if let Some(sha) = sha {
            body["sha"] = serde_json::Value::String(sha.to_string());
        }

        let response: FileCommitResponse = self
            .send_json(Method::PUT, url, Some(body), None, None)
            .await?;
        Ok(FileCommit {
            path: path.to_string(),
            commit_sha: response.commit.sha,
            content_sha: response.content.map(|content| content.sha),
        })
    }

    /// `POST /repos/{owner}/{repo}/pulls`
    #[allow(clippy::too_many_arguments)]
    pub async fn create_pull_request(
        &self,
        owner: &str,
        repo: &str,
        title: &str,
        head: &str,
        base: &str,
        body: Option<&str>,
    ) -> Result<PullRequest, GitHubError> {
        let url = self.api_url(&format!("{}/pulls", self.repo_base(owner, repo)?))?;
        let payload = serde_json::json!({
            "title": title,
            "head": head,
            "base": base,
            "body": body,
        });
        self.send_json(Method::POST, url, Some(payload), None, None)
            .await
    }

    /// 一次完整的 PR 流程：建分支 → 逐个写文件 → 建 PR。
    pub async fn publish_pull_request(
        &self,
        request: &PullRequestRequest,
    ) -> Result<PullRequest, GitHubError> {
        let info = self.repository(&request.owner, &request.repo).await?;
        let base = request
            .base
            .clone()
            .filter(|base| !base.trim().is_empty())
            .unwrap_or(info.default_branch);

        let branches = self.branches(&request.owner, &request.repo).await?;
        let base_sha = branches
            .iter()
            .find(|branch| branch.name == base)
            .map(|branch| branch.commit.sha.clone())
            .ok_or_else(|| GitHubError::Validation {
                message: format!("base 分支 {base} 不存在"),
            })?;

        match self
            .create_branch(&request.owner, &request.repo, &request.head, &base_sha)
            .await
        {
            Ok(_) => {}
            // 分支已存在时继续：PR 流程可重复执行（同一个一次性分支）。
            Err(GitHubError::Validation { message })
                if message.to_ascii_lowercase().contains("already exists") => {}
            Err(err) => return Err(err),
        }

        for file in &request.files {
            let sha = self
                .file_sha(&request.owner, &request.repo, &file.path, &request.head)
                .await?;
            self.put_file(
                &request.owner,
                &request.repo,
                &file.path,
                &request.head,
                &file.content,
                &format!("Update {}", file.path),
                sha.as_deref(),
            )
            .await?;
        }

        self.create_pull_request(
            &request.owner,
            &request.repo,
            &request.title,
            &request.head,
            &base,
            request.body.as_deref(),
        )
        .await
    }

    /// 下载任意 URL（release 资产）。返回写入字节数；不设大小上限。
    pub async fn download(
        &self,
        url: &Url,
        destination: &Path,
        cancel: Option<&CancelToken>,
    ) -> Result<u64, GitHubError> {
        self.download_limited(url, destination, cancel, u64::MAX)
            .await
    }

    /// 下载 release 资产并在流式写入时限制最大字节数（超过时返回 [`GitHubError::TooLarge`]）。
    pub async fn download_limited(
        &self,
        url: &Url,
        destination: &Path,
        cancel: Option<&CancelToken>,
        max_bytes: u64,
    ) -> Result<u64, GitHubError> {
        let mut response = self
            .send(
                Method::GET,
                url.clone(),
                None,
                Some(self.config.download_timeout),
                cancel,
            )
            .await?;

        let mut file =
            tokio::fs::File::create(destination)
                .await
                .map_err(|err| GitHubError::Io {
                    message: err.to_string(),
                })?;

        let mut total = 0u64;
        loop {
            let chunk = match cancel {
                Some(token) => tokio::select! {
                    _ = token.cancelled() => return Err(GitHubError::Cancelled),
                    chunk = response.chunk() => chunk,
                },
                None => response.chunk().await,
            };
            let Some(chunk) = chunk.map_err(|err| GitHubError::Network {
                kind: network_kind(&err),
                message: error_chain(&err),
            })?
            else {
                break;
            };
            let next_total = total.saturating_add(chunk.len() as u64);
            if next_total > max_bytes {
                return Err(GitHubError::TooLarge { limit: max_bytes });
            }
            use tokio::io::AsyncWriteExt as _;
            file.write_all(&chunk)
                .await
                .map_err(|err| GitHubError::Io {
                    message: err.to_string(),
                })?;
            total = next_total;
        }

        use tokio::io::AsyncWriteExt as _;
        file.flush().await.map_err(|err| GitHubError::Io {
            message: err.to_string(),
        })?;
        Ok(total)
    }

    // ---------------------------------------------------------------- 传输

    async fn send_json<T: DeserializeOwned>(
        &self,
        method: Method,
        url: Url,
        body: Option<serde_json::Value>,
        timeout: Option<Duration>,
        cancel: Option<&CancelToken>,
    ) -> Result<T, GitHubError> {
        let response = self.send(method, url, body, timeout, cancel).await?;
        response
            .json::<T>()
            .await
            .map_err(|err| GitHubError::Decode {
                message: err.to_string(),
            })
    }

    async fn send(
        &self,
        method: Method,
        url: Url,
        body: Option<serde_json::Value>,
        timeout: Option<Duration>,
        cancel: Option<&CancelToken>,
    ) -> Result<reqwest::Response, GitHubError> {
        let mut last_error: Option<GitHubError> = None;

        for attempt in 0..=self.config.max_retries {
            if cancel.is_some_and(CancelToken::is_cancelled) {
                return Err(GitHubError::Cancelled);
            }
            if let Some(wait) = self.blocked_for() {
                return Err(GitHubError::RateLimited {
                    retry_after: Some(wait),
                });
            }

            let slot = self.reserve_slot();
            let now = Instant::now();
            if slot > now && !sleep_or_cancel(slot - now, cancel).await {
                return Err(GitHubError::Cancelled);
            }

            let mut request = self.http.request(method.clone(), url.clone());
            if let Some(token) = self.authorized(&url) {
                request = request.bearer_auth(token.expose());
            }
            request = request
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", GITHUB_API_VERSION);
            if let Some(body) = &body {
                request = request.json(body);
            }
            if let Some(timeout) = timeout {
                request = request.timeout(timeout);
            }

            let response = match cancel {
                Some(token) => tokio::select! {
                    _ = token.cancelled() => return Err(GitHubError::Cancelled),
                    response = request.send() => response,
                },
                None => request.send().await,
            };

            match response {
                Ok(response) => {
                    if response.status().is_success() {
                        self.observe_rate_limit(response.headers());
                        return Ok(response);
                    }
                    let error = self.error_for_response(response).await;
                    if error.is_retryable() && attempt < self.config.max_retries {
                        let delay = self.retry_delay(&error, attempt);
                        let too_long = matches!(error, GitHubError::RateLimited { .. })
                            && delay > MAX_RATE_LIMIT_WAIT;
                        if !too_long {
                            if !sleep_or_cancel(delay, cancel).await {
                                return Err(GitHubError::Cancelled);
                            }
                            last_error = Some(error);
                            continue;
                        }
                    }
                    return Err(error);
                }
                Err(err) => {
                    let network = GitHubError::Network {
                        kind: network_kind(&err),
                        message: error_chain(&err),
                    };
                    if attempt < self.config.max_retries {
                        let delay = self.retry_delay(&network, attempt);
                        if !sleep_or_cancel(delay, cancel).await {
                            return Err(GitHubError::Cancelled);
                        }
                        last_error = Some(network);
                        continue;
                    }
                    return Err(network);
                }
            }
        }

        Err(last_error.unwrap_or(GitHubError::Unexpected {
            status: 0,
            message: "重试次数耗尽".to_string(),
        }))
    }

    async fn error_for_response(&self, response: reqwest::Response) -> GitHubError {
        let status = response.status();
        let headers = response.headers().clone();
        let remaining_zero = headers
            .get("x-ratelimit-remaining")
            .and_then(|value| value.to_str().ok())
            == Some("0");
        let reset_in = rate_limit_reset_in(&headers);
        if remaining_zero && let Some(reset) = reset_in {
            self.set_blocked(reset);
        }
        let retry_after = headers
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(crate::http::retry_after);

        let message = response
            .text()
            .await
            .map(|text| truncate(&text, 300))
            .unwrap_or_default();

        match status {
            StatusCode::UNAUTHORIZED => GitHubError::Unauthorized,
            StatusCode::FORBIDDEN
                if remaining_zero || message.to_ascii_lowercase().contains("rate limit") =>
            {
                GitHubError::RateLimited {
                    retry_after: retry_after.or(reset_in),
                }
            }
            StatusCode::FORBIDDEN => GitHubError::Forbidden { message },
            StatusCode::NOT_FOUND => GitHubError::NotFound,
            StatusCode::UNPROCESSABLE_ENTITY => GitHubError::Validation { message },
            StatusCode::TOO_MANY_REQUESTS => GitHubError::RateLimited {
                retry_after: retry_after.or(reset_in),
            },
            status if status.is_server_error() => GitHubError::Server {
                status: status.as_u16(),
            },
            status => GitHubError::Unexpected {
                status: status.as_u16(),
                message,
            },
        }
    }

    fn retry_delay(&self, error: &GitHubError, attempt: u32) -> Duration {
        if let GitHubError::RateLimited {
            retry_after: Some(wait),
        } = error
        {
            return *wait;
        }
        let factor = 2u32.saturating_pow(attempt.min(6));
        (self.config.retry_base_delay * factor).min(MAX_NETWORK_BACKOFF)
    }

    // ---------------------------------------------------------------- 限速

    fn reserve_slot(&self) -> Instant {
        let mut next = self
            .next_slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = Instant::now();
        let slot = if *next > now { *next } else { now };
        *next = slot + self.config.min_request_interval;
        slot
    }

    fn blocked_for(&self) -> Option<Duration> {
        let mut blocked = self
            .blocked_until
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match *blocked {
            Some(until) if until > Instant::now() => Some(until.duration_since(Instant::now())),
            Some(_) => {
                *blocked = None;
                None
            }
            None => None,
        }
    }

    fn set_blocked(&self, wait: Duration) {
        let mut blocked = self
            .blocked_until
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *blocked = Some(Instant::now() + wait);
    }

    fn observe_rate_limit(&self, headers: &HeaderMap) {
        if headers
            .get("x-ratelimit-remaining")
            .and_then(|value| value.to_str().ok())
            == Some("0")
            && let Some(reset) = rate_limit_reset_in(headers)
        {
            self.set_blocked(reset);
        }
    }

    fn authorized(&self, url: &Url) -> Option<&SecretToken> {
        let token = self.config.token.as_ref()?;
        if token.is_empty() {
            return None;
        }
        credentials_allowed(url, self.config.allow_loopback_credentials).then_some(token)
    }

    fn api_url(&self, path: &str) -> Result<Url, GitHubError> {
        let base = self.config.base_url.as_str().trim_end_matches('/');
        Url::parse(&format!("{base}/{path}")).map_err(|err| GitHubError::Validation {
            message: format!("URL 构造失败：{err}"),
        })
    }

    fn repo_base(&self, owner: &str, repo: &str) -> Result<String, GitHubError> {
        validate_slug(owner, "owner")?;
        validate_slug(repo, "repo")?;
        Ok(format!("repos/{owner}/{repo}"))
    }
}

/// 一次 PR 要写入的文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub content: Vec<u8>,
}

/// PR 流程的输入。`head` 可以是同仓分支名，也可以是 `user:branch`（fork）。
#[derive(Debug, Clone)]
pub struct PullRequestRequest {
    pub owner: String,
    pub repo: String,
    pub base: Option<String>,
    pub head: String,
    pub title: String,
    pub body: Option<String>,
    pub files: Vec<FileChange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileCommit {
    pub path: String,
    pub commit_sha: String,
    pub content_sha: Option<String>,
}

// ---------------------------------------------------------------- 模型

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

impl Release {
    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.tag_name)
    }

    pub fn is_stable(&self) -> bool {
        !self.prerelease && !self.draft
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: Option<u64>,
    /// GitHub 返回 `sha256:<hex>`；老仓库可能没有。
    #[serde(default)]
    pub digest: Option<String>,
}

impl ReleaseAsset {
    pub fn sha256(&self) -> Option<&str> {
        self.digest
            .as_deref()
            .and_then(|digest| digest.strip_prefix("sha256:"))
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct RepositoryInfo {
    pub full_name: String,
    pub default_branch: String,
    #[serde(default)]
    pub private: bool,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Branch {
    pub name: String,
    pub commit: BranchCommit,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BranchCommit {
    pub sha: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CommitSummary {
    pub sha: String,
    pub commit: CommitDetail,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CommitDetail {
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub author: Option<CommitAuthor>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CommitAuthor {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub date: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PullRequest {
    pub number: u64,
    pub html_url: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub title: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GitRef {
    #[serde(rename = "ref")]
    #[allow(dead_code)]
    reference: String,
    object: RefObject,
}

#[derive(Debug, Clone, Deserialize)]
struct RefObject {
    sha: String,
}

#[derive(Debug, Clone, Deserialize)]
struct ContentMeta {
    sha: String,
}

#[derive(Debug, Clone, Deserialize)]
struct FileCommitResponse {
    commit: RefObject,
    content: Option<ContentMeta>,
}

// ---------------------------------------------------------------- 工具

fn validate_slug(value: &str, what: &'static str) -> Result<(), GitHubError> {
    let valid = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if valid {
        Ok(())
    } else {
        Err(GitHubError::Validation {
            message: format!("{what} 含非法字符：{value:?}"),
        })
    }
}

/// URL path 编码：保留 `/` 作为分隔，其余按 RFC 3986 转义。
fn encode_path(path: &str) -> String {
    path.split('/')
        .map(|segment| {
            let mut encoded = String::with_capacity(segment.len());
            for byte in segment.bytes() {
                if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                    encoded.push(byte as char);
                } else {
                    encoded.push_str(&format!("%{byte:02X}"));
                }
            }
            encoded
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn rate_limit_reset_in(headers: &HeaderMap) -> Option<Duration> {
    let reset = headers
        .get("x-ratelimit-reset")?
        .to_str()
        .ok()?
        .parse::<u64>()
        .ok()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(Duration::from_secs(reset.saturating_sub(now)))
}

fn truncate(text: &str, max_chars: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    text.chars().take(max_chars).collect::<String>() + "…"
}

pub(crate) fn network_kind(err: &reqwest::Error) -> NetworkKind {
    if err.is_timeout() {
        return NetworkKind::Timeout;
    }
    let text = error_chain(err).to_ascii_lowercase();
    if text.contains("dns") || text.contains("resolve") {
        NetworkKind::Dns
    } else if text.contains("certificate") || text.contains("tls") || text.contains("ssl") {
        NetworkKind::Tls
    } else if err.is_connect() {
        NetworkKind::Connect
    } else {
        NetworkKind::Other
    }
}

pub(crate) fn error_chain(err: &reqwest::Error) -> String {
    let mut text = err.to_string();
    let mut source = std::error::Error::source(err);
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    crate::git::error::sanitize(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_path_segments_but_keeps_slashes() {
        assert_eq!(encode_path("dbs/user rules.json"), "dbs/user%20rules.json");
        assert_eq!(encode_path("a/b#c.txt"), "a/b%23c.txt");
    }

    #[test]
    fn validates_repository_slugs() {
        assert!(validate_slug("riman", "repo").is_ok());
        assert!(validate_slug("rimworld-versions", "repo").is_ok());
        assert!(validate_slug("bad/name", "repo").is_err());
        assert!(validate_slug("", "repo").is_err());
    }

    #[test]
    fn parses_asset_digest() {
        let asset = ReleaseAsset {
            name: "app.exe".to_string(),
            browser_download_url: "https://example.com/app.exe".to_string(),
            size: Some(1),
            digest: Some("sha256:abc".to_string()),
        };
        assert_eq!(asset.sha256(), Some("abc"));
    }
}
