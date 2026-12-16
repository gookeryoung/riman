//! Rentry.co 导入 / 上传适配（ADR 0001 P3）。
//!
//! 对齐 Python 版 `app/utils/rentry/wrapper.py` 的行为：
//! - 导入只接受 `https://rentry.co/<名称>`；配置了授权码时请求 `/raw` 并带
//!   `rentry-auth`，未配置时请求 `/edit`；
//! - 从正文提取 `packageid: ...`（大小写不敏感，允许 `{...}` 包裹）与
//!   `?id=<数字>`；
//! - 上传先 GET 根页取 `csrftoken` cookie，再 POST `/api/new` 提交表单并携带
//!   `Referer` / `rentry-auth` / cookie；
//! - 授权码只出现在请求头里，错误消息与日志不包含授权码（H12）。

use std::fmt;
use std::time::Duration;

use reqwest::header::{COOKIE, HeaderMap, REFERER, SET_COOKIE};
use reqwest::redirect::Policy;
use reqwest::{Client, StatusCode, Url};
use serde::Serialize;

use crate::secret::SecretToken;

/// 官方根地址（不含末尾斜杠，与 Python `BASE_URL` 一致）。
pub const DEFAULT_BASE_URL: &str = "https://rentry.co";
/// 授权码请求头名称（与 Python `_HEADERS` 一致）。
pub const AUTH_HEADER: &str = "rentry-auth";

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_ERROR_CHARS: usize = 300;

/// 导入结果：正文里的两类 id，各按出现顺序保留（可能重复，与 Python
/// `re.findall` 口径一致）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RentryImport {
    pub package_ids: Vec<String>,
    pub published_file_ids: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum RentryError {
    #[error("无效的 Rentry 链接：{0}")]
    InvalidLink(String),
    #[error("Rentry 请求参数无效：{message}")]
    Validation { message: String },
    #[error("Rentry 网络请求失败：{message}")]
    Network { message: String },
    #[error("Rentry 返回 HTTP {status}")]
    HttpStatus { status: u16 },
    #[error("Rentry 响应解析失败：{message}")]
    Decode { message: String },
    #[error("Rentry 上传失败：{message}")]
    UploadRejected { message: String },
    #[error("Rentry 返回的链接无效")]
    InvalidResultUrl,
}

impl RentryError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidLink(_) => "rentry.invalid_link",
            Self::Validation { .. } => "rentry.validation",
            Self::Network { .. } => "rentry.network",
            Self::HttpStatus { .. } => "rentry.http_status",
            Self::Decode { .. } => "rentry.decode",
            Self::UploadRejected { .. } => "rentry.upload_rejected",
            Self::InvalidResultUrl => "rentry.invalid_url",
        }
    }
}

/// 客户端配置。`base_url` 供测试指向本地 stub；生产用官方根地址。
#[derive(Clone)]
pub struct RentryConfig {
    pub base_url: Url,
    pub auth_code: Option<SecretToken>,
    pub user_agent: String,
    pub request_timeout: Duration,
}

impl fmt::Debug for RentryConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RentryConfig")
            .field("base_url", &self.base_url)
            .field("auth_code", &self.auth_code)
            .field("user_agent", &self.user_agent)
            .field("request_timeout", &self.request_timeout)
            .finish()
    }
}

impl Default for RentryConfig {
    fn default() -> Self {
        Self {
            base_url: Url::parse(DEFAULT_BASE_URL).expect("默认 Rentry 地址应合法"),
            auth_code: None,
            user_agent: crate::http::user_agent(),
            request_timeout: DEFAULT_TIMEOUT,
        }
    }
}

impl RentryConfig {
    pub fn new() -> Self {
        Self::default()
    }

