//! Git 模组安装：`POST /api/git/install`（ADR 0001 P3 / ADR 0006 D6）。
//!
//! 克隆到临时目录 → 校验 `About/About.xml` → 移入活动实例的 `local_folder/<repo>`；
//! 失败不改目标目录。安装由 `git-install` 任务执行，完成后重新扫描并推送 `mods_changed`。
//! token 只以内存凭据交给 libgit2（仅 `https://github.com`），不拼进 URL、不落盘（D4 / H12）。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use riman_core::{ModType, Paths, SettingsStore};
use riman_integrations::CancelToken;
use riman_integrations::git::install::{InstallOptions, install_from_git};
use riman_integrations::git::sync::{
    CheckOutcome, SyncOptions, SyncOutcome, check_repository, sync_repository,
};
use riman_integrations::git::{
    BasicCredentials, GitError, GitErrorKind, GitOptions, open as open_repo, parse_repo_url,
};
use serde::{Deserialize, Serialize};

use crate::api::TaskRef;
use crate::error::ApiError;
use crate::event::ServerEvent;
use crate::github::{GitHubSettings, resolve_github_token};
use crate::state::AppState;
use crate::task::TaskStatus;

const INSTALL_TIMEOUT: Duration = Duration::from_secs(300);
const GIT_UPDATE_TIMEOUT: Duration = Duration::from_secs(300);
const GIT_TASK_KINDS: &[&str] = &["git-install", "git-check", "git-update", "instance"];

#[derive(Clone)]
struct GitInstallSettings {
    local_folder: PathBuf,
    username: String,
    token: String,
}

fn load_git_settings(paths: &Paths) -> Result<GitInstallSettings, String> {
    let loaded = SettingsStore::new(paths.clone())
        .load()
        .map_err(|error| format!("读取设置失败：{error}"))?;
    let mut settings = loaded.settings;
    settings.ensure_instance_defaults(paths.root());
    let instance = settings.active_instance().ok_or_else(|| {
        format!(
            "没有名为 {} 的实例（设置项 current_instance）",
            settings.current_instance
        )
    })?;
    let raw = instance.local_folder.trim();
    if raw.is_empty() {
        return Err("当前实例未配置本地模组目录（local_folder）".to_string());
    }
    let local_folder = PathBuf::from(raw);
    if !local_folder.is_absolute() {
        return Err(format!(
            "本地模组目录必须是绝对路径：{}",
            local_folder.display()
        ));
    }
    if !local_folder.is_dir() {
        return Err(format!("本地模组目录不存在：{}", local_folder.display()));
    }
    Ok(GitInstallSettings {
        local_folder,
        username: settings.github_username.trim().to_string(),
        token: settings.github_token.trim().to_string(),
    })
}

/// `POST /api/git/install` 请求体。
#[derive(Debug, Deserialize)]
pub struct GitInstallBody {
    /// 仓库地址（支持 http(s)、ssh、`git@` 与 `file://`；不允许内嵌凭据）。
    pub url: String,
    /// 显式指定分支；未指定时使用 URL 里 `/tree/<branch>` 提取的分支或仓库默认分支。
    #[serde(default)]
    pub branch: Option<String>,
}

