//! 实例生命周期（ADR 0030 P0）：创建 / 克隆 / 备份 / 恢复 / 删除。
//!
//! 所有写操作统一走 `202 + task_id`，任务 kind = `instance`；响应与任务 detail 只含
//! 实例名 / 受管归档文件名 / 数量，不回显本机绝对路径（H12）。删除与覆盖恢复只触碰
//! `<RIMAN_HOME>/instances/<name>` 与受管归档目录，绝不删除外部游戏 / 模组目录。

use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use riman_core::settings::{Settings, Warning};
use riman_core::{Instance, Paths, SettingsStore};
use riman_integrations::CancelToken;
use riman_integrations::archive::{ExtractLimits, extract_zip_strict};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::api::TaskRef;
use crate::error::ApiError;
use crate::state::AppState;
use crate::task::TaskStatus;

const INSTANCE_KIND: &str = "instance";
const INSTANCE_TASK_KINDS: &[&str] = &[
    "sort",
    "apply",
    "launch",
    "git-install",
    "zip-install",
    "github-mod",
    "instance",
];
const ARCHIVE_MANIFEST: &str = "riman-instance.json";
/// 0.1.x 旧版使用的归档清单文件名；恢复时只读兼容旧归档（ADR 0033）。
const LEGACY_ARCHIVE_MANIFEST: &str = "rimsort-instance.json";

/// 读取归档清单：优先新文件名，缺失时回退旧文件名（只读兼容，ADR 0033）。
fn read_archive_manifest(extracted: &Path) -> std::io::Result<Vec<u8>> {
    fs::read(extracted.join(ARCHIVE_MANIFEST))
        .or_else(|_| fs::read(extracted.join(LEGACY_ARCHIVE_MANIFEST)))
}
const ARCHIVE_WORKSPACE: &str = "workspace";
const ARCHIVE_SCHEMA_VERSION: u32 = 1;
const INSTANCE_ARCHIVE_LIMITS: ExtractLimits = ExtractLimits {
    max_entries: 200_000,
    max_total_bytes: 8 * 1024 * 1024 * 1024,
};

// ---------------------------------------------------------------------------
// 请求解析
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
struct ArchiveManifest {
    schema_version: u32,
    name: String,
    instance: Value,
}

#[derive(Debug)]
enum InstanceAction {
    Create {
        name: String,
        clone_from: Option<String>,
        copy_local_mods: bool,
        copy_workshop: bool,
    },
    Backup {
        name: String,
    },
    Restore {
        archive: String,
        name: Option<String>,
        overwrite: bool,
    },
    Delete {
        name: String,
    },
}

impl InstanceAction {
    fn code(&self) -> &'static str {
        match self {
            Self::Create {
                clone_from: Some(_),
                ..
            } => "clone",
            Self::Create { .. } => "create",
            Self::Backup { .. } => "backup",
            Self::Restore { .. } => "restore",
            Self::Delete { .. } => "delete",
        }
    }
}

/// 校验实例名：非空、≤64 字符、无路径分隔符 / 控制字符 / Windows 非法字符，且不能是保留名
/// `Default`（大小写不敏感）。
fn validate_instance_name(raw: &str) -> Result<String, ApiError> {
    validate_instance_name_str(raw).map_err(ApiError::invalid_request)
}

fn validate_instance_name_str(raw: &str) -> Result<String, &'static str> {
    validate_name_common(raw)?;
    let name = raw.trim();
    if name.eq_ignore_ascii_case("Default") {
        return Err("Default 为保留实例名");
    }
    Ok(name.to_string())
}

fn validate_name_common(raw: &str) -> Result<(), &'static str> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return Err("实例名不能为空且不能超过 64 个字符");
    }
    if name == "." || name == ".." {
        return Err("实例名不合法");
    }
    if name.chars().any(|c| {
        c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return Err("实例名不能包含路径分隔符或特殊字符");
    }
    Ok(())
}

fn parse_object<'a>(
    value: &'a Value,
    allowed: &[&str],
) -> Result<&'a Map<String, Value>, ApiError> {
    let Some(object) = value.as_object() else {
        return Err(ApiError::invalid_request("请求体必须是 JSON 对象"));
    };
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(ApiError::invalid_request(format!("未知字段：{key}")));
    }
    Ok(object)
}

fn required_string(object: &Map<String, Value>, key: &str) -> Result<String, ApiError> {
    match object.get(key) {
        Some(Value::String(raw)) if !raw.trim().is_empty() => Ok(raw.trim().to_string()),
        _ => Err(ApiError::invalid_request(format!("{key} 必须是非空字符串"))),
    }
}

fn optional_string(object: &Map<String, Value>, key: &str) -> Result<Option<String>, ApiError> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) if raw.trim().is_empty() => {
            Err(ApiError::invalid_request(format!("{key} 不能为空字符串")))
        }
        Some(Value::String(raw)) => Ok(Some(raw.trim().to_string())),
        Some(_) => Err(ApiError::invalid_request(format!("{key} 必须是字符串"))),
    }
}

fn optional_bool(object: &Map<String, Value>, key: &str, default: bool) -> Result<bool, ApiError> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(ApiError::invalid_request(format!("{key} 必须是布尔值"))),
    }
}

// ---------------------------------------------------------------------------
// 公共校验 / 任务启动
// ---------------------------------------------------------------------------

fn ensure_writable(state: &AppState) -> Result<(), ApiError> {
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }
    Ok(())
}

fn ensure_idle(state: &AppState) -> Result<(), ApiError> {
    let busy = state.tasks().iter().any(|task| {
        !task.status.is_terminal() && INSTANCE_TASK_KINDS.contains(&task.kind.as_str())
    });
    if busy {
        return Err(ApiError::conflict("已有任务进行中，稍后再操作实例"));
    }
    Ok(())
}

