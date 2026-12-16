//! GitHub 外部集成接线：凭据状态与应用更新检查（ADR 0001 P3 / ADR 0006）。
//!
//! 凭据解析复用 `rimsort-integrations` 的 keyring → `settings.json` → 环境变量顺序；
//! HTTP 面只回布尔值 / 来源 / 掩码，绝不回显 token（H12）。更新检查没有 token 也能用
//! 公开的 Releases 接口（H19）。

use std::time::Duration;

use axum::Json;
use axum::extract::State;
use rimsort_core::{Paths, SettingsStore};
use rimsort_integrations::github::auth::{ResolvedToken, resolve_token};
use rimsort_integrations::github::{GitHubClient, GitHubConfig, GitHubError};
use rimsort_integrations::secret::system_store;
use rimsort_integrations::update::{UpdateError, check_for_app_update};
use serde::Serialize;

use crate::error::ApiError;
use crate::state::AppState;

const UPDATE_OWNER: &str = "RimSort";
const UPDATE_REPO: &str = "RimSort";
/// 与 Python 版一致：release notes 截断到 200 字符，避免响应体被长 changelog 撑大。
const RELEASE_NOTES_LIMIT: usize = 200;

/// 从设置里读 GitHub 相关字段；只读，不写盘。
pub(crate) struct GitHubSettings {
    pub(crate) username: String,
    pub(crate) token: String,
    pub(crate) update_check_enabled: bool,
}

pub(crate) fn load_github_settings(paths: &Paths) -> Result<GitHubSettings, String> {
    let loaded = SettingsStore::new(paths.clone())
        .load()
        .map_err(|error| format!("读取设置失败：{error}"))?;
    Ok(GitHubSettings {
        username: loaded.settings.github_username.trim().to_string(),
        token: loaded.settings.github_token.trim().to_string(),
        update_check_enabled: loaded.settings.github_update_check_enabled,
    })
}

pub(crate) fn resolve_github_token(
    settings: &GitHubSettings,
    env_token: Option<&str>,
) -> ResolvedToken {
    let store = system_store();
    resolve_token(
        store.as_ref(),
        &settings.username,
        Some(settings.token.as_str()),
        env_token,
    )
}

/// `GET /api/github/status` 的响应（前端 `GitHubStatus`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GitHubStatus {
    /// 任意来源解析到了非空 token；没有也能调用公开只读接口。
    pub token_configured: bool,
    /// `keyring` / `settings` / `environment` / `none`。
    pub token_source: &'static str,
    /// UI 展示用的掩码（如 `****cdef`）；没有 token 时为 `null`。
    pub token_masked: Option<String>,
    pub update_check_enabled: bool,
}

fn status_from(settings: Option<GitHubSettings>, env_token: Option<&str>) -> GitHubStatus {
    let settings = settings.unwrap_or(GitHubSettings {
        username: String::new(),
        token: String::new(),
        update_check_enabled: true,
    });
    let resolved = resolve_github_token(&settings, env_token);
    let token_masked = resolved
        .token
        .as_ref()
        .filter(|token| !token.is_empty())
        .map(|token| token.masked());
    GitHubStatus {
        token_configured: resolved.is_some(),
        token_source: resolved.source.as_str(),
        token_masked,
        update_check_enabled: settings.update_check_enabled,
    }
}

/// `GET /api/github/status`：只回能力与掩码，不回显 token（H12）。
pub async fn status(State(state): State<AppState>) -> Json<GitHubStatus> {
    let paths = state.paths().clone();
    let env_token = state.github_env_token();
    let result = tokio::task::spawn_blocking(move || {
        let settings = load_github_settings(&paths).ok();
        status_from(settings, env_token.as_deref())
    })
    .await
    .unwrap_or_else(|_| status_from(None, None));
    Json(result)
}

/// `POST /api/github/update/check` 的响应（前端 `UpdateCheckResult`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpdateCheckResult {
    pub available: bool,
    pub current_version: String,
    /// 仅在有更新时返回最新稳定版的 tag / 名称 / 发布时间 / 截断后的说明。
    pub latest_version: Option<String>,
    pub name: Option<String>,
    pub published_at: Option<String>,
    pub notes: Option<String>,
}

