//! Steam 外部集成接线：SteamCMD 下载任务、合集导入与能力探测（ADR 0001 P3 / ADR 0005）。
//!
//! 领域与外部调用在 `rimsort-core` / `rimsort-integrations`；这里只做装配：
//! - SteamCMD 可执行文件由 `rimsort serve --steamcmd` 或 `RIMSORT_STEAMCMD` 注入 `AppState`，
//!   未配置 / 文件不存在时下载入口关闭（`GET /api/steam/status` 的 `download = false`）；
//! - 下载目标目录取当前实例的 `steamcmd_install_path`，下载参数取设置里的
//!   `steamcmd_validate_downloads` / `steamcmd_delete_before_update`；
//! - 合集展开复用 `SteamClient::import_collection`，匹配到的已装有效模组按合集顺序追加到
//!   激活列表末尾（ADR 0005 D7）。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use rimsort_core::{Paths, SettingsStore};
use rimsort_integrations::CancelToken;
use rimsort_integrations::Error as IntegrationError;
use rimsort_integrations::steam::ApiKey;
use rimsort_integrations::steam::client::{SteamClient, SteamClientConfig};
use rimsort_integrations::steam::cmd::{DownloadEvent, SteamCmd, SteamCmdConfig};
use rimsort_integrations::steam::collection::{CollectionExpansion, extract_collection_id};
use rimsort_integrations::steam::validate_published_file_id;
use serde::{Deserialize, Serialize};

use crate::api::TaskRef;
use crate::error::ApiError;
use crate::event::ServerEvent;
use crate::state::AppState;
use crate::task::TaskStatus;

/// 覆盖 SteamCMD 可执行文件（或含 `steamcmd(.exe)` 的目录）的环境变量。
pub const STEAMCMD_ENV: &str = "RIMSORT_STEAMCMD";

/// 把用户给的路径解析成 SteamCMD 可执行文件。
///
/// 目录按平台补 `steamcmd.exe`（Windows）或 `steamcmd.sh`（Linux / macOS）；
/// 文件原样返回。路径不存在时不报错，交给调用方按「SteamCMD 不可用」处理。
pub fn resolve_steamcmd(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    if !path.is_dir() {
        return path.to_path_buf();
    }
    #[cfg(windows)]
    const CANDIDATES: [&str; 1] = ["steamcmd.exe"];
    #[cfg(not(windows))]
    const CANDIDATES: [&str; 2] = ["steamcmd.sh", "steamcmd"];
    for name in CANDIDATES {
        let candidate = path.join(name);
        if candidate.is_file() {
            return candidate;
        }
    }
    path.join(CANDIDATES[0])
}

/// 读 `RIMSORT_STEAMCMD`；空串视为未配置。
pub fn steamcmd_from_env() -> Option<PathBuf> {
    let raw = std::env::var_os(STEAMCMD_ENV)?;
    let text = raw.to_string_lossy();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(resolve_steamcmd(trimmed))
}

/// 从设置里读下载 / 合集需要的字段；只读，不写盘。
struct SteamSettings {
    api_key: String,
    install_dir: PathBuf,
    validate: bool,
    delete_before_update: bool,
}

fn load_steam_settings(paths: &Paths) -> Result<SteamSettings, String> {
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
    let raw_dir = instance.steamcmd_install_path.trim();
    let install_dir = if raw_dir.is_empty() {
        instance.resolved_folder(paths.root())
    } else {
        PathBuf::from(raw_dir)
    };
    if !install_dir.is_absolute() {
        return Err(format!(
            "实例的 SteamCMD 内容目录必须是绝对路径：{}",
            install_dir.display()
        ));
    }
    Ok(SteamSettings {
        api_key: settings.steam_apikey.trim().to_string(),
        install_dir,
        validate: settings.steamcmd_validate_downloads,
        delete_before_update: settings.steamcmd_delete_before_update,
    })
}

fn download_config(paths: &Paths, executable: Option<PathBuf>) -> Result<SteamCmdConfig, ApiError> {
    let Some(executable) = executable else {
        return Err(ApiError::invalid_request(
            "SteamCMD 不可用：未配置 SteamCMD 路径（用 `rimsort serve --steamcmd <路径>` 或环境变量 RIMSORT_STEAMCMD 指定）",
        ));
    };
    if !executable.is_file() {
        return Err(ApiError::invalid_request(format!(
            "SteamCMD 不可用：{}",
            executable.display()
        )));
    }
    let steam = load_steam_settings(paths).map_err(ApiError::invalid_request)?;
    let mut config = SteamCmdConfig::new(executable, steam.install_dir);
    config.validate = steam.validate;
    config.delete_before_update = steam.delete_before_update;
    Ok(config)
}

