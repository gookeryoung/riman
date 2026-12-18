//! GitHub Release 模组生命周期（ADR 0028）：
//! 跟踪表、更新检查、按 Release ZIP 安装、HEAD 克隆与版本切换。
//!
//! 约束（H12 / I1）：HTTP 响应、任务消息与错误都不含本机路径；模组只以 `path_hash` 指代。

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use riman_core::hash::path_hash;
use riman_core::{AuxStore, GitHubModEntry, Paths, SettingsStore};
use riman_integrations::CancelToken;
use riman_integrations::git::install::{InstallOptions, install_from_git, install_from_zip};
use riman_integrations::git::{BasicCredentials, GitError, GitErrorKind, GitOptions};
use riman_integrations::github::auth::ResolvedToken;
use riman_integrations::github::mods::{
    AssetSelection, GitHubRepoRef, MAX_RELEASE_ZIP_BYTES, Url as HttpUrl, find_release, has_update,
    is_custom_zip_asset, latest_stable_release, parse_github_repo, select_zip_asset,
    swap_mod_directory,
};
use riman_integrations::github::{
    GitHubClient, GitHubConfig, GitHubError, Release as GitHubRelease,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::TaskRef;
use crate::error::ApiError;
use crate::event::ServerEvent;
use crate::github::{GitHubSettings, resolve_github_token};
use crate::state::AppState;
use crate::task::TaskStatus;

const INSTALL_TIMEOUT: Duration = Duration::from_secs(300);
const GITHUB_MOD_TASK_KINDS: &[&str] = &["github-mod", "git-install", "zip-install", "instance"];
const GITHUB_MOD_KIND: &str = "github-mod";

#[derive(Clone)]
struct GitHubAuth {
    username: String,
    token: String,
}

impl GitHubAuth {
    fn settings(&self) -> GitHubSettings {
        GitHubSettings {
            username: self.username.clone(),
            token: self.token.clone(),
            update_check_enabled: true,
        }
    }
}

#[derive(Clone)]
struct GitHubModSettings {
    local_folder: PathBuf,
    auth: GitHubAuth,
}

fn load_auth(paths: &Paths) -> Result<GitHubAuth, String> {
    let loaded = SettingsStore::new(paths.clone())
        .load()
        .map_err(|_| "读取设置失败".to_string())?;
    Ok(GitHubAuth {
        username: loaded.settings.github_username.trim().to_string(),
        token: loaded.settings.github_token.trim().to_string(),
    })
}

fn load_mod_settings(paths: &Paths) -> Result<GitHubModSettings, String> {
    let loaded = SettingsStore::new(paths.clone())
        .load()
        .map_err(|_| "读取设置失败".to_string())?;
    let mut settings = loaded.settings;
    settings.ensure_instance_defaults(paths.root());
    let instance = settings
        .active_instance()
        .ok_or_else(|| "没有当前实例（设置项 current_instance）".to_string())?;
    let raw = instance.local_folder.trim();
    if raw.is_empty() {
        return Err("当前实例未配置本地模组目录（local_folder）".to_string());
    }
    let local_folder = PathBuf::from(raw);
    if !local_folder.is_absolute() {
        return Err("本地模组目录必须是绝对路径".to_string());
    }
    if !local_folder.is_dir() {
        return Err("本地模组目录不存在或不是目录".to_string());
    }
    Ok(GitHubModSettings {
        local_folder,
        auth: GitHubAuth {
            username: settings.github_username.trim().to_string(),
            token: settings.github_token.trim().to_string(),
        },
    })
}

fn build_client(base: &str, resolved: &ResolvedToken) -> Result<GitHubClient, ApiError> {
    let mut config = GitHubConfig::new()
        .with_base_url_str(base)
        .map_err(|_| ApiError::internal("GitHub API 地址无效"))?;
    config.request_timeout = Duration::from_secs(20);
    if let Some(token) = resolved.token.clone() {
        config = config.with_token(token);
    }
    GitHubClient::new(config).map_err(|_| ApiError::upstream("初始化 GitHub 客户端失败"))
}

async fn resolve_auth(state: &AppState) -> Result<(GitHubAuth, ResolvedToken), ApiError> {
    let paths = state.paths().clone();
    let env_token = state.github_env_token();
    tokio::task::spawn_blocking(move || {
        let auth = load_auth(&paths).map_err(ApiError::invalid_request)?;
        let resolved = resolve_github_token(&auth.settings(), env_token.as_deref());
        Ok::<_, ApiError>((auth, resolved))
    })
    .await
    .map_err(|_| ApiError::internal("读取 GitHub 设置失败"))?
}

fn open_aux(paths: &Paths) -> Result<AuxStore, ApiError> {
    AuxStore::open(paths.dbs_dir().join("aux.db"))
        .map_err(|_| ApiError::internal("打开模组跟踪数据库失败"))
}

fn ensure_writable(state: &AppState) -> Result<(), ApiError> {
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }
    Ok(())
}

