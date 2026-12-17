//! Steam 外部集成接线：SteamCMD 下载任务、合集导入与能力探测（ADR 0001 P3 / ADR 0005）。
//!
//! 领域与外部调用在 `rimsort-core` / `rimsort-integrations`；这里只做装配：
//! - SteamCMD 可执行文件由 `rimsort serve --steamcmd` 或 `RIMSORT_STEAMCMD` 注入 `AppState`，
//!   未配置 / 文件不存在时下载入口关闭（`GET /api/steam/status` 的 `download = false`）；
//! - 下载目标目录取当前实例的 `steamcmd_install_path`，下载参数取设置里的
//!   `steamcmd_validate_downloads` / `steamcmd_delete_before_update`；
//! - 合集展开复用 `SteamClient::import_collection`，匹配到的已装有效模组按合集顺序追加到
//!   激活列表末尾（ADR 0005 D7）。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use rimsort_core::{
    AuxStore, ModType, Paths, SettingsStore, WorkshopUpdate, WorkshopUpdateInput,
    classify_workshop_updates,
};
use rimsort_integrations::CancelToken;
use rimsort_integrations::Error as IntegrationError;
use rimsort_integrations::http::HttpClientConfig;
use rimsort_integrations::steam::ApiKey;
use rimsort_integrations::steam::acf::AcfWorkshop;
use rimsort_integrations::steam::acf_ops;
use rimsort_integrations::steam::client::{SteamClient, SteamClientConfig};
use rimsort_integrations::steam::cmd::{DownloadEvent, SteamCmd, SteamCmdConfig};
use rimsort_integrations::steam::collection::{CollectionExpansion, extract_collection_id};
use rimsort_integrations::steam::public_api::SteamPublicApi;
use rimsort_integrations::steam::steamworks::{DownloadOutcome, SubscriptionOutcome};
use rimsort_integrations::steam::validate_published_file_id;
use rimsort_integrations::steam::worker;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::TaskRef;
use crate::error::ApiError;
use crate::event::ServerEvent;
use crate::state::AppState;
use crate::task::TaskStatus;

/// 覆盖 SteamCMD 可执行文件（或含 `steamcmd(.exe)` 的目录）的环境变量。
pub const STEAMCMD_ENV: &str = "RIMSORT_STEAMCMD";

/// 托管目录与安装校验期望的 SteamCMD 可执行文件名。
pub(crate) fn steamcmd_exe_name() -> &'static str {
    if cfg!(windows) {
        "steamcmd.exe"
    } else {
        "steamcmd.sh"
    }
}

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

fn executable_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    let candidate = dir.join(name);
    candidate.is_file().then_some(candidate)
}

