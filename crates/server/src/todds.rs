//! TODDS 外部集成接线：纹理优化 / 清理任务（ADR 0001 P3）。
//!
//! 与 SteamCMD 相同的注入口径：`riman serve --todds <路径>`、环境变量
//! `RIMAN_TODDS`、设置 `todds_path`，或自动识别（可执行文件旁的 `todds/`、
//! 当前实例 `todds/`、数据根、旧版 RimSort 目录与 PATH，ADR 0024）；
//! 未配置 / 文件不存在时 `GET /api/todds/status` 返回 `available = false`（H19）。
//! 参与目录取设置 `todds_active_mods_target`：true 用当前激活列表，false 用当前实例的
//! `local_folder` 与 `workshop_folder`；路径列表写到 `<root>/cache/todds.txt`。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use riman_core::{Paths, SettingsStore};
use riman_integrations::CancelToken;
use riman_integrations::todds::{ToddsConfig, ToddsError, ToddsMode, ToddsRunner, write_path_list};
use serde::{Deserialize, Serialize};

use crate::api::TaskRef;
use crate::error::ApiError;
use crate::state::AppState;
use crate::task::TaskStatus;

/// 覆盖 TODDS 可执行文件（或含 `todds(.exe)` 的目录）的环境变量。
pub const TODDS_ENV: &str = "RIMAN_TODDS";

/// 把用户给的路径解析成 TODDS 可执行文件。
///
/// 目录按平台补 `todds.exe`（Windows）或 `todds`（Linux / macOS）；文件原样返回。
/// 路径不存在时不报错，交给调用方按「TODDS 不可用」处理。
pub fn resolve_todds(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    if !path.is_dir() {
        return path.to_path_buf();
    }
    path.join(todds_executable_name())
}

fn todds_executable_name() -> &'static str {
    if cfg!(windows) { "todds.exe" } else { "todds" }
}

/// 读 `RIMAN_TODDS`；空串视为未配置。
pub fn todds_from_env() -> Option<PathBuf> {
    let raw = std::env::var_os(TODDS_ENV)?;
    let text = raw.to_string_lossy();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(resolve_todds(trimmed))
}

/// 随包目录候选：`<exe 目录>/todds/` 与 `<exe 目录>/resources/todds/`（与 Python 版一致）。
pub fn bundled_todds() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let directory = executable.parent()?;
    let name = todds_executable_name();
    [
        directory.join("todds").join(name),
        directory.join("resources").join("todds").join(name),
    ]
    .into_iter()
    .find(|candidate| candidate.is_file())
}

/// 桌面壳与 CLI 的常规入口：环境变量优先，其次可执行文件旁的随包目录。
pub fn todds_from_env_or_bundled() -> Option<PathBuf> {
    todds_from_env().or_else(bundled_todds)
}