fn existing_non_empty(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_dir() => std::fs::read_dir(path)
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(true),
        Ok(_) => true,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

fn truncate_notes(text: &str) -> String {
    let trimmed = text.trim();
    let mut out: String = trimmed.chars().take(200).collect();
    if trimmed.chars().count() > 200 {
        out.push('…');
    }
    out
}

fn safe_label(value: &str, fallback: &str) -> String {
    let cleaned: String = value.chars().filter(|c| !c.is_control()).take(80).collect();
    if cleaned.trim().is_empty() {
        fallback.to_string()
    } else {
        cleaned
    }
}

fn repo_name_of(owner_repo: &str) -> &str {
    owner_repo
        .split_once('/')
        .map(|(_, repo)| repo)
        .filter(|repo| !repo.is_empty())
        .unwrap_or(owner_repo)
}

fn normalize_version(raw: Option<&str>, required: bool) -> Result<Option<String>, ApiError> {
    let value = raw.map(str::trim).filter(|value| !value.is_empty());
    match value {
        None if required => Err(ApiError::invalid_request(
            "版本不能为空（可填 HEAD 或 Release tag）",
        )),
        None => Ok(None),
        Some(value) => {
            if value.chars().any(char::is_control) || value.chars().count() > 128 {
                return Err(ApiError::invalid_request("版本号无效"));
            }
            Ok(Some(value.to_string()))
        }
    }
}

fn normalize_asset(raw: Option<&str>) -> Result<Option<String>, ApiError> {
    let value = raw.map(str::trim).filter(|value| !value.is_empty());
    let Some(value) = value else {
        return Ok(None);
    };
    if value
        .chars()
        .any(|c| c.is_control() || c == '/' || c == '\\')
        || value.chars().count() > 256
    {
        return Err(ApiError::invalid_request("资产名无效"));
    }
    Ok(Some(value.to_string()))
}

// ---------------------------------------------------------------- 视图

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct GitHubReleaseAssetView {
    pub name: String,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct GitHubReleaseOption {
    pub tag: String,
    pub name: String,
    pub published_at: Option<String>,
    pub prerelease: bool,
    pub notes: String,
    pub assets: Vec<GitHubReleaseAssetView>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct GitHubModItem {
    pub id: String,
    pub name: String,
    pub owner_repo: String,
    pub installed_version: String,
    pub installed_asset_name: Option<String>,
    pub installed_commit_sha: Option<String>,
    pub auto_update: bool,
    pub installed: bool,
    pub latest_version: Option<String>,
    pub has_update: bool,
    pub release_notes: Option<String>,
    pub releases: Vec<GitHubReleaseOption>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check_error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct GitHubModsView {
    pub items: Vec<GitHubModItem>,
}

#[derive(Debug, Serialize)]
pub struct GitHubModView {
    pub item: GitHubModItem,
}

fn release_option(release: &GitHubRelease) -> GitHubReleaseOption {
    GitHubReleaseOption {
        tag: release.tag_name.clone(),
        name: release.display_name().to_string(),
        published_at: release.published_at.clone(),
        prerelease: release.prerelease,
        notes: truncate_notes(release.body.as_deref().unwrap_or("")),
        assets: release
            .assets
            .iter()
            .filter(|asset| is_custom_zip_asset(asset))
            .map(|asset| GitHubReleaseAssetView {
                name: asset.name.clone(),
                size: asset.size,
            })
            .collect(),
    }
}

fn build_item(
    state: &AppState,
    entry: &GitHubModEntry,
    cache: Option<&[GitHubRelease]>,
    check_error: Option<&str>,
) -> GitHubModItem {
    let id = path_hash(Path::new(&entry.mod_path));
    let current = state.find_mod(&id);
    let name = current
        .as_ref()
        .map(|item| item.name().to_string())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| repo_name_of(&entry.owner_repo).to_string());
    let latest = cache.and_then(latest_stable_release);
    let latest_version = latest.map(|release| release.tag_name.clone());
    let release_notes = latest
        .and_then(|release| release.body.as_deref())
        .map(str::trim)
        .filter(|body| !body.is_empty())
        .map(truncate_notes);
    GitHubModItem {
        id,
        name,
        owner_repo: entry.owner_repo.clone(),
        installed_version: entry.installed_version.clone(),
        installed_asset_name: entry.installed_asset_name.clone(),
        installed_commit_sha: entry.installed_commit_sha.clone(),
        auto_update: entry.auto_update,
        installed: current.is_some(),
        latest_version,
        has_update: cache
            .map(|releases| has_update(releases, &entry.installed_version))
            .unwrap_or(false),
        release_notes,
        releases: cache
            .map(|releases| releases.iter().map(release_option).collect())
            .unwrap_or_default(),
        check_error: check_error.map(str::to_string),
    }
}

fn load_entries(paths: &Paths) -> Result<Vec<GitHubModEntry>, ApiError> {
    let store = open_aux(paths)?;
    store
        .github_mods()
        .map_err(|_| ApiError::internal("读取 GitHub 模组跟踪信息失败"))
}

// ---------------------------------------------------------------- 列表 / 检查 / 开关

/// `GET /api/github/mods`：列出跟踪的 GitHub Release 模组（含内存缓存的版本信息）。
pub async fn list(State(state): State<AppState>) -> Result<Json<GitHubModsView>, ApiError> {
    let paths = state.paths().clone();
    let entries = tokio::task::spawn_blocking(move || load_entries(&paths))
        .await
        .map_err(|_| ApiError::internal("读取 GitHub 模组跟踪信息失败"))??;
    let items = entries
        .iter()
        .map(|entry| {
            let cache = state.cached_github_releases(&entry.owner_repo);
            build_item(&state, entry, cache.as_deref(), None)
        })
        .collect();
    Ok(Json(GitHubModsView { items }))
}

/// `POST /api/github/mods/check` 请求体；缺省 / 空数组 = 全部跟踪项。
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHubModsCheckBody {
    #[serde(default)]
    pub ids: Option<Vec<String>>,
}

fn entry_id(entry: &GitHubModEntry) -> String {
    path_hash(Path::new(&entry.mod_path))
}

/// `POST /api/github/mods/check`：查询所选仓库的 Release，单项失败写入 `check_error`。
pub async fn check(
    State(state): State<AppState>,
    Json(body): Json<GitHubModsCheckBody>,
) -> Result<Json<GitHubModsView>, ApiError> {
    let paths = state.paths().clone();
    let entries = tokio::task::spawn_blocking(move || load_entries(&paths))
        .await
        .map_err(|_| ApiError::internal("读取 GitHub 模组跟踪信息失败"))??;

    let explicit: Option<Vec<String>> = body.ids.filter(|ids| !ids.is_empty());
    let mut selected_ids = Vec::new();
    if let Some(ids) = explicit {
        for raw in ids {
            let id = raw.trim();
            if id.is_empty() {
                return Err(ApiError::invalid_request("模组 id 不能为空"));
            }
            if !entries.iter().any(|entry| entry_id(entry) == id) {
                return Err(ApiError::invalid_request(
                    "所选模组不在 GitHub 跟踪列表中，请刷新后重试",
                ));
            }
            if !selected_ids.iter().any(|value: &String| value == id) {
                selected_ids.push(id.to_string());
            }
        }
    }
    let selected = |entry: &GitHubModEntry| -> bool {
        selected_ids.is_empty() || selected_ids.iter().any(|id| *id == entry_id(entry))
    };

    let (_auth, resolved) = resolve_auth(&state).await?;
    let client = build_client(&state.github_base(), &resolved)?;

    let mut unique_repos: Vec<String> = Vec::new();
    for entry in entries.iter().filter(|entry| selected(entry)) {
        if !unique_repos.iter().any(|repo| repo == &entry.owner_repo) {
            unique_repos.push(entry.owner_repo.clone());
        }
    }

    let mut errors: HashMap<String, String> = HashMap::new();
    for owner_repo in unique_repos {
        let Some(repo) = parse_github_repo(&format!("https://github.com/{owner_repo}")) else {
            errors.insert(owner_repo, "github.validation".to_string());
            continue;
        };
        match client.releases(&repo.owner, &repo.repo, 30).await {
            Ok(releases) => state.set_github_releases(owner_repo, releases).await,
            Err(error) => {
                errors.insert(owner_repo, error.code().to_string());
            }
        }
    }

    let items = entries
        .iter()
        .map(|entry| {
            let cache = state.cached_github_releases(&entry.owner_repo);
            let error = errors.get(&entry.owner_repo).map(String::as_str);
            build_item(&state, entry, cache.as_deref(), error)
        })
        .collect();
    Ok(Json(GitHubModsView { items }))
}

/// `PATCH /api/github/mods/{id}` 请求体。
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHubModPatchBody {
    pub auto_update: bool,
}

/// `PATCH /api/github/mods/{id}`：只更新 `auto_update` 开关（P0 不自动执行）。
pub async fn patch(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<GitHubModPatchBody>,
) -> Result<Json<GitHubModView>, ApiError> {
    let paths = state.paths().clone();
    let auto_update = body.auto_update;
    let entry = tokio::task::spawn_blocking(move || -> Result<Option<GitHubModEntry>, ApiError> {
        let store = open_aux(&paths)?;
        let entries = store
            .github_mods()
            .map_err(|_| ApiError::internal("读取 GitHub 模组跟踪信息失败"))?;
        let Some(mut entry) = entries.into_iter().find(|entry| entry_id(entry) == id) else {
            return Ok(None);
        };
        let changed = store
            .set_github_mod_auto_update(&entry.mod_path, auto_update)
            .map_err(|_| ApiError::internal("更新 GitHub 模组设置失败"))?;
        if !changed {
            return Ok(None);
        }
        entry.auto_update = auto_update;
        Ok(Some(entry))
    })
    .await
    .map_err(|_| ApiError::internal("更新 GitHub 模组设置失败"))??;
    let Some(entry) = entry else {
        return Err(ApiError::not_found("未找到该 GitHub 模组跟踪记录"));
    };
    let cache = state.cached_github_releases(&entry.owner_repo);
    let item = build_item(&state, &entry, cache.as_deref(), None);
    Ok(Json(GitHubModView { item }))
}

// ---------------------------------------------------------------- 安装 / 切换

/// `POST /api/github/mods/install` 请求体。
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHubModInstallBody {
    pub url: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub asset: Option<String>,
    #[serde(default)]
    pub overwrite: bool,
}

/// `POST /api/github/mods/{id}/switch` 请求体。
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHubModSwitchBody {
    pub version: String,
    #[serde(default)]
    pub asset: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModTaskAction {
    Install,
    Switch,
    ConvertToGit { reclone: bool },
}

struct ModTaskRequest {
    task_id: String,
    repo: GitHubRepoRef,
    target: PathBuf,
    requested_version: Option<String>,
    asset_name: Option<String>,
    allow_replace: bool,
    action: ModTaskAction,
    settings: GitHubModSettings,
    resolved: ResolvedToken,
    base_url: String,
}

/// `POST /api/github/mods/install`：创建 `github-mod` 任务，返回 `202 + task_id`。
pub async fn install(
    State(state): State<AppState>,
    Json(body): Json<GitHubModInstallBody>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    ensure_writable(&state)?;
    crate::bisect::ensure_not_active(&state)?;
    let repo = parse_github_repo(&body.url).ok_or_else(|| {
        ApiError::invalid_request("无效的 GitHub 仓库地址：仅支持 github.com 的 owner/repo")
    })?;
    let requested_version = normalize_version(body.version.as_deref(), false)?;
    let asset = normalize_asset(body.asset.as_deref())?;

    let paths = state.paths().clone();
    let env_token = state.github_env_token();
    let (settings, resolved) = tokio::task::spawn_blocking(move || {
        let settings = load_mod_settings(&paths).map_err(ApiError::invalid_request)?;
        let resolved = resolve_github_token(&settings.auth.settings(), env_token.as_deref());
        Ok::<_, ApiError>((settings, resolved))
    })
    .await
    .map_err(|_| ApiError::internal("读取 GitHub 模组设置失败"))??;

    let target = settings.local_folder.join(&repo.repo_name);
    if existing_non_empty(&target) && !body.overwrite {
        return Err(ApiError::conflict(
            "目标模组目录已存在或非空；如需替换请传 overwrite=true",
        ));
    }
    let task = state
        .try_create_exclusive_task(GITHUB_MOD_KIND, GITHUB_MOD_TASK_KINDS)
        .ok_or_else(|| ApiError::conflict("已有模组安装或更新任务进行中"))?;
    let task_id = task.id.clone();
    let worker = state.clone();
    let request = ModTaskRequest {
        task_id: task_id.clone(),
        repo,
        target,
        requested_version,
        asset_name: asset,
        allow_replace: body.overwrite,
        action: ModTaskAction::Install,
        settings,
        resolved,
        base_url: state.github_base(),
    };
    tokio::spawn(async move {
        run_mod_task(worker, request).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id })))
}

/// `POST /api/github/mods/{id}/switch`：切换已跟踪模组到指定 tag / HEAD。
pub async fn switch(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<GitHubModSwitchBody>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    ensure_writable(&state)?;
    crate::bisect::ensure_not_active(&state)?;
    let version = normalize_version(Some(&body.version), true)?.unwrap_or_default();
    let asset = normalize_asset(body.asset.as_deref())?;
    let paths = state.paths().clone();
    let env_token = state.github_env_token();
    let (entry, settings, resolved) = tokio::task::spawn_blocking(move || {
        let entries = load_entries(&paths)?;
        let Some(entry) = entries.into_iter().find(|entry| entry_id(entry) == id) else {
            return Err(ApiError::not_found("未找到该 GitHub 模组跟踪记录"));
        };
        let settings = load_mod_settings(&paths).map_err(ApiError::invalid_request)?;
        let target = PathBuf::from(&entry.mod_path);
        if target.parent() != Some(settings.local_folder.as_path()) || target.file_name().is_none()
        {
            return Err(ApiError::conflict(
                "该 GitHub 模组不在当前实例的本地模组目录中，无法切换版本",
            ));
        }
        let resolved = resolve_github_token(&settings.auth.settings(), env_token.as_deref());
        Ok::<_, ApiError>((entry, settings, resolved))
    })
    .await
    .map_err(|_| ApiError::internal("读取 GitHub 模组跟踪信息失败"))??;

    let repo = parse_github_repo(&format!("https://github.com/{}", entry.owner_repo))
        .ok_or_else(|| ApiError::internal("跟踪记录中的仓库地址无效"))?;
    let target = PathBuf::from(&entry.mod_path);
    let task = state
        .try_create_exclusive_task(GITHUB_MOD_KIND, GITHUB_MOD_TASK_KINDS)
        .ok_or_else(|| ApiError::conflict("已有模组安装或更新任务进行中"))?;
    let task_id = task.id.clone();
    let worker = state.clone();
    let request = ModTaskRequest {
        task_id: task_id.clone(),
        repo,
        target,
        requested_version: Some(version),
        asset_name: asset,
        allow_replace: true,
        action: ModTaskAction::Switch,
        settings,
        resolved,
        base_url: state.github_base(),
    };
    tokio::spawn(async move {
        run_mod_task(worker, request).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id })))
}

