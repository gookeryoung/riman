//! CNB（cnb.cool）公开发布页适配（ADR 0034）：应用更新的发布源。
//!
//! CNB OpenAPI（`api.cnb.cool`）所有端点都要求 Bearer 访问令牌，公开仓库的发布信息与附件
//! 走匿名 Web 路由：
//! - `GET {base}/{org}/{repo}/-/releases/latest` 307 到 `/-/releases/tag/{tag}`；
//! - 发布详情页 SSR 内嵌 `<script id="__NEXT_DATA__">`，其中
//!   `props.pageProps.releasesDetailData.release` 含标题、说明、预发布 / 草稿标记、发布时间与
//!   资产（下载路径、大小、`hashAlgo=sha256` 的 `hashValue`）；
//! - 资产 `path` 指向 `/-/releases/download/{tag}/{filename}`，匿名 GET 302 到有时效的
//!   `asset.cnb.cool` 下载地址。
//!
//! 约束（H12 / H19）：不发送任何凭据；请求限速与退避重试；错误只保留脱敏后的简短信息。

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use reqwest::header::RETRY_AFTER;
use reqwest::{Method, StatusCode, Url};
use serde_json::Value;

use crate::cancel::{CancelToken, sleep_or_cancel};
use crate::github::{NetworkKind, Release, ReleaseAsset, error_chain, network_kind};

pub const DEFAULT_BASE_URL: &str = "https://cnb.cool/";

/// 单页发布 HTML 上限：实测约 120–300 KB，超限视为异常响应（防止恶意响应撑爆内存）。
const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;
/// 单次请求最多等这么久的限流；再长就让调用方告诉用户，而不是静默挂住。
const MAX_RATE_LIMIT_WAIT: Duration = Duration::from_secs(5);
/// 网络错误的退避上限。
const MAX_NETWORK_BACKOFF: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum CnbError {
    #[error("CNB 认证失败：仓库或发布资源不可公开访问")]
    Unauthorized,
    #[error("CNB 拒绝访问：{message}")]
    Forbidden { message: String },
    #[error("请求的资源不存在")]
    NotFound,
    #[error("CNB 请求触发限流：需等待 {retry_after:?}")]
    RateLimited { retry_after: Option<Duration> },
    #[error("CNB 服务异常：HTTP {status}")]
    Server { status: u16 },
    #[error("网络请求失败（{kind:?}）：{message}")]
    Network { kind: NetworkKind, message: String },
    #[error("响应解析失败：{message}")]
    Decode { message: String },
    #[error("请求参数无效：{message}")]
    Validation { message: String },
    #[error("文件写入失败：{message}")]
    Io { message: String },
    #[error("请求已取消")]
    Cancelled,
    #[error("HTTP {status}：{message}")]
    Unexpected { status: u16, message: String },
}

impl CnbError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unauthorized => "cnb.unauthorized",
            Self::Forbidden { .. } => "cnb.forbidden",
            Self::NotFound => "cnb.not_found",
            Self::RateLimited { .. } => "cnb.rate_limited",
            Self::Server { .. } => "cnb.server",
            Self::Network { .. } => "cnb.network",
            Self::Decode { .. } => "cnb.decode",
            Self::Validation { .. } => "cnb.validation",
            Self::Io { .. } => "cnb.io",
            Self::Cancelled => "cnb.cancelled",
            Self::Unexpected { .. } => "cnb.unexpected",
        }
    }

    fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::RateLimited { .. } | Self::Server { .. } | Self::Network { .. }
        )
    }
}

/// 客户端配置。测试用 `base_url` 指向本地回环 stub。
#[derive(Debug, Clone)]
pub struct CnbConfig {
    pub base_url: Url,
    pub user_agent: String,
    pub request_timeout: Duration,
    pub download_timeout: Duration,
    /// 两次请求之间的最小间隔（H19 的本地限速）。
    pub min_request_interval: Duration,
    pub max_retries: u32,
    pub retry_base_delay: Duration,
}