/// `POST /api/github/update/check`：查 RimSort 最新 release，只有比当前版本新才算可用。
///
/// 更新检查被设置关闭 `400`；GitHub 网络 / 限流 / 认证失败 `502 upstream_error`。
pub async fn check_update(
    State(state): State<AppState>,
) -> Result<Json<UpdateCheckResult>, ApiError> {
    let paths = state.paths().clone();
    let env_token = state.github_env_token();
    let base = state.github_base();
    let (settings, resolved) = tokio::task::spawn_blocking(move || {
        let settings = load_github_settings(&paths).map_err(ApiError::invalid_request)?;
        let resolved = resolve_github_token(&settings, env_token.as_deref());
        Ok::<_, ApiError>((settings, resolved))
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取 GitHub 设置失败：{error}")))??;

    if !settings.update_check_enabled {
        return Err(ApiError::invalid_request(
            "已关闭 GitHub 更新检查（设置项 github_update_check_enabled）",
        ));
    }

    let mut config = GitHubConfig::new()
        .with_base_url_str(&base)
        .map_err(api_error_from_github)?;
    config.request_timeout = Duration::from_secs(15);
    if let Some(token) = resolved.token {
        config = config.with_token(token);
    }
    let client = GitHubClient::new(config).map_err(api_error_from_github)?;
    let release = check_for_app_update(
        &client,
        UPDATE_OWNER,
        UPDATE_REPO,
        env!("CARGO_PKG_VERSION"),
    )
    .await
    .map_err(api_error_from_update)?;

    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let Some(release) = release else {
        return Ok(Json(UpdateCheckResult {
            available: false,
            current_version,
            latest_version: None,
            name: None,
            published_at: None,
            notes: None,
        }));
    };
    let name = release
        .name
        .clone()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| release.tag_name.clone());
    Ok(Json(UpdateCheckResult {
        available: true,
        current_version,
        latest_version: Some(release.tag_name),
        name: Some(name),
        published_at: release.published_at,
        notes: release.body.map(|body| truncate_notes(&body)),
    }))
}

fn truncate_notes(text: &str) -> String {
    if text.chars().count() <= RELEASE_NOTES_LIMIT {
        return text.to_string();
    }
    let mut out: String = text
        .chars()
        .take(RELEASE_NOTES_LIMIT.saturating_sub(3))
        .collect();
    out.push_str("...");
    out
}

fn api_error_from_github(error: GitHubError) -> ApiError {
    match error {
        GitHubError::Validation { .. } => ApiError::invalid_request(error.to_string()),
        GitHubError::Cancelled => ApiError::conflict(error.to_string()),
        GitHubError::Unauthorized
        | GitHubError::Forbidden { .. }
        | GitHubError::NotFound
        | GitHubError::RateLimited { .. }
        | GitHubError::Server { .. }
        | GitHubError::Network { .. }
        | GitHubError::Decode { .. }
        | GitHubError::Io { .. }
        | GitHubError::Unexpected { .. } => ApiError::upstream(error.to_string()),
    }
}

fn api_error_from_update(error: UpdateError) -> ApiError {
    match error {
        UpdateError::GitHub(error) => api_error_from_github(error),
        UpdateError::Cancelled => ApiError::conflict("更新检查已取消"),
        UpdateError::MissingDigest
        | UpdateError::ChecksumMismatch { .. }
        | UpdateError::NoAssetForPlatform
        | UpdateError::Io { .. } => ApiError::internal(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rimsort_integrations::github::auth::TokenSource;

    #[test]
    fn truncates_release_notes_to_the_python_limit() {
        let short = "a".repeat(RELEASE_NOTES_LIMIT);
        assert_eq!(truncate_notes(&short), short);
        let long = "b".repeat(RELEASE_NOTES_LIMIT + 50);
        let truncated = truncate_notes(&long);
        assert_eq!(truncated.chars().count(), RELEASE_NOTES_LIMIT);
        assert!(truncated.ends_with("..."));
    }

    #[test]
    fn status_masks_tokens_and_reports_source() {
        let settings = GitHubSettings {
            username: String::new(),
            token: "ghp_secret_1234567890abcdef".to_string(),
            update_check_enabled: false,
        };
        let status = status_from(Some(settings), None);
        assert!(status.token_configured);
        assert_eq!(status.token_source, TokenSource::Settings.as_str());
        assert_eq!(status.token_masked.as_deref(), Some("****cdef"));
        assert!(!status.update_check_enabled);

        let env_status = status_from(
            Some(GitHubSettings {
                username: String::new(),
                token: String::new(),
                update_check_enabled: true,
            }),
            Some("env_secret_0000111122223333"),
        );
        assert_eq!(env_status.token_source, "environment");
        assert_eq!(env_status.token_masked.as_deref(), Some("****3333"));
    }
}