/// `POST /api/github/mods/{id}/convert-to-git`：移除 Release 跟踪并转换为普通 Git 模组。
pub async fn convert_to_git(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    ensure_writable(&state)?;
    crate::bisect::ensure_not_active(&state)?;
    let paths = state.paths().clone();
    let env_token = state.github_env_token();
    let (entry, settings, resolved) = tokio::task::spawn_blocking(move || {
        let entries = load_entries(&paths)?;
        let Some(entry) = entries.into_iter().find(|entry| entry_id(entry) == id) else {
            return Err(ApiError::not_found("未找到该 GitHub 模组跟踪记录"));
        };
        let settings = load_mod_settings(&paths).map_err(ApiError::invalid_request)?;
        let target = PathBuf::from(&entry.mod_path);
        if target.parent() != Some(settings.local_folder.as_path()) || target.file_name().is_none()
        {
            return Err(ApiError::conflict(
                "该 GitHub 模组不在当前实例的本地模组目录中，无法转换为 Git 跟踪",
            ));
        }
        let resolved = resolve_github_token(&settings.auth.settings(), env_token.as_deref());
        Ok::<_, ApiError>((entry, settings, resolved))
    })
    .await
    .map_err(|_| ApiError::internal("读取 GitHub 模组跟踪信息失败"))??;

    let repo = parse_github_repo(&format!("https://github.com/{}", entry.owner_repo))
        .ok_or_else(|| ApiError::internal("跟踪记录中的仓库地址无效"))?;
    let target = PathBuf::from(&entry.mod_path);
    let reclone = entry.installed_asset_name.is_some();
    let requested_version = if reclone {
        "HEAD".to_string()
    } else {
        entry.installed_version.clone()
    };
    let task = state
        .try_create_exclusive_task(GITHUB_MOD_KIND, GITHUB_MOD_TASK_KINDS)
        .ok_or_else(|| ApiError::conflict("已有模组安装或更新任务进行中"))?;
    let task_id = task.id.clone();
    let worker = state.clone();
    let request = ModTaskRequest {
        task_id: task_id.clone(),
        repo,
        target,
        requested_version: Some(requested_version),
        asset_name: None,
        allow_replace: true,
        action: ModTaskAction::ConvertToGit { reclone },
        settings,
        resolved,
        base_url: state.github_base(),
    };
    tokio::spawn(async move {
        run_mod_task(worker, request).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id })))
}