async fn load_settings_read_only(state: &AppState) -> Result<Settings, ApiError> {
    let paths = state.paths().clone();
    tokio::task::spawn_blocking(move || SettingsStore::new(paths).load_read_only())
        .await
        .map_err(|_| ApiError::internal("读取设置失败"))?
        .map_err(|_| ApiError::internal("读取设置失败"))
}

fn name_exists_case_insensitive(settings: &Settings, name: &str) -> bool {
    settings
        .instances
        .keys()
        .any(|existing| existing.eq_ignore_ascii_case(name))
}

fn archive_path_parts(raw: &str) -> Result<PathBuf, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("archive 必须是非空字符串".to_string());
    }
    let path = Path::new(raw);
    let is_zip = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"));
    if !is_zip {
        return Err("archive 必须是 .zip 归档".to_string());
    }
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    if raw == "." || raw == ".." || raw.contains('/') || raw.contains('\\') || raw.contains(':') {
        return Err("archive 必须是受管备份文件名或绝对路径".to_string());
    }
    Ok(PathBuf::from(raw))
}

fn resolve_archive_path(paths: &Paths, raw: &str) -> Result<PathBuf, String> {
    let path = archive_path_parts(raw)?;
    if path.is_absolute() {
        Ok(path)
    } else {
        Ok(managed_backups_dir(paths).join(path))
    }
}

fn managed_backups_dir(paths: &Paths) -> PathBuf {
    paths.backups_dir().join("instances")
}

fn start_task(
    state: &AppState,
    action: InstanceAction,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    ensure_writable(state)?;
    ensure_idle(state)?;
    let task = state
        .try_create_exclusive_task(INSTANCE_KIND, INSTANCE_TASK_KINDS)
        .ok_or_else(|| ApiError::conflict("已有任务进行中，稍后再操作实例"))?;
    let task_id = task.id.clone();
    let response = TaskRef {
        task_id: task_id.clone(),
    };
    let action_code = action.code();
    let cancel = CancelToken::new();
    let worker_state = state.clone();
    let watcher_state = state.clone();
    let watcher_task_id = task_id.clone();
    let watcher_cancel = cancel.clone();

    let watcher = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(150)).await;
            if !watcher_state.task_is_active(&watcher_task_id) {
                watcher_cancel.cancel();
                break;
            }
        }
    });

    tokio::spawn(async move {
        let blocking_state = worker_state.clone();
        let blocking_task_id = task_id.clone();
        let blocking_cancel = cancel.clone();
        let result = tokio::task::spawn_blocking(move || {
            run_instance_action(&blocking_state, &blocking_task_id, action, &blocking_cancel)
        })
        .await;
        watcher.abort();

        match result {
            Ok(Ok(success)) => {
                let detail = serde_json::to_value(success.detail).ok();
                worker_state.update_task_with_detail(
                    &task_id,
                    TaskStatus::Succeeded,
                    Some(100),
                    success.message,
                    detail,
                );
            }
            Ok(Err(Failure::Cancelled)) => {
                let detail = FailureDetail {
                    action: action_code,
                    code: "instance.cancelled",
                };
                worker_state.update_task_with_detail(
                    &task_id,
                    TaskStatus::Cancelled,
                    None,
                    "已取消",
                    serde_json::to_value(detail).ok(),
                );
            }
            Ok(Err(failure)) => {
                let detail = FailureDetail {
                    action: action_code,
                    code: failure.code(),
                };
                worker_state.update_task_with_detail(
                    &task_id,
                    TaskStatus::Failed,
                    None,
                    failure.message(),
                    serde_json::to_value(detail).ok(),
                );
            }
            Err(_) => {
                let detail = FailureDetail {
                    action: action_code,
                    code: "instance.io",
                };
                worker_state.update_task_with_detail(
                    &task_id,
                    TaskStatus::Failed,
                    None,
                    "实例操作失败（内部错误）",
                    serde_json::to_value(detail).ok(),
                );
            }
        }
    });

    Ok((StatusCode::ACCEPTED, Json(response)))
}

// ---------------------------------------------------------------------------
// HTTP 处理器
// ---------------------------------------------------------------------------

/// `POST /api/instances`：创建空白实例或从已有实例克隆。
pub async fn create_instance(
    State(state): State<AppState>,
    Json(value): Json<Value>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    ensure_writable(&state)?;
    crate::bisect::ensure_not_active(&state)?;
    ensure_idle(&state)?;
    let object = parse_object(
        &value,
        &["name", "clone_from", "copy_local_mods", "copy_workshop"],
    )?;
    let name = validate_instance_name(&required_string(object, "name")?)?;
    let clone_from = optional_string(object, "clone_from")?;
    if let Some(source) = &clone_from {
        validate_name_common(source).map_err(ApiError::invalid_request)?;
    }
    let copy_local_mods = optional_bool(object, "copy_local_mods", true)?;
    let copy_workshop = optional_bool(object, "copy_workshop", false)?;

    let settings = load_settings_read_only(&state).await?;
    if name_exists_case_insensitive(&settings, &name) {
        return Err(ApiError::conflict("实例名已存在"));
    }
    if let Some(source) = &clone_from
        && !settings.instances.contains_key(source)
    {
        return Err(ApiError::not_found(format!("没有名为 {source} 的实例")));
    }

    start_task(
        &state,
        InstanceAction::Create {
            name,
            clone_from,
            copy_local_mods,
            copy_workshop,
        },
    )
}