fn client_config(state: &AppState, steam: &SteamSettings) -> SteamClientConfig {
    SteamClientConfig {
        api_key: steam.api_key.clone(),
        base_url: Some(state.steam_base()),
        cache_dir: Some(state.paths().cache_dir().join("steam")),
        steamcmd_executable: state.steamcmd(),
        steamcmd_dir: Some(steam.install_dir.clone()),
        validate_downloads: steam.validate,
        delete_before_update: steam.delete_before_update,
        ..SteamClientConfig::default()
    }
}

/// `GET /api/steam/status` 的响应（前端 `SteamStatus`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SteamStatus {
    /// 配置了合法的 `steam_apikey`：可导入合集、可全量建库。
    pub metadata: bool,
    /// 注入的 SteamCMD 可执行文件存在：可发起下载任务。
    pub download: bool,
}

/// `GET /api/steam/status`：能力探测，只返回布尔值，不回显 key 或路径（H12）。
pub async fn status(State(state): State<AppState>) -> Json<SteamStatus> {
    let paths = state.paths().clone();
    let metadata = tokio::task::spawn_blocking(move || {
        SettingsStore::new(paths).load().ok().is_some_and(|loaded| {
            let key = loaded.settings.steam_apikey.trim();
            !key.is_empty() && ApiKey::parse(key).is_ok()
        })
    })
    .await
    .unwrap_or(false);
    let download = state.steamcmd().is_some_and(|path| path.is_file());
    Json(SteamStatus { metadata, download })
}

/// `POST /api/steam/download` 请求体。
#[derive(Debug, Deserialize)]
pub struct SteamDownloadBody {
    /// Workshop id 列表；去重后按批下载（每批 25）。
    pub pfids: Vec<String>,
}

/// 校验并去重 pfid，保持输入顺序。
fn normalize_pfids(raw: &[String]) -> Result<Vec<String>, String> {
    if raw.is_empty() {
        return Err("pfids 不能为空：至少提供一个 Workshop id".to_string());
    }
    let mut unique = Vec::with_capacity(raw.len());
    for value in raw {
        let id = value.trim();
        validate_published_file_id(id).map_err(|error| error.to_string())?;
        if !unique.iter().any(|existing| existing == id) {
            unique.push(id.to_string());
        }
    }
    Ok(unique)
}

