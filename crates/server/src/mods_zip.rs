//! ZIP 模组安装：`POST /api/mods/install-zip` 与 `/api/mods/install-zip/upload`（ADR 0022 D5 / D6）。
//!
//! 下载或落盘上传字节 → 解压识别模组根 → 按冲突策略校验 / 备份 / 移动 → 重扫并推送 `mods_changed`。
//! 响应、任务 detail 与错误消息只含目录名 / 数量，不回显真实路径（H12）。

use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use riman_core::{Paths, SettingsStore};
use riman_integrations::CancelToken;
use riman_integrations::git::install::{ZipConflictPolicy, ZipInstallError, install_zip_package};
use riman_integrations::http::{ConditionalHeaders, DownloadOutcome, HttpClient, HttpClientConfig};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::TaskRef;
use crate::error::ApiError;
use crate::event::ServerEvent;
use crate::state::AppState;
use crate::task::TaskStatus;

const ZIP_MAX_BYTES: u64 = 64 * 1024 * 1024;
const ZIP_TASK_KIND: &str = "zip-install";

#[derive(Clone)]
struct ZipSettings {
    local_folder: PathBuf,
    backup_base: PathBuf,
}

fn load_zip_settings(paths: &Paths) -> Result<ZipSettings, String> {
    let loaded = SettingsStore::new(paths.clone())
        .load()
        .map_err(|_| "读取设置失败".to_string())?;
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
        return Err("本地模组目录必须是绝对路径".to_string());
    }
    if !local_folder.is_dir() {
        return Err("本地模组目录不存在".to_string());
    }
    Ok(ZipSettings {
        local_folder,
        backup_base: paths.backups_dir().join("mods"),
    })
}

#[derive(Debug, Default, Deserialize)]
pub struct ZipUploadQuery {
    pub name: Option<String>,
    pub conflict: Option<String>,
}

fn parse_policy(raw: Option<&str>) -> Result<ZipConflictPolicy, String> {
    match raw {
        None => Ok(ZipConflictPolicy::Abort),
        Some(value) => ZipConflictPolicy::parse(value.trim())
            .ok_or_else(|| "conflict 只接受 abort / skip / overwrite".to_string()),
    }
}

fn validate_file_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 128 {
        return Err("ZIP 文件名不能为空且不能超过 128 个字符".to_string());
    }
    if name == "."
        || name == ".."
        || name.contains("..")
        || name.contains('/')
        || name.contains('\\')
        || name.chars().any(char::is_control)
    {
        return Err("ZIP 文件名包含非法字符或路径分隔符".to_string());
    }
    Ok(name.to_string())
}

fn mod_dir_name(file_name: &str) -> Result<String, String> {
    let name =
        if file_name.len() >= 4 && file_name[file_name.len() - 4..].eq_ignore_ascii_case(".zip") {
            &file_name[..file_name.len() - 4]
        } else {
            file_name
        };
    validate_file_name(name)
}

fn validate_url(raw: &str) -> Result<String, String> {
    let url = raw.trim();
    if url.is_empty() || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("ZIP 地址不能为空或包含空白 / 控制字符".to_string());
    }
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err("ZIP 地址仅支持 http / https".to_string());
    }
    let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or("");
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    if authority_end == 0 {
        return Err("ZIP 地址缺少主机名".to_string());
    }
    Ok(url.to_string())
}

fn url_file_name(url: &str) -> Option<String> {
    let after_scheme = url.split_once("://").map(|(_, rest)| rest)?;
    let path = after_scheme.find('/').map(|index| &after_scheme[index..])?;
    let path = path.split(['?', '#']).next().unwrap_or(path);
    let segment = path.rsplit('/').next().unwrap_or("").trim();
    if segment.is_empty() {
        None
    } else {
        Some(segment.to_string())
    }
}

fn has_zip_magic(path: &Path) -> bool {
    use std::io::Read as _;
    let mut header = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .map(|_| header == *b"PK\x03\x04")
        .unwrap_or(false)
}