/// `POST /api/instances/{name}/backup`：把实例工作区与元数据打成受管 ZIP。
pub async fn backup_instance(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    ensure_writable(&state)?;
    crate::bisect::ensure_not_active(&state)?;
    ensure_idle(&state)?;
    let name = validate_instance_name(&name)?;
    let settings = load_settings_read_only(&state).await?;
    if !settings.instances.contains_key(&name) {
        return Err(ApiError::not_found(format!("没有名为 {name} 的实例")));
    }
    start_task(&state, InstanceAction::Backup { name })
}

/// `POST /api/instances/restore`：从受管备份文件名或绝对 `.zip` 路径恢复实例。
pub async fn restore_instance(
    State(state): State<AppState>,
    Json(value): Json<Value>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    ensure_writable(&state)?;
    crate::bisect::ensure_not_active(&state)?;
    ensure_idle(&state)?;
    let object = parse_object(&value, &["archive", "name", "overwrite"])?;
    let archive_raw = required_string(object, "archive")?;
    let archive_path =
        resolve_archive_path(state.paths(), &archive_raw).map_err(ApiError::invalid_request)?;
    if !archive_path.is_file() {
        return Err(ApiError::invalid_request("归档文件不存在"));
    }
    let name = match optional_string(object, "name")? {
        Some(raw) => Some(validate_instance_name(&raw)?),
        None => None,
    };
    let overwrite = optional_bool(object, "overwrite", false)?;

    let settings = load_settings_read_only(&state).await?;
    if let Some(target) = &name {
        let exists = settings.instances.contains_key(target)
            || state.paths().instances_dir().join(target).exists();
        if exists {
            if !overwrite {
                return Err(ApiError::conflict(
                    "目标实例已存在；覆盖恢复需要 overwrite=true",
                ));
            }
            if settings.current_instance == *target {
                return Err(ApiError::conflict("当前实例不能覆盖恢复，请先切换实例"));
            }
        }
    }

    start_task(
        &state,
        InstanceAction::Restore {
            archive: archive_raw,
            name,
            overwrite,
        },
    )
}

/// `DELETE /api/instances/{name}`：删除自定义实例的受管工作区与设置条目。
pub async fn delete_instance(
    State(state): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    ensure_writable(&state)?;
    crate::bisect::ensure_not_active(&state)?;
    ensure_idle(&state)?;
    let name = validate_instance_name(&name)?;
    let settings = load_settings_read_only(&state).await?;
    if !settings.instances.contains_key(&name) {
        return Err(ApiError::not_found(format!("没有名为 {name} 的实例")));
    }
    if settings.current_instance == name {
        return Err(ApiError::conflict("当前实例不能删除，请先切换实例"));
    }
    start_task(&state, InstanceAction::Delete { name })
}

// ---------------------------------------------------------------------------
// 任务实现
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct SuccessDetail {
    action: &'static str,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cleared_paths: Option<usize>,
}

#[derive(Debug, Serialize)]
struct FailureDetail {
    action: &'static str,
    code: &'static str,
}

struct InstanceSuccess {
    message: String,
    detail: SuccessDetail,
}

#[derive(Debug)]
enum Failure {
    InvalidName(String),
    Conflict(String),
    NotFound(String),
    InvalidArchive,
    Io(String),
    Cancelled,
}

impl Failure {
    fn code(&self) -> &'static str {
        match self {
            Self::InvalidName(_) => "instance.invalid_name",
            Self::Conflict(_) => "instance.conflict",
            Self::NotFound(_) => "instance.not_found",
            Self::InvalidArchive => "instance.invalid_archive",
            Self::Io(_) => "instance.io",
            Self::Cancelled => "instance.cancelled",
        }
    }

    fn message(self) -> String {
        match self {
            Self::InvalidName(message)
            | Self::Conflict(message)
            | Self::NotFound(message)
            | Self::Io(message) => message,
            Self::InvalidArchive => "归档格式不合法或包含不安全条目".to_string(),
            Self::Cancelled => "已取消".to_string(),
        }
    }
}

fn io_kind_text(kind: std::io::ErrorKind) -> &'static str {
    match kind {
        std::io::ErrorKind::PermissionDenied => "权限不足",
        std::io::ErrorKind::NotFound => "路径不存在",
        std::io::ErrorKind::AlreadyExists => "目标已存在",
        std::io::ErrorKind::InvalidInput => "路径不合法",
        _ => "文件系统错误",
    }
}

fn io_failure(context: &str, error: &std::io::Error) -> Failure {
    Failure::Io(format!("{context}（{}）", io_kind_text(error.kind())))
}

fn check_cancel(cancel: &CancelToken) -> Result<(), Failure> {
    if cancel.is_cancelled() {
        Err(Failure::Cancelled)
    } else {
        Ok(())
    }
}

fn set_progress(state: &AppState, task_id: &str, progress: u8, message: &str) {
    state.update_task(task_id, TaskStatus::Running, Some(progress), message);
}

fn load_writable_settings(paths: &Paths) -> Result<(SettingsStore, Settings), Failure> {
    let store = SettingsStore::new(paths.clone());
    let loaded = store
        .load()
        .map_err(|_| Failure::Io("读取设置失败".to_string()))?;
    if let Some(read_only) = loaded.read_only {
        return Err(Failure::Conflict(format!(
            "设置处于只读模式：{}",
            read_only.reason
        )));
    }
    Ok((store, loaded.settings))
}

struct TempPath {
    path: PathBuf,
    armed: bool,
}

impl TempPath {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        if self.armed {
            let _ = remove_any(&self.path);
        }
    }
}