/// `POST /api/steam/download`：起一个 SteamCMD 下载任务，返回 `202 + task_id`。
///
/// `SteamCMD` 未配置 / 不存在、pfid 非法直接 `400`；已有下载任务进行中 `409`。
pub async fn download(
    State(state): State<AppState>,
    Json(body): Json<SteamDownloadBody>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let pfids = normalize_pfids(&body.pfids).map_err(ApiError::invalid_request)?;
    let paths = state.paths().clone();
    let executable = state.steamcmd();
    let config = tokio::task::spawn_blocking(move || download_config(&paths, executable))
        .await
        .map_err(|error| ApiError::internal(format!("读取 SteamCMD 设置失败：{error}")))??;

    let task = state
        .try_create_task("download")
        .ok_or_else(|| ApiError::conflict("已有下载任务进行中"))?;
    let worker = state.clone();
    let task_id = task.id.clone();
    tokio::spawn(async move {
        run_download(worker, task_id, config, pfids).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

async fn run_download(
    state: AppState,
    task_id: String,
    config: SteamCmdConfig,
    pfids: Vec<String>,
) {
    let total = pfids.len();
    if state
        .update_task(
            &task_id,
            TaskStatus::Running,
            Some(1),
            format!("准备下载 {total} 个条目"),
        )
        .is_none()
    {
        return;
    }

    let cancel = CancelToken::new();
    // 取消是协作式的：轮询任务是否已到终态，及时杀掉 SteamCMD 子进程（ADR 0005 I4）。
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

    let cmd = SteamCmd::new(config);
    let progress_state = state.clone();
    let progress_task = task_id.clone();
    let mut completed: BTreeSet<String> = BTreeSet::new();
    let mut failed: BTreeSet<String> = BTreeSet::new();
    let result = cmd
        .download(&pfids, &cancel, move |event| match event {
            DownloadEvent::ItemStarted(pfid) => {
                let done = completed.len() + failed.len();
                progress_state.update_task(
                    &progress_task,
                    TaskStatus::Running,
                    Some(progress_percent(done, total)),
                    format!("正在下载 {pfid}（已完成 {done}/{total}）"),
                );
            }
            DownloadEvent::ItemCompleted(pfid) => {
                completed.insert(pfid.clone());
                let done = completed.len() + failed.len();
                progress_state.update_task(
                    &progress_task,
                    TaskStatus::Running,
                    Some(progress_percent(done, total)),
                    format!("已下载 {pfid}（{done}/{total}）"),
                );
            }
            DownloadEvent::ItemFailed(pfid) => {
                failed.insert(pfid.clone());
                let done = completed.len() + failed.len();
                progress_state.update_task(
                    &progress_task,
                    TaskStatus::Running,
                    Some(progress_percent(done, total)),
                    format!("条目 {pfid} 下载失败（已处理 {done}/{total}）"),
                );
            }
            DownloadEvent::LoginFailed => {
                progress_state.update_task(
                    &progress_task,
                    TaskStatus::Running,
                    Some(1),
                    "Steam 匿名登录失败，请检查网络",
                );
            }
            // 原始输出不覆盖任务消息，避免刷屏；真值仍以任务终态与落盘目录为准。
            DownloadEvent::Stage(_) | DownloadEvent::Output(_) => {}
        })
        .await;
    watcher.abort();

    match result {
        Ok(report) => {
            if report.failed.is_empty() && report.completed.len() == total {
                let message = format!("下载完成：{} 个条目", report.completed.len());
                state.update_task(&task_id, TaskStatus::Succeeded, Some(100), message);
            } else if report.failed.is_empty() && report.completed.is_empty() {
                state.update_task(
                    &task_id,
                    TaskStatus::Failed,
                    None,
                    "下载失败：SteamCMD 未返回任何已下载条目",
                );
            } else {
                let message = if report.failed.is_empty() {
                    format!(
                        "下载未完成：成功 {} 个，共 {total} 个",
                        report.completed.len()
                    )
                } else {
                    format!(
                        "下载未完成：成功 {} 个，失败 {} 个（{}）；可在 Steam 客户端订阅后重试",
                        report.completed.len(),
                        report.failed.len(),
                        report.failed.join(", ")
                    )
                };
                state.update_task(&task_id, TaskStatus::Failed, None, message);
            }
        }
        Err(IntegrationError::Cancelled) => {
            state.update_task(&task_id, TaskStatus::Cancelled, None, "已取消");
        }
        Err(error) => {
            let message = match &error {
                IntegrationError::SteamCmdFailed { .. } => {
                    format!("下载失败：{error}；可在 Steam 客户端订阅后重试")
                }
                _ => format!("下载失败：{error}"),
            };
            state.update_task(&task_id, TaskStatus::Failed, None, message);
        }
    }
}

fn progress_percent(done: usize, total: usize) -> u8 {
    if total == 0 {
        return 95;
    }
    (5 + (done.min(total) * 90 / total) as u8).min(95)
}

/// `POST /api/steam/collections/import` 请求体。
#[derive(Debug, Deserialize)]
pub struct ImportCollectionBody {
    /// 合集链接或裸数字 id（支持 `?id=` 片段）。
    pub input: String,
}

/// `POST /api/steam/collections/import` 的响应（前端 `SteamCollectionImportResult`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CollectionImportResult {
    /// 访问到的合集 id（含嵌套）。
    pub collections: Vec<String>,
    /// 展开出的普通条目 id（按合集顺序去重）。
    pub members: Vec<String>,
    /// 不可访问 / 响应缺失的合集 id。
    pub missing: Vec<String>,
    /// 本次追加到激活列表末尾的模组（`path_hash`，按合集顺序）。
    pub appended: Vec<String>,
    /// 已在激活列表里的模组（`path_hash`）。
    pub already_active: Vec<String>,
    /// 合集里存在但当前未安装的 pfid，可交给 `/api/steam/download`。
    pub not_installed: Vec<String>,
    /// 已安装但扫描无效的 pfid，不追加。
    pub skipped_invalid: Vec<String>,
}

/// `POST /api/steam/collections/import`：展开合集并把已装有效成员追加到激活列表末尾。
///
/// 缺少 / 非法 `steam_apikey`、非法输入、不是合集 `400`；Steam 网络 / 上游失败 `502`。
pub async fn import_collection(
    State(state): State<AppState>,
    Json(body): Json<ImportCollectionBody>,
) -> Result<Json<CollectionImportResult>, ApiError> {
    let input = body.input.trim().to_string();
    if input.is_empty() {
        return Err(ApiError::invalid_request(
            "合集输入不能为空：请粘贴合集链接或数字 id",
        ));
    }
    if extract_collection_id(&input).is_none() {
        return Err(ApiError::invalid_request(format!(
            "无效的 Steam 合集链接或 id：{input}"
        )));
    }

    let paths = state.paths().clone();
    let steam = tokio::task::spawn_blocking(move || load_steam_settings(&paths))
        .await
        .map_err(|error| ApiError::internal(format!("读取 Steam 设置失败：{error}")))?
        .map_err(ApiError::invalid_request)?;
    if steam.api_key.is_empty() {
        return Err(ApiError::invalid_request(
            "未配置 Steam API key，无法导入合集（设置项 steam_apikey）",
        ));
    }
    ApiKey::parse(&steam.api_key)
        .map_err(|error| ApiError::invalid_request(format!("{error}（设置项 steam_apikey）")))?;

    let config = client_config(&state, &steam);
    let client = SteamClient::new(config, CancelToken::new())
        .map_err(|error| ApiError::internal(format!("初始化 Steam 客户端失败：{error}")))?;
    let expansion = client
        .import_collection(&input)
        .await
        .map_err(api_error_from_steam)?;
    Ok(Json(merge_collection_into_active(&state, &expansion)))
}

fn merge_collection_into_active(
    state: &AppState,
    expansion: &CollectionExpansion,
) -> CollectionImportResult {
    let mods = state.mods();
    let mut order = state.active_order();
    let mut active: BTreeSet<PathBuf> = order.iter().cloned().collect();
    let mut appended = Vec::new();
    let mut already_active = Vec::new();
    let mut not_installed = Vec::new();
    let mut skipped_invalid = Vec::new();

    for pfid in &expansion.members {
        let mut matched = mods
            .iter()
            .filter(|item| item.published_file_id.as_deref() == Some(pfid.as_str()));
        let Some(first) = matched.next() else {
            not_installed.push(pfid.clone());
            continue;
        };
        // 同一 pfid 有多份副本时优先取有效的那份（与排序 / 扫描口径一致）。
        let item = if first.valid {
            first
        } else if let Some(valid) = matched.find(|item| item.valid) {
            valid
        } else {
            skipped_invalid.push(pfid.clone());
            continue;
        };
        if active.contains(&item.path) {
            already_active.push(item.path_hash.clone());
        } else {
            active.insert(item.path.clone());
            order.push(item.path.clone());
            appended.push(item.path_hash.clone());
        }
    }

    if !appended.is_empty() {
        state.set_active_order(order);
        state.emit(ServerEvent::ModsChanged {
            lists: vec!["active".to_string()],
        });
    }

    CollectionImportResult {
        collections: expansion.collections.clone(),
        members: expansion.members.clone(),
        missing: expansion.missing.clone(),
        appended,
        already_active,
        not_installed,
        skipped_invalid,
    }
}

fn api_error_from_steam(error: IntegrationError) -> ApiError {
    match &error {
        IntegrationError::InvalidPublishedFileId(_)
        | IntegrationError::NotACollection(_)
        | IntegrationError::MissingApiKey
        | IntegrationError::InvalidApiKey
        | IntegrationError::Unavailable(_) => ApiError::invalid_request(error.to_string()),
        IntegrationError::Cancelled => ApiError::conflict(error.to_string()),
        IntegrationError::Network { .. }
        | IntegrationError::Upstream { .. }
        | IntegrationError::Unauthorized { .. }
        | IntegrationError::RateLimited { .. }
        | IntegrationError::Decode { .. }
        | IntegrationError::DeadlineExceeded(_) => ApiError::upstream(error.to_string()),
        _ => ApiError::internal(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_steamcmd_accepts_directory_and_file() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "rimsort-steam-resolve-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        let executable = if cfg!(windows) {
            dir.join("steamcmd.exe")
        } else {
            dir.join("steamcmd.sh")
        };
        std::fs::write(&executable, b"stub").expect("写占位文件");
        assert_eq!(resolve_steamcmd(&dir), executable);
        assert_eq!(resolve_steamcmd(&executable), executable);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn normalize_pfids_rejects_empty_and_invalid_and_dedupes() {
        assert!(normalize_pfids(&[]).is_err());
        assert!(normalize_pfids(&["../escape".to_string()]).is_err());
        assert_eq!(
            normalize_pfids(&[" 111 ".to_string(), "222".to_string(), "111".to_string()])
                .expect("合法"),
            vec!["111".to_string(), "222".to_string()]
        );
    }

    #[test]
    fn progress_percent_stays_between_5_and_95() {
        assert_eq!(progress_percent(0, 4), 5);
        assert_eq!(progress_percent(2, 4), 50);
        assert_eq!(progress_percent(4, 4), 95);
        assert_eq!(progress_percent(9, 4), 95);
    }
}