fn executable_on_path(name: &str) -> Option<PathBuf> {
    let raw = std::env::var_os("PATH")?;
    std::env::split_paths(&raw)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// 自动识别本机已有的 SteamCMD（ADR 0024）。
///
/// 优先级：当前实例目录的 `steamcmd/`（兼容 Python 版布局与 `steamcmd_install_path`）→
/// 托管目录 `<root>/steamcmd/` → 同一数据根其他实例 → 旧版 RimSort 数据根 →
/// PATH → 平台常见安装目录。只在 `steamcmd_path` 为空、且 CLI / 环境变量未注入时调用。
pub fn autodetect_steamcmd(
    paths: &Paths,
    settings: &rimsort_core::settings::Settings,
) -> Option<PathBuf> {
    let name = steamcmd_exe_name();
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(instance) = settings.active_instance() {
        dirs.push(instance.resolved_folder(paths.root()).join("steamcmd"));
        let install = instance.steamcmd_install_path.trim();
        if !install.is_empty() {
            let install = PathBuf::from(install);
            dirs.push(install.join("steamcmd"));
            dirs.push(install);
        }
    } else if !settings.current_instance.trim().is_empty() {
        dirs.push(
            paths
                .instances_dir()
                .join(settings.current_instance.trim())
                .join("steamcmd"),
        );
    }
    dirs.push(paths.steamcmd_dir());
    if let Ok(entries) = std::fs::read_dir(paths.instances_dir()) {
        let mut others: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path().join("steamcmd"))
            .collect();
        others.sort();
        dirs.extend(others);
    }
    for legacy in paths.legacy_roots() {
        if let Some(instance) = settings.active_instance() {
            dirs.push(
                legacy
                    .join("instances")
                    .join(&instance.name)
                    .join("steamcmd"),
            );
        }
        dirs.push(legacy.join("steamcmd"));
    }
    if let Some(found) = dirs.iter().find_map(|dir| executable_in_dir(dir, name)) {
        return Some(found);
    }
    for candidate in ["steamcmd.exe", "steamcmd.sh", "steamcmd"] {
        if let Some(found) = executable_on_path(candidate) {
            return Some(found);
        }
    }
    #[cfg(windows)]
    {
        let common = [
            ("ProgramFiles(x86)", ["Steam", "steamcmd"]),
            ("ProgramFiles", ["Steam", "steamcmd"]),
            ("LOCALAPPDATA", ["Steam", "steamcmd"]),
        ];
        for (var, parts) in common {
            if let Some(base) = std::env::var_os(var) {
                let dir = parts
                    .iter()
                    .fold(PathBuf::from(base), |path, part| path.join(part));
                if let Some(found) = executable_in_dir(&dir, name) {
                    return Some(found);
                }
            }
        }
        if let Some(found) = executable_in_dir(Path::new(r"C:\SteamCMD"), name) {
            return Some(found);
        }
    }
    None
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

/// SteamCMD 的 Workshop ACF 路径：`<install_dir>/steamapps/workshop/appworkshop_294100.acf`。
pub fn steamcmd_acf_path(install_dir: &Path) -> PathBuf {
    install_dir
        .join("steamapps")
        .join("workshop")
        .join("appworkshop_294100.acf")
}

/// SteamCMD 的 depotcache 目录：`<install_dir>/depotcache`。
pub fn steamcmd_depotcache_dir(install_dir: &Path) -> PathBuf {
    install_dir.join("depotcache")
}

/// SteamCMD 已下载的 Workshop 内容根目录：
/// `<install_dir>/steamapps/workshop/content/294100`。
pub fn steamcmd_workshop_content_dir(install_dir: &Path) -> PathBuf {
    install_dir
        .join("steamapps")
        .join("workshop")
        .join("content")
        .join("294100")
}

/// 校验 SteamCMD 可执行文件并读取当前实例的 Steam 路径设置。
fn require_steamcmd(
    paths: &Paths,
    executable: Option<PathBuf>,
) -> Result<(PathBuf, SteamSettings), ApiError> {
    let Some(executable) = executable else {
        return Err(ApiError::invalid_request(
            "SteamCMD 不可用：未检测到 SteamCMD（可在外部集成设置 steamcmd_path、用 `rimsort serve --steamcmd <路径>`、环境变量 RIMSORT_STEAMCMD 指定，或安装托管 SteamCMD）",
        ));
    };
    if !executable.is_file() {
        return Err(ApiError::invalid_request(format!(
            "SteamCMD 不可用：{}",
            executable.display()
        )));
    }
    let steam = load_steam_settings(paths).map_err(ApiError::invalid_request)?;
    Ok((executable, steam))
}

fn download_config(paths: &Paths, executable: Option<PathBuf>) -> Result<SteamCmdConfig, ApiError> {
    let (executable, steam) = require_steamcmd(paths, executable)?;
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
    /// 解析到的 SteamCMD 可执行文件存在：可发起下载任务。
    pub download: bool,
    /// Steamworks 三态：`disabled` / `unavailable` / `ready`（ADR 0024：Steam 运行且启用集成时自动探测）。
    pub steamworks: &'static str,
    /// Steam 客户端进程是否在运行（只读探测）。
    pub steam_running: bool,
}

/// `GET /api/steam/status`：能力探测，只返回布尔值与状态枚举，不回显 key 或路径（H12）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ImportLegacySteamKeyResult {
    /// 是否从旧版（Python RimSort）配置中找到并写入了合法 key。
    pub imported: bool,
}

/// `POST /api/steam/apikey/import-legacy`：从旧版数据根的 `settings.json` 迁移已有
/// `steam_apikey` 到当前全局设置（只写、不回显 key / 路径，H12）。
///
/// 读取顺序：每个 `legacy_root` 的顶层 `settings.json`，再按目录名字典序查
/// `instances/*/settings.json`；只接受 `ApiKey::parse` 合法的 32 字符 key。
/// 找不到合法 key 时返回 `{ imported: false }`，不写盘。
pub async fn import_legacy_steam_key(
    State(state): State<AppState>,
) -> Result<Json<ImportLegacySteamKeyResult>, ApiError> {
    let paths = state.paths().clone();
    let imported = tokio::task::spawn_blocking(move || import_legacy_steam_key_sync(&paths))
        .await
        .map_err(|_| ApiError::internal("导入旧版 Steam API key 失败"))??;
    Ok(Json(ImportLegacySteamKeyResult { imported }))
}

fn import_legacy_steam_key_sync(paths: &Paths) -> Result<bool, ApiError> {
    let Some(key) = find_legacy_steam_key(paths) else {
        return Ok(false);
    };
    let patch = crate::settings::SettingsPatch::parse(&json!({ "steam_apikey": key }))
        .map_err(ApiError::invalid_request)?;
    let current = crate::settings::load_summary(paths);
    crate::settings::persist(paths, &current, &patch)?;
    Ok(true)
}

fn find_legacy_steam_key(paths: &Paths) -> Option<String> {
    for root in paths.legacy_roots() {
        if let Some(key) = read_steam_key_from_settings(&root.join("settings.json")) {
            return Some(key);
        }
        let Ok(entries) = std::fs::read_dir(root.join("instances")) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        dirs.sort();
        for dir in dirs {
            if let Some(key) = read_steam_key_from_settings(&dir.join("settings.json")) {
                return Some(key);
            }
        }
    }
    None
}