    /// 从字符串解析根地址（server 装配用）；强制 http(s) 且以 `/` 结尾。
    pub fn with_base_url_str(mut self, base: &str) -> Result<Self, RentryError> {
        let mut url = Url::parse(base.trim()).map_err(|err| RentryError::Validation {
            message: format!("Rentry 根地址无效：{err}"),
        })?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(RentryError::Validation {
                message: "Rentry 根地址必须是 http(s)".to_string(),
            });
        }
        url.set_query(None);
        url.set_fragment(None);
        if !url.path().ends_with('/') {
            let path = format!("{}/", url.path());
            url.set_path(&path);
        }
        self.base_url = url;
        Ok(self)
    }

    pub fn with_auth_code(mut self, auth_code: SecretToken) -> Self {
        self.auth_code = (!auth_code.is_empty()).then_some(auth_code);
        self
    }
}

/// Rentry 客户端；克隆只共享内部 `reqwest::Client`。
#[derive(Clone)]
pub struct RentryClient {
    http: Client,
    config: RentryConfig,
}

impl fmt::Debug for RentryClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RentryClient")
            .field("config", &self.config)
            .finish()
    }
}

impl RentryClient {
    pub fn new(config: RentryConfig) -> Result<Self, RentryError> {
        if !matches!(config.base_url.scheme(), "http" | "https") {
            return Err(RentryError::Validation {
                message: "Rentry 根地址必须是 http(s)".to_string(),
            });
        }
        let allowed_host = config
            .base_url
            .host_str()
            .map(str::to_ascii_lowercase)
            .ok_or_else(|| RentryError::Validation {
                message: "Rentry 根地址缺少主机名".to_string(),
            })?;
        // 自定义 `rentry-auth` 不在 reqwest 的敏感头名单里；只允许同主机重定向，
        // 防止授权码被带到别的域名。
        let policy = Policy::custom(move |attempt| {
            if attempt.previous().len() >= 5 {
                return attempt.error("Rentry 重定向次数过多");
            }
            let same_host = attempt
                .url()
                .host_str()
                .is_some_and(|host| host.eq_ignore_ascii_case(&allowed_host));
            if same_host {
                attempt.follow()
            } else {
                attempt.stop()
            }
        });
        let http = Client::builder()
            .user_agent(&config.user_agent)
            .timeout(config.request_timeout)
            .redirect(policy)
            .build()
            .map_err(|err| RentryError::Network {
                message: redact_error(err, config.auth_code.as_ref()),
            })?;
        Ok(Self { http, config })
    }

    pub fn config(&self) -> &RentryConfig {
        &self.config
    }

    /// 拉取并解析一个 Rentry 链接。
    pub async fn import(&self, link: &str) -> Result<RentryImport, RentryError> {
        let slug = validate_link(link)?;
        let suffix = if self.config.auth_code.is_some() {
            "raw"
        } else {
            "edit"
        };
        let url = self
            .config
            .base_url
            .join(&format!("{slug}/{suffix}"))
            .map_err(|err| RentryError::Validation {
                message: format!("拼接 Rentry 请求地址失败：{err}"),
            })?;
        let mut request = self.http.get(url);
        if let Some(auth) = &self.config.auth_code {
            request = request
                .header(REFERER, self.referer())
                .header(AUTH_HEADER, auth.expose());
        }
        let response = request
            .send()
            .await
            .map_err(|err| self.network_error(err))?;
        let status = response.status();
        if status != StatusCode::OK {
            return Err(RentryError::HttpStatus {
                status: status.as_u16(),
            });
        }
        let content = response
            .text()
            .await
            .map_err(|err| self.network_error(err))?;
        Ok(parse_rentry_content(&content))
    }