impl Default for CnbConfig {
    fn default() -> Self {
        Self {
            base_url: Url::parse(DEFAULT_BASE_URL).expect("默认 CNB 地址应合法"),
            user_agent: crate::http::user_agent(),
            request_timeout: Duration::from_secs(30),
            download_timeout: Duration::from_secs(300),
            min_request_interval: Duration::from_millis(250),
            max_retries: 3,
            retry_base_delay: Duration::from_secs(1),
        }
    }
}

impl CnbConfig {
    pub fn new() -> Self {
        Self::default()
    }

    /// 从字符串解析发布页根地址（server 装配用，避免把 `url` 类型泄露到上层）。
    pub fn with_base_url_str(mut self, base: &str) -> Result<Self, CnbError> {
        let url = Url::parse(base.trim()).map_err(|err| CnbError::Validation {
            message: format!("CNB 地址无效：{err}"),
        })?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(CnbError::Validation {
                message: "CNB 地址必须是 http(s)".to_string(),
            });
        }
        self.base_url = url;
        Ok(self)
    }
}

/// 线程安全的 CNB 发布页客户端；克隆只共享内部的 `reqwest::Client` 与限速状态。
pub struct CnbReleaseClient {
    http: reqwest::Client,
    config: CnbConfig,
    next_slot: Mutex<Instant>,
}

impl std::fmt::Debug for CnbReleaseClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CnbReleaseClient")
            .field("base_url", &self.config.base_url)
            .finish()
    }
}

impl CnbReleaseClient {
    pub fn new(config: CnbConfig) -> Result<Self, CnbError> {
        if !matches!(config.base_url.scheme(), "http" | "https") {
            return Err(CnbError::Validation {
                message: "base_url 必须是 http(s)".to_string(),
            });
        }
        let http = reqwest::Client::builder()
            .user_agent(&config.user_agent)
            .timeout(config.request_timeout)
            .redirect(reqwest::redirect::Policy::limited(10))
            .build()
            .map_err(|err| CnbError::Network {
                kind: network_kind(&err),
                message: error_chain(&err),
            })?;
        Ok(Self {
            http,
            config,
            next_slot: Mutex::new(Instant::now()),
        })
    }

    pub fn config(&self) -> &CnbConfig {
        &self.config
    }

    /// 查最新发布：`GET {base}/{org}/{repo}/-/releases/latest` 跟随 307 落到发布详情页，
    /// 从内嵌的 `__NEXT_DATA__` 解析 release；404 或未落到详情页（例如尚无发布）返回 `Ok(None)`。
    pub async fn latest_release(&self, org: &str, repo: &str) -> Result<Option<Release>, CnbError> {
        let org = validate_slug(org, "org")?;
        let repo = validate_slug(repo, "repo")?;
        let url = self.base_join(&format!("{org}/{repo}/-/releases/latest"))?;
        let response = match self.send(Method::GET, url, None, None).await {
            Ok(response) => response,
            Err(CnbError::NotFound) => return Ok(None),
            Err(err) => return Err(err),
        };
        let final_url = response.url().clone();
        let Some(tag_from_url) = tag_from_release_page_url(&final_url, &org, &repo) else {
            // 没有可用的最新发布（入口没有重定向到详情页）：按「无更新」降级。
            return Ok(None);
        };
        let body = read_body(response, MAX_PAGE_BYTES).await?;
        let html = std::str::from_utf8(&body).map_err(|_| CnbError::Decode {
            message: "发布页不是有效的 UTF-8 文本".to_string(),
        })?;
        let release = parse_release_page(html, &org, &repo, &tag_from_url, &self.config.base_url)?;
        Ok(Some(release))
    }