fn executable_on_path(name: &str) -> Option<PathBuf> {
    let raw = std::env::var_os("PATH")?;
    std::env::split_paths(&raw)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// 自动识别本机已有的 TODDS（ADR 0024）。
///
/// 优先级：可执行文件旁的随包目录 → 当前实例目录的 `todds/`（兼容 Python 版与
/// `steamcmd_install_path`）→ `<root>/todds/` → 旧数据根 → `riman` 常见安装目录 →
/// 旧版 RimSort 常见安装目录 → PATH。只在 `todds_path` 为空、且 CLI / 环境变量未注入时调用。
/// `include_host` 为 `false` 时只查当前数据根内的候选目录，忽略随包目录、旧数据根、
/// 常见安装目录与宿主 PATH（测试隔离本机安装，H14）。
pub fn autodetect_todds(
    paths: &Paths,
    settings: &riman_core::settings::Settings,
    include_host: bool,
) -> Option<PathBuf> {
    if include_host && let Some(found) = bundled_todds() {
        return Some(found);
    }
    let name = todds_executable_name();
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(instance) = settings.active_instance() {
        candidates.push(
            instance
                .resolved_folder(paths.root())
                .join("todds")
                .join(name),
        );
        let install = instance.steamcmd_install_path.trim();
        if !install.is_empty() {
            candidates.push(PathBuf::from(install).join("todds").join(name));
        }
    } else if !settings.current_instance.trim().is_empty() {
        candidates.push(
            paths
                .instances_dir()
                .join(settings.current_instance.trim())
                .join("todds")
                .join(name),
        );
    }
    candidates.push(paths.root().join("todds").join(name));
    if include_host {
        for legacy in paths.legacy_roots() {
            if let Some(instance) = settings.active_instance() {
                candidates.push(
                    legacy
                        .join("instances")
                        .join(&instance.name)
                        .join("todds")
                        .join(name),
                );
            }
            candidates.push(legacy.join("todds").join(name));
        }
        #[cfg(windows)]
        {
            if let Some(local) = std::env::var_os("LOCALAPPDATA") {
                let local = PathBuf::from(local);
                for product in ["riman", "RimSort"] {
                    candidates.push(local.join(product).join("todds").join(name));
                    candidates.push(
                        local
                            .join("Programs")
                            .join(product)
                            .join("todds")
                            .join(name),
                    );
                }
            }
            if let Some(program_files) = std::env::var_os("ProgramFiles") {
                for product in ["riman", "RimSort"] {
                    candidates.push(
                        PathBuf::from(&program_files)
                            .join(product)
                            .join("todds")
                            .join(name),
                    );
                }
            }
        }
    }
    if let Some(found) = candidates.into_iter().find(|path| path.is_file()) {
        return Some(found);
    }
    if !include_host {
        return None;
    }
    for candidate in ["todds.exe", "todds"] {
        if let Some(found) = executable_on_path(candidate) {
            return Some(found);
        }
    }
    None
}

/// 从设置里读 TODDS 需要的字段；只读，不写盘。
struct ToddsSettings {
    preset: String,
    custom_command: String,
    active_mods_target: bool,
    dry_run: bool,
    overwrite: bool,
    local_folder: Option<PathBuf>,
    workshop_folder: Option<PathBuf>,
}

fn load_todds_settings(paths: &Paths) -> Result<ToddsSettings, String> {
    let loaded = SettingsStore::new(paths.clone())
        .load()
        .map_err(|error| format!("读取设置失败：{error}"))?;
    let mut settings = loaded.settings;
    settings.ensure_instance_defaults(paths.root());
    let (local_folder, workshop_folder) = settings
        .active_instance()
        .map(|instance| {
            (
                non_empty_path(&instance.local_folder),
                non_empty_path(&instance.workshop_folder),
            )
        })
        .unwrap_or((None, None));
    Ok(ToddsSettings {
        preset: settings.todds_preset.trim().to_string(),
        custom_command: settings.todds_custom_command.trim().to_string(),
        active_mods_target: settings.todds_active_mods_target,
        dry_run: settings.todds_dry_run,
        overwrite: settings.todds_overwrite,
        local_folder,
        workshop_folder,
    })
}

fn non_empty_path(value: &str) -> Option<PathBuf> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

/// `GET /api/todds/status` 的响应（前端 `ToddsStatus`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToddsStatus {
    /// 解析到的 TODDS 可执行文件存在：可发起纹理优化 / 清理任务。
    pub available: bool,
    /// 托管目录 `<root>/todds/` 中存在可执行文件。
    pub managed: bool,
    /// 托管安装记录的版本号（`.riman-version`）；没有标记文件时为 `null`。
    pub installed_version: Option<String>,
}