fn read_steam_key_from_settings(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let key = value.get("steam_apikey")?.as_str()?.trim();
    ApiKey::parse(key).ok().map(|_| key.to_string())
}

pub async fn status(State(state): State<AppState>) -> Json<SteamStatus> {
    let paths = state.paths().clone();
    let metadata_task = tokio::task::spawn_blocking(move || {
        SettingsStore::new(paths).load().ok().is_some_and(|loaded| {
            let key = loaded.settings.steam_apikey.trim();
            !key.is_empty() && ApiKey::parse(key).is_ok()
        })
    });
    let (metadata, steam_running) = tokio::join!(metadata_task, state.refresh_steam_status());
    let download = state.steamcmd().is_some_and(|path| path.is_file());
    Json(SteamStatus {
        metadata: metadata.unwrap_or(false),
        download,
        steamworks: state.steamworks_state(),
        steam_running,
    })
}

/// `POST /api/steam/ensure` 的响应。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SteamEnsureResult {
    /// 本次调用是否拉起了 Steam 客户端。
    pub started: bool,
    /// 调用结束前最近一次探测的 Steam 进程状态。
    pub steam_running: bool,
}

/// 拉起 Steam 后等待进程出现的轮询次数与间隔（共约 5 秒）。
const ENSURE_RUNNING_POLLS: u32 = 10;
const ENSURE_POLL_INTERVAL: Duration = Duration::from_millis(500);
/// Steamworks 初始化重试次数（Steam 刚启动时可能还没就绪）。
const ENSURE_INIT_ATTEMPTS: u32 = 3;

/// `POST /api/steam/ensure`：未运行则拉起 Steam，随后带重试地初始化 Steamworks。
///
/// 拉起失败返回 `400 invalid_request`；Steamworks 初始化失败不报错（原因经
/// `GET /api/steam/status` 的 `steamworks = "unavailable"` 体现）。
pub async fn ensure(State(state): State<AppState>) -> Result<Json<SteamEnsureResult>, ApiError> {
    let mut started = false;
    let mut running = state.steam_is_running();
    if !running {
        state
            .launch_steam_client()
            .map_err(ApiError::invalid_request)?;
        started = true;
        for _ in 0..ENSURE_RUNNING_POLLS {
            tokio::time::sleep(ENSURE_POLL_INTERVAL).await;
            if state.steam_is_running() {
                running = true;
                break;
            }
        }
    }
    if running {
        state.probe_steamworks(ENSURE_INIT_ATTEMPTS).await;
    }
    let steam_running = state.steam_is_running();
    Ok(Json(SteamEnsureResult {
        started,
        steam_running,
    }))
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
            let completed_pfids: Vec<String> = report.completed.to_vec();
            state.clear_todds_converted_by_pfids(&completed_pfids);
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

/// `POST /api/steam/depotcache/clear` 的响应。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DepotCacheResult {
    /// 是否真的删除了 depotcache（目录不存在时为 `false`）。
    pub cleared: bool,
}