    /// 下载发布资产（可跟随 CNB 302 到 `asset.cnb.cool` 签名地址）。返回写入字节数。
    pub async fn download(
        &self,
        url: &Url,
        destination: &Path,
        cancel: Option<&CancelToken>,
    ) -> Result<u64, CnbError> {
        use tokio::io::AsyncWriteExt as _;

        let mut response = self
            .send(
                Method::GET,
                url.clone(),
                Some(self.config.download_timeout),
                cancel,
            )
            .await?;

        let mut file = tokio::fs::File::create(destination)
            .await
            .map_err(|err| CnbError::Io {
                message: err.to_string(),
            })?;

        let mut total = 0u64;
        loop {
            let chunk = match cancel {
                Some(token) => tokio::select! {
                    _ = token.cancelled() => return Err(CnbError::Cancelled),
                    chunk = response.chunk() => chunk,
                },
                None => response.chunk().await,
            };
            let Some(chunk) = chunk.map_err(|err| CnbError::Network {
                kind: network_kind(&err),
                message: error_chain(&err),
            })?
            else {
                break;
            };
            file.write_all(&chunk).await.map_err(|err| CnbError::Io {
                message: err.to_string(),
            })?;
            total = total.saturating_add(chunk.len() as u64);
        }

        file.flush().await.map_err(|err| CnbError::Io {
            message: err.to_string(),
        })?;
        Ok(total)
    }

    // ---------------------------------------------------------------- 传输

    async fn send(
        &self,
        method: Method,
        url: Url,
        timeout: Option<Duration>,
        cancel: Option<&CancelToken>,
    ) -> Result<reqwest::Response, CnbError> {
        let mut last_error: Option<CnbError> = None;

        for attempt in 0..=self.config.max_retries {
            if cancel.is_some_and(CancelToken::is_cancelled) {
                return Err(CnbError::Cancelled);
            }
            let slot = self.reserve_slot();
            let now = Instant::now();
            if slot > now && !sleep_or_cancel(slot - now, cancel).await {
                return Err(CnbError::Cancelled);
            }

            let mut request = self.http.request(method.clone(), url.clone());
            if let Some(timeout) = timeout {
                request = request.timeout(timeout);
            }

            let response = match cancel {
                Some(token) => tokio::select! {
                    _ = token.cancelled() => return Err(CnbError::Cancelled),
                    response = request.send() => response,
                },
                None => request.send().await,
            };

            match response {
                Ok(response) => {
                    if response.status().is_success() {
                        return Ok(response);
                    }
                    let error = error_for_response(response).await;
                    if error.is_retryable() && attempt < self.config.max_retries {
                        let delay = self.retry_delay(&error, attempt);
                        let too_long = matches!(error, CnbError::RateLimited { .. })
                            && delay > MAX_RATE_LIMIT_WAIT;
                        if !too_long {
                            if !sleep_or_cancel(delay, cancel).await {
                                return Err(CnbError::Cancelled);
                            }
                            last_error = Some(error);
                            continue;
                        }
                    }
                    return Err(error);
                }
                Err(err) => {
                    let network = CnbError::Network {
                        kind: network_kind(&err),
                        message: error_chain(&err),
                    };
                    if attempt < self.config.max_retries {
                        let delay = self.retry_delay(&network, attempt);
                        if !sleep_or_cancel(delay, cancel).await {
                            return Err(CnbError::Cancelled);
                        }
                        last_error = Some(network);
                        continue;
                    }
                    return Err(network);
                }
            }
        }

        Err(last_error.unwrap_or(CnbError::Unexpected {
            status: 0,
            message: "重试次数耗尽".to_string(),
        }))
    }

    fn retry_delay(&self, error: &CnbError, attempt: u32) -> Duration {
        if let CnbError::RateLimited {
            retry_after: Some(wait),
        } = error
        {
            return *wait;
        }
        let factor = 2u32.saturating_pow(attempt.min(6));
        (self.config.retry_base_delay * factor).min(MAX_NETWORK_BACKOFF)
    }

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

