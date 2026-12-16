//! Git 模组安装：`POST /api/git/install`（ADR 0001 P3 / ADR 0006 D6）。
//!
//! 克隆到临时目录 → 校验 `About/About.xml` → 移入活动实例的 `local_folder/<repo>`；
//! 失败不改目标目录。安装由 `git-install` 任务执行，完成后重新扫描并推送 `mods_changed`。
//! token 只以内存凭据交给 libgit2（仅 `https://github.com`），不拼进 URL、不落盘（D4 / H12）。

use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use rimsort_core::{Paths, SettingsStore};
use rimsort_integrations::CancelToken;
use rimsort_integrations::git::install::{InstallOptions, install_from_git};
use rimsort_integrations::git::{
    BasicCredentials, GitError, GitErrorKind, GitOptions, parse_repo_url,
};
use serde::Deserialize;

use crate::api::TaskRef;
use crate::error::ApiError;
use crate::event::ServerEvent;
use crate::github::{GitHubSettings, resolve_github_token};
use crate::state::AppState;
use crate::task::TaskStatus;

const INSTALL_TIMEOUT: Duration = Duration::from_secs(300);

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
        .try_create_task("git-install")
        .ok_or_else(|| ApiError::conflict("已有 Git 安装任务进行中"))?;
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
                    let installed_name = installed
                        .path
                        .file_name()
                        .map(|value| value.to_string_lossy().into_owned())
                        .unwrap_or_else(|| name.clone());
                    state.update_task(
                        &task_id,
                        TaskStatus::Succeeded,
                        Some(100),
                        format!("已安装模组 {installed_name}"),
                    );
                }
                Err(error) => {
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
            std::env::temp_dir().join(format!("rimsort-git-target-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        assert!(!existing_non_empty(&dir.join("missing")));
        assert!(!existing_non_empty(&dir));
        std::fs::write(dir.join("file.txt"), b"x").expect("写文件");
        assert!(existing_non_empty(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }
}