fn remove_any(path: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn run_instance_action(
    state: &AppState,
    task_id: &str,
    action: InstanceAction,
    cancel: &CancelToken,
) -> Result<InstanceSuccess, Failure> {
    let paths = state.paths().clone();
    set_progress(state, task_id, 0, "准备实例操作");
    match action {
        InstanceAction::Create {
            name,
            clone_from,
            copy_local_mods,
            copy_workshop,
        } => match clone_from {
            Some(source) => create_clone(
                state,
                task_id,
                &paths,
                &name,
                &source,
                copy_local_mods,
                copy_workshop,
                cancel,
            ),
            None => create_blank(state, task_id, &paths, &name, cancel),
        },
        InstanceAction::Backup { name } => {
            backup_instance_task(state, task_id, &paths, &name, cancel)
        }
        InstanceAction::Restore {
            archive,
            name,
            overwrite,
        } => restore_instance_task(
            state,
            task_id,
            &paths,
            &archive,
            name.as_deref(),
            overwrite,
            cancel,
        ),
        InstanceAction::Delete { name } => {
            delete_instance_task(state, task_id, &paths, &name, cancel)
        }
    }
}

fn create_blank(
    _state: &AppState,
    task_id: &str,
    paths: &Paths,
    name: &str,
    cancel: &CancelToken,
) -> Result<InstanceSuccess, Failure> {
    check_cancel(cancel)?;
    let (store, mut settings) = load_writable_settings(paths)?;
    if name_exists_case_insensitive(&settings, name) {
        return Err(Failure::Conflict("实例名已存在".to_string()));
    }
    let instances_dir = paths.instances_dir();
    fs::create_dir_all(&instances_dir).map_err(|error| io_failure("创建实例目录失败", &error))?;
    let final_dir = instances_dir.join(name);
    if fs::symlink_metadata(&final_dir).is_ok() {
        return Err(Failure::Conflict("实例目录已存在".to_string()));
    }
    let staging = TempPath::new(instances_dir.join(format!(".create-{task_id}")));
    fs::create_dir_all(staging.path.join("InstanceData").join("Config"))
        .map_err(|error| io_failure("创建实例目录失败", &error))?;
    fs::create_dir_all(staging.path.join("Mods"))
        .map_err(|error| io_failure("创建实例目录失败", &error))?;
    check_cancel(cancel)?;
    fs::rename(&staging.path, &final_dir)
        .map_err(|error| io_failure("创建实例目录失败", &error))?;

    let mut instance = Instance::new(name, paths.root());
    instance.config_folder = final_dir
        .join("InstanceData")
        .join("Config")
        .display()
        .to_string();
    instance.local_folder = final_dir.join("Mods").display().to_string();
    settings.instances.insert(name.to_string(), instance);
    if let Err(_error) = store.save_with_backup(&settings) {
        let _ = remove_any(&final_dir);
        return Err(Failure::Io("保存设置失败（文件系统错误）".to_string()));
    }
    Ok(InstanceSuccess {
        message: format!("已创建实例 {name}"),
        detail: SuccessDetail {
            action: "create",
            name: name.to_string(),
            file: None,
            cleared_paths: None,
        },
    })
}

#[allow(clippy::too_many_arguments)]
fn create_clone(
    state: &AppState,
    task_id: &str,
    paths: &Paths,
    name: &str,
    source_name: &str,
    copy_local_mods: bool,
    copy_workshop: bool,
    cancel: &CancelToken,
) -> Result<InstanceSuccess, Failure> {
    check_cancel(cancel)?;
    let (store, mut settings) = load_writable_settings(paths)?;
    if name_exists_case_insensitive(&settings, name) {
        return Err(Failure::Conflict("实例名已存在".to_string()));
    }
    let Some(source) = settings.instances.get(source_name).cloned() else {
        return Err(Failure::NotFound(format!("没有名为 {source_name} 的实例")));
    };
    let instances_dir = paths.instances_dir();
    fs::create_dir_all(&instances_dir).map_err(|error| io_failure("创建实例目录失败", &error))?;
    let final_dir = instances_dir.join(name);
    if fs::symlink_metadata(&final_dir).is_ok() {
        return Err(Failure::Conflict("实例目录已存在".to_string()));
    }

    let mut staging = TempPath::new(instances_dir.join(format!(".create-{task_id}")));
    let staged_config = staging.path.join("InstanceData").join("Config");
    let staged_local = staging.path.join("Mods");
    fs::create_dir_all(&staged_config).map_err(|error| io_failure("创建实例目录失败", &error))?;
    fs::create_dir_all(&staged_local).map_err(|error| io_failure("创建实例目录失败", &error))?;

    set_progress(state, task_id, 10, "复制实例配置");
    let source_config = source.config_folder.trim();
    if !source_config.is_empty() {
        copy_tree(
            Path::new(source_config),
            &staged_config,
            state,
            task_id,
            cancel,
        )?;
    }
    check_cancel(cancel)?;

    set_progress(state, task_id, 40, "复制本地模组");
    if copy_local_mods {
        let source_local = source.local_folder.trim();
        if !source_local.is_empty() {
            copy_tree(
                Path::new(source_local),
                &staged_local,
                state,
                task_id,
                cancel,
            )?;
        }
    }
    check_cancel(cancel)?;

    set_progress(state, task_id, 70, "复制创意工坊目录");
    let mut workshop_folder = source.workshop_folder.clone();
    if copy_workshop {
        let staged_workshop = staging.path.join("Workshop");
        fs::create_dir_all(&staged_workshop)
            .map_err(|error| io_failure("创建实例目录失败", &error))?;
        let source_workshop = source.workshop_folder.trim();
        if !source_workshop.is_empty() {
            copy_tree(
                Path::new(source_workshop),
                &staged_workshop,
                state,
                task_id,
                cancel,
            )?;
        }
        workshop_folder = final_dir.join("Workshop").display().to_string();
    }
    check_cancel(cancel)?;

    let mut instance = source;
    instance.name = name.to_string();
    instance.steamcmd_install_path = Instance::new(name, paths.root()).steamcmd_install_path;
    instance.instance_folder_override.clear();
    instance.config_folder = final_dir
        .join("InstanceData")
        .join("Config")
        .display()
        .to_string();
    instance.local_folder = final_dir.join("Mods").display().to_string();
    instance.workshop_folder = workshop_folder;
    if instance.game_folder.trim().is_empty() {
        // 保留源实例的游戏目录（空白也按空白保留），不做自动探测。
    }

    fs::rename(&staging.path, &final_dir)
        .map_err(|error| io_failure("创建实例目录失败", &error))?;
    staging.disarm();
    settings.instances.insert(name.to_string(), instance);
    if let Err(_error) = store.save_with_backup(&settings) {
        let _ = remove_any(&final_dir);
        return Err(Failure::Io("保存设置失败（文件系统错误）".to_string()));
    }

    Ok(InstanceSuccess {
        message: format!("已克隆实例 {name}"),
        detail: SuccessDetail {
            action: "clone",
            name: name.to_string(),
            file: None,
            cleared_paths: None,
        },
    })
}

fn copy_tree(
    src: &Path,
    dst: &Path,
    state: &AppState,
    task_id: &str,
    cancel: &CancelToken,
) -> Result<(), Failure> {
    check_cancel(cancel)?;
    let meta = match fs::symlink_metadata(src) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_failure("读取源目录失败", &error)),
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dst).map_err(|error| io_failure("创建目标目录失败", &error))?;
    let mut entries = fs::read_dir(src)
        .map_err(|error| io_failure("读取源目录失败", &error))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| io_failure("读取源目录失败", &error))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        check_cancel(cancel)?;
        let file_type = entry
            .file_type()
            .map_err(|error| io_failure("读取源目录失败", &error))?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_tree(&from, &to, state, task_id, cancel)?;
        } else if file_type.is_file() {
            copy_file(&from, &to, state, task_id, cancel)?;
        }
    }
    Ok(())
}

