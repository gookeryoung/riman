//! GitHub 外部集成接线：凭据状态与应用更新检查（ADR 0001 P3 / ADR 0006 / ADR 0034）。
//!
//! 凭据解析复用 `riman-integrations` 的 keyring → `settings.json` → 环境变量顺序；
//! HTTP 面只回布尔值 / 来源 / 掩码，绝不回显 token（H12）。更新检查与下载走 CNB 公开
//! 发布页，不需要 GitHub token（H19）。

use std::collections::HashSet;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use riman_core::{Paths, SettingsStore};
use riman_integrations::cnb::{CnbConfig, CnbError, CnbReleaseClient};
use riman_integrations::github::auth::{ResolvedToken, resolve_token};
use riman_integrations::github::{
    FileChange, GitHubClient, GitHubConfig, GitHubError, PullRequestRequest,
};
use riman_integrations::secret::system_store;
use riman_integrations::update::{UpdateError, check_for_app_update};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::state::AppState;

// 应用更新源：CNB 自有仓库的公开 Release 页（ADR 0034）。
pub(crate) const UPDATE_OWNER: &str = "gkzhou";
pub(crate) const UPDATE_REPO: &str = "riman";
/// release notes 截断到 200 字符，避免响应体被长 changelog 撑大。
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

/// `POST /api/github/update/check`：查 riman 最新 release，只有比当前版本新才算可用。
///
/// 更新检查被设置关闭 `400`；CNB 网络 / 限流 / 响应异常 `502 upstream_error`。
pub async fn check_update(
    State(state): State<AppState>,
) -> Result<Json<UpdateCheckResult>, ApiError> {
    let paths = state.paths().clone();
    let base = state.cnb_base();
    let settings = tokio::task::spawn_blocking(move || {
        load_github_settings(&paths).map_err(ApiError::invalid_request)
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取 GitHub 设置失败：{error}")))??;

    if !settings.update_check_enabled {
        return Err(ApiError::invalid_request(
            "已关闭更新检查（设置项 github_update_check_enabled）",
        ));
    }

    let client = update_release_client(&base)?;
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

/// `POST /api/github/pull-request` 里的一个待写入文件（UTF-8 文本）。
#[derive(Debug, Clone, Deserialize)]
pub struct GitHubPullRequestFile {
    pub path: String,
    pub content: String,
}

/// `POST /api/github/pull-request` 请求体：建分支 → 写文件 → 建 PR。
#[derive(Debug, Clone, Deserialize)]
pub struct GitHubPullRequestBody {
    pub owner: String,
    pub repo: String,
    #[serde(default)]
    pub base: Option<String>,
    pub head: String,
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    pub files: Vec<GitHubPullRequestFile>,
}

/// `POST /api/github/pull-request` 响应（前端 `GitHubPullRequestResult`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GitHubPullRequestResult {
    pub number: u64,
    pub html_url: String,
    pub state: String,
    pub title: String,
}

const MAX_PR_TITLE_CHARS: usize = 256;
const MAX_PR_FILES: usize = 100;
const MAX_PR_PATH_CHARS: usize = 1024;

/// 校验并规范化 PR 请求（纯函数；失败返回 `400 invalid_request`）。
fn normalize_pull_request(body: GitHubPullRequestBody) -> Result<PullRequestRequest, ApiError> {
    let owner = body.owner.trim();
    let repo = body.repo.trim();
    if owner.is_empty() || repo.is_empty() {
        return Err(ApiError::invalid_request(
            "创建 PR 需要非空的 owner 与 repo",
        ));
    }

    let head = normalize_head(&body.head)?;
    let base = match body.base.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(base) => Some(validate_branch_name(base, "base")?),
    };

    let title = body.title.trim();
    if title.is_empty() {
        return Err(ApiError::invalid_request("PR 标题 title 不能为空"));
    }
    if title.chars().count() > MAX_PR_TITLE_CHARS {
        return Err(ApiError::invalid_request(format!(
            "PR 标题最长 {MAX_PR_TITLE_CHARS} 个字符"
        )));
    }
    if title.chars().any(char::is_control) {
        return Err(ApiError::invalid_request("PR 标题不能包含控制字符或换行"));
    }

    if body.files.is_empty() {
        return Err(ApiError::invalid_request("PR 至少需要一个文件（files）"));
    }
    if body.files.len() > MAX_PR_FILES {
        return Err(ApiError::invalid_request(format!(
            "一次最多提交 {MAX_PR_FILES} 个文件"
        )));
    }
    let mut seen = HashSet::new();
    let mut files = Vec::with_capacity(body.files.len());
    for file in body.files {
        let path = validate_file_path(&file.path)?;
        if !seen.insert(path.clone()) {
            return Err(ApiError::invalid_request(format!(
                "PR 文件路径重复：{path}"
            )));
        }
        files.push(FileChange {
            path,
            content: file.content.into_bytes(),
        });
    }

    Ok(PullRequestRequest {
        owner: owner.to_string(),
        repo: repo.to_string(),
        base,
        head,
        title: title.to_string(),
        body: body.body,
        files,
    })
}

fn normalize_head(raw: &str) -> Result<String, ApiError> {
    let head = raw.trim();
    if head.is_empty() {
        return Err(ApiError::invalid_request("head 分支不能为空"));
    }
    let mut parts = head.split(':');
    let first = parts.next().unwrap_or_default();
    let second = parts.next();
    if parts.next().is_some() {
        return Err(ApiError::invalid_request(
            "head 分支格式应为 branch 或 owner:branch",
        ));
    }
    match second {
        Some(branch) => {
            if first.is_empty()
                || !first
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
            {
                return Err(ApiError::invalid_request(
                    "head 里的 fork owner 只能包含字母、数字、- 与 _",
                ));
            }
            let branch = validate_branch_name(branch, "head 分支")?;
            Ok(format!("{first}:{branch}"))
        }
        None => validate_branch_name(first, "head 分支"),
    }
}

fn validate_branch_name(raw: &str, label: &str) -> Result<String, ApiError> {
    let branch = raw.trim();
    if branch.is_empty() {
        return Err(ApiError::invalid_request(format!("{label} 不能为空")));
    }
    if branch.chars().count() > 255 {
        return Err(ApiError::invalid_request(format!("{label} 过长")));
    }
    let invalid_shape = branch == "@"
        || branch.starts_with('/')
        || branch.ends_with('/')
        || branch.starts_with('.')
        || branch.ends_with('.')
        || branch.contains("..")
        || branch.contains("//")
        || branch.contains("@{")
        || branch.contains('\\')
        || branch
            .split('/')
            .any(|segment| segment.is_empty() || segment.ends_with(".lock"));
    let invalid_chars = branch.chars().any(|ch| {
        ch.is_control()
            || ch.is_whitespace()
            || matches!(ch, '~' | '^' | ':' | '?' | '*' | '[' | ']')
    });
    if invalid_shape || invalid_chars {
        return Err(ApiError::invalid_request(format!(
            "{label} 不是合法的 Git 分支名：{branch}"
        )));
    }
    Ok(branch.to_string())
}

fn validate_file_path(raw: &str) -> Result<String, ApiError> {
    if raw.is_empty() || raw.trim() != raw {
        return Err(ApiError::invalid_request("PR 文件路径不能为空或带首尾空白"));
    }
    if raw.chars().count() > MAX_PR_PATH_CHARS {
        return Err(ApiError::invalid_request(format!(
            "PR 文件路径最长 {MAX_PR_PATH_CHARS} 个字符"
        )));
    }
    let invalid = raw.starts_with('/')
        || raw.ends_with('/')
        || raw.contains('\\')
        || raw.chars().any(char::is_control)
        || raw
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..");
    if invalid {
        return Err(ApiError::invalid_request(format!(
            "PR 文件路径不合法（需为仓库内相对路径）：{raw}"
        )));
    }
    Ok(raw.to_string())
}

/// `POST /api/github/pull-request`：用配置的 token 建分支 → 写文件 → 建 PR。
///
/// 参数不合法 / 未配置 token `400 invalid_request`；GitHub 认证、权限、限流、5xx 与
/// 网络失败 `502 upstream_error`（不回显 token，H12）。成功 `200 + GitHubPullRequestResult`。
pub async fn create_pull_request(
    State(state): State<AppState>,
    Json(body): Json<GitHubPullRequestBody>,
) -> Result<Json<GitHubPullRequestResult>, ApiError> {
    let request = normalize_pull_request(body)?;

    let paths = state.paths().clone();
    let env_token = state.github_env_token();
    let (_, resolved) = tokio::task::spawn_blocking(move || {
        let settings = load_github_settings(&paths).map_err(ApiError::invalid_request)?;
        let resolved = resolve_github_token(&settings, env_token.as_deref());
        Ok::<_, ApiError>((settings, resolved))
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取 GitHub 设置失败：{error}")))??;

    if resolved.token.is_none() {
        return Err(ApiError::invalid_request(
            "未配置 GitHub token，无法创建 PR（可在设置中填写 github_token 或使用 RIMAN_GITHUB_TOKEN）",
        ));
    }

    let mut config = GitHubConfig::new()
        .with_base_url_str(&state.github_base())
        .map_err(api_error_from_github)?;
    config.request_timeout = Duration::from_secs(30);
    if let Some(token) = resolved.token {
        config = config.with_token(token);
    }
    let client = GitHubClient::new(config).map_err(api_error_from_github)?;
    let pull = client
        .publish_pull_request(&request)
        .await
        .map_err(api_error_from_github)?;
    Ok(Json(GitHubPullRequestResult {
        number: pull.number,
        html_url: pull.html_url,
        state: pull.state,
        title: pull.title,
    }))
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
        | GitHubError::TooLarge { .. }
        | GitHubError::Unexpected { .. } => ApiError::upstream(error.to_string()),
    }
}

/// 构造应用更新用的 CNB 客户端（不携带任何凭据，ADR 0034）。
pub(crate) fn update_release_client(base: &str) -> Result<CnbReleaseClient, ApiError> {
    let mut config = CnbConfig::new()
        .with_base_url_str(base)
        .map_err(api_error_from_cnb)?;
    config.request_timeout = Duration::from_secs(15);
    CnbReleaseClient::new(config).map_err(api_error_from_cnb)
}

fn api_error_from_cnb(error: CnbError) -> ApiError {
    match error {
        CnbError::Validation { .. } => ApiError::invalid_request(error.to_string()),
        CnbError::Cancelled => ApiError::conflict(error.to_string()),
        CnbError::Unauthorized
        | CnbError::Forbidden { .. }
        | CnbError::NotFound
        | CnbError::RateLimited { .. }
        | CnbError::Server { .. }
        | CnbError::Network { .. }
        | CnbError::Decode { .. }
        | CnbError::Io { .. }
        | CnbError::Unexpected { .. } => ApiError::upstream(error.to_string()),
    }
}

fn api_error_from_update(error: UpdateError) -> ApiError {
    match error {
        UpdateError::Cnb(error) => api_error_from_cnb(error),
        UpdateError::Cancelled => ApiError::conflict("更新检查已取消"),
        UpdateError::MissingDigest
        | UpdateError::ChecksumMismatch { .. }
        | UpdateError::TooLarge { .. }
        | UpdateError::NoAssetForPlatform
        | UpdateError::Io { .. } => ApiError::internal(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use riman_integrations::github::auth::TokenSource;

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

    fn valid_body() -> GitHubPullRequestBody {
        GitHubPullRequestBody {
            owner: " riman ".to_string(),
            repo: " Community-Rules ".to_string(),
            base: None,
            head: " riman/update-rules ".to_string(),
            title: " Update rules ".to_string(),
            body: Some("generated by riman".to_string()),
            files: vec![GitHubPullRequestFile {
                path: "dbs/communityRules.json".to_string(),
                content: "{}".to_string(),
            }],
        }
    }

    #[test]
    fn normalizes_pull_request_and_accepts_fork_head() {
        let request = normalize_pull_request(valid_body()).expect("请求应合法");
        assert_eq!(request.owner, "riman");
        assert_eq!(request.repo, "Community-Rules");
        assert_eq!(request.head, "riman/update-rules");
        assert_eq!(request.title, "Update rules");
        assert_eq!(request.base, None);
        assert_eq!(request.files.len(), 1);

        let mut fork = valid_body();
        fork.base = Some(" main ".to_string());
        fork.head = " alice:feature/pr-1 ".to_string();
        let request = normalize_pull_request(fork).expect("fork head 应合法");
        assert_eq!(request.base.as_deref(), Some("main"));
        assert_eq!(request.head, "alice:feature/pr-1");
    }

    #[test]
    fn rejects_unsafe_branch_and_file_path_values() {
        for head in [
            "",
            "bad branch",
            "a..b",
            "/leading",
            "trailing/",
            "a//b",
            "head.lock",
            "a:b:c",
            "owner:",
        ] {
            let mut body = valid_body();
            body.head = head.to_string();
            assert!(
                normalize_pull_request(body).is_err(),
                "head={head:?} 应被拒绝"
            );
        }
        for path in [
            "",
            "/abs.json",
            "a/../b.json",
            "a/./b.json",
            "a//b.json",
            "a\\b.json",
            "dir/",
            "  leading.json",
        ] {
            let mut body = valid_body();
            body.files[0].path = path.to_string();
            assert!(
                normalize_pull_request(body).is_err(),
                "path={path:?} 应被拒绝"
            );
        }

        let mut duplicate = valid_body();
        duplicate.files.push(GitHubPullRequestFile {
            path: "dbs/communityRules.json".to_string(),
            content: "{}".to_string(),
        });
        assert!(normalize_pull_request(duplicate).is_err());

        let mut empty_files = valid_body();
        empty_files.files.clear();
        assert!(normalize_pull_request(empty_files).is_err());
    }
}
