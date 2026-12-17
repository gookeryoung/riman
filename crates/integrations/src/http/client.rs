//! 带限速、重试与脱敏的 HTTP 客户端。
//!
//! 只有本模块持有 `reqwest::Client`：Steam 通道共用它，GitHub 通道后续复用。
//! 错误文案在这里统一脱敏（H12），上层拿到的 message 不会包含 key。

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::header::{ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED, RETRY_AFTER};
use serde::de::DeserializeOwned;
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

use super::limit::{RateLimit, RetryPolicy, TokenBucket};
use crate::cancel::CancelToken;
use crate::{Error, Result};

/// HTTP 客户端参数。
#[derive(Debug, Clone)]
pub struct HttpClientConfig {
    /// 令牌桶参数。
    pub rate_limit: RateLimit,
    /// 重试策略。
    pub retry: RetryPolicy,
    /// 单个请求的超时（连接 + 读完响应）。
    pub request_timeout: Duration,
    /// 单次任务的总时限（ADR 0005：10 分钟）。
    pub task_deadline: Duration,
    /// 显式下载代理（`http://` / `https://`）；空或 `None` 时跟随系统 / 环境变量。
    pub proxy: Option<String>,
}

impl Default for HttpClientConfig {
    fn default() -> Self {
        Self {
            rate_limit: RateLimit::default(),
            retry: RetryPolicy::default(),
            request_timeout: Duration::from_secs(60),
            task_deadline: Duration::from_secs(600),
            proxy: None,
        }
    }
}

/// 条件下载请求头（来自 `.http_cache.json`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConditionalHeaders {
    pub if_none_match: Option<String>,
    pub if_modified_since: Option<String>,
}

/// 下载响应里需要落进 `.http_cache.json` 的校验头。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadValidators {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

/// 条件下载结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadOutcome {
    /// 服务端返回 304：本地已有最新内容，不写盘。
    NotModified,
    /// 200 已完整写入目标文件。
    Downloaded(DownloadValidators),
}

/// 共享的异步 HTTP 客户端；克隆廉价（内部 `Arc`）。
#[derive(Clone)]
pub struct HttpClient {
    client: reqwest::Client,
    limiter: Arc<Mutex<TokenBucket>>,
    retry: RetryPolicy,
    task_deadline: Duration,
    cancel: CancelToken,
    secret: Option<String>,
}

impl std::fmt::Debug for HttpClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HttpClient")
            .field("retry", &self.retry)
            .field("task_deadline", &self.task_deadline)
            // 凭据永远只显示掩码（H12）。
            .field("secret", &self.secret.as_ref().map(|_| "***"))
            .finish_non_exhaustive()
    }
}

impl HttpClient {
    /// 建客户端；同时把凭据原文交给脱敏逻辑（只用于替换，不参与请求）。
    pub fn new(
        config: HttpClientConfig,
        cancel: CancelToken,
        secret: Option<String>,
    ) -> Result<Self> {
        let mut builder = reqwest::Client::builder()
            .user_agent(super::user_agent())
            .timeout(config.request_timeout);
        if let Some(proxy) = config
            .proxy
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            let proxy = reqwest::Proxy::all(proxy).map_err(|_| Error::Network {
                message: "下载代理地址无效".to_string(),
            })?;
            builder = builder.proxy(proxy);
        }
        let client = builder.build().map_err(|error| Error::Network {
            message: format!("初始化 HTTP 客户端失败：{}", error.without_url()),
        })?;