// ---------------------------------------------------------------- 任务执行

enum ResolvedSource {
    Zip {
        version: String,
        asset_name: String,
        url: HttpUrl,
    },
    Head,
}

/// `local_folder` 下的临时安装目录；离开作用域即清理。
struct StagingDir(PathBuf);

impl StagingDir {
    fn create_in(parent: &Path) -> io::Result<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        for attempt in 0..32u32 {
            let path = parent.join(format!(
                ".riman-github-{}-{nanos}-{attempt}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "failed to create staging directory",
        ))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

enum ModError {
    GitHub(GitHubError),
    ReleaseNotFound,
    NoAsset,
    AmbiguousAsset { count: usize },
    AssetNotFound,
    InvalidAssetUrl,
    TooLarge,
    Git(GitError),
    Io,
    ConflictTargetExists,
    TaskJoin,
}

impl ModError {
    fn code(&self) -> &'static str {
        match self {
            Self::GitHub(error) => error.code(),
            Self::ReleaseNotFound => "github_mod.release_not_found",
            Self::NoAsset => "github_mod.no_asset",
            Self::AmbiguousAsset { .. } => "github_mod.ambiguous_asset",
            Self::AssetNotFound => "github_mod.asset_not_found",
            Self::InvalidAssetUrl => "github_mod.asset_url",
            Self::TooLarge => "github_mod.too_large",
            Self::Git(error) => match error.kind() {
                GitErrorKind::Cancelled => "github_mod.cancelled",
                GitErrorKind::MissingAboutXml => "github_mod.missing_about",
                GitErrorKind::InvalidArchive => "github_mod.invalid_archive",
                GitErrorKind::Io => "github_mod.io",
                _ => "github_mod.install",
            },
            Self::Io => "github_mod.io",
            Self::ConflictTargetExists => "github_mod.conflict",
            Self::TaskJoin => "github_mod.internal",
        }
    }

    fn message(&self) -> String {
        match self {
            Self::GitHub(error) => github_error_message(error).to_string(),
            Self::ReleaseNotFound => "未找到指定的版本，请检查版本号".to_string(),
            Self::NoAsset => "该版本没有可用的模组 ZIP 资产，请改用 HEAD 或其它版本".to_string(),
            Self::AmbiguousAsset { count } => {
                format!("该版本有 {count} 个 ZIP 资产，请指定 asset 资产名")
            }
            Self::AssetNotFound => "指定的资产不在该版本的 ZIP 资产中".to_string(),
            Self::InvalidAssetUrl => "更新包下载地址无效".to_string(),
            Self::TooLarge => "更新包超过 64 MiB 大小上限".to_string(),
            Self::Git(error) => error.kind().message().to_string(),
            Self::Io => "读写模组目录或跟踪数据库失败".to_string(),
            Self::ConflictTargetExists => {
                "目标模组目录已存在或非空；如需替换请传 overwrite=true".to_string()
            }
            Self::TaskJoin => "后台任务异常".to_string(),
        }
    }
}

fn github_error_message(error: &GitHubError) -> &'static str {
    match error {
        GitHubError::Unauthorized => "GitHub 认证失败，请检查 token",
        GitHubError::Forbidden { .. } => "GitHub 拒绝访问",
        GitHubError::NotFound => "未找到 GitHub 仓库或版本发布",
        GitHubError::RateLimited { .. } => "GitHub 请求触发限流，请稍后重试",
        GitHubError::Server { .. }
        | GitHubError::Network { .. }
        | GitHubError::Unexpected { .. } => "连接 GitHub 失败，请检查网络后重试",
        GitHubError::Decode { .. } => "GitHub 响应无法解析",
        GitHubError::Validation { .. } => "GitHub 请求参数无效",
        GitHubError::Io { .. } => "写入模组文件失败",
        GitHubError::TooLarge { .. } => "更新包超过大小限制",
        GitHubError::Cancelled => "已取消",
    }
}