    fn base_join(&self, path: &str) -> Result<Url, CnbError> {
        self.config
            .base_url
            .join(path)
            .map_err(|err| CnbError::Validation {
                message: format!("URL 构造失败：{err}"),
            })
    }
}

async fn error_for_response(response: reqwest::Response) -> CnbError {
    let status = response.status();
    let retry_after = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(crate::http::retry_after);
    let message = response
        .text()
        .await
        .map(|text| truncate(&text, 300))
        .unwrap_or_default();

    match status {
        StatusCode::UNAUTHORIZED => CnbError::Unauthorized,
        StatusCode::FORBIDDEN => CnbError::Forbidden { message },
        StatusCode::NOT_FOUND => CnbError::NotFound,
        StatusCode::TOO_MANY_REQUESTS => CnbError::RateLimited { retry_after },
        status if status.is_server_error() => CnbError::Server {
            status: status.as_u16(),
        },
        status => CnbError::Unexpected {
            status: status.as_u16(),
            message,
        },
    }
}

async fn read_body(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, CnbError> {
    let mut body = Vec::new();
    loop {
        let chunk = response.chunk().await.map_err(|err| CnbError::Network {
            kind: network_kind(&err),
            message: error_chain(&err),
        })?;
        let Some(chunk) = chunk else {
            break;
        };
        if body.len().saturating_add(chunk.len()) > limit {
            return Err(CnbError::Decode {
                message: "发布页内容超过大小上限".to_string(),
            });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// 从发布页最终 URL（`/{org}/{repo}/-/releases/tag/{tag}`）提取 tag。
fn tag_from_release_page_url(url: &Url, org: &str, repo: &str) -> Option<String> {
    let prefix = format!("/{org}/{repo}/-/releases/tag/");
    let rest = url.path().strip_prefix(&prefix)?;
    let tag = rest.trim_matches('/');
    if tag.is_empty() {
        None
    } else {
        Some(tag.to_string())
    }
}

/// 解析 CNB 发布详情页 HTML 内嵌的 `__NEXT_DATA__` JSON，映射为 `Release`。
fn parse_release_page(
    html: &str,
    org: &str,
    repo: &str,
    fallback_tag: &str,
    base_url: &Url,
) -> Result<Release, CnbError> {
    let json = extract_next_data(html).ok_or_else(|| CnbError::Decode {
        message: "发布页缺少 __NEXT_DATA__".to_string(),
    })?;
    let root: Value = serde_json::from_str(json).map_err(|err| CnbError::Decode {
        message: format!("发布页数据解析失败：{err}"),
    })?;
    let page_props = root
        .pointer("/props/pageProps")
        .ok_or_else(|| CnbError::Decode {
            message: "发布页缺少 pageProps".to_string(),
        })?;
    let release = page_props
        .pointer("/releasesDetailData/release")
        .filter(|value| value.is_object())
        .ok_or_else(|| CnbError::Decode {
            message: "发布页缺少 release 详情".to_string(),
        })?;

    let tag_name = release
        .get("tagRef")
        .and_then(Value::as_str)
        .and_then(|value| value.strip_prefix("refs/tags/"))
        .filter(|value| !value.is_empty())
        .or_else(|| {
            page_props
                .get("tagName")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
        })
        .map(str::to_string)
        .unwrap_or_else(|| fallback_tag.to_string());

    let name = release
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let body = release
        .get("body")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let prerelease = release
        .get("isPrerelease")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let draft = release
        .get("isDraft")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let published_at = release
        .get("publishedAt")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let assets = release
        .get("assets")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| parse_asset(item, org, repo, &tag_name, base_url))
                .collect()
        })
        .unwrap_or_default();

    Ok(Release {
        tag_name,
        name,
        body,
        prerelease,
        draft,
        published_at,
        assets,
    })
}

fn parse_asset(
    item: &Value,
    org: &str,
    repo: &str,
    tag: &str,
    base_url: &Url,
) -> Option<ReleaseAsset> {
    let name = item
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_string();
    let path = item
        .get("path")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("/{org}/{repo}/-/releases/download/{tag}/{name}"));
    let url = if path.starts_with("http://") || path.starts_with("https://") {
        Url::parse(&path).ok()?
    } else {
        base_url.join(&path).ok()?
    };
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let size = item.get("sizeInByte").and_then(Value::as_u64);
    let digest = match (
        item.get("hashAlgo").and_then(Value::as_str),
        item.get("hashValue").and_then(Value::as_str),
    ) {
        (Some(algo), Some(value))
            if algo.eq_ignore_ascii_case("sha256") && !value.trim().is_empty() =>
        {
            Some(format!("sha256:{}", value.trim().to_ascii_lowercase()))
        }
        _ => None,
    };
    Some(ReleaseAsset {
        name,
        browser_download_url: url.to_string(),
        size,
        digest,
    })
}

