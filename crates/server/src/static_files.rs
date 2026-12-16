//! 前端构建产物托管：给 `rimsort serve` 的浏览器模式提供同源页面。
//!
//! 只做只读静态文件与 `/` → `index.html`；不列目录、不做 SPA 回退，未知路径一律 404。
//! `/api/**` 未知路径仍按 API 404 处理，避免静态回退吞掉接口错误。路径做百分号解码后
//! 拒绝 `.` / `..` / 反斜杠 / 盘符，再用 canonicalize 确认没有逃出静态根目录。

use std::path::{Path, PathBuf};

use axum::extract::State;
use axum::http::header::{ALLOW, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, HeaderValue};
use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};

use crate::state::AppState;

pub async fn serve(State(state): State<AppState>, method: Method, uri: Uri) -> Response {
    let Some(root) = state.static_dir() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let path = uri.path();
    if path == "/api" || path.starts_with("/api/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    if method != Method::GET && method != Method::HEAD {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            [(ALLOW, HeaderValue::from_static("GET, HEAD"))],
        )
            .into_response();
    }
    let Some(relative) = normalize_path(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let head = method == Method::HEAD;
    match tokio::task::spawn_blocking(move || read_static_file(&root, &relative)).await {
        Ok(Ok(file)) => file_response(file, head),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

struct StaticFile {
    bytes: Vec<u8>,
    content_type: &'static str,
    cache_control: &'static str,
}

fn file_response(file: StaticFile, head: bool) -> Response {
    let len = file.bytes.len();
    let body = if head {
        axum::body::Body::empty()
    } else {
        axum::body::Body::from(file.bytes)
    };
    let mut response = Response::new(body);
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(file.content_type));
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static(file.cache_control));
    response.headers_mut().insert(
        axum::http::header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if head && let Ok(value) = HeaderValue::from_str(&len.to_string()) {
        response.headers_mut().insert(CONTENT_LENGTH, value);
    }
    response
}

fn read_static_file(root: &Path, relative: &Path) -> std::io::Result<StaticFile> {
    let canonical_root = root.canonicalize()?;
    let candidate = canonical_root.join(relative).canonicalize()?;
    if !candidate.starts_with(&canonical_root) || !candidate.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "static file not found",
        ));
    }
    let bytes = std::fs::read(&candidate)?;
    let (content_type, cache_control) = metadata_for(relative);
    Ok(StaticFile {
        bytes,
        content_type,
        cache_control,
    })
}

/// 把请求路径映射为静态根下的相对路径；非法或可能越界的路径返回 `None`。
fn normalize_path(path: &str) -> Option<PathBuf> {
    let raw = path.strip_prefix('/')?;
    if raw.is_empty() {
        return Some(PathBuf::from("index.html"));
    }
    let decoded = percent_decode(raw)?;
    let text = std::str::from_utf8(&decoded).ok()?;
    if text.contains('\0') || text.contains('\\') {
        return None;
    }
    let mut relative = PathBuf::new();
    for segment in text.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return None;
        }
        // Windows 盘符 / NTFS 备用数据流与所有控制字符都不该出现在静态资源名里。
        if segment.contains(':') || segment.chars().any(char::is_control) {
            return None;
        }
        relative.push(segment);
    }
    Some(relative)
}

fn percent_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = hex_value(*bytes.get(index + 1)?)?;
            let low = hex_value(*bytes.get(index + 2)?)?;
            out.push((high << 4) | low);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    Some(out)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn metadata_for(relative: &Path) -> (&'static str, &'static str) {
    let is_index = relative == Path::new("index.html");
    let content_type = match relative
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("html") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("ico") => "image/x-icon",
        Some("wasm") => "application/wasm",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };
    // 带内容哈希的 assets 可长缓存；入口页必须每次回源，否则升级后还加载旧 JS。
    let cache_control = if is_index || relative.extension().is_none() {
        "no-cache"
    } else if relative
        .components()
        .any(|component| component.as_os_str() == "assets")
    {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (content_type, cache_control)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_root_and_nested_assets() {
        assert_eq!(normalize_path("/"), Some(PathBuf::from("index.html")));
        assert_eq!(
            normalize_path("/assets/index-aYkEDs4m.js"),
            Some(PathBuf::from("assets/index-aYkEDs4m.js"))
        );
        assert_eq!(
            normalize_path("/assets/a%20b.css"),
            Some(PathBuf::from("assets/a b.css"))
        );
    }

    #[test]
    fn rejects_traversal_and_windows_special_segments() {
        for path in [
            "/assets/../secret",
            "/%2e%2e/secret",
            "/assets/%2e%2e/%2e%2e/C:/Windows/win.ini",
            "/assets%5csecret",
            "//etc/passwd",
            "/assets/",
            "/assets/.",
            "/C:/temp.txt",
            "/assets/a%00.js",
            "/assets/%zz.js",
        ] {
            assert_eq!(normalize_path(path), None, "应拒绝：{path}");
        }
    }

    #[test]
    fn picks_content_types_and_cache_policy() {
        assert_eq!(
            metadata_for(Path::new("index.html")),
            ("text/html; charset=utf-8", "no-cache")
        );
        assert_eq!(
            metadata_for(Path::new("assets/app.js")),
            (
                "text/javascript; charset=utf-8",
                "public, max-age=31536000, immutable"
            )
        );
        assert_eq!(
            metadata_for(Path::new("favicon.ico")),
            ("image/x-icon", "no-cache")
        );
    }
}
