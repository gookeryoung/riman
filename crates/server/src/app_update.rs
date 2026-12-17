//! 应用更新下载任务（ADR 0027 / S0013）。
//!
//! 只负责「查最新稳定版 → 选平台安装包 → 下载到 cache/updates → sha256 校验 → 写入 prepared」；
//! 安装交接由桌面壳 `install_app_update` 完成。任务消息与 detail 不携带本机路径（H12）。

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use rimsort_integrations::cancel::CancelToken;
use rimsort_integrations::github::auth::ResolvedToken;
use rimsort_integrations::github::{GitHubClient, GitHubConfig, GitHubError};
use rimsort_integrations::update::{
    InstallerKind, MAX_APP_UPDATE_BYTES, Platform, PreparedUpdate, UpdateError,
    check_for_app_update, download_and_prepare, is_install_supported, select_asset,
};
use serde::Serialize;

use crate::api::TaskRef;
use crate::error::ApiError;
use crate::github::{UPDATE_OWNER, UPDATE_REPO, load_github_settings, resolve_github_token};
use crate::state::AppState;
use crate::task::TaskStatus;

pub(crate) const APP_UPDATE_TASK_KIND: &str = "app-update";

/// `POST /api/github/update/download`：创建互斥的 `app-update` 下载任务。
pub async fn download(
    State(state): State<AppState>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let paths = state.paths().clone();
    let env_token = state.github_env_token();
    let base = state.github_base();
    let (settings, resolved) = tokio::task::spawn_blocking(move || {
        let settings =
            load_github_settings(&paths).map_err(|_| ApiError::internal("读取 GitHub 设置失败"))?;
        let resolved = resolve_github_token(&settings, env_token.as_deref());
        Ok::<_, ApiError>((settings, resolved))
    })
    .await
    .map_err(|_| ApiError::internal("读取 GitHub 设置失败"))??;

    if !settings.update_check_enabled {
        return Err(ApiError::invalid_request(
            "已关闭 GitHub 更新检查（设置项 github_update_check_enabled）",
        ));
    }

    let client = build_client(&base, resolved)?;
    let task = state
        .try_create_task(APP_UPDATE_TASK_KIND)
        .ok_or_else(|| ApiError::conflict("已有应用更新下载任务进行中"))?;
    let task_id = task.id.clone();
    state.clear_prepared_update();

    let state_for_worker = state.clone();
    let client = Arc::new(client);
    tokio::spawn(async move {
        run_download(state_for_worker, task_id, client).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

fn build_client(base: &str, resolved: ResolvedToken) -> Result<GitHubClient, ApiError> {
    let mut config = GitHubConfig::new()
        .with_base_url_str(base)
        .map_err(|_| ApiError::internal("GitHub 地址配置无效"))?;
    config.request_timeout = Duration::from_secs(15);
    if let Some(token) = resolved.token {
        config = config.with_token(token);
    }
    GitHubClient::new(config).map_err(|_| ApiError::internal("初始化 GitHub 客户端失败"))
}

async fn run_download(state: AppState, task_id: String, client: Arc<GitHubClient>) {
    if state
        .update_task(&task_id, TaskStatus::Running, Some(2), "正在获取最新版本")
        .is_none()
    {
        return;
    }

    let cache_dir = state.paths().updates_dir();
    let cleanup = tokio::task::spawn_blocking({
        let cache_dir = cache_dir.clone();
        move || clear_update_cache(&cache_dir)
    })
    .await;
    if !matches!(cleanup, Ok(Ok(()))) {
        finish_failure(&state, &task_id, "update.io", "清理安装包缓存失败");
        return;
    }

    let cancel = CancelToken::new();
    let watcher = spawn_cancel_watcher(&state, &task_id, &cancel);
    let outcome = execute_download(&state, &task_id, &client, &cache_dir, &cancel).await;
    watcher.abort();

    if !state.task_is_active(&task_id) {
        return;
    }

    match outcome {
        Ok(prepared) => {
            if state
                .update_task(&task_id, TaskStatus::Running, Some(80), "正在校验安装包")
                .is_none()
            {
                let _ = std::fs::remove_file(&prepared.path);
                return;
            }
            if state.settings_summary().enable_backup_before_update {
                let paths = state.paths().clone();
                let backed_up =
                    tokio::task::spawn_blocking(move || backup_settings_before_update(&paths))
                        .await;
                if !matches!(backed_up, Ok(Ok(_))) {
                    tracing::warn!("应用更新前备份设置失败，继续交接安装包");
                }
            }
            let detail = AppUpdateSuccessDetail {
                asset_name: prepared.asset_name.clone(),
                installer: prepared.installer.as_str(),
                sha256: prepared.sha256.clone(),
            };
            state.set_prepared_update(prepared.clone());
            let finished = state.update_task_with_detail(
                &task_id,
                TaskStatus::Succeeded,
                Some(100),
                format!("已下载并校验 {}", prepared.asset_name),
                serde_json::to_value(detail).ok(),
            );
            if finished.is_none() {
                // 极小窗口内被取消：回退 prepared 并清理文件，避免留下未关联任务的安装包。
                state.clear_prepared_update_if(&prepared);
                let _ = std::fs::remove_file(&prepared.path);
            }
        }
        Err(failure) => {
            finish_failure(&state, &task_id, failure.code, failure.message);
        }
    }
}

async fn execute_download(
    state: &AppState,
    task_id: &str,
    client: &GitHubClient,
    cache_dir: &Path,
    cancel: &CancelToken,
) -> Result<PreparedUpdate, UpdateFailure> {
    let release =
        check_for_app_update(client, UPDATE_OWNER, UPDATE_REPO, env!("CARGO_PKG_VERSION"))
            .await
            .map_err(UpdateFailure::from_update_error)?;
    let Some(release) = release else {
        return Err(UpdateFailure::new(
            "update.no_update",
            "当前已是最新版本，无需下载",
        ));
    };
    let Some(asset) = select_asset(&release.assets, Platform::current()) else {
        return Err(UpdateFailure::new(
            "update.no_asset",
            "当前平台没有可用的安装包",
        ));
    };
    let kind = InstallerKind::from_asset_name(&asset.name);
    if !is_install_supported(kind) {
        return Err(UpdateFailure::new(
            "update.unsupported_installer",
            "该安装包不支持自动安装",
        ));
    }
    if asset.size.is_some_and(|size| size > MAX_APP_UPDATE_BYTES) {
        return Err(UpdateFailure::new(
            "update.too_large",
            "安装包超过 100 MiB 上限",
        ));
    }

    if state
        .update_task(
            task_id,
            TaskStatus::Running,
            Some(20),
            format!("正在下载 {}", asset.name),
        )
        .is_none()
    {
        return Err(UpdateFailure::cancelled());
    }

    let prepared = download_and_prepare(client, asset, cache_dir, None, Some(cancel))
        .await
        .map_err(UpdateFailure::from_update_error)?;
    Ok(prepared)
}

fn finish_failure(state: &AppState, task_id: &str, code: &str, message: &str) {
    if !state.task_is_active(task_id) {
        return;
    }
    let detail = serde_json::json!({ "code": code });
    state.update_task_with_detail(task_id, TaskStatus::Failed, None, message, Some(detail));
}

/// ADR 0030 P1：`enable_backup_before_update` 开启时，在交接安装包前把
/// `settings.json` 与 `ui-prefs.json` 复制到 `backups/app_update/<时间戳>/`（只读源文件）。
fn backup_settings_before_update(paths: &rimsort_core::Paths) -> std::io::Result<bool> {
    let sources = [
        (paths.settings_file(), "settings.json"),
        (paths.ui_prefs_file(), "ui-prefs.json"),
    ];
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    let dir = paths
        .backups_dir()
        .join("app_update")
        .join(stamp.to_string());
    let mut copied = false;
    for (source, name) in sources {
        if !source.is_file() {
            continue;
        }
        std::fs::create_dir_all(&dir)?;
        std::fs::copy(&source, dir.join(name))?;
        copied = true;
    }
    Ok(copied)
}

fn clear_update_cache(dir: &Path) -> std::io::Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            std::fs::remove_dir_all(&path)?;
        } else {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

fn spawn_cancel_watcher(
    state: &AppState,
    task_id: &str,
    cancel: &CancelToken,
) -> tokio::task::JoinHandle<()> {
    let state = state.clone();
    let task_id = task_id.to_string();
    let cancel = cancel.clone();
    tokio::spawn(async move {
        loop {
            if !state.task_is_active(&task_id) {
                cancel.cancel();
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
}

#[derive(Debug, Clone, Serialize)]
struct AppUpdateSuccessDetail {
    asset_name: String,
    installer: &'static str,
    sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct UpdateFailure {
    code: &'static str,
    message: &'static str,
}

impl UpdateFailure {
    fn new(code: &'static str, message: &'static str) -> Self {
        Self { code, message }
    }

    fn cancelled() -> Self {
        Self::new("update.cancelled", "已取消")
    }

    fn from_update_error(error: UpdateError) -> Self {
        match error {
            UpdateError::GitHub(error) => Self::from_github_error(&error),
            UpdateError::MissingDigest => {
                Self::new("update.missing_digest", "安装包缺少 sha256 摘要，无法校验")
            }
            UpdateError::ChecksumMismatch { .. } => {
                Self::new("update.checksum_mismatch", "安装包 sha256 校验失败")
            }
            UpdateError::TooLarge { .. } => {
                Self::new("update.too_large", "安装包超过 100 MiB 上限")
            }
            UpdateError::NoAssetForPlatform => {
                Self::new("update.no_asset", "当前平台没有可用的安装包")
            }
            UpdateError::Io { .. } => Self::new("update.io", "写入安装包缓存失败"),
            UpdateError::Cancelled => Self::cancelled(),
        }
    }

    /// 固定中文文案，绝不透传 GitHub 原始错误文本或本机路径（H12）。
    fn from_github_error(error: &GitHubError) -> Self {
        let code = error.code();
        let message = match error {
            GitHubError::Unauthorized | GitHubError::Forbidden { .. } => {
                "GitHub 拒绝访问，请检查 token 权限"
            }
            GitHubError::RateLimited { .. } => "GitHub 请求触发限流，请稍后重试",
            GitHubError::NotFound => "未找到可用的版本发布信息",
            GitHubError::Network { .. }
            | GitHubError::Server { .. }
            | GitHubError::Unexpected { .. } => "连接 GitHub 失败，请检查网络后重试",
            GitHubError::Decode { .. } | GitHubError::Validation { .. } => {
                "GitHub 返回的更新信息无效"
            }
            GitHubError::Io { .. } => "写入安装包缓存失败",
            GitHubError::TooLarge { .. } => "更新包超过大小上限",
            GitHubError::Cancelled => "已取消",
        };
        Self { code, message }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("系统时间应晚于 UNIX_EPOCH")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rimsort-app-update-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        dir
    }

    #[test]
    fn failure_messages_are_fixed_and_path_free() {
        let io = UpdateFailure::from_update_error(UpdateError::Io {
            message: "C:\\Users\\secret\\cache\\updates".to_string(),
        });
        assert_eq!(io.code, "update.io");
        assert!(!io.message.contains("secret"));
        assert!(!io.message.contains("C:\\"));

        let github = UpdateFailure::from_update_error(UpdateError::GitHub(GitHubError::Network {
            kind: rimsort_integrations::github::NetworkKind::Connect,
            message: "http://127.0.0.1/secret".to_string(),
        }));
        assert_eq!(github.code, "github.network");
        assert!(!github.message.contains("secret"));
        assert!(!github.message.contains("127.0.0.1"));
    }

    #[test]
    fn clears_existing_cache_entries_and_ignores_missing_dir() {
        let dir = temp_dir("cache");
        let nested = dir.join("nested");
        std::fs::create_dir_all(&nested).expect("建子目录");
        std::fs::write(dir.join("old.exe.part"), b"part").expect("写旧文件");
        std::fs::write(nested.join("file"), b"nested").expect("写子目录文件");
        clear_update_cache(&dir).expect("清理应成功");
        assert!(std::fs::read_dir(&dir).expect("读目录").next().is_none());

        let missing = dir.join("missing");
        clear_update_cache(&missing).expect("目录不存在应忽略");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_settings_before_update_copies_existing_files() {
        let root = temp_dir("backup");
        let paths = rimsort_core::Paths::from_root(root.clone());
        assert!(!backup_settings_before_update(&paths).expect("无文件时不报错"));
        std::fs::write(paths.settings_file(), "{\"schema_version\":1}").expect("写 settings");
        std::fs::write(paths.ui_prefs_file(), "{}").expect("写 ui-prefs");
        assert!(backup_settings_before_update(&paths).expect("备份"));
        let dir = paths.backups_dir().join("app_update");
        let stamp = std::fs::read_dir(&dir)
            .expect("备份目录")
            .next()
            .expect("至少一个时间戳目录")
            .expect("条目")
            .path();
        assert_eq!(
            std::fs::read_to_string(stamp.join("settings.json")).expect("备份 settings"),
            "{\"schema_version\":1}"
        );
        assert_eq!(
            std::fs::read_to_string(stamp.join("ui-prefs.json")).expect("备份 ui-prefs"),
            "{}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