/// 取 `<script id="__NEXT_DATA__" ...>...</script>` 里的 JSON 文本。
fn extract_next_data(html: &str) -> Option<&str> {
    ["id=\"__NEXT_DATA__\"", "id='__NEXT_DATA__'"]
        .into_iter()
        .find_map(|marker| {
            let start = html.find(marker)?;
            let open_end = html[start..].find('>')? + start;
            let rest = &html[open_end + 1..];
            let close = rest.find("</script>")?;
            Some(rest[..close].trim())
        })
}

fn validate_slug(value: &str, what: &'static str) -> Result<String, CnbError> {
    let valid = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if valid {
        Ok(value.to_string())
    } else {
        Err(CnbError::Validation {
            message: format!("{what} 含非法字符：{value:?}"),
        })
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    text.chars().take(max_chars).collect::<String>() + "…"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://cnb.cool/").expect("base url")
    }

    fn page(json: Value) -> String {
        format!(
            r#"<!DOCTYPE html><html><body><script id="__NEXT_DATA__" type="application/json">{json}</script></body></html>"#
        )
    }

    fn release_json(overrides: Value) -> Value {
        let mut release = serde_json::json!({
            "tagRef": "refs/tags/v99.0.0",
            "title": "riman v99",
            "body": "line1\nline2",
            "isPrerelease": false,
            "isDraft": false,
            "isLatest": true,
            "publishedAt": "2026-12-17T00:00:00Z",
            "assets": [{
                "name": "riman-99.0.0-windows-x64-setup.exe",
                "path": "/gkzhou/riman/-/releases/download/v99.0.0/riman-99.0.0-windows-x64-setup.exe",
                "sizeInByte": 1234,
                "hashAlgo": "sha256",
                "hashValue": "AABB"
            }]
        });
        if let (Some(target), Some(patch)) = (release.as_object_mut(), overrides.as_object()) {
            for (key, value) in patch {
                target.insert(key.clone(), value.clone());
            }
        }
        release
    }

    fn page_for(release: Value) -> String {
        page(serde_json::json!({
            "props": { "pageProps": {
                "tagName": "v99.0.0",
                "releasesDetailData": { "release": release }
            }}
        }))
    }

    #[test]
    fn parses_release_page_and_assets() {
        let html = page_for(release_json(serde_json::json!({})));
        let release =
            parse_release_page(&html, "gkzhou", "riman", "v99.0.0", &base()).expect("应解析成功");
        assert_eq!(release.tag_name, "v99.0.0");
        assert_eq!(release.name.as_deref(), Some("riman v99"));
        assert_eq!(release.body.as_deref(), Some("line1\nline2"));
        assert!(!release.prerelease);
        assert!(!release.draft);
        assert_eq!(
            release.published_at.as_deref(),
            Some("2026-12-17T00:00:00Z")
        );
        assert_eq!(release.assets.len(), 1);
        let asset = &release.assets[0];
        assert_eq!(asset.name, "riman-99.0.0-windows-x64-setup.exe");
        assert_eq!(
            asset.browser_download_url,
            "https://cnb.cool/gkzhou/riman/-/releases/download/v99.0.0/riman-99.0.0-windows-x64-setup.exe"
        );
        assert_eq!(asset.size, Some(1234));
        assert_eq!(asset.digest.as_deref(), Some("sha256:aabb"));
        assert_eq!(asset.sha256(), Some("aabb"));
    }

    #[test]
    fn falls_back_to_tag_name_and_synthesizes_asset_path() {
        let release = release_json(serde_json::json!({
            "tagRef": "main",
            "assets": [{ "name": "riman-linux-x64.AppImage" }]
        }));
        let html = page(serde_json::json!({
            "props": { "pageProps": {
                "tagName": "v1.2.3",
                "releasesDetailData": { "release": release }
            }}
        }));
        let parsed = parse_release_page(&html, "gkzhou", "riman", "v0.0.1", &base())
            .expect("应回退到 pageProps.tagName");
        assert_eq!(parsed.tag_name, "v1.2.3");
        assert_eq!(
            parsed.assets[0].browser_download_url,
            "https://cnb.cool/gkzhou/riman/-/releases/download/v1.2.3/riman-linux-x64.AppImage"
        );
        assert!(parsed.assets[0].digest.is_none());
        assert!(parsed.assets[0].size.is_none());

        let html = page_for(serde_json::json!({ "assets": [] }));
        let parsed = parse_release_page(&html, "gkzhou", "riman", "v1.2.3", &base())
            .expect("tagRef 缺 refs/tags/ 前缀时回退 pageProps.tagName");
        assert_eq!(parsed.tag_name, "v99.0.0");
    }

    #[test]
    fn ignores_non_sha256_or_empty_digest() {
        let release = release_json(serde_json::json!({
            "assets": [
                { "name": "a.exe", "hashAlgo": "md5", "hashValue": "abcd" },
                { "name": "b.exe", "hashAlgo": "sha256", "hashValue": "  " }
            ]
        }));
        let parsed = parse_release_page(&page_for(release), "gkzhou", "riman", "v99.0.0", &base())
            .expect("应解析成功");
        assert!(parsed.assets.iter().all(|asset| asset.digest.is_none()));
    }

    #[test]
    fn rejects_page_without_next_data_or_release() {
        let err = parse_release_page("<html></html>", "gkzhou", "riman", "v1", &base())
            .expect_err("缺 __NEXT_DATA__ 应失败");
        assert!(matches!(err, CnbError::Decode { .. }));
        assert_eq!(err.code(), "cnb.decode");

        let html = page(serde_json::json!({"props": {"pageProps": {"tagName": "v1"}}}));
        let err = parse_release_page(&html, "gkzhou", "riman", "v1", &base())
            .expect_err("缺 release 详情应失败");
        assert!(matches!(err, CnbError::Decode { .. }));
    }

    #[test]
    fn extracts_tag_from_release_page_url_only_for_matching_repo() {
        let url = Url::parse("https://cnb.cool/gkzhou/riman/-/releases/tag/v0.1.1").expect("url");
        assert_eq!(
            tag_from_release_page_url(&url, "gkzhou", "riman").as_deref(),
            Some("v0.1.1")
        );
        let list = Url::parse("https://cnb.cool/gkzhou/riman/-/releases").expect("url");
        assert!(tag_from_release_page_url(&list, "gkzhou", "riman").is_none());
        let other = Url::parse("https://cnb.cool/other/riman/-/releases/tag/v1").expect("url");
        assert!(tag_from_release_page_url(&other, "gkzhou", "riman").is_none());
    }

    #[test]
    fn validates_repository_slugs() {
        assert!(validate_slug("gkzhou", "org").is_ok());
        assert!(validate_slug("riman", "repo").is_ok());
        assert!(validate_slug("bad/name", "repo").is_err());
        assert!(validate_slug("", "org").is_err());
    }
}