/// `GET /api/todds/status`：只回能力 / 版本与布尔值，不回显路径（H12）。
pub async fn status(State(state): State<AppState>) -> Json<ToddsStatus> {
    Json(ToddsStatus {
        available: state.todds().is_some_and(|path| path.is_file()),
        managed: crate::todds_install::managed_installed(&state),
        installed_version: crate::todds_install::installed_version(&state),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToddsAction {
    Optimize,
    Clean,
}

impl ToddsAction {
    fn parse(raw: Option<&str>) -> Result<Self, ApiError> {
        match raw.map(str::trim) {
            None | Some("") | Some("optimize") => Ok(Self::Optimize),
            Some("clean") => Ok(Self::Clean),
            Some(other) => Err(ApiError::invalid_request(format!(
                "未知的 TODDS 操作：{other}，可用 optimize / clean"
            ))),
        }
    }

    fn mode(self) -> ToddsMode {
        match self {
            Self::Optimize => ToddsMode::Optimize,
            Self::Clean => ToddsMode::Clean,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Optimize => "TODDS 优化完成",
            Self::Clean => "TODDS 清理完成",
        }
    }
}

/// `POST /api/todds/run` 请求体。
#[derive(Debug, Deserialize)]
pub struct ToddsRunBody {
    /// `optimize`（缺省）或 `clean`。
    #[serde(default)]
    pub action: Option<String>,
}

/// `POST /api/todds/run`：起一个 TODDS 任务，返回 `202 + task_id`。
///
/// 未配置 / 不存在的可执行文件、非法操作、自定义命令无法解析、没有可处理目录均
/// `400 invalid_request`；已有未终态 `kind = todds` 任务 `409 conflict`。
pub async fn run(
    State(state): State<AppState>,
    Json(body): Json<ToddsRunBody>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let action = ToddsAction::parse(body.action.as_deref())?;

    let Some(executable) = state.todds() else {
        return Err(ApiError::invalid_request(
            "TODDS 不可用：未检测到 TODDS（可在外部集成设置 todds_path、用 `riman serve --todds <路径>` 或环境变量 RIMAN_TODDS 指定）",
        ));
    };
    if !executable.is_file() {
        return Err(ApiError::invalid_request(format!(
            "TODDS 不可用：{}",
            executable.display()
        )));
    }

    let paths = state.paths().clone();
    let settings = tokio::task::spawn_blocking(move || load_todds_settings(&paths))
        .await
        .map_err(|error| ApiError::internal(format!("读取 TODDS 设置失败：{error}")))?
        .map_err(ApiError::invalid_request)?;

    let candidates: Vec<PathBuf> = if settings.active_mods_target {
        state.active_order()
    } else {
        settings
            .local_folder
            .iter()
            .chain(settings.workshop_folder.iter())
            .cloned()
            .collect()
    };
    let targets = existing_absolute_dirs(candidates);
    if targets.is_empty() {
        let reason = if settings.active_mods_target {
            "当前激活列表里没有已存在的模组目录"
        } else {
            "当前实例未配置可用的本地 / 创意工坊模组目录"
        };
        return Err(ApiError::invalid_request(format!(
            "TODDS 没有可处理的目录：{reason}"
        )));
    }

    let runner = ToddsRunner::new(ToddsConfig {
        executable,
        preset: settings.preset,
        dry_run: settings.dry_run,
        overwrite: settings.overwrite,
        custom_command: settings.custom_command,
    });
    // 自定义命令引号不配对在起任务前就报 400，不建必然失败的任务。
    runner
        .command_args(action.mode(), Path::new("todds.txt"))
        .map_err(|error| ApiError::invalid_request(error.to_string()))?;

    let task = state
        .try_create_exclusive_task("todds", &["todds", crate::textures::TEXTURE_TASK_KIND])
        .ok_or_else(|| ApiError::conflict("已有 TODDS 任务进行中"))?;
    let worker = state.clone();
    let task_id = task.id.clone();
    let dry_run = settings.dry_run;
    tokio::spawn(async move {
        run_todds(worker, task_id, runner, action, dry_run, targets).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

fn existing_absolute_dirs(candidates: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    let mut targets = Vec::new();
    for candidate in candidates {
        if candidate.as_os_str().is_empty() || !candidate.is_dir() {
            continue;
        }
        let absolute = std::path::absolute(&candidate).unwrap_or(candidate);
        if seen.insert(absolute.clone()) {
            targets.push(absolute);
        }
    }
    targets
}

/// 路径比较键：统一 `/` 分隔、去尾部 `/`，Windows 下小写（ADR 0025 D3）。
fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let trimmed = text.trim_end_matches('/');
    if cfg!(windows) {
        trimmed.to_lowercase()
    } else {
        trimmed.to_string()
    }
}

fn path_within_target(item_key: &str, target_key: &str) -> bool {
    if item_key == target_key {
        return true;
    }
    if target_key.is_empty() {
        return item_key.starts_with('/');
    }
    item_key
        .strip_prefix(target_key)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// TODDS 目标目录命中的当前扫描模组：路径等于目标或位于目标目录下；
/// 官方内容永不标记；`require_png` 时还要求 `Textures/` 至少有一个 PNG（D6）。
fn target_hit_mods(
    state: &AppState,
    targets: &[PathBuf],
    require_png: bool,
) -> Vec<riman_core::ListedMod> {
    let keys: Vec<String> = targets.iter().map(|target| path_key(target)).collect();
    state
        .mods()
        .into_iter()
        .filter(|item| {
            if riman_core::is_official_mod(item) {
                return false;
            }
            let item_key = path_key(&item.path);
            if !keys
                .iter()
                .any(|target| path_within_target(&item_key, target))
            {
                return false;
            }
            !require_png || riman_core::mod_has_png_textures(&item.path)
        })
        .collect()
}

async fn run_todds(
    state: AppState,
    task_id: String,
    runner: ToddsRunner,
    action: ToddsAction,
    dry_run: bool,
    targets: Vec<PathBuf>,
) {
    let total = targets.len();
    if state
        .update_task(
            &task_id,
            TaskStatus::Running,
            Some(10),
            format!("准备运行 TODDS（{total} 个目录）"),
        )
        .is_none()
    {
        return;
    }

    let path_list = state.paths().cache_dir().join("todds.txt");
    if let Err(error) = write_path_list(&path_list, &targets) {
        state.update_task(
            &task_id,
            TaskStatus::Failed,
            None,
            format!("TODDS 执行失败：{error}"),
        );
        return;
    }

    let cancel = CancelToken::new();
    // 取消是协作式的：轮询任务是否已到终态，及时杀掉 TODDS 子进程。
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

    let result = runner.run(action.mode(), &path_list, &cancel).await;
    watcher.abort();

    match result {
        Ok(_report) => {
            if !dry_run {
                match action {
                    ToddsAction::Optimize => {
                        let hit = target_hit_mods(&state, &targets, true);
                        state.mark_todds_converted(
                            &hit,
                            riman_core::ToddsConvertedSource::ToddsOptimize,
                        );
                    }
                    ToddsAction::Clean => {
                        let ids: Vec<String> = target_hit_mods(&state, &targets, false)
                            .into_iter()
                            .map(|item| item.path_hash)
                            .collect();
                        state.clear_todds_converted(&ids);
                    }
                }
            }
            let label = if dry_run {
                "TODDS 试运行完成"
            } else {
                action.label()
            };
            state.update_task(
                &task_id,
                TaskStatus::Succeeded,
                Some(100),
                format!("{label}（{total} 个目录）"),
            );
        }
        Err(ToddsError::Cancelled) => {
            state.update_task(&task_id, TaskStatus::Cancelled, None, "已取消");
        }
        Err(error) => {
            let message = match &error {
                ToddsError::Failed { .. } => error.to_string(),
                _ => format!("TODDS 执行失败：{error}"),
            };
            state.update_task(&task_id, TaskStatus::Failed, None, message);
        }
    }
}

/// 启动游戏前的 TODDS 结果；写入 launch 任务 `detail.todds`（ADR 0012 P1）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LaunchToddsOutcome {
    pub status: &'static str,
    pub reason: Option<String>,
}

impl LaunchToddsOutcome {
    pub fn succeeded() -> Self {
        Self {
            status: "succeeded",
            reason: None,
        }
    }

    pub fn failed(reason: impl Into<String>) -> Self {
        Self {
            status: "failed",
            reason: Some(reason.into()),
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        let mut value = serde_json::json!({ "status": self.status });
        if let Some(reason) = &self.reason {
            value["reason"] = serde_json::Value::String(reason.clone());
        }
        value
    }
}

/// 按当前设置跑一次 TODDS optimize（启动前钩子）；失败只返回原因，不中断启动。
///
/// 错误文案不包含绝对路径（H12）。
pub(crate) async fn run_for_launch(state: &AppState) -> LaunchToddsOutcome {
    let Some(executable) = state.todds() else {
        return LaunchToddsOutcome::failed(
            "TODDS 不可用：未配置 TODDS 路径（用 `riman serve --todds <路径>` 或环境变量 RIMAN_TODDS 指定）",
        );
    };
    if !executable.is_file() {
        return LaunchToddsOutcome::failed("TODDS 不可用：可执行文件不存在");
    }
    let paths = state.paths().clone();
    let settings = match tokio::task::spawn_blocking(move || load_todds_settings(&paths)).await {
        Ok(Ok(settings)) => settings,
        Ok(Err(_)) | Err(_) => return LaunchToddsOutcome::failed("读取 TODDS 设置失败"),
    };
    let candidates: Vec<PathBuf> = if settings.active_mods_target {
        state.active_order()
    } else {
        settings
            .local_folder
            .iter()
            .chain(settings.workshop_folder.iter())
            .cloned()
            .collect()
    };
    let targets = existing_absolute_dirs(candidates);
    if targets.is_empty() {
        let reason = if settings.active_mods_target {
            "当前激活列表里没有已存在的模组目录"
        } else {
            "当前实例未配置可用的本地 / 创意工坊模组目录"
        };
        return LaunchToddsOutcome::failed(reason);
    }
    let dry_run = settings.dry_run;
    let runner = ToddsRunner::new(ToddsConfig {
        executable,
        preset: settings.preset,
        dry_run,
        overwrite: settings.overwrite,
        custom_command: settings.custom_command,
    });
    if runner
        .command_args(ToddsMode::Optimize, Path::new("todds.txt"))
        .is_err()
    {
        return LaunchToddsOutcome::failed("自定义 TODDS 命令无法解析");
    }
    let path_list = state.paths().cache_dir().join("todds.txt");
    if write_path_list(&path_list, &targets).is_err() {
        return LaunchToddsOutcome::failed("写入 TODDS 目录列表失败");
    }
    let cancel = CancelToken::new();
    match runner.run(ToddsMode::Optimize, &path_list, &cancel).await {
        Ok(_) => {
            if !dry_run {
                let hit = target_hit_mods(state, &targets, true);
                state.mark_todds_converted(&hit, riman_core::ToddsConvertedSource::LaunchHook);
            }
            LaunchToddsOutcome::succeeded()
        }
        Err(ToddsError::InvalidCustomCommand { .. }) => {
            LaunchToddsOutcome::failed("自定义 TODDS 命令无法解析")
        }
        Err(ToddsError::Failed { code, .. }) => {
            LaunchToddsOutcome::failed(format!("TODDS 执行失败（退出码 {code}）"))
        }
        Err(ToddsError::Cancelled) => LaunchToddsOutcome::failed("TODDS 已取消"),
        Err(ToddsError::Unavailable { .. }) => {
            LaunchToddsOutcome::failed("TODDS 不可用：可执行文件不存在")
        }
        Err(ToddsError::Io { .. }) => LaunchToddsOutcome::failed("TODDS 文件操作失败"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_todds_accepts_directory_and_file() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "riman-todds-resolve-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        let executable = dir.join(todds_executable_name());
        std::fs::write(&executable, b"stub").expect("写占位文件");
        assert_eq!(resolve_todds(&dir), executable);
        assert_eq!(resolve_todds(&executable), executable);
        std::fs::remove_dir_all(&dir).ok();
    }
}