    /// 上传纯文本页面，返回 `https://rentry.co/...` 链接。
    pub async fn upload(&self, text: &str) -> Result<String, RentryError> {
        if text.is_empty() {
            return Err(RentryError::Validation {
                message: "上传内容不能为空".to_string(),
            });
        }

        let csrf_response = self
            .http
            .get(self.config.base_url.clone())
            .send()
            .await
            .map_err(|err| self.network_error(err))?;
        let status = csrf_response.status();
        if !status.is_success() {
            return Err(RentryError::HttpStatus {
                status: status.as_u16(),
            });
        }
        let cookies = collect_cookies(csrf_response.headers());
        let csrf = cookies
            .iter()
            .rev()
            .find(|(name, _)| name == "csrftoken")
            .map(|(_, value)| value.clone())
            .ok_or_else(|| RentryError::Decode {
                message: "根页响应未包含 csrftoken cookie".to_string(),
            })?;
        let cookie_header = cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ");
        let post_url =
            self.config
                .base_url
                .join("api/new")
                .map_err(|err| RentryError::Validation {
                    message: format!("拼接 Rentry 上传地址失败：{err}"),
                })?;
        let mut request = self
            .http
            .post(post_url)
            .header(REFERER, self.referer())
            .header(COOKIE, cookie_header)
            .form(&[("csrfmiddlewaretoken", csrf.as_str()), ("text", text)]);
        if let Some(auth) = &self.config.auth_code {
            request = request.header(AUTH_HEADER, auth.expose());
        }
        let response = request
            .send()
            .await
            .map_err(|err| self.network_error(err))?;
        let http_status = response.status();
        let body = response
            .text()
            .await
            .map_err(|err| self.network_error(err))?;
        let json: serde_json::Value = match serde_json::from_str(&body) {
            Ok(value) => value,
            Err(_) if !http_status.is_success() => {
                return Err(RentryError::HttpStatus {
                    status: http_status.as_u16(),
                });
            }
            Err(err) => {
                return Err(RentryError::Decode {
                    message: format!("Rentry 返回非 JSON 响应：{err}"),
                });
            }
        };
        if !is_success_status(&json) {
            return Err(RentryError::UploadRejected {
                message: upload_error_message(&json, self.config.auth_code.as_ref()),
            });
        }
        let url = json
            .get("url")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RentryError::Decode {
                message: "上传响应缺少 url".to_string(),
            })?;
        validate_result_url(url)?;
        Ok(url.to_string())
    }

    fn referer(&self) -> String {
        self.config
            .base_url
            .as_str()
            .trim_end_matches('/')
            .to_string()
    }

    fn network_error(&self, err: reqwest::Error) -> RentryError {
        RentryError::Network {
            message: redact_error(err, self.config.auth_code.as_ref()),
        }
    }
}

