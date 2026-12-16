//! CORS：让 Tauri webview 的跨源 `fetch` 能打到本地回环 server。
//!
//! webview 文档页在 `http://tauri.localhost`（Windows）/ `tauri://localhost`（macOS、Linux），
//! 而 server 在 `http://127.0.0.1:<随机端口>`——不同源，浏览器先发 `OPTIONS` 预检，
//! 预检不带自定义头，必须在 token 中间件之前放行，且响应要带 `Access-Control-Allow-Origin`
//! 等头；普通请求与 SSE 同样要带 `Access-Control-Allow-Origin`。
//!
//! 没有引入 `tower-http`：只需要白名单 Origin + 预检，逻辑不到 60 行（AGENTS §5.1 新依赖
//! 须先说明理由），等真有 cookie / 凭证需求再换。

use axum::extract::Request;
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN,
    ACCESS_CONTROL_MAX_AGE, ACCESS_CONTROL_REQUEST_HEADERS, ACCESS_CONTROL_REQUEST_METHOD,
    HeaderMap, HeaderName, HeaderValue, ORIGIN, VARY,
};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::token;

/// 允许的 webview 文档源：打包态（Tauri 2 各平台）+ `tauri dev` 的 Vite 端口。
const ALLOWED_ORIGINS: &[&str] = &[
    "http://tauri.localhost",
    "https://tauri.localhost",
    "tauri://localhost",
    "http://localhost:1420",
    "http://127.0.0.1:1420",
];

/// 预检响应里声明的允许方法。`DELETE` 目前没用上，留给后续实例 / 规则删除端点。
const ALLOWED_METHODS: &str = "GET, POST, PUT, PATCH, DELETE, OPTIONS";

/// 预检里允许的请求头（小写比较）。
const ALLOWED_HEADERS: &[&str] = &["content-type", "accept", token::HEADER];

const PREFLIGHT_MAX_AGE_SECS: &str = "600";

fn origin_of(headers: &HeaderMap) -> Option<String> {
    headers
        .get(ORIGIN)
        .and_then(|value| value.to_str().ok())
        .filter(|origin| ALLOWED_ORIGINS.contains(origin))
        .map(str::to_string)
}

/// 请求方要的头里挑出白名单允许的（保持小写、逗号分隔）。
fn allowed_request_headers(headers: &HeaderMap) -> String {
    let requested = headers
        .get(ACCESS_CONTROL_REQUEST_HEADERS)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();

    let mut allowed: Vec<String> = Vec::new();
    for name in requested
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let lower = name.to_ascii_lowercase();
        if ALLOWED_HEADERS.contains(&lower.as_str()) && !allowed.contains(&lower) {
            allowed.push(lower);
        }
    }
    if allowed.is_empty() {
        ALLOWED_HEADERS.join(", ")
    } else {
        allowed.join(", ")
    }
}

fn append_vary(headers: &mut HeaderMap, value: &str) {
    let existing = headers
        .get(VARY)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if existing
        .split(',')
        .any(|item| item.trim().eq_ignore_ascii_case(value))
    {
        return;
    }
    let combined = if existing.is_empty() {
        value.to_string()
    } else {
        format!("{existing}, {value}")
    };
    if let Ok(parsed) = HeaderValue::from_str(&combined) {
        headers.insert(VARY, parsed);
    }
}

/// 外层中间件：白名单 Origin 的预检直接 204；其余请求放行并给响应补 CORS 头。
pub async fn apply(request: Request, next: Next) -> Response {
    let Some(origin) = origin_of(request.headers()) else {
        return next.run(request).await;
    };

    let is_preflight = request.method() == Method::OPTIONS
        && request
            .headers()
            .contains_key(ACCESS_CONTROL_REQUEST_METHOD);
    if is_preflight {
        let mut headers = HeaderMap::new();
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, origin_value(&origin));
        headers.insert(
            ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static(ALLOWED_METHODS),
        );
        let allow_headers = allowed_request_headers(request.headers());
        if let Ok(value) = HeaderValue::from_str(&allow_headers) {
            headers.insert(ACCESS_CONTROL_ALLOW_HEADERS, value);
        }
        headers.insert(
            ACCESS_CONTROL_MAX_AGE,
            HeaderValue::from_static(PREFLIGHT_MAX_AGE_SECS),
        );
        for item in [
            "Origin",
            "Access-Control-Request-Method",
            "Access-Control-Request-Headers",
        ] {
            append_vary(&mut headers, item);
        }
        return (StatusCode::NO_CONTENT, headers).into_response();
    }

    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, origin_value(&origin));
    headers.insert(
        HeaderName::from_static("access-control-expose-headers"),
        HeaderValue::from_static("content-type"),
    );
    append_vary(headers, "Origin");
    response
}

fn origin_value(origin: &str) -> HeaderValue {
    HeaderValue::from_str(origin).expect("白名单 Origin 都是合法 ASCII 头值")
}