        Ok(Self {
            client,
            limiter: Arc::new(Mutex::new(TokenBucket::new(config.rate_limit))),
            retry: config.retry,
            task_deadline: config.task_deadline,
            cancel,
            secret,
        })
    }

    /// 取消令牌；长任务需要把同一个令牌往下传。
    pub fn cancel_token(&self) -> &CancelToken {
        &self.cancel
    }

    /// GET 并解析 JSON。
    pub async fn get_json<T: DeserializeOwned>(
        &self,
        url: &str,
        query: &[(String, String)],
    ) -> Result<T> {
        self.send::<T>(Method::Get, url, query).await
    }

    /// POST 表单并解析 JSON。
    pub async fn post_form_json<T: DeserializeOwned>(
        &self,
        url: &str,
        form: &[(String, String)],
    ) -> Result<T> {
        self.send::<T>(Method::Post, url, form).await
    }

    async fn send<T: DeserializeOwned>(
        &self,
        method: Method,
        url: &str,
        params: &[(String, String)],
    ) -> Result<T> {
        let started = Instant::now();
        let mut last_error: Option<Error> = None;

        for attempt in 1..=self.retry.max_attempts {
            if self.cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if started.elapsed() >= self.task_deadline {
                return Err(Error::DeadlineExceeded(self.task_deadline));
            }
            self.throttle().await?;

            let request = match method {
                Method::Get => self.client.get(url).query(params),
                Method::Post => self.client.post(url).form(params),
            };

            // 请求在飞行中也要能被取消：用户点「取消」不该等到 60s 超时。
            let outcome = tokio::select! {
                () = self.cancel.cancelled() => return Err(Error::Cancelled),
                result = request.send() => result,
            };

            match outcome {
                Ok(response) => {
                    let status = response.status();
                    if status.is_success() {
                        let bytes = response.bytes().await.map_err(|error| Error::Network {
                            message: self.network_message(error),
                        })?;
                        return serde_json::from_slice(&bytes).map_err(|error| Error::Decode {
                            message: error.to_string(),
                        });
                    }

                    let retry_after = response
                        .headers()
                        .get(RETRY_AFTER)
                        .and_then(|value| value.to_str().ok())
                        .and_then(super::retry_after);
                    let body = response.text().await.unwrap_or_default();
                    let code = status.as_u16();

                    // 401/403 是凭据问题，重试只会浪费配额。
                    if code == 401 || code == 403 {
                        return Err(Error::Unauthorized { status: code });
                    }

                    let error = if code == 429 {
                        Error::RateLimited { retry_after }
                    } else {
                        Error::Upstream {
                            status: code,
                            message: self.sanitize(&body),
                        }
                    };
                    let retryable = code == 429 || status.is_server_error();
                    if !retryable || attempt == self.retry.max_attempts {
                        return Err(error);
                    }

                    last_error = Some(error);
                    let delay = self.retry.delay_with_retry_after(attempt, retry_after);
                    self.sleep_until(started, delay).await?;
                }
                Err(error) => {
                    let retryable = error.is_timeout() || error.is_connect() || error.is_request();
                    let wrapped = Error::Network {
                        message: self.network_message(error),
                    };
                    if !retryable || attempt == self.retry.max_attempts {
                        return Err(wrapped);
                    }
                    last_error = Some(wrapped);
                    self.sleep_until(started, self.retry.delay(attempt)).await?;
                }
            }
        }

        Err(last_error.unwrap_or(Error::Unavailable("请求没有执行")))
    }

    /// 流式 GET 到本地文件，支持条件头、取消、重试与大小上限。
    ///
    /// `304 Not Modified` 返回 [`DownloadOutcome::NotModified`]，不触碰 `destination`；
    /// 任何失败都会删除已写入的 `destination`。
    pub async fn download_to_file(
        &self,
        url: &str,
        conditional: &ConditionalHeaders,
        max_bytes: u64,
        destination: &Path,
    ) -> Result<DownloadOutcome> {
        self.download_to_file_with_progress(url, conditional, max_bytes, destination, |_, _| {})
            .await
    }

    /// 同 [`Self::download_to_file`]，每次收到响应体分片时回调 `(已下载字节, 总字节)`；
    /// 总字节取自 `Content-Length`（缺失时为 `None`），重试会从 0 重新上报。
    pub async fn download_to_file_with_progress<F>(
        &self,
        url: &str,
        conditional: &ConditionalHeaders,
        max_bytes: u64,
        destination: &Path,
        mut on_progress: F,
    ) -> Result<DownloadOutcome>
    where
        F: FnMut(u64, Option<u64>) + Send,
    {
        let started = Instant::now();
        let mut last_error: Option<Error> = None;

        for attempt in 1..=self.retry.max_attempts {
            if self.cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if started.elapsed() >= self.task_deadline {
                return Err(Error::DeadlineExceeded(self.task_deadline));
            }
            self.throttle().await?;

            let mut request = self.client.get(url);
            if let Some(etag) = &conditional.if_none_match {
                request = request.header(IF_NONE_MATCH, etag);
            }
            if let Some(modified) = &conditional.if_modified_since {
                request = request.header(IF_MODIFIED_SINCE, modified);
            }

            let outcome = tokio::select! {
                () = self.cancel.cancelled() => return Err(Error::Cancelled),
                result = request.send() => result,
            };

            match outcome {
                Ok(response) => {
                    let status = response.status();
                    if status == reqwest::StatusCode::NOT_MODIFIED {
                        return Ok(DownloadOutcome::NotModified);
                    }
                    if status.is_success() {
                        let validators = DownloadValidators {
                            etag: header_value(response.headers(), ETAG),
                            last_modified: header_value(response.headers(), LAST_MODIFIED),
                        };
                        match self
                            .write_body(response, max_bytes, destination, &mut on_progress)
                            .await
                        {
                            Ok(()) => return Ok(DownloadOutcome::Downloaded(validators)),
                            Err(error) => {
                                let _ = tokio::fs::remove_file(destination).await;
                                let retryable = matches!(error, Error::Network { .. });
                                if !retryable || attempt == self.retry.max_attempts {
                                    return Err(error);
                                }
                                last_error = Some(error);
                                self.sleep_until(started, self.retry.delay(attempt)).await?;
                            }
                        }
                        continue;
                    }

                    let retry_after = response
                        .headers()
                        .get(RETRY_AFTER)
                        .and_then(|value| value.to_str().ok())
                        .and_then(super::retry_after);
                    let body = response.text().await.unwrap_or_default();
                    let code = status.as_u16();

                    // 401/403 是凭据问题，重试只会浪费配额。
                    if code == 401 || code == 403 {
                        return Err(Error::Unauthorized { status: code });
                    }

                    let error = if code == 429 {
                        Error::RateLimited { retry_after }
                    } else {
                        Error::Upstream {
                            status: code,
                            message: self.sanitize(&body),
                        }
                    };
                    let retryable = code == 429 || status.is_server_error();
                    if !retryable || attempt == self.retry.max_attempts {
                        return Err(error);
                    }

                    last_error = Some(error);
                    let delay = self.retry.delay_with_retry_after(attempt, retry_after);
                    self.sleep_until(started, delay).await?;
                }
                Err(error) => {
                    let retryable = error.is_timeout() || error.is_connect() || error.is_request();
                    let wrapped = Error::Network {
                        message: self.network_message(error),
                    };
                    if !retryable || attempt == self.retry.max_attempts {
                        return Err(wrapped);
                    }
                    last_error = Some(wrapped);
                    self.sleep_until(started, self.retry.delay(attempt)).await?;
                }
            }
        }

        Err(last_error.unwrap_or(Error::Unavailable("请求没有执行")))
    }

    async fn write_body<F>(
        &self,
        mut response: reqwest::Response,
        max_bytes: u64,
        destination: &Path,
        on_progress: &mut F,
    ) -> Result<()>
    where
        F: FnMut(u64, Option<u64>) + Send,
    {
        let total_len = response.content_length();
        if let Some(length) = total_len
            && length > max_bytes
        {
            return Err(Error::DownloadTooLarge { limit: max_bytes });
        }
        let mut file = tokio::fs::File::create(destination)
            .await
            .map_err(|error| Error::io(destination, error))?;
        on_progress(0, total_len);
        let mut total: u64 = 0;
        loop {
            let next = tokio::select! {
                () = self.cancel.cancelled() => return Err(Error::Cancelled),
                chunk = response.chunk() => chunk,
            };
            match next {
                Ok(Some(chunk)) => {
                    total = total.saturating_add(chunk.len() as u64);
                    if total > max_bytes {
                        return Err(Error::DownloadTooLarge { limit: max_bytes });
                    }
                    file.write_all(&chunk)
                        .await
                        .map_err(|error| Error::io(destination, error))?;
                    on_progress(total, total_len);
                }
                Ok(None) => break,
                Err(error) => {
                    return Err(Error::Network {
                        message: self.network_message(error),
                    });
                }
            }
        }
        file.flush()
            .await
            .map_err(|error| Error::io(destination, error))?;
        Ok(())
    }

    /// 从令牌桶取一个令牌；超出速率时等待。
    async fn throttle(&self) -> Result<()> {
        let wait = {
            let mut bucket = self.limiter.lock().await;
            bucket.reserve(Instant::now())
        };
        self.pause(wait).await
    }

    /// 等待退避；同时响应取消，且不越过任务总时限。
    async fn sleep_until(&self, started: Instant, delay: Duration) -> Result<()> {
        let remaining = self.task_deadline.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(Error::DeadlineExceeded(self.task_deadline));
        }
        self.pause(delay.min(remaining)).await
    }

    async fn pause(&self, delay: Duration) -> Result<()> {
        if delay.is_zero() {
            return Ok(());
        }
        tokio::select! {
            () = tokio::time::sleep(delay) => Ok(()),
            () = self.cancel.cancelled() => Err(Error::Cancelled),
        }
    }

    fn network_message(&self, error: reqwest::Error) -> String {
        let without_url = format!("{}", error.without_url());
        self.sanitize(&without_url)
    }

    /// 去掉 cookie / 空白噪声，截断到 200 字符，并替换凭据原文。
    fn sanitize(&self, text: &str) -> String {
        let redacted = match &self.secret {
            Some(secret) if !secret.is_empty() => text.replace(secret, "***"),
            _ => text.to_string(),
        };
        let compact = redacted.split_whitespace().collect::<Vec<_>>().join(" ");
        truncate_chars(&compact, 200)
    }
}