/// `POST /api/steam/depotcache/clear`：清理 SteamCMD 的 depotcache 目录（ADR 0018 D2）。
///
/// SteamCMD 未配置 / 不存在或内容目录不存在 `400`；目录本身缺失返回 `{ cleared: false }`。
pub async fn clear_depotcache(
    State(state): State<AppState>,
) -> Result<Json<DepotCacheResult>, ApiError> {
    let paths = state.paths().clone();
    let executable = state.steamcmd();
    let install_dir = tokio::task::spawn_blocking(move || {
        require_steamcmd(&paths, executable).map(|(_, steam)| steam.install_dir)
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取 SteamCMD 设置失败：{error}")))??;
    if !install_dir.is_dir() {
        return Err(ApiError::invalid_request(format!(
            "SteamCMD 目录不存在：{}",
            install_dir.display()
        )));
    }
    let depotcache = steamcmd_depotcache_dir(&install_dir);
    let cleared = tokio::task::spawn_blocking(move || acf_ops::clear_depot_cache(&depotcache))
        .await
        .map_err(|error| ApiError::internal(format!("清理 depotcache 失败：{error}")))?
        .map_err(|error| ApiError::internal(format!("清理 depotcache 失败：{error}")))?;
    Ok(Json(DepotCacheResult { cleared }))
}

/// `POST /api/steam/acf/import` 的 `content` 大小上限（16 MiB）。
pub const ACF_IMPORT_MAX_BYTES: usize = 16 * 1024 * 1024;

/// `POST /api/steam/acf/import`：把客户端读出的 ACF 文本合并进当前 SteamCMD ACF。
///
/// 只接受 `{ "content": string }`（未知字段 / 缺字段 / 超限 `400`）；目标 ACF 缺失 `400`；
/// 目标 ACF 或导入内容解析失败 `422 parse_error` 且不写任何文件；写前复制 `<acf>.backup`。
pub async fn import_acf(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<acf_ops::ImportReport>, ApiError> {
    let Some(map) = body.as_object() else {
        return Err(ApiError::invalid_request("请求体必须是 JSON 对象"));
    };
    if let Some(key) = map.keys().find(|key| key.as_str() != "content") {
        return Err(ApiError::invalid_request(format!("未知字段：{key}")));
    }
    let Some(content) = map.get("content").and_then(Value::as_str) else {
        return Err(ApiError::invalid_request("缺少字符串字段 content"));
    };
    if content.len() > ACF_IMPORT_MAX_BYTES {
        return Err(ApiError::invalid_request("content 过大：最多 16 MiB"));
    }

    let paths = state.paths().clone();
    let root = state.paths().root().to_path_buf();
    let steam = tokio::task::spawn_blocking(move || load_steam_settings(&paths))
        .await
        .map_err(|error| ApiError::internal(format!("读取 Steam 设置失败：{error}")))?
        .map_err(ApiError::invalid_request)?;
    let acf_path = steamcmd_acf_path(&steam.install_dir);
    if !acf_path.is_file() {
        return Err(ApiError::invalid_request(format!(
            "SteamCMD ACF 文件不存在：{}",
            acf_path.display()
        )));
    }
    if let Err(error) = AcfWorkshop::from_file(&acf_path) {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "parse_error",
            format!("目标 ACF 解析失败：{error}"),
        ));
    }
    if let Err(error) = AcfWorkshop::parse(content) {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "parse_error",
            format!("导入内容解析失败：{error}"),
        ));
    }

    let content = content.to_string();
    let report = tokio::task::spawn_blocking(move || -> Result<acf_ops::ImportReport, ApiError> {
        let tmp_dir = root.join("tmp");
        std::fs::create_dir_all(&tmp_dir)
            .map_err(|error| ApiError::internal(format!("创建临时目录失败：{error}")))?;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let tmp_path = tmp_dir.join(format!("acf-import-{}-{nanos}.acf", std::process::id()));
        std::fs::write(&tmp_path, content.as_bytes())
            .map_err(|error| ApiError::internal(format!("写入临时 ACF 失败：{error}")))?;
        let result = acf_ops::import_workshop_sections(&acf_path, &tmp_path);
        let _ = std::fs::remove_file(&tmp_path);
        result.map_err(api_error_from_steam)
    })
    .await
    .map_err(|error| ApiError::internal(format!("导入 ACF 失败：{error}")))??;
    Ok(Json(report))
}

/// 解析 `{ pfids: string[] }`（仅允许该字段；去重保序、纯数字校验）。
fn parse_pfids_body(body: &Value) -> Result<Vec<String>, String> {
    let Some(map) = body.as_object() else {
        return Err("请求体必须是 JSON 对象".to_string());
    };
    if let Some(key) = map.keys().find(|key| key.as_str() != "pfids") {
        return Err(format!("未知字段：{key}"));
    }
    let Some(items) = map.get("pfids").and_then(Value::as_array) else {
        return Err("缺少字符串数组字段 pfids".to_string());
    };
    let mut raw = Vec::with_capacity(items.len());
    for item in items {
        let Some(text) = item.as_str() else {
            return Err("pfids 的元素必须是字符串".to_string());
        };
        raw.push(text.to_string());
    }
    normalize_pfids(&raw)
}

/// 按 SteamDB 黑名单过滤 pfid（被忽略的 id 不进入 Steamworks 原生调用）。
fn blacklisted_pfids(state: &AppState, pfids: &[String]) -> Vec<String> {
    let path = rimsort_core::db::db_path(&state.paths().dbs_dir(), rimsort_core::db::DbKind::Steam);
    let Ok(db) = rimsort_core::db::load_steam_db(&path) else {
        return Vec::new();
    };
    pfids
        .iter()
        .filter(|pfid| db.get(pfid).is_some_and(|entry| entry.blacklist.value))
        .cloned()
        .collect()
}

/// 订阅类动作（三个端点的共同骨架）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubscriptionAction {
    Subscribe,
    Unsubscribe,
    Resubscribe,
}

impl SubscriptionAction {
    fn verb(self) -> &'static str {
        match self {
            Self::Subscribe => "订阅",
            Self::Unsubscribe => "取消订阅",
            Self::Resubscribe => "重新订阅",
        }
    }

    /// 传给 `steamworks-worker` 子进程的动作名。
    fn worker_name(self) -> &'static str {
        match self {
            Self::Subscribe => "subscribe",
            Self::Unsubscribe => "unsubscribe",
            Self::Resubscribe => "resubscribe",
        }
    }
}