/// 校验 Rentries 链接并返回链接里的 slug。
///
/// 只接受 `https://rentry.co/<slug>`（可带末尾 `/raw` / `/edit` 与 `/`）；
/// 拒绝其他主机、非 https、查询参数 / 片段以及可疑路径。
pub fn validate_link(link: &str) -> Result<String, RentryError> {
    let trimmed = link.trim();
    if trimmed.is_empty() {
        return Err(RentryError::InvalidLink(
            "链接不能为空，请输入 https://rentry.co/<名称> 链接".to_string(),
        ));
    }
    let url = Url::parse(trimmed).map_err(|_| {
        RentryError::InvalidLink("请输入完整的 https://rentry.co/<名称> 链接".to_string())
    })?;
    if url.scheme() != "https"
        || url.host_str() != Some("rentry.co")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return Err(RentryError::InvalidLink(
            "只接受 https://rentry.co/ 下的链接".to_string(),
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(RentryError::InvalidLink(
            "Rentry 链接不支持查询参数或锚点".to_string(),
        ));
    }
    let segments: Vec<&str> = url
        .path()
        .trim_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    let slug = match segments.as_slice() {
        [slug] => *slug,
        [slug, "raw" | "edit"] => *slug,
        _ => {
            return Err(RentryError::InvalidLink(
                "链接应为 https://rentry.co/<名称>".to_string(),
            ));
        }
    };
    let valid = !slug.is_empty()
        && slug != "."
        && slug != ".."
        && slug.len() <= 128
        && slug
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'));
    if !valid {
        return Err(RentryError::InvalidLink(
            "Rentry 链接名称包含不支持的字符".to_string(),
        ));
    }
    Ok(slug.to_string())
}

/// 从 Rentry 正文提取两类 id；保序、保留重复，与 Python `re.findall` 一致。
pub fn parse_rentry_content(content: &str) -> RentryImport {
    RentryImport {
        package_ids: find_package_ids(content),
        published_file_ids: find_published_file_ids(content),
    }
}

fn find_package_ids(content: &str) -> Vec<String> {
    const NEEDLE: &[u8] = b"packageid:";
    let bytes = content.as_bytes();
    let mut found = Vec::new();
    let mut index = 0usize;
    while index + NEEDLE.len() <= bytes.len() {
        if bytes[index..index + NEEDLE.len()].eq_ignore_ascii_case(NEEDLE) {
            let after_colon = index + NEEDLE.len();
            // NEEDLE 全为 ASCII，匹配位置必是 UTF-8 字符边界。
            let rest = &content[after_colon..];
            let trimmed = rest.trim_start();
            let whitespace_len = rest.len() - trimmed.len();
            let value_len: usize = trimmed
                .chars()
                .take_while(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '.'))
                .map(char::len_utf8)
                .sum();
            if value_len > 0 {
                found.push(trimmed[..value_len].to_string());
                index = after_colon + whitespace_len + value_len;
                continue;
            }
        }
        index += 1;
    }
    found
}

fn find_published_file_ids(content: &str) -> Vec<String> {
    const NEEDLE: &[u8] = b"?id=";
    let bytes = content.as_bytes();
    let mut found = Vec::new();
    let mut index = 0usize;
    while index + NEEDLE.len() <= bytes.len() {
        if &bytes[index..index + NEEDLE.len()] == NEEDLE {
            let start = index + NEEDLE.len();
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > start {
                found.push(content[start..end].to_string());
                index = end;
                continue;
            }
        }
        index += 1;
    }
    found
}

fn collect_cookies(headers: &HeaderMap) -> Vec<(String, String)> {
    let mut cookies = Vec::new();
    for value in headers.get_all(SET_COOKIE).iter() {
        let Ok(text) = value.to_str() else { continue };
        let first = text.split(';').next().unwrap_or_default().trim();
        let Some((name, value)) = first.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if !name.is_empty() {
            cookies.push((name.to_string(), value.trim().to_string()));
        }
    }
    cookies
}

fn is_success_status(json: &serde_json::Value) -> bool {
    match json.get("status") {
        Some(serde_json::Value::String(text)) => text.trim() == "200",
        Some(serde_json::Value::Number(number)) => number.as_u64() == Some(200),
        _ => false,
    }
}

fn upload_error_message(json: &serde_json::Value, auth_code: Option<&SecretToken>) -> String {
    let content = json
        .get("content")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .trim();
    let errors = json
        .get("errors")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .trim();
    let mut parts = Vec::new();
    if !content.is_empty() {
        parts.push(content.to_string());
    }
    if !errors.is_empty() {
        parts.push(errors.to_string());
    }
    let raw = if parts.is_empty() {
        "Rentry 拒绝了上传请求".to_string()
    } else {
        parts.join("；")
    };
    let redacted = redact_text(&raw, auth_code);
    truncate_chars(&redacted, MAX_ERROR_CHARS)
}

fn validate_result_url(text: &str) -> Result<(), RentryError> {
    let url = Url::parse(text).map_err(|_| RentryError::InvalidResultUrl)?;
    let host_ok = url
        .host_str()
        .is_some_and(|host| host == "rentry.co" || host.ends_with(".rentry.co"));
    if url.scheme() != "https" || !host_ok {
        return Err(RentryError::InvalidResultUrl);
    }
    Ok(())
}