fn copy_file(
    src: &Path,
    dst: &Path,
    _state: &AppState,
    _task_id: &str,
    cancel: &CancelToken,
) -> Result<(), Failure> {
    let mut input = fs::File::open(src).map_err(|error| io_failure("读取源文件失败", &error))?;
    let mut output =
        fs::File::create(dst).map_err(|error| io_failure("写入目标文件失败", &error))?;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        check_cancel(cancel)?;
        let read = input
            .read(&mut buffer)
            .map_err(|error| io_failure("读取源文件失败", &error))?;
        if read == 0 {
            break;
        }
        output
            .write_all(&buffer[..read])
            .map_err(|error| io_failure("写入目标文件失败", &error))?;
    }
    Ok(())
}

#[derive(Default)]
struct ArchiveCounts {
    entries: usize,
    total_bytes: u64,
}

fn count_entry(counts: &mut ArchiveCounts, bytes: u64) -> Result<(), Failure> {
    counts.entries = counts.entries.saturating_add(1);
    counts.total_bytes = counts.total_bytes.saturating_add(bytes);
    if counts.entries > INSTANCE_ARCHIVE_LIMITS.max_entries
        || counts.total_bytes > INSTANCE_ARCHIVE_LIMITS.max_total_bytes
    {
        return Err(Failure::Io(
            "实例工作区超过归档上限（200000 条目 / 8 GiB）".to_string(),
        ));
    }
    Ok(())
}

fn relative_zip_path(rel: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for component in rel.components() {
        match component {
            Component::Normal(part) => {
                let text = part.to_string_lossy().replace('\\', "/");
                if !text.is_empty() {
                    parts.push(text);
                }
            }
            _ => return None,
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn write_zip_dir(writer: &mut zip::ZipWriter<fs::File>, entry_name: &str) -> Result<(), Failure> {
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    writer
        .add_directory(entry_name, options)
        .map_err(|_| Failure::Io("写入归档失败".to_string()))
}

fn write_zip_file(
    writer: &mut zip::ZipWriter<fs::File>,
    entry_name: &str,
    source: &Path,
    cancel: &CancelToken,
) -> Result<(), Failure> {
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    writer
        .start_file(entry_name, options)
        .map_err(|_| Failure::Io("写入归档失败".to_string()))?;
    let mut input =
        fs::File::open(source).map_err(|error| io_failure("读取实例工作区失败", &error))?;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        check_cancel(cancel)?;
        let read = input
            .read(&mut buffer)
            .map_err(|error| io_failure("读取实例工作区失败", &error))?;
        if read == 0 {
            break;
        }
        writer
            .write_all(&buffer[..read])
            .map_err(|_| Failure::Io("写入归档失败".to_string()))?;
    }
    Ok(())
}

fn add_workspace_dir_to_zip(
    writer: &mut zip::ZipWriter<fs::File>,
    dir: &Path,
    rel: &Path,
    counts: &mut ArchiveCounts,
    cancel: &CancelToken,
) -> Result<(), Failure> {
    check_cancel(cancel)?;
    let mut entries = fs::read_dir(dir)
        .map_err(|error| io_failure("读取实例工作区失败", &error))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| io_failure("读取实例工作区失败", &error))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        check_cancel(cancel)?;
        let file_type = entry
            .file_type()
            .map_err(|error| io_failure("读取实例工作区失败", &error))?;
        let path = entry.path();
        let Some(zip_rel) = relative_zip_path(&rel.join(entry.file_name())) else {
            continue;
        };
        if file_type.is_dir() {
            count_entry(counts, 0)?;
            write_zip_dir(writer, &format!("{ARCHIVE_WORKSPACE}/{zip_rel}/"))?;
            add_workspace_dir_to_zip(writer, &path, &rel.join(entry.file_name()), counts, cancel)?;
        } else if file_type.is_file() {
            let size = entry
                .metadata()
                .map_err(|error| io_failure("读取实例工作区失败", &error))?
                .len();
            count_entry(counts, size)?;
            write_zip_file(
                writer,
                &format!("{ARCHIVE_WORKSPACE}/{zip_rel}"),
                &path,
                cancel,
            )?;
        }
    }
    Ok(())
}