async fn start_subscription(
    state: AppState,
    body: Value,
    action: SubscriptionAction,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let pfids = parse_pfids_body(&body).map_err(ApiError::invalid_request)?;
    state
        .require_steamworks_ready()
        .await
        .map_err(ApiError::invalid_request)?;
    let ignored = blacklisted_pfids(&state, &pfids);
    let targets: Vec<String> = pfids
        .into_iter()
        .filter(|pfid| !ignored.iter().any(|item| item == pfid))
        .collect();
    let task = state
        .try_create_task("steamworks")
        .ok_or_else(|| ApiError::conflict("已有订阅类任务进行中"))?;
    let task_id = task.id.clone();
    let worker_state = state.clone();
    tokio::spawn(async move {
        run_subscription(worker_state, task_id, action, targets, ignored).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

/// `POST /api/steam/subscribe`：批量订阅工坊条目（`kind = "steamworks"` 任务）。
pub async fn subscribe(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    start_subscription(state, body, SubscriptionAction::Subscribe).await
}

/// `POST /api/steam/unsubscribe`：批量取消订阅工坊条目。
pub async fn unsubscribe(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    start_subscription(state, body, SubscriptionAction::Unsubscribe).await
}

/// `POST /api/steam/resubscribe`：批量重订阅（取消 → 等待 → 订阅 → 等待 → 高优先级下载）。
pub async fn resubscribe(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    start_subscription(state, body, SubscriptionAction::Resubscribe).await
}

fn outcome_failures<T>(outcomes: &[T], failed: impl Fn(&T) -> bool) -> usize {
    outcomes.iter().filter(|outcome| failed(outcome)).count()
}

async fn run_subscription(
    state: AppState,
    task_id: String,
    action: SubscriptionAction,
    pfids: Vec<String>,
    ignored: Vec<String>,
) {
    let verb = action.verb();
    let count = pfids.len();
    let start_message = if count == 0 {
        format!("没有需要{verb}的条目（全部被黑名单忽略）")
    } else {
        format!("正在{verb} {count} 个条目")
    };
    if state
        .update_task(&task_id, TaskStatus::Running, Some(10), start_message)
        .is_none()
    {
        return;
    }

    let ignored_for_error = ignored.clone();
    if count == 0 {
        let detail = json!({
            "ignored": ignored,
            "results": Vec::<SubscriptionOutcome>::new(),
        });
        state.update_task_with_detail(
            &task_id,
            TaskStatus::Succeeded,
            Some(100),
            format!("{verb}完成：没有需要处理的条目"),
            Some(detail),
        );
        return;
    }

    // 在短命子进程里执行原生调用并等待其退出：Steam 按进程追踪 App Running，子进程退出后
    // 才会立即提交取消订阅的 ACF 条目移除与内容清理（ADR 0018 真实验证）。
    let result = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        worker::run_subscription(action.worker_name(), &pfids)
    })
    .await;

    match result {
        Ok(Ok(mut detail)) => {
            if let Some(map) = detail.as_object_mut() {
                map.insert("ignored".to_string(), json!(ignored));
            }
            let (success, failures) = outcome_counts(action, &detail);
            let succeeded_pfids = successful_subscription_pfids(action, &detail);
            state.clear_todds_converted_by_pfids(&succeeded_pfids);
            let message = if failures == 0 {
                format!("{verb}完成：{success} 个条目")
            } else {
                format!("{verb}完成：成功 {success} 个，失败 {failures} 个")
            };
            let status = if success == 0 && failures > 0 {
                TaskStatus::Failed
            } else {
                TaskStatus::Succeeded
            };
            state.update_task_with_detail(&task_id, status, Some(100), message, Some(detail));
        }
        Ok(Err(error)) => {
            let detail = json!({ "ignored": ignored_for_error, "error": error });
            state.update_task_with_detail(
                &task_id,
                TaskStatus::Failed,
                None,
                format!("{verb}失败：{error}"),
                Some(detail),
            );
        }
        Err(error) => {
            let message = format!("{verb}任务异常：{error}");
            let detail = json!({ "ignored": ignored_for_error, "error": message });
            state.update_task_with_detail(
                &task_id,
                TaskStatus::Failed,
                None,
                message,
                Some(detail),
            );
        }
    }
}

/// 订阅类任务里成功处理的 pfid（取消 / 重订阅也会改变磁盘内容，需要清掉已转换标签）。
fn successful_subscription_pfids(action: SubscriptionAction, detail: &Value) -> Vec<String> {
    let key = match action {
        SubscriptionAction::Resubscribe => "subscribed",
        SubscriptionAction::Subscribe | SubscriptionAction::Unsubscribe => "results",
    };
    let outcomes: Vec<SubscriptionOutcome> =
        serde_json::from_value(detail.get(key).cloned().unwrap_or(Value::Null)).unwrap_or_default();
    outcomes
        .into_iter()
        .filter(|item| item.ok)
        .map(|item| item.published_file_id)
        .collect()
}

/// 从任务 detail 里统计成功 / 失败条目（重订阅看 `subscribed`）。
fn outcome_counts(action: SubscriptionAction, detail: &Value) -> (usize, usize) {
    match action {
        SubscriptionAction::Subscribe | SubscriptionAction::Unsubscribe => {
            let outcomes: Vec<SubscriptionOutcome> =
                serde_json::from_value(detail.get("results").cloned().unwrap_or(Value::Null))
                    .unwrap_or_default();
            let failures = outcome_failures(&outcomes, |item| !item.ok);
            (outcomes.len().saturating_sub(failures), failures)
        }
        SubscriptionAction::Resubscribe => {
            let outcomes: Vec<SubscriptionOutcome> =
                serde_json::from_value(detail.get("subscribed").cloned().unwrap_or(Value::Null))
                    .unwrap_or_default();
            let failed_subscribes = outcome_failures(&outcomes, |item| !item.ok);
            let downloads: Vec<DownloadOutcome> =
                serde_json::from_value(detail.get("downloads").cloned().unwrap_or(Value::Null))
                    .unwrap_or_default();
            let failed_downloads = outcome_failures(&downloads, |item| !item.queued);
            let success = outcomes
                .len()
                .saturating_sub(failed_subscribes)
                .min(downloads.len());
            (success, failed_subscribes + failed_downloads)
        }
    }
}

/// `POST /api/steam/workshop/check-updates` 的响应（`detail` 里的计数口径）。
pub const WORKSHOP_UPDATE_CHUNK: usize = 500;

/// `GET /api/steam/workshop/updates` 的响应（ADR 0021 D3）。
#[derive(Debug, Serialize)]
pub struct WorkshopUpdateList {
    pub items: Vec<WorkshopUpdate>,
}

/// `GET /api/steam/workshop/updates`：只读派生可更新列表（ADR 0021 D3）。
///
/// 不联网、不写盘、不建备份；无活动实例返回 `400 invalid_request`。
pub async fn workshop_updates(
    State(state): State<AppState>,
) -> Result<Json<WorkshopUpdateList>, ApiError> {
    let report = tokio::task::spawn_blocking(move || build_workshop_update_report(&state))
        .await
        .map_err(|error| ApiError::internal(format!("读取 Workshop 更新列表失败：{error}")))??;
    Ok(Json(report))
}

fn build_workshop_update_report(state: &AppState) -> Result<WorkshopUpdateList, ApiError> {
    let paths = state.paths();
    let loaded = SettingsStore::new(paths.clone())
        .load_read_only()
        .map_err(|_| ApiError::invalid_request("读取设置失败"))?;
    let mut settings = loaded;
    settings.ensure_instance_defaults(paths.root());
    let instance = settings
        .active_instance()
        .ok_or_else(|| ApiError::invalid_request("没有活动的 RimWorld 实例"))?;

    let steamcmd_acf = {
        let raw = instance.steamcmd_install_path.trim();
        let install_dir = if raw.is_empty() {
            instance.resolved_folder(paths.root())
        } else {
            PathBuf::from(raw)
        };
        install_dir
            .is_absolute()
            .then(|| steamcmd_acf_path(&install_dir))
    };
    let steam_acf = {
        let raw = instance.workshop_folder.trim();
        if raw.is_empty() {
            None
        } else {
            let workshop = PathBuf::from(raw);
            if workshop.is_absolute() {
                workshop
                    .parent()
                    .and_then(Path::parent)
                    .map(|directory| directory.join("appworkshop_294100.acf"))
            } else {
                None
            }
        }
    };
    let mut acf_times = read_acf_update_times(steamcmd_acf.as_deref());
    for (pfid, time) in read_acf_update_times(steam_acf.as_deref()) {
        let entry = acf_times.entry(pfid).or_insert(0);
        *entry = (*entry).max(time);
    }

    let aux_path = paths.dbs_dir().join("aux.db");
    let aux = aux_path
        .is_file()
        .then(|| AuxStore::open_read_only(&aux_path).ok())
        .flatten();
    let mods = state.mods();
    let mut inputs = Vec::with_capacity(mods.len());
    for item in &mods {
        let key = item.path.to_string_lossy();
        let entry = aux
            .as_ref()
            .and_then(|store| store.get(&key).ok().flatten());
        let aux_acf = entry
            .as_ref()
            .map(|entry| entry.acf_time_updated)
            .filter(|time| *time > 0);
        let aux_external = entry
            .as_ref()
            .map(|entry| entry.external_time_updated)
            .filter(|time| *time > 0);
        let file_time = item
            .published_file_id
            .as_deref()
            .and_then(|pfid| acf_times.get(pfid.trim()).copied())
            .filter(|time| *time > 0);
        let acf_time = match (aux_acf, file_time) {
            (Some(left), Some(right)) => Some(left.max(right)),
            (left, right) => left.or(right),
        };
        inputs.push(WorkshopUpdateInput {
            id: &item.path_hash,
            published_file_id: item.published_file_id.as_deref().unwrap_or(""),
            name: item.name(),
            package_id: item.package_id().map(|package_id| package_id.as_str()),
            mod_type: item.mod_type,
            valid: item.valid,
            folder_modified_time: directory_mtime_secs(&item.path),
            acf_time_updated: acf_time,
            external_time_updated: aux_external,
        });
    }
    Ok(WorkshopUpdateList {
        items: classify_workshop_updates(&inputs),
    })
}

fn read_acf_update_times(path: Option<&Path>) -> BTreeMap<String, i64> {
    let mut times = BTreeMap::new();
    let Some(path) = path.filter(|path| path.is_file()) else {
        return times;
    };
    let Ok(acf) = AcfWorkshop::from_file(path) else {
        return times;
    };
    for item in acf.workshop_items() {
        let Some(time) = item.time_updated.filter(|time| *time > 0) else {
            continue;
        };
        let entry = times.entry(item.published_file_id).or_insert(0);
        *entry = (*entry).max(time);
    }
    times
}

fn directory_mtime_secs(path: &Path) -> Option<i64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let elapsed = modified.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(elapsed.as_secs()).ok()
}

