//! 带限速、重试与脱敏的 HTTP 客户端。
//!
//! 只有本模块持有 `reqwest::Client`：Steam 通道共用它，GitHub 通道后续复用。
//! 错误文案在这里统一脱敏（H12），上层拿到的 message 不会包含 key。

use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::header::RETRY_AFTER;
use serde::de::DeserializeOwned;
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
}

impl Default for HttpClientConfig {
    fn default() -> Self {
        Self {
            rate_limit: RateLimit::default(),
            retry: RetryPolicy::default(),
            request_timeout: Duration::from_secs(60),
            task_deadline: Duration::from_secs(600),
        }
    }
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
        let client = reqwest::Client::builder()
            .user_agent(super::user_agent())
            .timeout(config.request_timeout)
            .build()
            .map_err(|error| Error::Network {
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

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut truncated: String = text.chars().take(max_chars).collect();
    truncated.push('…');
    truncated
}