fn utc_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    // Howard Hinnant 的 civil_from_days 算法，把 Unix 天数转成 UTC 年月日。
    let z = days + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

fn unique_backup_name(backups_dir: &Path, name: &str, prefix: Option<&str>) -> String {
    let base = match prefix {
        Some(label) => format!("{name}-{label}-{}", utc_stamp()),
        None => format!("{name}-{}", utc_stamp()),
    };
    let mut candidate = format!("{base}.zip");
    let mut suffix = 2u32;
    while backups_dir.join(&candidate).exists() {
        candidate = format!("{base}-{suffix}.zip");
        suffix += 1;
    }
    candidate
}

#[allow(clippy::too_many_arguments)]
fn write_backup_archive(
    paths: &Paths,
    workspace: &Path,
    name: &str,
    instance: &Instance,
    file_name: &str,
    task_id: &str,
    cancel: &CancelToken,
) -> Result<(), Failure> {
    let backups_dir = managed_backups_dir(paths);
    fs::create_dir_all(&backups_dir).map_err(|error| io_failure("创建备份目录失败", &error))?;
    let final_path = backups_dir.join(file_name);
    let tmp_path = backups_dir.join(format!(".backup-{task_id}.zip.tmp"));
    let mut guard = TempPath::new(tmp_path.clone());
    let file =
        fs::File::create(&tmp_path).map_err(|error| io_failure("创建归档文件失败", &error))?;
    let mut writer = zip::ZipWriter::new(file);
    let manifest = ArchiveManifest {
        schema_version: ARCHIVE_SCHEMA_VERSION,
        name: name.to_string(),
        instance: instance.to_value(),
    };
    let manifest_bytes =
        serde_json::to_vec(&manifest).map_err(|_| Failure::Io("生成归档元数据失败".to_string()))?;
    let mut counts = ArchiveCounts::default();
    count_entry(&mut counts, manifest_bytes.len() as u64)?;
    write_zip_file_bytes(&mut writer, ARCHIVE_MANIFEST, &manifest_bytes)?;

    count_entry(&mut counts, 0)?;
    write_zip_dir(&mut writer, &format!("{ARCHIVE_WORKSPACE}/"))?;
    if fs::symlink_metadata(workspace).is_ok_and(|meta| meta.is_dir()) {
        add_workspace_dir_to_zip(&mut writer, workspace, Path::new(""), &mut counts, cancel)?;
    }

    check_cancel(cancel)?;
    let file = writer
        .finish()
        .map_err(|_| Failure::Io("写入归档失败".to_string()))?;
    drop(file);
    fs::rename(&tmp_path, &final_path).map_err(|error| io_failure("保存归档失败", &error))?;
    guard.disarm();
    Ok(())
}

fn write_zip_file_bytes(
    writer: &mut zip::ZipWriter<fs::File>,
    entry_name: &str,
    bytes: &[u8],
) -> Result<(), Failure> {
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    writer
        .start_file(entry_name, options)
        .map_err(|_| Failure::Io("写入归档失败".to_string()))?;
    writer
        .write_all(bytes)
        .map_err(|_| Failure::Io("写入归档失败".to_string()))
}

fn backup_instance_task(
    state: &AppState,
    task_id: &str,
    paths: &Paths,
    name: &str,
    cancel: &CancelToken,
) -> Result<InstanceSuccess, Failure> {
    check_cancel(cancel)?;
    let (_store, settings) = load_writable_settings(paths)?;
    let Some(instance) = settings.instances.get(name).cloned() else {
        return Err(Failure::NotFound(format!("没有名为 {name} 的实例")));
    };
    let backups_dir = managed_backups_dir(paths);
    fs::create_dir_all(&backups_dir).map_err(|error| io_failure("创建备份目录失败", &error))?;
    let file_name = unique_backup_name(&backups_dir, name, None);
    set_progress(state, task_id, 20, "打包实例工作区");
    let workspace = paths.instances_dir().join(name);
    write_backup_archive(
        paths, &workspace, name, &instance, &file_name, task_id, cancel,
    )?;
    check_cancel(cancel)?;
    set_progress(state, task_id, 100, "备份完成");
    Ok(InstanceSuccess {
        message: format!("已备份实例 {name}"),
        detail: SuccessDetail {
            action: "backup",
            name: name.to_string(),
            file: Some(file_name),
            cleared_paths: None,
        },
    })
}

fn rewrite_under(raw: &str, from: &Path, to: &Path) -> Option<String> {
    let path = Path::new(raw);
    path.strip_prefix(from)
        .ok()
        .map(|relative| to.join(relative).display().to_string())
}

fn clear_missing_paths(instance: &mut Instance) -> usize {
    let mut cleared = 0usize;
    for value in [
        &mut instance.game_folder,
        &mut instance.config_folder,
        &mut instance.local_folder,
        &mut instance.workshop_folder,
    ] {
        let raw = value.trim().to_string();
        if raw.is_empty() {
            continue;
        }
        if !Path::new(&raw).is_dir() {
            value.clear();
            cleared += 1;
        }
    }
    cleared
}