fn clone_credentials(
    clone_url: &str,
    settings: &GitInstallSettings,
    env_token: Option<&str>,
) -> Option<BasicCredentials> {
    let https_url = clone_url.to_ascii_lowercase();
    if !https_url.starts_with("https://github.com/")
        && !https_url.starts_with("https://www.github.com/")
    {
        return None;
    }
    let github = GitHubSettings {
        username: settings.username.clone(),
        token: settings.token.clone(),
        update_check_enabled: true,
    };
    let token = resolve_github_token(&github, env_token).token?;
    let username = if settings.username.is_empty() {
        "x-access-token".to_string()
    } else {
        settings.username.clone()
    };
    Some(BasicCredentials::new(username, token.expose().to_string()))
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

/// `POST /api/git/install`：起一个 Git 安装任务，返回 `202 + task_id`。
///
/// 地址非法 / 未配置本地模组目录 `400`；目标目录已存在且非空 `409`；同类任务进行中 `409`。
pub async fn install(
    State(state): State<AppState>,
    Json(body): Json<GitInstallBody>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    crate::bisect::ensure_not_active(&state)?;
    let parsed = parse_repo_url(&body.url).ok_or_else(|| {
        ApiError::invalid_request(
            "无效的 Git 仓库地址：支持 http/https、ssh、git@ 与 file://，且地址里不能携带凭据",
        )
    })?;
    let explicit_branch = body
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    if explicit_branch
        .as_deref()
        .is_some_and(|branch| branch.chars().any(char::is_control))
    {
        return Err(ApiError::invalid_request("分支名包含无效的控制字符"));
    }
    let branch = explicit_branch.or(parsed.branch);

    let paths = state.paths().clone();
    let env_token = state.github_env_token();
    let url_for_credentials = parsed.clone_url.clone();
    let (settings, credentials) = tokio::task::spawn_blocking(move || {
        let settings = load_git_settings(&paths).map_err(ApiError::invalid_request)?;
        let credentials = clone_credentials(&url_for_credentials, &settings, env_token.as_deref());
        Ok::<_, ApiError>((settings, credentials))
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取 Git 安装设置失败：{error}")))??;

    let target = settings.local_folder.join(&parsed.repo_name);
    if existing_non_empty(&target) {
        return Err(ApiError::conflict(format!(
            "目标目录已存在或非空：{}",
            target.display()
        )));
    }

    let task = state
        .try_create_exclusive_task("git-install", GIT_TASK_KINDS)
        .ok_or_else(|| ApiError::conflict("已有 Git 任务进行中"))?;
    let worker = state.clone();
    let task_id = task.id.clone();
    let name = parsed.repo_name.clone();
    let clone_url = parsed.clone_url.clone();
    tokio::spawn(async move {
        run_install(
            worker,
            task_id,
            clone_url,
            target,
            name,
            branch,
            credentials,
        )
        .await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

async fn run_install(
    state: AppState,
    task_id: String,
    clone_url: String,
    target: PathBuf,
    name: String,
    branch: Option<String>,
    credentials: Option<BasicCredentials>,
) {
    if state
        .update_task(
            &task_id,
            TaskStatus::Running,
            Some(10),
            format!("正在安装 {name}"),
        )
        .is_none()
    {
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

    let options = InstallOptions {
        branch,
        depth: Some(1),
        credentials,
        git: GitOptions::default()
            .with_cancel(cancel)
            .with_timeout(INSTALL_TIMEOUT),
    };
    let install_target = target.clone();
    let result = tokio::task::spawn_blocking(move || {
        install_from_git(&clone_url, &install_target, &options)
    })
    .await;
    watcher.abort();

    match result {
        Ok(Ok(installed)) => {
            let installed_id = riman_core::hash::path_hash(&installed.path);
            let installed_name = installed
                .path
                .file_name()
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_else(|| name.clone());
            let paths = state.paths().clone();
            let rescan = tokio::task::spawn_blocking(move || {
                crate::instance::bootstrap_with(&paths, || None)
            })
            .await;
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
                    state.clear_todds_converted(&[installed_id]);
                    state.update_task(
                        &task_id,
                        TaskStatus::Succeeded,
                        Some(100),
                        format!("已安装模组 {installed_name}"),
                    );
                }
                Err(error) => {
                    state.clear_todds_converted(&[installed_id]);
                    state.update_task(
                        &task_id,
                        TaskStatus::Succeeded,
                        Some(100),
                        format!("已安装模组 {name}，但刷新模组列表失败：{error}"),
                    );
                }
            }
        }
        Ok(Err(error)) if error.kind() == GitErrorKind::Cancelled => {
            state.update_task(&task_id, TaskStatus::Cancelled, None, "已取消");
        }
        Ok(Err(error)) => {
            state.update_task(
                &task_id,
                TaskStatus::Failed,
                None,
                format!("安装失败：{}", git_error_message(&error)),
            );
        }
        Err(error) => {
            state.update_task(
                &task_id,
                TaskStatus::Failed,
                None,
                format!("安装失败：后台任务异常：{error}"),
            );
        }
    }
}

/// `POST /api/git/check` 请求体：缺省 / 空数组表示当前实例全部 Git 模组（ADR 0022 D3）。
#[derive(Debug, Default, Deserialize)]
pub struct GitCheckBody {
    #[serde(default)]
    pub ids: Option<Vec<String>>,
}

/// `POST /api/git/update` 请求体：非空，只接受当前实例的 Git 模组 `path_hash`。
#[derive(Debug, Default, Deserialize)]
pub struct GitUpdateBody {
    #[serde(default)]
    pub ids: Vec<String>,
}

#[derive(Clone)]
struct GitTarget {
    id: String,
    name: String,
    path: PathBuf,
}

#[derive(Debug, Serialize)]
struct GitCheckItem {
    id: String,
    name: String,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    ahead: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    behind: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}

#[derive(Debug, Serialize)]
struct GitCheckDetail {
    items: Vec<GitCheckItem>,
}

#[derive(Debug, Serialize)]
struct GitUpdateItem {
    id: String,
    name: String,
    outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}

#[derive(Debug, Serialize)]
struct GitUpdateDetail {
    items: Vec<GitUpdateItem>,
    updated: usize,
    failed: usize,
}

fn ensure_writable(state: &AppState) -> Result<(), ApiError> {
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }
    Ok(())
}

fn select_git_targets(
    state: &AppState,
    ids: Option<&[String]>,
) -> Result<Vec<GitTarget>, ApiError> {
    let explicit = ids.filter(|ids| !ids.is_empty());
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    if let Some(ids) = explicit {
        for raw in ids {
            let id = raw.trim();
            if id.is_empty() {
                return Err(ApiError::invalid_request("模组 id 不能为空"));
            }
            if !seen.insert(id.to_string()) {
                continue;
            }
            let Some(item) = state.find_mod(id) else {
                return Err(ApiError::invalid_request(
                    "所选模组不存在或已变化，请刷新后重试",
                ));
            };
            if item.mod_type != ModType::Git {
                return Err(ApiError::invalid_request("仅支持 Git 模组"));
            }
            targets.push(GitTarget {
                id: item.path_hash.clone(),
                name: item.name().to_string(),
                path: item.path,
            });
        }
    } else {
        for item in state.mods() {
            if item.mod_type == ModType::Git {
                targets.push(GitTarget {
                    id: item.path_hash.clone(),
                    name: item.name().to_string(),
                    path: item.path,
                });
            }
        }
    }
    if targets.is_empty() {
        return Err(ApiError::invalid_request("当前实例没有 Git 模组"));
    }
    Ok(targets)
}

async fn load_task_git_settings(state: &AppState) -> Result<GitInstallSettings, ApiError> {
    let paths = state.paths().clone();
    tokio::task::spawn_blocking(move || {
        load_git_settings(&paths).map_err(ApiError::invalid_request)
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取 Git 设置失败：{error}")))?
}

fn spawn_cancel_watcher(
    state: &AppState,
    task_id: &str,
    cancel: CancelToken,
) -> tokio::task::JoinHandle<()> {
    let state = state.clone();
    let task_id = task_id.to_string();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(150)).await;
            if !state.task_is_active(&task_id) {
                cancel.cancel();
                break;
            }
        }
    })
}

fn repo_credentials(
    path: &Path,
    settings: &GitInstallSettings,
    env_token: Option<&str>,
) -> Option<BasicCredentials> {
    let repo = open_repo(path).ok()?;
    let remote = repo.find_remote("origin").ok()?;
    let url = remote.url().ok()?.to_string();
    clone_credentials(&url, settings, env_token)
}

fn short_hash(hash: &str) -> String {
    hash.chars().take(7).collect()
}

fn check_item(target: &GitTarget, outcome: CheckOutcome) -> GitCheckItem {
    match outcome {
        CheckOutcome::UpToDate { .. } => GitCheckItem {
            id: target.id.clone(),
            name: target.name.clone(),
            status: "up_to_date",
            ahead: None,
            behind: None,
            message: None,
        },
        CheckOutcome::UpdateAvailable { behind, .. } => GitCheckItem {
            id: target.id.clone(),
            name: target.name.clone(),
            status: "update_available",
            ahead: None,
            behind: Some(behind),
            message: None,
        },
        CheckOutcome::Ahead { .. } => GitCheckItem {
            id: target.id.clone(),
            name: target.name.clone(),
            status: "ahead",
            ahead: None,
            behind: None,
            message: None,
        },
        CheckOutcome::Diverged { ahead, behind } => GitCheckItem {
            id: target.id.clone(),
            name: target.name.clone(),
            status: "diverged",
            ahead: Some(ahead),
            behind: Some(behind),
            message: None,
        },
    }
}

/// `POST /api/git/check`：检查当前实例 Git 模组的远端更新（只 fetch，不改工作区）。
pub async fn check(
    State(state): State<AppState>,
    Json(body): Json<GitCheckBody>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    ensure_writable(&state)?;
    let targets = select_git_targets(&state, body.ids.as_deref())?;
    let settings = load_task_git_settings(&state).await?;
    let env_token = state.github_env_token();
    let task = state
        .try_create_exclusive_task("git-check", GIT_TASK_KINDS)
        .ok_or_else(|| ApiError::conflict("已有 Git 任务进行中"))?;
    let worker = state.clone();
    let task_id = task.id.clone();
    tokio::spawn(async move {
        run_check(worker, task_id, targets, settings, env_token).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

async fn run_check(
    state: AppState,
    task_id: String,
    targets: Vec<GitTarget>,
    settings: GitInstallSettings,
    env_token: Option<String>,
) {
    let total = targets.len();
    if state
        .update_task(
            &task_id,
            TaskStatus::Running,
            Some(5),
            format!("正在检查 {total} 个 Git 模组"),
        )
        .is_none()
    {
        return;
    }
    let cancel = CancelToken::new();
    let watcher = spawn_cancel_watcher(&state, &task_id, cancel.clone());
    let mut items = Vec::with_capacity(total);
    for (index, target) in targets.iter().enumerate() {
        if !state.task_is_active(&task_id) {
            watcher.abort();
            return;
        }
        let progress = (10 + (index as u32 * 80 / total.max(1) as u32)) as u8;
        if state
            .update_task(
                &task_id,
                TaskStatus::Running,
                Some(progress),
                format!("正在检查 {}", target.name),
            )
            .is_none()
        {
            watcher.abort();
            return;
        }
        let path = target.path.clone();
        let settings_for = settings.clone();
        let token_for = env_token.clone();
        let cancel_for = cancel.clone();
        let result = tokio::task::spawn_blocking(move || {
            let credentials = repo_credentials(&path, &settings_for, token_for.as_deref());
            let options = SyncOptions {
                credentials,
                git: GitOptions::default()
                    .with_cancel(cancel_for)
                    .with_timeout(GIT_UPDATE_TIMEOUT),
                ..SyncOptions::new()
            };
            check_repository(&path, &options)
        })
        .await;
        if !state.task_is_active(&task_id) {
            watcher.abort();
            return;
        }
        match result {
            Ok(Ok(outcome)) => items.push(check_item(target, outcome)),
            Ok(Err(error)) if error.kind() == GitErrorKind::Cancelled => {
                watcher.abort();
                state.update_task(&task_id, TaskStatus::Cancelled, None, "已取消");
                return;
            }
            Ok(Err(error)) => items.push(GitCheckItem {
                id: target.id.clone(),
                name: target.name.clone(),
                status: "error",
                ahead: None,
                behind: None,
                message: Some(error.kind().message().to_string()),
            }),
            Err(_) => items.push(GitCheckItem {
                id: target.id.clone(),
                name: target.name.clone(),
                status: "error",
                ahead: None,
                behind: None,
                message: Some("后台任务异常".to_string()),
            }),
        }
    }
    watcher.abort();
    let available = items
        .iter()
        .filter(|item| item.status == "update_available")
        .count();
    let errors = items.iter().filter(|item| item.status == "error").count();
    let detail = GitCheckDetail { items };
    let message = format!("检查完成：{available} 个可更新，{errors} 个失败");
    state.update_task_with_detail(
        &task_id,
        TaskStatus::Succeeded,
        Some(100),
        message,
        serde_json::to_value(detail).ok(),
    );
}

/// `POST /api/git/update`：对所选 Git 模组执行 fast-forward 更新。
pub async fn update(
    State(state): State<AppState>,
    Json(body): Json<GitUpdateBody>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    ensure_writable(&state)?;
    crate::bisect::ensure_not_active(&state)?;
    if body.ids.is_empty() {
        return Err(ApiError::invalid_request("ids 不能为空"));
    }
    let targets = select_git_targets(&state, Some(&body.ids))?;
    let settings = load_task_git_settings(&state).await?;
    let env_token = state.github_env_token();
    let task = state
        .try_create_exclusive_task("git-update", GIT_TASK_KINDS)
        .ok_or_else(|| ApiError::conflict("已有 Git 任务进行中"))?;
    let worker = state.clone();
    let task_id = task.id.clone();
    tokio::spawn(async move {
        run_update(worker, task_id, targets, settings, env_token).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

async fn refresh_mods_after_update(state: &AppState) -> bool {
    let paths = state.paths().clone();
    let rescan =
        tokio::task::spawn_blocking(move || crate::instance::bootstrap_with(&paths, || None)).await;
    match rescan {
        Ok(boot) => {
            state.replace_mods_keep_active(boot.mods);
            if let Some(instance) = boot.instance {
                state.set_instance(instance);
            }
            state.emit(ServerEvent::ModsChanged {
                lists: vec!["active".to_string(), "inactive".to_string()],
            });
            true
        }
        Err(_) => false,
    }
}

async fn run_update(
    state: AppState,
    task_id: String,
    targets: Vec<GitTarget>,
    settings: GitInstallSettings,
    env_token: Option<String>,
) {
    let total = targets.len();
    if state
        .update_task(
            &task_id,
            TaskStatus::Running,
            Some(5),
            format!("正在更新 {total} 个 Git 模组"),
        )
        .is_none()
    {
        return;
    }
    let cancel = CancelToken::new();
    let watcher = spawn_cancel_watcher(&state, &task_id, cancel.clone());
    let mut items = Vec::with_capacity(total);
    let mut updated = 0usize;
    let mut failed = 0usize;
    let mut updated_ids: Vec<String> = Vec::new();
    for (index, target) in targets.iter().enumerate() {
        if !state.task_is_active(&task_id) {
            watcher.abort();
            return;
        }
        let progress = (10 + (index as u32 * 80 / total.max(1) as u32)) as u8;
        if state
            .update_task(
                &task_id,
                TaskStatus::Running,
                Some(progress),
                format!("正在更新 {}", target.name),
            )
            .is_none()
        {
            watcher.abort();
            return;
        }
        let path = target.path.clone();
        let settings_for = settings.clone();
        let token_for = env_token.clone();
        let cancel_for = cancel.clone();
        let result = tokio::task::spawn_blocking(move || {
            let credentials = repo_credentials(&path, &settings_for, token_for.as_deref());
            let options = SyncOptions {
                credentials,
                git: GitOptions::default()
                    .with_cancel(cancel_for)
                    .with_timeout(GIT_UPDATE_TIMEOUT),
                ..SyncOptions::new()
            };
            sync_repository(&path, &options)
        })
        .await;
        if !state.task_is_active(&task_id) {
            watcher.abort();
            return;
        }
        match result {
            Ok(Ok(SyncOutcome::Updated { from, to })) => {
                updated += 1;
                updated_ids.push(target.id.clone());
                items.push(GitUpdateItem {
                    id: target.id.clone(),
                    name: target.name.clone(),
                    outcome: "updated",
                    from: Some(short_hash(&from)),
                    to: Some(short_hash(&to)),
                    message: None,
                });
            }
            Ok(Ok(SyncOutcome::UpToDate { .. })) => items.push(GitUpdateItem {
                id: target.id.clone(),
                name: target.name.clone(),
                outcome: "up_to_date",
                from: None,
                to: None,
                message: None,
            }),
            Ok(Ok(SyncOutcome::Ahead { .. })) => items.push(GitUpdateItem {
                id: target.id.clone(),
                name: target.name.clone(),
                outcome: "ahead",
                from: None,
                to: None,
                message: None,
            }),
            Ok(Err(error)) if error.kind() == GitErrorKind::Cancelled => {
                watcher.abort();
                state.update_task(&task_id, TaskStatus::Cancelled, None, "已取消");
                return;
            }
            Ok(Err(error)) => {
                failed += 1;
                let outcome = match error.kind() {
                    GitErrorKind::DirtyWorkTree => "dirty",
                    GitErrorKind::Diverged => "diverged",
                    _ => "error",
                };
                items.push(GitUpdateItem {
                    id: target.id.clone(),
                    name: target.name.clone(),
                    outcome,
                    from: None,
                    to: None,
                    message: Some(error.kind().message().to_string()),
                });
            }
            Err(_) => {
                failed += 1;
                items.push(GitUpdateItem {
                    id: target.id.clone(),
                    name: target.name.clone(),
                    outcome: "error",
                    from: None,
                    to: None,
                    message: Some("后台任务异常".to_string()),
                });
            }
        }
    }
    watcher.abort();

    let mut refresh_failed = false;
    if updated > 0 {
        refresh_failed = !refresh_mods_after_update(&state).await;
        state.clear_todds_converted(&updated_ids);
    }
    let status = if failed > 0 {
        TaskStatus::Failed
    } else {
        TaskStatus::Succeeded
    };
    let mut message = if failed > 0 {
        format!("Git 更新完成：更新 {updated} 个，失败 {failed} 个")
    } else if updated > 0 {
        format!("已更新 {updated} 个 Git 模组")
    } else {
        "所选 Git 模组无需更新".to_string()
    };
    if refresh_failed {
        message.push_str("（刷新模组列表失败）");
    }
    let detail = GitUpdateDetail {
        items,
        updated,
        failed,
    };
    state.update_task_with_detail(
        &task_id,
        status,
        Some(100),
        message,
        serde_json::to_value(detail).ok(),
    );
}

/// 面向用户的错误文案：类别消息 + 详情（详情已由集成层脱敏）。
fn git_error_message(error: &GitError) -> String {
    match error.detail() {
        Some(detail) if !detail.is_empty() => format!("{}（{detail}）", error.kind().message()),
        _ => error.kind().message().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_non_empty_directories_and_missing_paths() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let dir =
            std::env::temp_dir().join(format!("riman-git-target-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        assert!(!existing_non_empty(&dir.join("missing")));
        assert!(!existing_non_empty(&dir));
        std::fs::write(dir.join("file.txt"), b"x").expect("写文件");
        assert!(existing_non_empty(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }
}