fn cancel_task(state: &AppState, task_id: &str) {
    state.update_task(task_id, TaskStatus::Cancelled, None, "已取消");
}

fn fail_task(state: &AppState, task_id: &str, error: &ModError) {
    state.update_task_with_detail(
        task_id,
        TaskStatus::Failed,
        None,
        error.message(),
        Some(json!({ "code": error.code() })),
    );
}

fn clone_credentials(
    clone_url: &str,
    settings: &GitHubModSettings,
    resolved: &ResolvedToken,
) -> Option<BasicCredentials> {
    let lower = clone_url.to_ascii_lowercase();
    if !lower.starts_with("https://github.com/") && !lower.starts_with("https://www.github.com/") {
        return None;
    }
    let token = resolved.token.as_ref()?.clone();
    if token.is_empty() {
        return None;
    }
    let username = if settings.auth.username.is_empty() {
        "x-access-token".to_string()
    } else {
        settings.auth.username.clone()
    };
    Some(BasicCredentials::new(username, token.expose().to_string()))
}

async fn resolve_source(
    client: &GitHubClient,
    state: &AppState,
    repo: &GitHubRepoRef,
    requested_version: Option<&str>,
    asset_name: Option<&str>,
) -> Result<ResolvedSource, ModError> {
    let requested = requested_version
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if requested == Some("HEAD") {
        return Ok(ResolvedSource::Head);
    }
    let releases = client
        .releases(&repo.owner, &repo.repo, 30)
        .await
        .map_err(ModError::GitHub)?;
    state
        .set_github_releases(repo.owner_repo.clone(), releases.clone())
        .await;
    let release = match requested {
        Some(tag) => find_release(&releases, tag).ok_or(ModError::ReleaseNotFound)?,
        None => match latest_stable_release(&releases) {
            Some(release) => release,
            None => return Ok(ResolvedSource::Head),
        },
    };
    let asset = select_zip_asset(release, asset_name).map_err(|selection| match selection {
        AssetSelection::Multiple { count } => ModError::AmbiguousAsset { count },
        AssetSelection::NotFound => ModError::AssetNotFound,
        AssetSelection::NoAsset => ModError::NoAsset,
    })?;
    if asset.size.is_some_and(|size| size > MAX_RELEASE_ZIP_BYTES) {
        return Err(ModError::TooLarge);
    }
    let url = HttpUrl::parse(&asset.browser_download_url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .ok_or(ModError::InvalidAssetUrl)?;
    Ok(ResolvedSource::Zip {
        version: release.tag_name.clone(),
        asset_name: asset.name.clone(),
        url,
    })
}

async fn run_mod_task(state: AppState, request: ModTaskRequest) {
    let task_id = request.task_id.clone();
    let start_message = match request.action {
        ModTaskAction::ConvertToGit { reclone: false } => "正在移除跟踪记录",
        _ => "正在查询版本信息",
    };
    if state
        .update_task(&task_id, TaskStatus::Running, Some(10), start_message)
        .is_none()
    {
        return;
    }

    // 已是 HEAD 克隆：只需要移出 Release 跟踪表，文件保持不变。
    if matches!(
        request.action,
        ModTaskAction::ConvertToGit { reclone: false }
    ) {
        let mod_path = request.target.to_string_lossy().into_owned();
        let paths = state.paths().clone();
        let removed = tokio::task::spawn_blocking(move || -> Result<(), ModError> {
            let store = AuxStore::open(paths.dbs_dir().join("aux.db")).map_err(|_| ModError::Io)?;
            store
                .delete_github_mod_by_path(&mod_path)
                .map_err(|_| ModError::Io)?;
            Ok(())
        })
        .await;
        match removed {
            Ok(Ok(())) => {
                let id = path_hash(&request.target);
                let version = request
                    .requested_version
                    .clone()
                    .unwrap_or_else(|| "HEAD".to_string());
                let message = format!("已将 {} 转换为 Git 跟踪", request.repo.repo_name);
                state.update_task_with_detail(
                    &task_id,
                    TaskStatus::Succeeded,
                    Some(100),
                    message,
                    Some(json!({
                        "id": id,
                        "owner_repo": request.repo.owner_repo,
                        "version": version,
                        "asset_name": null,
                    })),
                );
            }
            Ok(Err(error)) => fail_task(&state, &task_id, &error),
            Err(_) => fail_task(&state, &task_id, &ModError::TaskJoin),
        }
        return;
    }

    let cancel = CancelToken::new();
    let watcher = {
        let state = state.clone();
        let task_id = task_id.clone();
        let cancel = cancel.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(150)).await;
                if !state.task_is_active(&task_id) {
                    cancel.cancel();
                    break;
                }
            }
        })
    };

    let client = match build_client(&request.base_url, &request.resolved) {
        Ok(client) => client,
        Err(_) => {
            watcher.abort();
            fail_task(&state, &task_id, &ModError::Io);
            return;
        }
    };
    let source = resolve_source(
        &client,
        &state,
        &request.repo,
        request.requested_version.as_deref(),
        request.asset_name.as_deref(),
    )
    .await;
    if cancel.is_cancelled() {
        watcher.abort();
        cancel_task(&state, &task_id);
        return;
    }
    let source = match source {
        Ok(source) => source,
        Err(ModError::GitHub(GitHubError::Cancelled)) => {
            watcher.abort();
            cancel_task(&state, &task_id);
            return;
        }
        Err(error) => {
            watcher.abort();
            fail_task(&state, &task_id, &error);
            return;
        }
    };

    let staging = match StagingDir::create_in(&request.settings.local_folder) {
        Ok(staging) => staging,
        Err(_) => {
            watcher.abort();
            fail_task(&state, &task_id, &ModError::Io);
            return;
        }
    };

    let (version, asset_name, zip_path, clone_url): (
        String,
        Option<String>,
        Option<PathBuf>,
        Option<String>,
    ) = match source {
        ResolvedSource::Zip {
            version,
            asset_name,
            url,
        } => {
            let label = safe_label(&asset_name, "更新包");
            if state
                .update_task(
                    &task_id,
                    TaskStatus::Running,
                    Some(35),
                    format!("正在下载 {label}"),
                )
                .is_none()
            {
                watcher.abort();
                cancel_task(&state, &task_id);
                return;
            }
            let zip_path = staging.path().join("package.zip");
            match client
                .download_limited(&url, &zip_path, Some(&cancel), MAX_RELEASE_ZIP_BYTES)
                .await
            {
                Ok(_) => {}
                Err(GitHubError::Cancelled) => {
                    watcher.abort();
                    cancel_task(&state, &task_id);
                    return;
                }
                Err(error) => {
                    watcher.abort();
                    fail_task(&state, &task_id, &ModError::GitHub(error));
                    return;
                }
            }
            (version, Some(asset_name), Some(zip_path), None)
        }
        ResolvedSource::Head => {
            if state
                .update_task(&task_id, TaskStatus::Running, Some(45), "正在克隆仓库")
                .is_none()
            {
                watcher.abort();
                cancel_task(&state, &task_id);
                return;
            }
            (
                "HEAD".to_string(),
                None,
                None,
                Some(request.repo.clone_url.clone()),
            )
        }
    };

    if state
        .update_task(
            &task_id,
            TaskStatus::Running,
            Some(70),
            "正在校验并安装模组",
        )
        .is_none()
    {
        watcher.abort();
        cancel_task(&state, &task_id);
        return;
    }

    let credentials = clone_credentials(
        &request.repo.clone_url,
        &request.settings,
        &request.resolved,
    );
    let stage_target = staging.path().join("mod");
    let target = request.target.clone();
    let allow_replace = request.allow_replace;
    let cancel_install = cancel.clone();
    let install_clone_url = clone_url.clone().unwrap_or_default();
    let install_result =
        tokio::task::spawn_blocking(move || -> Result<Option<String>, ModError> {
            if cancel_install.is_cancelled() {
                return Err(ModError::Git(GitError::new(GitErrorKind::Cancelled)));
            }
            let installed = match zip_path {
                Some(zip_path) => {
                    install_from_zip(&zip_path, &stage_target).map_err(ModError::Git)?
                }
                None => {
                    let options = InstallOptions {
                        branch: None,
                        depth: Some(1),
                        credentials,
                        git: GitOptions::default()
                            .with_cancel(cancel_install.clone())
                            .with_timeout(INSTALL_TIMEOUT),
                    };
                    install_from_git(&install_clone_url, &stage_target, &options)
                        .map_err(ModError::Git)?
                }
            };
            if cancel_install.is_cancelled() {
                return Err(ModError::Git(GitError::new(GitErrorKind::Cancelled)));
            }
            if !allow_replace && existing_non_empty(&target) {
                return Err(ModError::ConflictTargetExists);
            }
            swap_mod_directory(&stage_target, &target).map_err(|_| ModError::Io)?;
            Ok(installed.commit)
        })
        .await;
    watcher.abort();
    drop(staging);

    let commit = match install_result {
        Ok(Ok(commit)) => commit,
        Ok(Err(ModError::Git(error))) if error.kind() == GitErrorKind::Cancelled => {
            cancel_task(&state, &task_id);
            return;
        }
        Ok(Err(error)) => {
            fail_task(&state, &task_id, &error);
            return;
        }
        Err(_) => {
            fail_task(&state, &task_id, &ModError::TaskJoin);
            return;
        }
    };

    let mod_path = request.target.to_string_lossy().into_owned();
    let owner_repo = request.repo.owner_repo.clone();
    let version_for_db = version.clone();
    let asset_for_db = asset_name.clone();
    let paths = state.paths().clone();
    let convert_to_git = matches!(request.action, ModTaskAction::ConvertToGit { .. });
    let write_result = tokio::task::spawn_blocking(move || -> Result<(), ModError> {
        let store = AuxStore::open(paths.dbs_dir().join("aux.db")).map_err(|_| ModError::Io)?;
        if convert_to_git {
            store
                .delete_github_mod_by_path(&mod_path)
                .map_err(|_| ModError::Io)?;
            return Ok(());
        }
        store
            .upsert_github_mod(
                &owner_repo,
                &mod_path,
                &version_for_db,
                asset_for_db.as_deref(),
                commit.as_deref(),
            )
            .map_err(|_| ModError::Io)
    })
    .await;
    match write_result {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            fail_task(&state, &task_id, &error);
            return;
        }
        Err(_) => {
            fail_task(&state, &task_id, &ModError::TaskJoin);
            return;
        }
    }

    let id = path_hash(&request.target);
    let paths = state.paths().clone();
    let rescan =
        tokio::task::spawn_blocking(move || crate::instance::bootstrap_with(&paths, || None)).await;
    let mut refresh_failed = false;
    match rescan {
        Ok(boot) => {
            let active = boot.active.len();
            state.set_mods(boot.mods);
            if active > 0 {
                state.set_active_order(boot.active);
            }
            if let Some(instance) = boot.instance {
                state.set_instance(instance);
            }
            state.emit(ServerEvent::ModsChanged {
                lists: vec!["active".to_string(), "inactive".to_string()],
            });
            state.clear_todds_converted(std::slice::from_ref(&id));
        }
        Err(_) => refresh_failed = true,
    }

    let repo_name = request.repo.repo_name.clone();
    let version_label = safe_label(&version, "HEAD");
    let message = match request.action {
        ModTaskAction::Install => format!("已安装模组 {repo_name}（{version_label}）"),
        ModTaskAction::Switch => format!("已切换模组 {repo_name} 到 {version_label}"),
        ModTaskAction::ConvertToGit { .. } => format!("已将 {repo_name} 转换为 Git 跟踪"),
    };
    let message = if refresh_failed {
        format!("{message}（刷新模组列表失败）")
    } else {
        message
    };
    let detail = json!({
        "id": id,
        "owner_repo": request.repo.owner_repo,
        "version": version,
        "asset_name": asset_name,
    });
    state.update_task_with_detail(
        &task_id,
        TaskStatus::Succeeded,
        Some(100),
        message,
        Some(detail),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_and_asset_validation_is_path_free() {
        assert!(normalize_version(None, false).expect("空").is_none());
        assert!(normalize_version(None, true).is_err());
        assert_eq!(
            normalize_version(Some(" HEAD "), true).expect("HEAD"),
            Some("HEAD".to_string())
        );
        assert!(normalize_version(Some("v1\n2"), false).is_err());
        assert!(normalize_asset(Some("../a.zip")).is_err());
        assert!(normalize_asset(Some("a/b.zip")).is_err());
        assert_eq!(
            normalize_asset(Some(" Mod-1.0.zip ")).expect("资产"),
            Some("Mod-1.0.zip".to_string())
        );
    }

    #[test]
    fn safe_labels_drop_controls() {
        assert_eq!(safe_label("v1.0\n2", "HEAD"), "v1.02");
        assert_eq!(safe_label(" \n ", "HEAD"), "HEAD");
    }

    fn file_url(path: &Path) -> String {
        let normalized = path.display().to_string().replace('\\', "/");
        if normalized.starts_with('/') {
            format!("file://{normalized}")
        } else {
            format!("file:///{normalized}")
        }
    }

    #[tokio::test]
    async fn head_install_clones_local_repo_and_tracks_head() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("时间")
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("riman-github-head-{}-{nanos}", std::process::id()));
        let local = root.join("game").join("Mods");
        fs::create_dir_all(&local).expect("建本地模组目录");
        let settings_doc = json!({
            "schema_version": 1,
            "current_instance": "Default",
            "instances": {
                "Default": {
                    "name": "Default",
                    "local_folder": local.display().to_string()
                }
            }
        });
        fs::write(root.join("settings.json"), settings_doc.to_string()).expect("写设置");

        let source = root.join("source");
        fs::create_dir_all(source.join("About")).expect("建 About");
        fs::write(
            source.join("About").join("About.xml"),
            b"<ModMetaData><packageId>Test.HeadMod</packageId><name>Head Mod</name></ModMetaData>",
        )
        .expect("写 About.xml");
        fs::write(source.join("README.md"), b"head").expect("写 README");
        let repo = git2::Repository::init(&source).expect("初始化仓库");
        let mut index = repo.index().expect("索引");
        index
            .add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None)
            .expect("stage");
        index.write().expect("写索引");
        let tree_id = index.write_tree().expect("写树");
        let tree = repo.find_tree(tree_id).expect("读树");
        let signature = git2::Signature::now("riman Test", "test@example.com").expect("签名");
        repo.commit(Some("HEAD"), &signature, &signature, "init", &tree, &[])
            .expect("提交");

        let state = AppState::with_token(
            Paths::from_root(root.clone()),
            crate::Token::new("test-token"),
        );
        state.set_github_env_token(None);
        let task = state
            .try_create_exclusive_task(GITHUB_MOD_KIND, GITHUB_MOD_TASK_KINDS)
            .expect("创建任务");
        let request = ModTaskRequest {
            task_id: task.id.clone(),
            repo: GitHubRepoRef {
                owner: "Owner".to_string(),
                repo: "Repo".to_string(),
                owner_repo: "Owner/Repo".to_string(),
                clone_url: file_url(&source),
                repo_name: "Repo".to_string(),
            },
            target: local.join("Repo"),
            requested_version: Some("HEAD".to_string()),
            asset_name: None,
            allow_replace: false,
            action: ModTaskAction::Install,
            settings: GitHubModSettings {
                local_folder: local.clone(),
                auth: GitHubAuth {
                    username: String::new(),
                    token: String::new(),
                },
            },
            resolved: ResolvedToken::none(),
            base_url: "http://127.0.0.1:1".to_string(),
        };
        run_mod_task(state.clone(), request).await;

        let finished = state.task(&task.id).expect("任务应存在");
        assert_eq!(finished.status, TaskStatus::Succeeded, "{finished:?}");
        assert_eq!(finished.detail.as_ref().expect("detail")["version"], "HEAD");
        assert!(finished.message.contains("HEAD"), "{}", finished.message);
        assert_eq!(
            fs::read_to_string(local.join("Repo").join("README.md")).expect("README"),
            "head"
        );
        assert!(local.join("Repo").join("About").join("About.xml").is_file());
        assert!(!local.join("Repo.riman_backup").exists());
        let store = AuxStore::open(root.join("dbs").join("aux.db")).expect("aux");
        let entries = store.github_mods().expect("跟踪行");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].installed_version, "HEAD");
        assert!(entries[0].installed_commit_sha.is_some());
        assert!(entries[0].installed_asset_name.is_none());
        let joined = format!(
            "{} {}",
            finished.message,
            finished.detail.unwrap_or_default()
        );
        assert!(
            !joined.contains(&local.display().to_string()),
            "任务响应不能包含本机路径：{joined}"
        );

        // 发布版跟踪行转换为 Git：重克隆 HEAD，移除跟踪行并保留 Git 目录。
        let target = local.join("Repo");
        let target_str = target.to_string_lossy().into_owned();
        store
            .upsert_github_mod(
                "Owner/Repo",
                &target_str,
                "v1.0.0",
                Some("Repo-1.0.0.zip"),
                None,
            )
            .expect("改回 Release 跟踪行");
        drop(store);
        let convert_task = state
            .try_create_exclusive_task(GITHUB_MOD_KIND, GITHUB_MOD_TASK_KINDS)
            .expect("创建转换任务");
        let convert_request = ModTaskRequest {
            task_id: convert_task.id.clone(),
            repo: GitHubRepoRef {
                owner: "Owner".to_string(),
                repo: "Repo".to_string(),
                owner_repo: "Owner/Repo".to_string(),
                clone_url: file_url(&source),
                repo_name: "Repo".to_string(),
            },
            target: target.clone(),
            requested_version: Some("HEAD".to_string()),
            asset_name: None,
            allow_replace: true,
            action: ModTaskAction::ConvertToGit { reclone: true },
            settings: GitHubModSettings {
                local_folder: local.clone(),
                auth: GitHubAuth {
                    username: String::new(),
                    token: String::new(),
                },
            },
            resolved: ResolvedToken::none(),
            base_url: "http://127.0.0.1:1".to_string(),
        };
        run_mod_task(state.clone(), convert_request).await;
        let converted = state.task(&convert_task.id).expect("转换任务应存在");
        assert_eq!(converted.status, TaskStatus::Succeeded, "{converted:?}");
        assert!(converted.message.contains("转换"), "{}", converted.message);
        assert_eq!(
            converted.detail.as_ref().expect("detail")["version"],
            "HEAD"
        );
        assert_eq!(
            converted.detail.as_ref().expect("detail")["asset_name"],
            serde_json::Value::Null
        );
        let store = AuxStore::open(root.join("dbs").join("aux.db")).expect("aux");
        assert!(store.github_mods().expect("跟踪行").is_empty());
        assert_eq!(
            fs::read_to_string(target.join("README.md")).expect("README"),
            "head"
        );

        fs::remove_dir_all(&root).ok();
    }
}