#[derive(Debug, Clone, Copy)]
enum Method {
    Get,
    Post,
}

fn header_value(
    headers: &reqwest::header::HeaderMap,
    name: reqwest::header::HeaderName,
) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut truncated: String = text.chars().take(max_chars).collect();
    truncated.push('…');
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn client(cancel: CancelToken, max_attempts: u32) -> HttpClient {
        let config = HttpClientConfig {
            retry: RetryPolicy {
                max_attempts,
                base_delay: Duration::from_millis(10),
                max_delay: Duration::from_millis(20),
            },
            ..HttpClientConfig::default()
        };
        HttpClient::new(config, cancel, None).expect("客户端可构造")
    }

    fn temp_dir(tag: &str) -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix(&format!("rimsort-http-{tag}-"))
            .tempdir()
            .expect("建临时目录")
    }

    #[tokio::test]
    async fn download_sends_conditional_headers_and_returns_validators() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/archive.zip"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("etag", "\"v2\"")
                    .insert_header("last-modified", "Thu, 22 Oct 2015 07:28:00 GMT")
                    .set_body_bytes(b"zip-bytes".to_vec()),
            )
            .expect(1)
            .mount(&server)
            .await;

        let dir = temp_dir("download");
        let destination = dir.path().join("db.zip");
        let http = client(CancelToken::new(), 1);
        let conditional = ConditionalHeaders {
            if_none_match: Some("\"v1\"".to_string()),
            if_modified_since: Some("Wed, 21 Oct 2015 07:28:00 GMT".to_string()),
        };
        let outcome = http
            .download_to_file(
                &format!("{}/archive.zip", server.uri()),
                &conditional,
                1024,
                &destination,
            )
            .await
            .expect("下载成功");
        assert_eq!(
            outcome,
            DownloadOutcome::Downloaded(DownloadValidators {
                etag: Some("\"v2\"".to_string()),
                last_modified: Some("Thu, 22 Oct 2015 07:28:00 GMT".to_string()),
            })
        );
        assert_eq!(
            std::fs::read(&destination).expect("读下载文件"),
            b"zip-bytes"
        );
        let requests = server.received_requests().await.expect("读取请求");
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0]
                .headers
                .get("if-none-match")
                .and_then(|v| v.to_str().ok()),
            Some("\"v1\"")
        );
        assert_eq!(
            requests[0]
                .headers
                .get("if-modified-since")
                .and_then(|v| v.to_str().ok()),
            Some("Wed, 21 Oct 2015 07:28:00 GMT")
        );
    }

    #[tokio::test]
    async fn download_reports_progress_bytes_and_total() {
        let server = MockServer::start().await;
        let body = vec![b'x'; 4096];
        Mock::given(method("GET"))
            .and(path("/archive.zip"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
            .mount(&server)
            .await;

        let dir = temp_dir("progress");
        let destination = dir.path().join("db.zip");
        let http = client(CancelToken::new(), 1);
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = events.clone();
        let outcome = http
            .download_to_file_with_progress(
                &format!("{}/archive.zip", server.uri()),
                &ConditionalHeaders::default(),
                1024 * 1024,
                &destination,
                move |downloaded, total| {
                    sink.lock().expect("锁事件").push((downloaded, total));
                },
            )
            .await
            .expect("下载成功");
        assert!(matches!(outcome, DownloadOutcome::Downloaded(_)));
        let events = events.lock().expect("读事件").clone();
        assert_eq!(events.first().copied(), Some((0, Some(body.len() as u64))));
        assert_eq!(
            events.last().copied(),
            Some((body.len() as u64, Some(body.len() as u64)))
        );
        assert!(
            events.windows(2).all(|pair| pair[0].0 <= pair[1].0),
            "已下载字节应单调递增：{events:?}"
        );
    }

    #[tokio::test]
    async fn download_returns_not_modified_without_touching_destination() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/archive.zip"))
            .respond_with(ResponseTemplate::new(304))
            .mount(&server)
            .await;

        let dir = temp_dir("not-modified");
        let destination = dir.path().join("db.zip");
        let http = client(CancelToken::new(), 1);
        let conditional = ConditionalHeaders {
            if_none_match: Some("\"v1\"".to_string()),
            if_modified_since: None,
        };
        let outcome = http
            .download_to_file(
                &format!("{}/archive.zip", server.uri()),
                &conditional,
                1024,
                &destination,
            )
            .await
            .expect("304 是成功");
        assert_eq!(outcome, DownloadOutcome::NotModified);
        assert!(!destination.exists());
    }

    #[tokio::test]
    async fn download_rejects_oversized_body_and_cleans_up() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/archive.zip"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![b'x'; 64]))
            .mount(&server)
            .await;

        let dir = temp_dir("oversized");
        let destination = dir.path().join("db.zip");
        let http = client(CancelToken::new(), 1);
        let error = http
            .download_to_file(
                &format!("{}/archive.zip", server.uri()),
                &ConditionalHeaders::default(),
                16,
                &destination,
            )
            .await
            .expect_err("超过上限应失败");
        assert!(matches!(error, Error::DownloadTooLarge { limit: 16 }));
        assert!(!destination.exists());
    }

    #[tokio::test]
    async fn download_maps_non_success_status_to_error() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/missing.zip"))
            .respond_with(ResponseTemplate::new(404).set_body_string("not found"))
            .mount(&server)
            .await;
        let dir = temp_dir("non-2xx");
        let destination = dir.path().join("db.zip");
        let http = client(CancelToken::new(), 1);
        let error = http
            .download_to_file(
                &format!("{}/missing.zip", server.uri()),
                &ConditionalHeaders::default(),
                1024,
                &destination,
            )
            .await
            .expect_err("404 应失败");
        assert!(
            matches!(error, Error::Upstream { status: 404, .. }),
            "{error}"
        );
        assert!(!destination.exists());
        assert_eq!(
            server.received_requests().await.expect("请求").len(),
            1,
            "404 不应重试"
        );

        let failing = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/error.zip"))
            .respond_with(ResponseTemplate::new(500).set_body_string("boom"))
            .mount(&failing)
            .await;
        let error = client(CancelToken::new(), 1)
            .download_to_file(
                &format!("{}/error.zip", failing.uri()),
                &ConditionalHeaders::default(),
                1024,
                &destination,
            )
            .await
            .expect_err("500 应失败");
        assert!(
            matches!(error, Error::Upstream { status: 500, .. }),
            "{error}"
        );
        assert!(!destination.exists());
    }

    #[tokio::test]
    async fn download_stops_on_cancel_and_cleans_up() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/slow.zip"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(Duration::from_secs(2))
                    .set_body_bytes(vec![b'z'; 32]),
            )
            .mount(&server)
            .await;

        let dir = temp_dir("cancel");
        let destination = dir.path().join("db.zip");
        let cancel = CancelToken::new();
        let http = client(cancel.clone(), 1);
        let url = format!("{}/slow.zip", server.uri());
        let handle = tokio::spawn({
            let destination = destination.clone();
            async move {
                http.download_to_file(&url, &ConditionalHeaders::default(), 1024, &destination)
                    .await
            }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        cancel.cancel();
        let error = handle.await.expect("任务未 panic").expect_err("应被取消");
        assert!(matches!(error, Error::Cancelled));
        assert!(!destination.exists());
    }
}