/// `POST /api/steam/workshop/check-updates`：起一个 Workshop 更新检查任务（ADR 0018 D7）。
///
/// 需要合法 `steam_apikey` 与当前实例（缺失 `400`）；已有未终态任务 `409`。
pub async fn check_workshop_updates(
    State(state): State<AppState>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let paths = state.paths().clone();
    let steam = tokio::task::spawn_blocking(move || load_steam_settings(&paths))
        .await
        .map_err(|error| ApiError::internal(format!("读取 Steam 设置失败：{error}")))?
        .map_err(ApiError::invalid_request)?;
    if steam.api_key.is_empty() {
        return Err(ApiError::invalid_request(
            "未配置 Steam API key，无法检查 Workshop 更新（设置项 steam_apikey）",
        ));
    }
    ApiKey::parse(&steam.api_key)
        .map_err(|error| ApiError::invalid_request(format!("{error}（设置项 steam_apikey）")))?;

    let task = state
        .try_create_task("workshop_update")
        .ok_or_else(|| ApiError::conflict("已有 Workshop 更新检查任务进行中"))?;
    let task_id = task.id.clone();
    let worker = state.clone();
    let base = state.steam_base();
    tokio::spawn(async move {
        run_workshop_update_check(worker, task_id, base).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

async fn run_workshop_update_check(state: AppState, task_id: String, base: String) {
    if state
        .update_task(&task_id, TaskStatus::Running, Some(5), "正在收集工坊模组")
        .is_none()
    {
        return;
    }

    let mut pfid_paths: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for item in state.mods() {
        if !matches!(item.mod_type, ModType::SteamWorkshop | ModType::SteamCmd) {
            continue;
        }
        let Some(pfid) = item
            .published_file_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        pfid_paths
            .entry(pfid.to_string())
            .or_default()
            .push(item.path.to_string_lossy().into_owned());
    }
    let pfids: Vec<String> = pfid_paths.keys().cloned().collect();
    let checked = pfids.len();
    if checked == 0 {
        state.update_task_with_detail(
            &task_id,
            TaskStatus::Succeeded,
            Some(100),
            "没有可检查的工坊模组",
            Some(json!({ "checked": 0, "updated": 0, "failed_pfids": [] })),
        );
        return;
    }

    state.update_task(
        &task_id,
        TaskStatus::Running,
        Some(20),
        format!("正在查询 {checked} 个工坊条目"),
    );
    let api = match SteamPublicApi::new(base, HttpClientConfig::default(), CancelToken::new()) {
        Ok(api) => api,
        Err(error) => {
            state.update_task_with_detail(
                &task_id,
                TaskStatus::Failed,
                None,
                format!("检查 Workshop 更新失败：{error}"),
                Some(json!({ "checked": 0, "updated": 0, "failed_pfids": pfids })),
            );
            return;
        }
    };

    let mut details = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for chunk in pfids.chunks(WORKSHOP_UPDATE_CHUNK) {
        match api.get_details(chunk).await {
            Ok(found) => details.extend(found),
            Err(_) => failed.extend(chunk.iter().cloned()),
        }
    }
    let returned: BTreeSet<String> = details
        .iter()
        .map(|detail| detail.publishedfileid.clone())
        .collect();
    for pfid in &pfids {
        if !returned.contains(pfid) && !failed.iter().any(|item| item == pfid) {
            failed.push(pfid.clone());
        }
    }
    failed.sort();
    failed.dedup();

    let dbs_dir = state.paths().dbs_dir();
    let paths_for_write = pfid_paths.clone();
    let write_result = tokio::task::spawn_blocking(move || -> Result<usize, String> {
        let store = AuxStore::open(dbs_dir.join("aux.db")).map_err(|error| error.to_string())?;
        let mut updated = 0usize;
        for detail in &details {
            let Some(paths) = paths_for_write.get(&detail.publishedfileid) else {
                continue;
            };
            let created = i64::try_from(detail.time_created).unwrap_or(0);
            let updated_time = i64::try_from(detail.time_updated).unwrap_or(0);
            if created <= 0 && updated_time <= 0 {
                continue;
            }
            for key in paths {
                let current = store
                    .get_or_create(key)
                    .map_err(|error| error.to_string())?;
                let new_created = if created > 0 {
                    created
                } else {
                    current.external_time_created
                };
                let new_updated = if updated_time > 0 {
                    updated_time
                } else {
                    current.external_time_updated
                };
                store
                    .set_external_times(key, new_created, new_updated)
                    .map_err(|error| error.to_string())?;
                updated += 1;
            }
        }
        Ok(updated)
    })
    .await;

    match write_result {
        Ok(Ok(updated)) => {
            let message = if failed.is_empty() {
                format!("更新检查完成：检查 {checked} 个，写入 {updated} 个")
            } else {
                format!(
                    "更新检查完成：检查 {checked} 个，写入 {updated} 个，失败 {} 个",
                    failed.len()
                )
            };
            let status = if updated == 0 && !failed.is_empty() {
                TaskStatus::Failed
            } else {
                TaskStatus::Succeeded
            };
            state.update_task_with_detail(
                &task_id,
                status,
                Some(100),
                message,
                Some(json!({ "checked": checked, "updated": updated, "failed_pfids": failed })),
            );
        }
        Ok(Err(error)) => {
            state.update_task_with_detail(
                &task_id,
                TaskStatus::Failed,
                None,
                format!("写入 aux 时间戳失败：{error}"),
                Some(json!({ "checked": checked, "updated": 0, "failed_pfids": failed })),
            );
        }
        Err(error) => {
            state.update_task_with_detail(
                &task_id,
                TaskStatus::Failed,
                None,
                format!("更新检查任务异常：{error}"),
                Some(json!({ "checked": checked, "updated": 0, "failed_pfids": failed })),
            );
        }
    }
}

fn api_error_from_steam(error: IntegrationError) -> ApiError {
    match &error {
        IntegrationError::Acf { .. } => ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "parse_error",
            error.to_string(),
        ),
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

    #[test]
    fn steamcmd_path_helpers_match_layout() {
        let install = Path::new("/opt/steamcmd");
        assert_eq!(
            steamcmd_acf_path(install),
            install
                .join("steamapps")
                .join("workshop")
                .join("appworkshop_294100.acf")
        );
        assert_eq!(steamcmd_depotcache_dir(install), install.join("depotcache"));
        assert_eq!(
            steamcmd_workshop_content_dir(install),
            install
                .join("steamapps")
                .join("workshop")
                .join("content")
                .join("294100")
        );
    }

    #[test]
    fn parse_pfids_body_rejects_unknown_and_bad_shapes() {
        assert!(parse_pfids_body(&json!({"pfids": ["123"], "x": 1})).is_err());
        assert!(parse_pfids_body(&json!({"pfids": "123"})).is_err());
        assert!(parse_pfids_body(&json!({"pfids": [123]})).is_err());
        assert!(parse_pfids_body(&json!({"pfids": []})).is_err());
        assert!(parse_pfids_body(&json!({"pfids": ["../x"]})).is_err());
        assert_eq!(
            parse_pfids_body(&json!({"pfids": [" 123 ", "456", "123"]})).expect("合法"),
            vec!["123".to_string(), "456".to_string()]
        );
    }

    #[test]
    fn blacklist_filter_keeps_order_and_ignores_unknown_db() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let root = std::env::temp_dir().join(format!(
            "rimsort-steam-blacklist-{}-{nanos}",
            std::process::id()
        ));
        let paths = Paths::from_root(root.clone());
        let state = AppState::with_token(paths.clone(), crate::token::Token::new("t"));
        let pfids = vec!["111".to_string(), "222".to_string(), "333".to_string()];
        // 没有 steamDB.json：不过滤。
        assert!(blacklisted_pfids(&state, &pfids).is_empty());

        std::fs::create_dir_all(paths.dbs_dir()).expect("建 dbs");
        let db = json!({
            "version": 1,
            "database": {
                "111": {"packageId": "A", "blacklist": {"value": true}},
                "222": {"packageId": "B"},
                "333": {"packageId": "C", "blacklist": {"value": false}}
            }
        });
        std::fs::write(paths.dbs_dir().join("steamDB.json"), db.to_string()).expect("写库");
        assert_eq!(blacklisted_pfids(&state, &pfids), vec!["111".to_string()]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn successful_subscription_pfids_only_returns_ok_items() {
        let detail = json!({
            "results": [
                { "published_file_id": "111", "ok": true },
                { "published_file_id": "222", "ok": false, "error": "nope" }
            ],
            "subscribed": [
                { "published_file_id": "333", "ok": true }
            ]
        });
        assert_eq!(
            successful_subscription_pfids(SubscriptionAction::Subscribe, &detail),
            vec!["111".to_string()]
        );
        assert_eq!(
            successful_subscription_pfids(SubscriptionAction::Unsubscribe, &detail),
            vec!["111".to_string()]
        );
        assert_eq!(
            successful_subscription_pfids(SubscriptionAction::Resubscribe, &detail),
            vec!["333".to_string()]
        );
        assert!(
            successful_subscription_pfids(SubscriptionAction::Subscribe, &json!({})).is_empty()
        );
    }
}