fn redact_error(err: reqwest::Error, auth_code: Option<&SecretToken>) -> String {
    let text = err.without_url().to_string();
    truncate_chars(&redact_text(&text, auth_code), MAX_ERROR_CHARS)
}

fn redact_text(text: &str, auth_code: Option<&SecretToken>) -> String {
    match auth_code {
        Some(code) if !code.is_empty() => text.replace(code.expose(), "***"),
        _ => text.to_string(),
    }
}

fn truncate_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut truncated: String = text.chars().take(limit).collect();
    truncated.push_str("...");
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_only_rentry_co_https_links() {
        assert_eq!(
            validate_link("https://rentry.co/abc_1-2").unwrap(),
            "abc_1-2"
        );
        assert_eq!(validate_link(" https://rentry.co/abc/raw ").unwrap(), "abc");
        assert_eq!(validate_link("https://rentry.co/abc/edit/").unwrap(), "abc");

        for bad in [
            "",
            "http://rentry.co/abc",
            "https://evil.example/abc",
            "https://rentry.co.evil.example/abc",
            "https://rentry.co/",
            "https://rentry.co/abc/def",
            "https://rentry.co/abc?x=1",
            "https://rentry.co/abc#frag",
            "https://rentry.co/..",
            "https://rentry.co/a%2Fb",
            "https://user@rentry.co/abc",
            "https://rentry.co:8443/abc",
        ] {
            assert!(validate_link(bad).is_err(), "应拒绝：{bad}");
        }
    }

    #[test]
    fn parses_package_and_published_file_ids_in_order() {
        let content = concat!(
            "# RimWorld mod list\n",
            "{packageid: Bob.Tools}\n",
            "packageId:  Alice.Util\n",
            "PACKAGEID:Carol.Core\n",
            "!!! warning 4. [X](https://steamcommunity.com/sharedfiles/filedetails/?id=222) {packageid: Steam.Dup_steam}\n",
            "packageid: ??? 无有效值\n",
            "https://steamcommunity.com/sharedfiles/filedetails/?id=111&x=1\n",
            "?id=222"
        );
        let parsed = parse_rentry_content(content);
        assert_eq!(
            parsed.package_ids,
            vec!["Bob.Tools", "Alice.Util", "Carol.Core", "Steam.Dup_steam"]
        );
        assert_eq!(parsed.published_file_ids, vec!["222", "111", "222"]);
    }

    #[test]
    fn collects_cookies_from_set_cookie_headers() {
        let mut headers = HeaderMap::new();
        headers.append(
            SET_COOKIE,
            "csrftoken=abc123; Path=/; SameSite=Lax".parse().unwrap(),
        );
        headers.append(SET_COOKIE, "sessionid=xyz; HttpOnly".parse().unwrap());
        let cookies = collect_cookies(&headers);
        assert_eq!(
            cookies,
            vec![
                ("csrftoken".to_string(), "abc123".to_string()),
                ("sessionid".to_string(), "xyz".to_string())
            ]
        );
    }

    #[test]
    fn rejects_non_rentry_result_urls() {
        assert!(validate_result_url("https://rentry.co/abc").is_ok());
        assert!(validate_result_url("https://sub.rentry.co/abc").is_ok());
        assert!(validate_result_url("http://rentry.co/abc").is_err());
        assert!(validate_result_url("https://evilrentry.co/abc").is_err());
        assert!(validate_result_url("https://example.com/abc").is_err());
    }

    #[test]
    fn upload_errors_redact_auth_code() {
        let auth = SecretToken::new("top-secret-auth");
        let json = serde_json::json!({
            "status": "400",
            "content": "bad auth top-secret-auth",
            "errors": "try again"
        });
        let message = upload_error_message(&json, Some(&auth));
        assert!(message.contains("bad auth ***"));
        assert!(!message.contains("top-secret-auth"));
    }
}