#[allow(clippy::too_many_arguments)]
fn restore_instance_task(
    state: &AppState,
    task_id: &str,
    paths: &Paths,
    archive_raw: &str,
    requested_name: Option<&str>,
    overwrite: bool,
    cancel: &CancelToken,
) -> Result<InstanceSuccess, Failure> {
    check_cancel(cancel)?;
    let archive_path =
        resolve_archive_path(paths, archive_raw).map_err(|_| Failure::InvalidArchive)?;
    if !archive_path.is_file() {
        return Err(Failure::InvalidArchive);
    }
    let (store, mut settings) = load_writable_settings(paths)?;
    let instances_dir = paths.instances_dir();
    fs::create_dir_all(&instances_dir).map_err(|error| io_failure("创建实例目录失败", &error))?;

    let staging = TempPath::new(instances_dir.join(format!(".restore-{task_id}")));
    let extracted = staging.path.join("extracted");
    fs::create_dir_all(&extracted).map_err(|error| io_failure("创建恢复暂存目录失败", &error))?;
    set_progress(state, task_id, 15, "解压归档");
    extract_zip_strict(&archive_path, &extracted, &INSTANCE_ARCHIVE_LIMITS)
        .map_err(|_| Failure::InvalidArchive)?;
    check_cancel(cancel)?;

    let manifest_bytes = read_archive_manifest(&extracted).map_err(|_| Failure::InvalidArchive)?;
    let manifest: ArchiveManifest =
        serde_json::from_slice(&manifest_bytes).map_err(|_| Failure::InvalidArchive)?;
    if manifest.schema_version != ARCHIVE_SCHEMA_VERSION {
        return Err(Failure::InvalidArchive);
    }
    validate_name_common(&manifest.name).map_err(|_| Failure::InvalidArchive)?;
    let manifest_name = manifest.name.trim().to_string();
    let manifest_object = manifest
        .instance
        .as_object()
        .ok_or(Failure::InvalidArchive)?;
    let mut warnings: Vec<Warning> = Vec::new();
    let archived_instance = Instance::from_map(&manifest_name, manifest_object, &mut warnings);

    let target_name = match requested_name {
        Some(name) => validate_instance_name_str(name)
            .map_err(|message| Failure::InvalidName(message.to_string()))?,
        None => validate_instance_name_str(&manifest_name)
            .map_err(|message| Failure::InvalidName(message.to_string()))?,
    };

    let target_dir = instances_dir.join(&target_name);
    let settings_exists = settings.instances.contains_key(&target_name);
    let dir_meta = fs::symlink_metadata(&target_dir).ok();
    let dir_exists = dir_meta.is_some();
    if dir_meta
        .as_ref()
        .is_some_and(|meta| !meta.file_type().is_dir() || meta.file_type().is_symlink())
    {
        return Err(Failure::Conflict("目标实例工作区不是目录".to_string()));
    }
    if settings_exists || dir_exists {
        if !overwrite {
            return Err(Failure::Conflict(
                "目标实例已存在；覆盖恢复需要 overwrite=true".to_string(),
            ));
        }
        if settings.current_instance == target_name {
            return Err(Failure::Conflict(
                "当前实例不能覆盖恢复，请先切换实例".to_string(),
            ));
        }
    }

    let extracted_workspace = extracted.join(ARCHIVE_WORKSPACE);
    let extracted_meta =
        fs::symlink_metadata(&extracted_workspace).map_err(|_| Failure::InvalidArchive)?;
    if !extracted_meta.is_dir() || extracted_meta.file_type().is_symlink() {
        return Err(Failure::InvalidArchive);
    }

    // 覆盖前先备份旧工作区（连同旧元数据），失败则不触碰目标。
    let mut old_moved = false;
    let tombstone = instances_dir.join(format!(".replace-{task_id}"));
    if settings_exists || dir_exists {
        set_progress(state, task_id, 35, "备份被覆盖的实例");
        let old_instance = settings
            .instances
            .get(&target_name)
            .cloned()
            .unwrap_or_else(|| archived_instance.clone());
        let backups_dir = managed_backups_dir(paths);
        fs::create_dir_all(&backups_dir).map_err(|error| io_failure("创建备份目录失败", &error))?;
        let backup_name = unique_backup_name(&backups_dir, &target_name, Some("pre-restore"));
        write_backup_archive(
            paths,
            &target_dir,
            &target_name,
            &old_instance,
            &backup_name,
            task_id,
            cancel,
        )?;
        if dir_exists {
            fs::rename(&target_dir, &tombstone)
                .map_err(|error| io_failure("移动旧实例工作区失败", &error))?;
            old_moved = true;
        }
    }
    check_cancel(cancel)?;

    set_progress(state, task_id, 60, "写入恢复的实例工作区");
    if let Err(error) = fs::rename(&extracted_workspace, &target_dir) {
        if old_moved {
            let _ = fs::rename(&tombstone, &target_dir);
        }
        return Err(io_failure("恢复实例工作区失败", &error));
    }

    let old_workspace = instances_dir.join(&manifest_name);
    let mut instance = archived_instance;
    instance.name = target_name.clone();
    instance.instance_folder_override.clear();
    if let Some(rewritten) = rewrite_under(&instance.config_folder, &old_workspace, &target_dir) {
        instance.config_folder = rewritten;
    }
    if let Some(rewritten) = rewrite_under(&instance.local_folder, &old_workspace, &target_dir) {
        instance.local_folder = rewritten;
    }
    if let Some(rewritten) = rewrite_under(&instance.workshop_folder, &old_workspace, &target_dir) {
        instance.workshop_folder = rewritten;
    }
    if let Some(rewritten) =
        rewrite_under(&instance.steamcmd_install_path, &old_workspace, &target_dir)
    {
        instance.steamcmd_install_path = rewritten;
    }
    if instance.steamcmd_install_path.trim().is_empty() {
        instance.steamcmd_install_path =
            Instance::new(&target_name, paths.root()).steamcmd_install_path;
    }
    let cleared_paths = clear_missing_paths(&mut instance);

    set_progress(state, task_id, 85, "保存实例设置");
    settings.instances.insert(target_name.clone(), instance);
    if store.save_with_backup(&settings).is_err() {
        let _ = remove_any(&target_dir);
        if old_moved {
            let _ = fs::rename(&tombstone, &target_dir);
        }
        return Err(Failure::Io("保存设置失败（文件系统错误）".to_string()));
    }
    if old_moved && remove_any(&tombstone).is_err() {
        tracing::warn!("清理被覆盖的旧实例工作区失败");
    }
    set_progress(state, task_id, 100, "恢复完成");
    Ok(InstanceSuccess {
        message: format!("已恢复实例 {target_name}"),
        detail: SuccessDetail {
            action: "restore",
            name: target_name,
            file: None,
            cleared_paths: Some(cleared_paths),
        },
    })
}