fn has_zip_bytes_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[..4] == *b"PK\x03\x04"
}

async fn load_zip_settings_async(state: &AppState) -> Result<ZipSettings, ApiError> {
    let paths = state.paths().clone();
    tokio::task::spawn_blocking(move || {
        load_zip_settings(&paths).map_err(ApiError::invalid_request)
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取 ZIP 安装设置失败：{error}")))?
}

fn ensure_writable(state: &AppState) -> Result<(), ApiError> {
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }
    Ok(())
}

enum ZipTaskSource {
    Url(String),
    Upload(Bytes),
}

#[derive(Debug, Serialize)]
struct ZipInstallDetail {
    installed: Vec<String>,
    skipped_files: usize,
    overwritten_files: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    backup_name: Option<String>,
}

#[derive(Debug, Serialize)]
struct ZipConflictDetail {
    code: &'static str,
    conflicts: Vec<String>,
    conflict_count: usize,
}

/// `POST /api/mods/install-zip`：从 URL 下载 ZIP 并安装（JSON 请求体）。
pub async fn install_from_url(
    State(state): State<AppState>,
    Json(value): Json<Value>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let Some(object) = value.as_object() else {
        return Err(ApiError::invalid_request("请求体必须是 JSON 对象"));
    };
    if let Some(key) = object
        .keys()
        .find(|key| !matches!(key.as_str(), "url" | "name" | "conflict"))
    {
        return Err(ApiError::invalid_request(format!("未知字段：{key}")));
    }
    let url_raw = object
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::invalid_request("url 必须是非空字符串"))?;
    let url = validate_url(url_raw).map_err(ApiError::invalid_request)?;
    let policy = match object.get("conflict") {
        None | Some(Value::Null) => ZipConflictPolicy::Abort,
        Some(Value::String(value)) => {
            parse_policy(Some(value)).map_err(ApiError::invalid_request)?
        }
        Some(_) => {
            return Err(ApiError::invalid_request(
                "conflict 只接受 abort / skip / overwrite",
            ));
        }
    };
    let bare_name = match object.get("name") {
        None | Some(Value::Null) => {
            let file_name = url_file_name(&url).ok_or_else(|| {
                ApiError::invalid_request("无法从 URL 获取 ZIP 文件名，请提供 name")
            })?;
            let file_name = validate_file_name(&file_name).map_err(ApiError::invalid_request)?;
            mod_dir_name(&file_name).map_err(ApiError::invalid_request)?
        }
        Some(Value::String(name)) => {
            let file_name = validate_file_name(name).map_err(ApiError::invalid_request)?;
            mod_dir_name(&file_name).map_err(ApiError::invalid_request)?
        }
        Some(_) => return Err(ApiError::invalid_request("name 必须是字符串")),
    };

    ensure_writable(&state)?;
    crate::bisect::ensure_not_active(&state)?;
    let settings = load_zip_settings_async(&state).await?;
    let task = state
        .try_create_task(ZIP_TASK_KIND)
        .ok_or_else(|| ApiError::conflict("已有 ZIP 安装任务进行中"))?;
    let worker = state.clone();
    let task_id = task.id.clone();
    tokio::spawn(async move {
        run_install(
            worker,
            task_id,
            ZipTaskSource::Url(url),
            settings,
            policy,
            bare_name,
        )
        .await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

/// `POST /api/mods/install-zip/upload?name=<文件名>&conflict=<策略>`：原始 ZIP 字节上传。
pub async fn install_from_upload(
    State(state): State<AppState>,
    Query(query): Query<ZipUploadQuery>,
    body: Bytes,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let name_raw = query
        .name
        .as_deref()
        .ok_or_else(|| ApiError::invalid_request("缺少文件名参数 name"))?;
    let file_name = validate_file_name(name_raw).map_err(ApiError::invalid_request)?;
    let bare_name = mod_dir_name(&file_name).map_err(ApiError::invalid_request)?;
    let policy = parse_policy(query.conflict.as_deref()).map_err(ApiError::invalid_request)?;
    if !has_zip_bytes_magic(&body) {
        return Err(ApiError::invalid_request("上传内容不是有效的 ZIP 压缩包"));
    }
    ensure_writable(&state)?;
    crate::bisect::ensure_not_active(&state)?;
    let settings = load_zip_settings_async(&state).await?;
    let task = state
        .try_create_task(ZIP_TASK_KIND)
        .ok_or_else(|| ApiError::conflict("已有 ZIP 安装任务进行中"))?;
    let worker = state.clone();
    let task_id = task.id.clone();
    tokio::spawn(async move {
        run_install(
            worker,
            task_id,
            ZipTaskSource::Upload(body),
            settings,
            policy,
            bare_name,
        )
        .await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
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

async fn refresh_mods_after_zip(state: &AppState) -> bool {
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

async fn run_install(
    state: AppState,
    task_id: String,
    source: ZipTaskSource,
    settings: ZipSettings,
    policy: ZipConflictPolicy,
    bare_name: String,
) {
    if state
        .update_task(&task_id, TaskStatus::Running, Some(5), "正在准备 ZIP 安装")
        .is_none()
    {
        return;
    }
    let cancel = CancelToken::new();
    let watcher = spawn_cancel_watcher(&state, &task_id, cancel.clone());
    let work_dir = state.paths().cache_dir().join("zip-install").join(&task_id);
    let zip_path = work_dir.join("archive.zip");
    let local_folder = settings.local_folder.clone();

    let result = run_install_inner(
        &state, &task_id, source, settings, policy, bare_name, &cancel, &work_dir, &zip_path,
    )
    .await;
    watcher.abort();
    let _ = tokio::fs::remove_dir_all(&work_dir).await;

    if state
        .task(&task_id)
        .is_none_or(|task| task.status.is_terminal())
    {
        return;
    }
    match result {
        Ok(outcome) => {
            let refresh_failed = !refresh_mods_after_zip(&state).await;
            let installed_hashes: Vec<String> = outcome
                .installed
                .iter()
                .map(|name| riman_core::hash::path_hash(&local_folder.join(name)))
                .collect();
            state.clear_todds_converted(&installed_hashes);
            let mut message = if outcome.installed.len() == 1 {
                format!("已安装 ZIP 模组 {}", outcome.installed[0])
            } else {
                format!("已安装 ZIP 模组：{}", outcome.installed.join("、"))
            };
            if refresh_failed {
                message.push_str("（刷新模组列表失败）");
            }
            let detail = ZipInstallDetail {
                installed: outcome.installed,
                skipped_files: outcome.skipped_files,
                overwritten_files: outcome.overwritten_files,
                backup_name: outcome.backup_name,
            };
            state.update_task_with_detail(
                &task_id,
                TaskStatus::Succeeded,
                Some(100),
                message,
                serde_json::to_value(detail).ok(),
            );
        }
        Err(ZipRunError::Conflict(conflicts)) => {
            let detail = ZipConflictDetail {
                code: "zip_conflict",
                conflict_count: conflicts.len(),
                conflicts,
            };
            state.update_task_with_detail(
                &task_id,
                TaskStatus::Failed,
                None,
                "目标目录已存在，未写入任何文件".to_string(),
                serde_json::to_value(detail).ok(),
            );
        }
        Err(ZipRunError::Cancelled) => {
            state.update_task(&task_id, TaskStatus::Cancelled, None, "已取消");
        }
        Err(ZipRunError::Message(message)) => {
            state.update_task(&task_id, TaskStatus::Failed, None, message);
        }
    }
}

enum ZipRunError {
    Cancelled,
    Conflict(Vec<String>),
    Message(String),
}

fn zip_error_message(kind: riman_integrations::git::GitErrorKind) -> String {
    use riman_integrations::git::GitErrorKind;
    match kind {
        GitErrorKind::MissingAboutXml => {
            "安装失败：压缩包缺少 About/About.xml，不能作为模组安装".to_string()
        }
        GitErrorKind::InvalidArchive => "安装失败：压缩包无效或包含不安全的路径".to_string(),
        GitErrorKind::PathNotDirectory => "安装失败：本地模组目录不可用".to_string(),
        GitErrorKind::Cancelled => "已取消".to_string(),
        other => format!("安装失败：{}", other.message()),
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_install_inner(
    state: &AppState,
    task_id: &str,
    source: ZipTaskSource,
    settings: ZipSettings,
    policy: ZipConflictPolicy,
    bare_name: String,
    cancel: &CancelToken,
    work_dir: &Path,
    zip_path: &Path,
) -> Result<riman_integrations::git::install::ZipInstallOutcome, ZipRunError> {
    tokio::fs::create_dir_all(work_dir)
        .await
        .map_err(|_| ZipRunError::Message("创建临时目录失败".to_string()))?;
    match source {
        ZipTaskSource::Upload(bytes) => {
            if cancel.is_cancelled() {
                return Err(ZipRunError::Cancelled);
            }
            state.update_task(task_id, TaskStatus::Running, Some(20), "正在保存上传的 ZIP");
            tokio::fs::write(zip_path, bytes)
                .await
                .map_err(|_| ZipRunError::Message("保存上传文件失败".to_string()))?;
        }
        ZipTaskSource::Url(url) => {
            state.update_task(
                task_id,
                TaskStatus::Running,
                Some(15),
                "正在下载 ZIP 压缩包",
            );
            let client = HttpClient::new(HttpClientConfig::default(), cancel.clone(), None)
                .map_err(|_| ZipRunError::Message("初始化下载客户端失败".to_string()))?;
            let outcome = client
                .download_to_file(
                    &url,
                    &ConditionalHeaders::default(),
                    ZIP_MAX_BYTES,
                    zip_path,
                )
                .await;
            if cancel.is_cancelled() {
                return Err(ZipRunError::Cancelled);
            }
            match outcome {
                Ok(DownloadOutcome::Downloaded(_)) => {}
                Ok(DownloadOutcome::NotModified) | Err(_) => {
                    return Err(ZipRunError::Message(
                        "下载 ZIP 失败，请检查网络或链接".to_string(),
                    ));
                }
            }
        }
    }
    if cancel.is_cancelled() {
        return Err(ZipRunError::Cancelled);
    }
    let magic_path = zip_path.to_path_buf();
    let is_zip = tokio::task::spawn_blocking(move || has_zip_magic(&magic_path))
        .await
        .map_err(|_| ZipRunError::Message("校验 ZIP 失败".to_string()))?;
    if !is_zip {
        return Err(ZipRunError::Message(
            "安装失败：下载内容不是有效的 ZIP 压缩包".to_string(),
        ));
    }
    if state
        .update_task(task_id, TaskStatus::Running, Some(35), "正在解压并安装 ZIP")
        .is_none()
    {
        return Err(ZipRunError::Cancelled);
    }
    let zip_for_task = zip_path.to_path_buf();
    let local_folder = settings.local_folder.clone();
    let backup_base = settings.backup_base.clone();
    let cancel_for = cancel.clone();
    let joined = tokio::task::spawn_blocking(move || {
        install_zip_package(
            &zip_for_task,
            &local_folder,
            Some(&bare_name),
            policy,
            &backup_base,
            Some(&cancel_for),
        )
    })
    .await;
    match joined {
        Ok(Ok(outcome)) => Ok(outcome),
        Ok(Err(ZipInstallError::Conflict { conflicts })) => Err(ZipRunError::Conflict(conflicts)),
        Ok(Err(ZipInstallError::Cancelled)) => Err(ZipRunError::Cancelled),
        Ok(Err(ZipInstallError::Git(error))) => {
            Err(ZipRunError::Message(zip_error_message(error.kind())))
        }
        Err(_) => Err(ZipRunError::Message("安装失败：后台任务异常".to_string())),
    }
}