fn delete_instance_task(
    state: &AppState,
    task_id: &str,
    paths: &Paths,
    name: &str,
    cancel: &CancelToken,
) -> Result<InstanceSuccess, Failure> {
    check_cancel(cancel)?;
    let (store, mut settings) = load_writable_settings(paths)?;
    if name.eq_ignore_ascii_case("Default") {
        return Err(Failure::InvalidName("Default 为保留实例名".to_string()));
    }
    if !settings.instances.contains_key(name) {
        return Err(Failure::NotFound(format!("没有名为 {name} 的实例")));
    }
    if settings.current_instance == name {
        return Err(Failure::Conflict(
            "当前实例不能删除，请先切换实例".to_string(),
        ));
    }
    let workspace = paths.instances_dir().join(name);
    let exists = fs::symlink_metadata(&workspace).is_ok();
    let tombstone = paths.instances_dir().join(format!(".deleting-{task_id}"));
    let mut moved = false;
    if exists {
        fs::rename(&workspace, &tombstone)
            .map_err(|error| io_failure("删除实例工作区失败", &error))?;
        moved = true;
    }
    settings.instances.shift_remove(name);
    if store.save_with_backup(&settings).is_err() {
        if moved {
            let _ = fs::rename(&tombstone, &workspace);
        }
        return Err(Failure::Io("保存设置失败（文件系统错误）".to_string()));
    }
    if moved && remove_any(&tombstone).is_err() {
        tracing::warn!("清理已删除实例的工作区失败");
    }
    set_progress(state, task_id, 100, "删除完成");
    Ok(InstanceSuccess {
        message: format!("已删除实例 {name}"),
        detail: SuccessDetail {
            action: "delete",
            name: name.to_string(),
            file: None,
            cleared_paths: None,
        },
    })
}

// ---------------------------------------------------------------------------
// 单元测试：归档名 / 时间戳 / 安全清单
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_default_and_path_names() {
        assert!(validate_instance_name("Default").is_err());
        assert!(validate_instance_name("default").is_err());
        assert!(validate_instance_name("a/b").is_err());
        assert!(validate_instance_name("a\\b").is_err());
        assert!(validate_instance_name("   ").is_err());
        assert_eq!(validate_instance_name(" 测试实例 ").unwrap(), "测试实例");
    }

    #[test]
    fn archive_path_requires_zip_and_managed_or_absolute() {
        assert!(archive_path_parts("foo.txt").is_err());
        assert!(archive_path_parts("../foo.zip").is_err());
        assert!(archive_path_parts("sub/foo.zip").is_err());
        assert!(archive_path_parts("foo.zip").is_ok());
        let absolute = std::env::temp_dir().join("foo.zip");
        assert!(archive_path_parts(&absolute.display().to_string()).is_ok());
    }

    #[test]
    fn utc_stamp_has_expected_shape() {
        let stamp = utc_stamp();
        assert_eq!(stamp.len(), 15);
        assert!(stamp.as_bytes()[8] == b'-');
    }

    #[test]
    fn archive_manifest_accepts_legacy_name() {
        let base = std::env::temp_dir().join(format!(
            "riman-manifest-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).expect("建临时目录");
        fs::write(base.join(LEGACY_ARCHIVE_MANIFEST), b"{\"legacy\":true}").expect("写旧清单");
        assert_eq!(
            read_archive_manifest(&base).expect("读取旧清单"),
            b"{\"legacy\":true}"
        );
        fs::write(base.join(ARCHIVE_MANIFEST), b"{\"current\":true}").expect("写新清单");
        assert_eq!(
            read_archive_manifest(&base).expect("读取新清单"),
            b"{\"current\":true}"
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn rewrite_under_replaces_prefix_only() {
        let base = std::env::temp_dir().join("riman-rewrite-test");
        let old = base.join("instances").join("Old");
        let new = base.join("instances").join("New");
        assert_eq!(
            rewrite_under(&old.join("Mods").display().to_string(), &old, &new),
            Some(new.join("Mods").display().to_string())
        );
        assert_eq!(
            rewrite_under(
                &base.join("external").join("Mods").display().to_string(),
                &old,
                &new
            ),
            None
        );
    }
}
