//! `POST /api/textures/convert`：选中模组内 PNG 纹理批量转 DDS（ADR 0023）。
//!
//! 领域规则在 `riman_core::textures::plan_mod_textures`（只扫 `<模组>/Textures/`、
//! 处理覆盖策略与相对路径）；本模块负责 HTTP 校验、只读 / 后端门控、跳过官方
//! 内容、隔离暂存目录、调用 TODDS 或内置纯 Rust 编码器以及把结果原子写回目标
//! `.dds`。请求、响应、任务文案与 `detail` 都不含真实绝对路径（H12）。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use riman_core::textures::{
    DdsFormat, OverwritePolicy, TextureBackend, TextureConvertOptions, TextureSkip,
    plan_mod_textures,
};
use riman_core::{
    ModType, TEXTURE_MANIFEST_SCHEMA_VERSION, TEXTURE_MANIFEST_SOURCE, TextureEstimateResponse,
    TextureJob, TextureManifest, TextureManifestEntry, TextureManifestMode, TextureManifestSummary,
    build_estimate_response, dds_file_dimensions, estimate_mod_textures, is_official_mod,
    is_safe_backup_file, is_safe_texture_relative_path, is_valid_manifest_id, load_manifest_file,
    make_manifest_id, parse_texture_max_edge, restore_file_atomic, save_manifest_file, sha256_file,
};
use riman_integrations::CancelToken;
use riman_integrations::texture_encode::{RustEncodeOptions, encode_png_to_dds};
use riman_integrations::todds::{ToddsConfig, ToddsConvertOptions, ToddsError, ToddsRunner};
use serde::Serialize;
use serde_json::Value;

use crate::api::TaskRef;
use crate::error::ApiError;
use crate::mods_delete::is_official_expansion;
use crate::state::AppState;
use crate::task::TaskStatus;

/// 转换任务 kind（同时用于同 kind / TODDS 互斥）。
pub const TEXTURE_TASK_KIND: &str = "texture_convert";
/// 回滚任务 kind（ADR 0041 D5）。
pub const TEXTURE_ROLLBACK_TASK_KIND: &str = "texture_rollback";
/// 纹理写盘任务互斥组：TODDS 外部优化、图片转 DDS、纹理回滚三者互斥。
pub const TEXTURE_TASK_KINDS: &[&str] = &["todds", TEXTURE_TASK_KIND, TEXTURE_ROLLBACK_TASK_KIND];

struct ConvertRequest {
    ids: Vec<String>,
    options: TextureConvertOptions,
}

fn parse_request(body: &Value) -> Result<ConvertRequest, String> {
    let Some(map) = body.as_object() else {
        return Err("请求体必须是 JSON 对象".to_string());
    };
    if let Some(key) = map
        .keys()
        .find(|key| !matches!(key.as_str(), "ids" | "options"))
    {
        return Err(format!("未知字段：{key}"));
    }
    let Some(items) = map.get("ids").and_then(Value::as_array) else {
        return Err("缺少字符串数组字段 ids".to_string());
    };
    let mut ids: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        let Some(id) = item.as_str() else {
            return Err("ids 的元素必须是字符串".to_string());
        };
        if id.is_empty() {
            return Err("ids 不能包含空字符串".to_string());
        }
        if !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_string());
        }
    }
    if ids.is_empty() {
        return Err("ids 不能为空".to_string());
    }

    let options = match map.get("options") {
        None | Some(Value::Null) => TextureConvertOptions::default(),
        Some(Value::Object(fields)) => parse_options(fields)?,
        Some(_) => return Err("options 必须是 JSON 对象".to_string()),
    };
    Ok(ConvertRequest { ids, options })
}

fn parse_options(fields: &serde_json::Map<String, Value>) -> Result<TextureConvertOptions, String> {
    if let Some(key) = fields.keys().find(|key| {
        !matches!(
            key.as_str(),
            "backend" | "format" | "mipmaps" | "fix_size" | "overwrite" | "max_edge"
        )
    }) {
        return Err(format!("options 含未知字段：{key}"));
    }
    let mut options = TextureConvertOptions::default();
    if let Some(value) = fields.get("backend") {
        let Some(raw) = value.as_str() else {
            return Err("options.backend 必须是字符串".to_string());
        };
        options.backend = TextureBackend::parse(raw)
            .ok_or_else(|| "options.backend 只接受 todds / rust".to_string())?;
    }
    if let Some(value) = fields.get("format") {
        let Some(raw) = value.as_str() else {
            return Err("options.format 必须是字符串".to_string());
        };
        options.format = DdsFormat::parse(raw)
            .ok_or_else(|| "options.format 只接受 auto / bc1 / bc7（不支持 BC3）".to_string())?;
    }
    if let Some(value) = fields.get("mipmaps") {
        let Some(flag) = value.as_bool() else {
            return Err("options.mipmaps 必须是布尔值".to_string());
        };
        options.mipmaps = flag;
    }
    if let Some(value) = fields.get("fix_size") {
        let Some(flag) = value.as_bool() else {
            return Err("options.fix_size 必须是布尔值".to_string());
        };
        options.fix_size = flag;
    }
    if let Some(value) = fields.get("overwrite") {
        let Some(raw) = value.as_str() else {
            return Err("options.overwrite 必须是字符串".to_string());
        };
        options.overwrite = OverwritePolicy::parse(raw)
            .ok_or_else(|| "options.overwrite 只接受 skip / overwrite / rename".to_string())?;
    }
    if let Some(value) = fields.get("max_edge") {
        options.max_edge = match value {
            Value::Null => None,
            Value::Number(number) => number
                .as_u64()
                .and_then(parse_texture_max_edge)
                .map(Some)
                .ok_or_else(|| "options.max_edge 只接受 2048 / 1024 / 512 或 null".to_string())?,
            _ => return Err("options.max_edge 必须是整数或 null".to_string()),
        };
    }
    if options.backend == TextureBackend::Todds && options.max_edge.is_some() {
        return Err("TODDS 后端不支持最大边长缩放，请改用内置 Rust 编码器或关闭缩放".to_string());
    }
    Ok(options)
}

/// 任务 `detail` 里的一条跳过 / 失败记录（只有 `path_hash` 与模组内相对路径）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TextureEntry {
    pub id: String,
    pub file: String,
    pub reason: String,
}

/// 转换任务终态 `detail`（前端 `TextureConvertDetail`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TextureConvertDetail {
    pub converted: usize,
    pub skipped: Vec<TextureEntry>,
    pub failed: Vec<TextureEntry>,
}

/// `POST /api/textures/convert`：body `{ ids, options? }`，返回 `202 + task_id`。
///
/// 校验顺序：字段 / 选项 `400` → 设置只读 `409` → 后端可用性 `400`（仅
/// `backend = todds` 检查 TODDS，`rust` 始终可用）→ 未知 id `404` → 已有
/// TODDS / 转换任务 `409`。官方内容跳过、没有可转换 PNG 或全部候选被跳过都
/// 不算错误：仍创建任务并直接以 `succeeded` 结束（0 个文件）。
pub async fn convert(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let request = parse_request(&body).map_err(ApiError::invalid_request)?;
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.clone().unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }

    let todds_runner = match request.options.backend {
        TextureBackend::Todds => {
            let Some(executable) = state.todds() else {
                return Err(ApiError::invalid_request(
                    "TODDS 不可用：未配置 TODDS 路径（用 `riman serve --todds <路径>` 或环境变量 RIMAN_TODDS 指定）",
                ));
            };
            if !executable.is_file() {
                return Err(ApiError::invalid_request("TODDS 不可用：可执行文件不存在"));
            }
            Some(ToddsRunner::new(ToddsConfig::new(executable)))
        }
        TextureBackend::Rust => None,
    };

    let mut targets = Vec::with_capacity(request.ids.len());
    let mut skipped: Vec<TextureEntry> = Vec::new();
    for id in &request.ids {
        let Some(item) = state.find_mod(id) else {
            return Err(ApiError::not_found("模组不存在或已被删除"));
        };
        if is_official_expansion(&item) || item.mod_type == ModType::Ludeon {
            skipped.push(entry(&item.path_hash, "", "official_expansion"));
            continue;
        }
        targets.push(item);
    }

    let mut jobs: Vec<TextureJob> = Vec::new();
    for item in &targets {
        let plan = plan_mod_textures(&item.path_hash, &item.path, &request.options);
        jobs.extend(plan.files);
        skipped.extend(plan.skipped.into_iter().map(entry_from_skip));
    }

    let task = state
        .try_create_exclusive_task(TEXTURE_TASK_KIND, TEXTURE_TASK_KINDS)
        .ok_or_else(|| ApiError::conflict("已有 TODDS、图片转 DDS 或纹理回滚任务进行中"))?;
    let task_id = task.id.clone();
    let state_for_worker = state.clone();
    match request.options.backend {
        TextureBackend::Todds => {
            let runner = todds_runner.expect("TODDS 可用性已在建任务前校验");
            let todds_options = ToddsConvertOptions {
                format: request.options.format,
                mipmaps: request.options.mipmaps,
                fix_size: request.options.fix_size,
            };
            tokio::spawn(async move {
                run_conversion(
                    state_for_worker,
                    task_id,
                    runner,
                    todds_options,
                    jobs,
                    skipped,
                )
                .await;
            });
        }
        TextureBackend::Rust => {
            let rust_options = RustEncodeOptions {
                format: request.options.format,
                mipmaps: request.options.mipmaps,
                fix_size: request.options.fix_size,
                max_edge: request.options.max_edge,
            };
            tokio::spawn(async move {
                run_rust_conversion(state_for_worker, task_id, rust_options, jobs, skipped).await;
            });
        }
    }
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

fn entry_from_skip(skip: TextureSkip) -> TextureEntry {
    TextureEntry {
        id: skip.id,
        file: skip.file,
        reason: skip.reason.to_string(),
    }
}

fn entry(id: &str, file: &str, reason: &str) -> TextureEntry {
    TextureEntry {
        id: id.to_string(),
        file: file.to_string(),
        reason: reason.to_string(),
    }
}

fn finish_empty(state: &AppState, task_id: &str, skipped: &[TextureEntry]) {
    let message = if skipped.is_empty() {
        "所选模组没有可转换的 PNG 纹理（仅处理 Textures/ 目录下的 PNG）".to_string()
    } else if skipped
        .iter()
        .any(|entry| matches!(entry.reason.as_str(), "exists" | "not_allowed"))
    {
        format!(
            "图片转 DDS 完成：0 个文件（跳过 {} 个，目标 DDS 已存在或不可覆盖，可调整覆盖策略）",
            skipped.len()
        )
    } else {
        format!("图片转 DDS 完成：0 个文件（跳过 {} 个）", skipped.len())
    };
    state.update_task_with_detail(
        task_id,
        TaskStatus::Succeeded,
        Some(100),
        message,
        Some(detail_json(0, skipped, &[])),
    );
}

fn unix_now_i64() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// 单次转换任务的清单写入器（ADR 0041 D4）：每成功写回一个文件即备份覆盖前
/// 旧目标（若有）并原子更新清单；没有任何成功文件时不留下清单目录。
struct ConversionManifestRecorder {
    dir: PathBuf,
    manifest_path: PathBuf,
    id: String,
    created_at: i64,
    backend: TextureBackend,
    format: DdsFormat,
    max_edge: Option<u16>,
    manifest: Option<TextureManifest>,
}

impl ConversionManifestRecorder {
    fn new(
        state: &AppState,
        task_id: &str,
        backend: TextureBackend,
        format: DdsFormat,
        max_edge: Option<u16>,
    ) -> Self {
        let created_at = unix_now_i64();
        let id = make_manifest_id(created_at, task_id);
        let dir = state.paths().textures_backups_dir().join(&id);
        let manifest_path = dir.join("manifest.json");
        Self {
            dir,
            manifest_path,
            id,
            created_at,
            backend,
            format,
            max_edge,
            manifest: None,
        }
    }

    fn empty_manifest(&self) -> TextureManifest {
        TextureManifest {
            schema_version: TEXTURE_MANIFEST_SCHEMA_VERSION,
            id: self.id.clone(),
            created_at: self.created_at,
            source: TEXTURE_MANIFEST_SOURCE.to_string(),
            backend: self.backend,
            format: self.format,
            max_edge: self.max_edge,
            rolled_back_at: None,
            entries: Vec::new(),
        }
    }

    /// 写回一个暂存 DDS：覆盖旧目标先备份，发布成功后记录条目并原子保存清单。
    /// 失败原因只返回固定原因码（`encode_failed` / `io_error`），不暴露路径。
    fn record(
        &mut self,
        job: &TextureJob,
        staged_dds: &Path,
        target: &Path,
        task_id: &str,
    ) -> Result<(), &'static str> {
        let staged_meta = fs::symlink_metadata(staged_dds).map_err(|_| "encode_failed")?;
        if staged_meta.file_type().is_symlink() || !staged_meta.file_type().is_file() {
            return Err("encode_failed");
        }
        let target_meta = match fs::symlink_metadata(target) {
            Ok(meta) => Some(meta),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err("io_error"),
        };
        if let Some(meta) = &target_meta
            && (meta.file_type().is_symlink() || !meta.file_type().is_file())
        {
            return Err("io_error");
        }
        let sha256 = sha256_file(staged_dds).map_err(|_| "io_error")?;
        let size = staged_meta.len();
        let (width, height) = dds_file_dimensions(staged_dds).unwrap_or((0, 0));
        let source_file = job.file.clone();
        let target_file = target_relative_for_job(job).ok_or("io_error")?;
        let entry_index = self
            .manifest
            .as_ref()
            .map(|manifest| manifest.entries.len())
            .unwrap_or(0);

        let mut previous_sha256 = None;
        let mut backup_file = None;
        let mut backup_path: Option<PathBuf> = None;
        if target_meta.is_some() {
            let previous = sha256_file(target).map_err(|_| "io_error")?;
            let backup_name = format!("prior-{entry_index}.bin");
            let backup = self.dir.join(&backup_name);
            copy_file_atomic(target, &backup, task_id).map_err(|_| "io_error")?;
            previous_sha256 = Some(previous);
            backup_file = Some(backup_name);
            backup_path = Some(backup);
        }

        if let Err(reason) = publish_dds(staged_dds, target, task_id) {
            if let Some(path) = &backup_path {
                let _ = fs::remove_file(path);
            }
            return Err(reason);
        }

        let entry = TextureManifestEntry {
            mod_id: job.id.clone(),
            source_file,
            target_file,
            sha256,
            size,
            width,
            height,
            mode: if target_meta.is_some() {
                TextureManifestMode::Overwritten
            } else {
                TextureManifestMode::Created
            },
            previous_sha256,
            backup_file,
        };
        let mut next_manifest = self
            .manifest
            .clone()
            .unwrap_or_else(|| self.empty_manifest());
        next_manifest.entries.push(entry);
        if save_manifest_file(&self.manifest_path, &next_manifest).is_err() {
            // 清单保存失败：撤回本次发布，避免出现无法回滚的落盘改动。
            if let Some(backup) = &backup_path {
                if restore_file_atomic(backup, target, task_id).is_err() {
                    let _ = fs::remove_file(target);
                }
                let _ = fs::remove_file(backup);
            } else {
                let _ = fs::remove_file(target);
            }
            return Err("io_error");
        }
        self.manifest = Some(next_manifest);
        Ok(())
    }
}

impl Drop for ConversionManifestRecorder {
    fn drop(&mut self) {
        if self
            .manifest
            .as_ref()
            .is_none_or(|manifest| manifest.entries.is_empty())
        {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

fn target_relative_for_job(job: &TextureJob) -> Option<String> {
    let parent = job.file.rsplit_once('/').map(|(parent, _name)| parent)?;
    let name = job.target.file_name()?.to_string_lossy();
    Some(format!("{parent}/{name}"))
}

/// 同目录临时文件 + rename 的原子文件复制（覆盖备份用）。
fn copy_file_atomic(source: &Path, target: &Path, task_id: &str) -> std::io::Result<()> {
    let Some(parent) = target.parent() else {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    };
    fs::create_dir_all(parent)?;
    let Some(name) = target
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
    else {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    };
    let temp = parent.join(format!(".{name}.riman-tmp-{task_id}"));
    let copy_result = (|| -> std::io::Result<()> {
        fs::copy(source, &temp)?;
        fs::OpenOptions::new().write(true).open(&temp)?.sync_all()
    })();
    if let Err(error) = copy_result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    if target.exists() && fs::remove_file(target).is_err() {
        let _ = fs::remove_file(&temp);
        return Err(std::io::Error::other("remove old backup failed"));
    }
    if fs::rename(&temp, target).is_err() {
        let _ = fs::remove_file(&temp);
        return Err(std::io::Error::other("rename backup failed"));
    }
    Ok(())
}

async fn run_conversion(
    state: AppState,
    task_id: String,
    runner: ToddsRunner,
    options: ToddsConvertOptions,
    jobs: Vec<TextureJob>,
    skipped: Vec<TextureEntry>,
) {
    if jobs.is_empty() {
        finish_empty(&state, &task_id, &skipped);
        return;
    }
    let mut recorder = ConversionManifestRecorder::new(
        &state,
        &task_id,
        TextureBackend::Todds,
        options.format,
        None,
    );
    let total = jobs.len();
    if state
        .update_task(
            &task_id,
            TaskStatus::Running,
            Some(10),
            format!("正在准备 {total} 个 PNG 纹理"),
        )
        .is_none()
    {
        return;
    }

    let staging = state
        .paths()
        .cache_dir()
        .join("texture-convert")
        .join(&task_id);
    let _ = std::fs::remove_dir_all(&staging);
    if let Err(_error) = std::fs::create_dir_all(staging.join("jobs")) {
        state.update_task_with_detail(
            &task_id,
            TaskStatus::Failed,
            None,
            "创建纹理暂存目录失败",
            Some(detail_json(0, &skipped, &failed_all(&jobs, "io_error"))),
        );
        return;
    }

    let mut failed: Vec<TextureEntry> = Vec::new();
    let mut staged: Vec<(usize, TextureJob, PathBuf)> = Vec::new();
    for (index, job) in jobs.into_iter().enumerate() {
        let directory = staging.join("jobs").join(index.to_string());
        let staged_png = directory.join("texture.png");
        let staged_dds = directory.join("texture.dds");
        let copied = std::fs::create_dir_all(&directory)
            .and_then(|()| std::fs::copy(&job.source, &staged_png));
        match copied {
            Ok(_) => staged.push((index, job, staged_dds)),
            Err(_) => failed.push(entry(&job.id, &job.file, "io_error")),
        }
    }
    if staged.is_empty() {
        let _ = std::fs::remove_dir_all(&staging);
        let detail = detail_json(0, &skipped, &failed);
        state.update_task_with_detail(
            &task_id,
            TaskStatus::Failed,
            None,
            format!("图片转 DDS 失败：{} 个文件未转换", failed.len()),
            Some(detail),
        );
        return;
    }

    let path_list = staging.join("list.txt");
    let list_content = staged
        .iter()
        .map(|(index, _job, _dds)| {
            staging
                .join("jobs")
                .join(index.to_string())
                .join("texture.png")
                .to_string_lossy()
                .into_owned()
        })
        .collect::<Vec<_>>()
        .join("\n");
    if std::fs::write(&path_list, list_content).is_err() {
        let _ = std::fs::remove_dir_all(&staging);
        let mut all_failed = failed;
        for (_index, job, _dds) in staged {
            all_failed.push(entry(&job.id, &job.file, "io_error"));
        }
        let detail = detail_json(0, &skipped, &all_failed);
        state.update_task_with_detail(
            &task_id,
            TaskStatus::Failed,
            None,
            "写入 TODDS 路径列表失败",
            Some(detail),
        );
        return;
    }

    if state
        .update_task(
            &task_id,
            TaskStatus::Running,
            Some(30),
            format!("正在调用 TODDS 转换 {} 个 PNG", staged.len()),
        )
        .is_none()
    {
        let _ = std::fs::remove_dir_all(&staging);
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

    let result = runner.convert(&options, &path_list, &cancel).await;
    watcher.abort();

    match result {
        Ok(_report) => {
            if state
                .update_task(&task_id, TaskStatus::Running, Some(80), "正在写回 DDS 文件")
                .is_none()
            {
                let _ = std::fs::remove_dir_all(&staging);
                return;
            }
            let mut converted = 0usize;
            let mut converted_ids: Vec<String> = Vec::new();
            for (_index, job, staged_dds) in staged {
                if !state.task_is_active(&task_id) {
                    let _ = fs::remove_dir_all(&staging);
                    return;
                }
                match recorder.record(&job, &staged_dds, &job.target, &task_id) {
                    Ok(()) => {
                        converted += 1;
                        if !converted_ids.contains(&job.id) {
                            converted_ids.push(job.id);
                        }
                    }
                    Err(reason) => {
                        failed.push(entry(&job.id, &job.file, reason));
                    }
                }
            }
            let _ = std::fs::remove_dir_all(&staging);
            finish_converted(
                &state,
                &task_id,
                converted,
                &converted_ids,
                &skipped,
                failed,
            );
        }
        Err(ToddsError::Cancelled) => {
            let _ = std::fs::remove_dir_all(&staging);
            state.update_task(&task_id, TaskStatus::Cancelled, None, "已取消");
        }
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            let message = match &error {
                ToddsError::Failed { code, .. } => {
                    format!("TODDS 执行失败（退出码 {code}）")
                }
                ToddsError::Unavailable { .. } => "TODDS 不可用".to_string(),
                ToddsError::InvalidCustomCommand { .. } => "TODDS 参数无效".to_string(),
                ToddsError::Io { .. } => "TODDS 文件操作失败".to_string(),
                ToddsError::Cancelled => "已取消".to_string(),
            };
            let mut all_failed = failed;
            for (_index, job, _dds) in staged {
                all_failed.push(entry(&job.id, &job.file, "encode_failed"));
            }
            let detail = detail_json(0, &skipped, &all_failed);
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

/// 任务成功 / 部分失败收尾：标记成功模组、写终态 detail 与固定消息（ADR 0025 D5）。
fn finish_converted(
    state: &AppState,
    task_id: &str,
    converted: usize,
    converted_ids: &[String],
    skipped: &[TextureEntry],
    failed: Vec<TextureEntry>,
) {
    let to_mark: Vec<_> = state
        .mods()
        .into_iter()
        .filter(|item| {
            converted_ids.iter().any(|id| id == &item.path_hash)
                && !failed.iter().any(|entry| entry.id == item.path_hash)
        })
        .collect();
    state.mark_todds_converted(&to_mark, riman_core::ToddsConvertedSource::TextureConvert);
    let detail = detail_json(converted, skipped, &failed);
    if failed.is_empty() {
        let message = if skipped.is_empty() {
            format!("图片转 DDS 完成：{converted} 个文件")
        } else {
            format!(
                "图片转 DDS 完成：{converted} 个文件（跳过 {} 个）",
                skipped.len()
            )
        };
        state.update_task_with_detail(
            task_id,
            TaskStatus::Succeeded,
            Some(100),
            message,
            Some(detail),
        );
    } else {
        state.update_task_with_detail(
            task_id,
            TaskStatus::Failed,
            Some(100),
            format!("图片转 DDS 失败：{} 个文件未转换", failed.len()),
            Some(detail),
        );
    }
}

/// Rust 后端的逐文件进度百分比：从 10（准备）到 90（最后一个文件开始前），终态 100。
fn rust_progress_percent(done: usize, total: usize) -> u8 {
    if total == 0 {
        return 100;
    }
    let done = done.min(total);
    10 + ((done * 80) / total) as u8
}

/// 内置纯 Rust BCn 编码后端：逐文件解码 / 编码到暂存目录并原子写回。
///
/// 源 PNG 只读，始终不修改；任务被取消（`task_is_active` 转 false）时在下一个
/// 检查点退出并清理暂存目录，尚未写回的文件不会落盘；已写回文件保留。
async fn run_rust_conversion(
    state: AppState,
    task_id: String,
    options: RustEncodeOptions,
    jobs: Vec<TextureJob>,
    skipped: Vec<TextureEntry>,
) {
    if jobs.is_empty() {
        finish_empty(&state, &task_id, &skipped);
        return;
    }
    let mut recorder = ConversionManifestRecorder::new(
        &state,
        &task_id,
        TextureBackend::Rust,
        options.format,
        options.max_edge,
    );
    let total = jobs.len();
    if state
        .update_task(
            &task_id,
            TaskStatus::Running,
            Some(10),
            format!("正在准备 {total} 个 PNG 纹理"),
        )
        .is_none()
    {
        return;
    }

    let staging = state
        .paths()
        .cache_dir()
        .join("texture-convert")
        .join(&task_id);
    let _ = std::fs::remove_dir_all(&staging);
    if std::fs::create_dir_all(staging.join("jobs")).is_err() {
        state.update_task_with_detail(
            &task_id,
            TaskStatus::Failed,
            None,
            "创建纹理暂存目录失败",
            Some(detail_json(0, &skipped, &failed_all(&jobs, "io_error"))),
        );
        return;
    }

    let mut converted = 0usize;
    let mut converted_ids: Vec<String> = Vec::new();
    let mut failed: Vec<TextureEntry> = Vec::new();
    for (index, job) in jobs.into_iter().enumerate() {
        if !state.task_is_active(&task_id) {
            let _ = std::fs::remove_dir_all(&staging);
            return;
        }
        if state
            .update_task(
                &task_id,
                TaskStatus::Running,
                Some(rust_progress_percent(index, total)),
                format!("正在转换纹理 {}/{}：{}", index + 1, total, job.file),
            )
            .is_none()
        {
            let _ = std::fs::remove_dir_all(&staging);
            return;
        }

        let directory = staging.join("jobs").join(index.to_string());
        let staged_dds = directory.join("texture.dds");
        if std::fs::create_dir_all(&directory).is_err() {
            failed.push(entry(&job.id, &job.file, "io_error"));
            continue;
        }
        let source = job.source.clone();
        let destination = staged_dds.clone();
        let encoded =
            tokio::task::spawn_blocking(move || encode_png_to_dds(&source, &destination, &options))
                .await;
        // 编码期间可能被取消：写回前再确认任务仍活跃，避免取消后落盘新 DDS。
        if !state.task_is_active(&task_id) {
            let _ = std::fs::remove_dir_all(&staging);
            return;
        }
        match encoded {
            Ok(Ok(_info)) => match recorder.record(&job, &staged_dds, &job.target, &task_id) {
                Ok(()) => {
                    converted += 1;
                    if !converted_ids.contains(&job.id) {
                        converted_ids.push(job.id.clone());
                    }
                }
                Err(reason) => failed.push(entry(&job.id, &job.file, reason)),
            },
            Ok(Err(error)) => failed.push(entry(&job.id, &job.file, error.reason_code())),
            Err(_) => failed.push(entry(&job.id, &job.file, "encode_failed")),
        }
    }
    let _ = std::fs::remove_dir_all(&staging);
    finish_converted(
        &state,
        &task_id,
        converted,
        &converted_ids,
        &skipped,
        failed,
    );
}

fn failed_all(jobs: &[TextureJob], reason: &str) -> Vec<TextureEntry> {
    jobs.iter()
        .map(|job| entry(&job.id, &job.file, reason))
        .collect()
}

fn detail_json(converted: usize, skipped: &[TextureEntry], failed: &[TextureEntry]) -> Value {
    serde_json::to_value(TextureConvertDetail {
        converted,
        skipped: skipped.to_vec(),
        failed: failed.to_vec(),
    })
    .unwrap_or(Value::Null)
}

/// `GET /api/textures/estimate`：活动模组纹理显存估算（只读、只解头、只返回模组标识与数值）。
pub async fn estimate(State(state): State<AppState>) -> Json<TextureEstimateResponse> {
    let mods = state.mods_in_active_order();
    let response = tokio::task::spawn_blocking(move || {
        let mut items = Vec::new();
        for item in mods {
            if !item.valid
                || item.mod_type == ModType::Ludeon
                || is_official_expansion(&item)
                || is_official_mod(&item)
            {
                continue;
            }
            let estimate = estimate_mod_textures(&item.path);
            items.push((item.path_hash.clone(), item.name().to_string(), estimate));
        }
        build_estimate_response(items)
    })
    .await
    .unwrap_or_default();
    Json(response)
}

#[derive(Debug, Serialize)]
pub struct TextureManifestListResponse {
    pub items: Vec<TextureManifestSummary>,
}

#[derive(Debug, Serialize)]
pub struct TextureManifestDetailResponse {
    pub id: String,
    pub created_at: i64,
    pub source: String,
    pub backend: TextureBackend,
    pub format: DdsFormat,
    pub max_edge: Option<u16>,
    pub rolled_back_at: Option<i64>,
    pub entries: Vec<TextureManifestEntry>,
}

fn list_manifest_summaries(root: &Path) -> Vec<TextureManifestSummary> {
    let mut items = Vec::new();
    let Ok(entries) = fs::read_dir(root) else {
        return items;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() || file_type.is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !is_valid_manifest_id(&name) {
            continue;
        }
        let manifest_path = entry.path().join("manifest.json");
        let Ok(Some(manifest)) = load_manifest_file(&manifest_path) else {
            continue;
        };
        if manifest.id != name {
            continue;
        }
        items.push(manifest.summary());
    }
    items.sort_by(|left, right| {
        right
            .created_at
            .cmp(&left.created_at)
            .then_with(|| right.id.cmp(&left.id))
    });
    items
}

fn load_manifest_by_id(root: &Path, id: &str) -> Option<(TextureManifest, PathBuf)> {
    if !is_valid_manifest_id(id) {
        return None;
    }
    let dir = root.join(id);
    let meta = fs::symlink_metadata(&dir).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return None;
    }
    let manifest = load_manifest_file(&dir.join("manifest.json")).ok()??;
    if manifest.id != id {
        return None;
    }
    Some((manifest, dir))
}

/// `GET /api/textures/manifests`：转换清单摘要列表（只读模式可用，不返回 entries 与路径）。
pub async fn list_manifests(State(state): State<AppState>) -> Json<TextureManifestListResponse> {
    let root = state.paths().textures_backups_dir();
    let items = tokio::task::spawn_blocking(move || list_manifest_summaries(&root))
        .await
        .unwrap_or_default();
    Json(TextureManifestListResponse { items })
}

/// `GET /api/textures/manifests/{id}`：清单详情（只读模式可用）。
pub async fn manifest_detail(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<TextureManifestDetailResponse>, ApiError> {
    if !is_valid_manifest_id(&id) {
        return Err(ApiError::invalid_request("id 格式无效"));
    }
    let root = state.paths().textures_backups_dir();
    let loaded = tokio::task::spawn_blocking(move || load_manifest_by_id(&root, &id))
        .await
        .ok()
        .flatten();
    let Some((manifest, _dir)) = loaded else {
        return Err(ApiError::not_found("纹理清单不存在"));
    };
    Ok(Json(TextureManifestDetailResponse {
        id: manifest.id,
        created_at: manifest.created_at,
        source: manifest.source,
        backend: manifest.backend,
        format: manifest.format,
        max_edge: manifest.max_edge,
        rolled_back_at: manifest.rolled_back_at,
        entries: manifest.entries,
    }))
}

fn parse_rollback_request(body: &Value) -> Result<String, String> {
    let Some(map) = body.as_object() else {
        return Err("请求体必须是 JSON 对象".to_string());
    };
    if let Some(key) = map.keys().find(|key| key.as_str() != "id") {
        return Err(format!("未知字段：{key}"));
    }
    let Some(id) = map.get("id").and_then(Value::as_str) else {
        return Err("缺少字符串字段 id".to_string());
    };
    if !is_valid_manifest_id(id) {
        return Err("id 格式无效".to_string());
    }
    Ok(id.to_string())
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct TextureRollbackDetail {
    pub removed: usize,
    pub restored: usize,
    pub skipped: Vec<TextureEntry>,
    pub failed: Vec<TextureEntry>,
}

/// `POST /api/textures/rollback`：body `{ id }`，创建互斥的 `texture_rollback` 任务。
///
/// 校验顺序：字段 / id `400` → 设置只读 `409` → 清单不存在 `404` → 已回滚 `409`
/// → 已有 `todds` / `texture_convert` / `texture_rollback` 未终态任务 `409`。
pub async fn rollback(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<TaskRef>), ApiError> {
    let id = parse_rollback_request(&body).map_err(ApiError::invalid_request)?;
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.clone().unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }
    let root = state.paths().textures_backups_dir();
    let loaded = tokio::task::spawn_blocking(move || load_manifest_by_id(&root, &id))
        .await
        .ok()
        .flatten();
    let Some((manifest, manifest_dir)) = loaded else {
        return Err(ApiError::not_found("纹理清单不存在"));
    };
    if manifest.rolled_back_at.is_some() {
        return Err(ApiError::conflict("该纹理清单已回滚"));
    }
    let task = state
        .try_create_exclusive_task(TEXTURE_ROLLBACK_TASK_KIND, TEXTURE_TASK_KINDS)
        .ok_or_else(|| ApiError::conflict("已有 TODDS、图片转 DDS 或纹理回滚任务进行中"))?;
    let task_id = task.id.clone();
    let worker = state.clone();
    tokio::spawn(async move {
        run_rollback(worker, task_id, manifest, manifest_dir).await;
    });
    Ok((StatusCode::ACCEPTED, Json(TaskRef { task_id: task.id })))
}

struct RollbackOutcome {
    detail: TextureRollbackDetail,
    changed_ids: Vec<String>,
    cancelled: bool,
    finalize_error: bool,
}

enum EntryAction {
    Removed,
    Restored,
    Skipped(&'static str),
    Failed(&'static str),
}

fn join_safe_relative(root: &Path, relative: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in relative.split('/') {
        path.push(part);
    }
    path
}

/// 校验模组内 `Textures/` 相对路径并逐段检查符号链接；目标不存在返回 `Ok(None)`。
fn resolve_safe_texture_target(
    mod_root: &Path,
    relative: &str,
) -> Result<Option<PathBuf>, &'static str> {
    if !is_safe_texture_relative_path(relative, true) {
        return Err("not_allowed");
    }
    let parts: Vec<&str> = relative.split('/').collect();
    let mut current = mod_root.to_path_buf();
    for (index, part) in parts.iter().enumerate() {
        current.push(part);
        let is_last = index + 1 == parts.len();
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err("not_allowed");
                }
                if is_last {
                    if !meta.file_type().is_file() {
                        return Err("not_allowed");
                    }
                    return Ok(Some(current));
                }
                if !meta.file_type().is_dir() {
                    return Err("not_allowed");
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(_) => return Err("io_error"),
        }
    }
    Ok(None)
}

fn process_rollback_entry(
    state: &AppState,
    entry: &TextureManifestEntry,
    manifest_dir: &Path,
    task_id: &str,
) -> EntryAction {
    let Some(item) = state.find_mod(&entry.mod_id) else {
        return EntryAction::Skipped("mod_missing");
    };
    if item.mod_type == ModType::Ludeon || is_official_expansion(&item) || is_official_mod(&item) {
        return EntryAction::Skipped("not_allowed");
    }
    if !is_safe_texture_relative_path(&entry.target_file, true) {
        return EntryAction::Skipped("not_allowed");
    }
    let target_state = match resolve_safe_texture_target(&item.path, &entry.target_file) {
        Ok(value) => value,
        Err("not_allowed") => return EntryAction::Skipped("not_allowed"),
        Err(_) => return EntryAction::Failed("io_error"),
    };
    let target_path = join_safe_relative(&item.path, &entry.target_file);
    match entry.mode {
        TextureManifestMode::Created => match target_state {
            None => EntryAction::Skipped("missing"),
            Some(path) => match sha256_file(&path) {
                Ok(hash) if hash == entry.sha256 => match fs::remove_file(&path) {
                    Ok(()) => EntryAction::Removed,
                    Err(_) => EntryAction::Failed("io_error"),
                },
                Ok(_) => EntryAction::Skipped("modified"),
                Err(_) => EntryAction::Failed("io_error"),
            },
        },
        TextureManifestMode::Overwritten => {
            let (Some(previous), Some(backup_name)) = (&entry.previous_sha256, &entry.backup_file)
            else {
                return EntryAction::Failed("backup_missing");
            };
            if !is_safe_backup_file(backup_name) {
                return EntryAction::Failed("backup_missing");
            }
            let backup = manifest_dir.join(backup_name);
            let backup_ok = match fs::symlink_metadata(&backup) {
                Ok(meta) if meta.file_type().is_file() && !meta.file_type().is_symlink() => {
                    sha256_file(&backup).ok().as_deref() == Some(previous.as_str())
                }
                _ => false,
            };
            if !backup_ok {
                return EntryAction::Failed("backup_missing");
            }
            if let Some(path) = &target_state {
                let hash = match sha256_file(path) {
                    Ok(hash) => hash,
                    Err(_) => return EntryAction::Failed("io_error"),
                };
                if hash == *previous {
                    return EntryAction::Skipped("already_restored");
                }
                if hash != entry.sha256 {
                    return EntryAction::Skipped("modified");
                }
            }
            match restore_file_atomic(&backup, &target_path, task_id) {
                Ok(()) => EntryAction::Restored,
                Err(_) => EntryAction::Failed("io_error"),
            }
        }
    }
}

fn cleanup_manifest_backups(manifest_dir: &Path) {
    let Ok(entries) = fs::read_dir(manifest_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() || file_type.is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if is_safe_backup_file(&name) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn execute_rollback(
    state: &AppState,
    task_id: &str,
    manifest: &TextureManifest,
    manifest_dir: &Path,
) -> RollbackOutcome {
    let total = manifest.entries.len();
    let mut detail = TextureRollbackDetail::default();
    let mut changed_ids: Vec<String> = Vec::new();
    for (index, entry) in manifest.entries.iter().enumerate() {
        if !state.task_is_active(task_id) {
            return RollbackOutcome {
                detail,
                changed_ids,
                cancelled: true,
                finalize_error: false,
            };
        }
        let progress = (index * 80)
            .checked_div(total)
            .map_or(90, |offset| 10 + offset as u8);
        if state
            .update_task(
                task_id,
                TaskStatus::Running,
                Some(progress),
                format!(
                    "正在回滚纹理 {}/{}：{}",
                    index + 1,
                    total,
                    entry.target_file
                ),
            )
            .is_none()
        {
            return RollbackOutcome {
                detail,
                changed_ids,
                cancelled: true,
                finalize_error: false,
            };
        }
        match process_rollback_entry(state, entry, manifest_dir, task_id) {
            EntryAction::Removed => {
                detail.removed += 1;
                if !changed_ids.contains(&entry.mod_id) {
                    changed_ids.push(entry.mod_id.clone());
                }
            }
            EntryAction::Restored => {
                detail.restored += 1;
                if !changed_ids.contains(&entry.mod_id) {
                    changed_ids.push(entry.mod_id.clone());
                }
            }
            EntryAction::Skipped(reason) => detail.skipped.push(TextureEntry {
                id: entry.mod_id.clone(),
                file: entry.target_file.clone(),
                reason: reason.to_string(),
            }),
            EntryAction::Failed(reason) => detail.failed.push(TextureEntry {
                id: entry.mod_id.clone(),
                file: entry.target_file.clone(),
                reason: reason.to_string(),
            }),
        }
    }
    if !state.task_is_active(task_id) {
        return RollbackOutcome {
            detail,
            changed_ids,
            cancelled: true,
            finalize_error: false,
        };
    }
    let mut finalize_error = false;
    if detail.failed.is_empty() {
        let mut finalized = manifest.clone();
        finalized.rolled_back_at = Some(unix_now_i64());
        if save_manifest_file(&manifest_dir.join("manifest.json"), &finalized).is_err() {
            finalize_error = true;
        } else {
            cleanup_manifest_backups(manifest_dir);
        }
    }
    RollbackOutcome {
        detail,
        changed_ids,
        cancelled: false,
        finalize_error,
    }
}

async fn run_rollback(
    state: AppState,
    task_id: String,
    manifest: TextureManifest,
    manifest_dir: PathBuf,
) {
    if state
        .update_task(&task_id, TaskStatus::Running, Some(5), "正在检查纹理清单")
        .is_none()
    {
        return;
    }
    let worker = state.clone();
    let worker_task = task_id.clone();
    let joined = tokio::task::spawn_blocking(move || {
        execute_rollback(&worker, &worker_task, &manifest, &manifest_dir)
    })
    .await;
    let outcome = match joined {
        Ok(outcome) => outcome,
        Err(_) => RollbackOutcome {
            detail: TextureRollbackDetail::default(),
            changed_ids: Vec::new(),
            cancelled: false,
            finalize_error: true,
        },
    };
    if !outcome.changed_ids.is_empty() {
        state.clear_todds_converted(&outcome.changed_ids);
    }
    if outcome.cancelled || !state.task_is_active(&task_id) {
        return;
    }
    let detail_value = serde_json::to_value(&outcome.detail).unwrap_or(Value::Null);
    if outcome.finalize_error {
        state.update_task_with_detail(
            &task_id,
            TaskStatus::Failed,
            Some(100),
            "更新纹理清单状态失败",
            Some(detail_value),
        );
        return;
    }
    if outcome.detail.failed.is_empty() {
        let message = if outcome.detail.skipped.is_empty() {
            format!(
                "纹理回滚完成：删除 {} 个，恢复 {} 个",
                outcome.detail.removed, outcome.detail.restored
            )
        } else {
            format!(
                "纹理回滚完成：删除 {} 个，恢复 {} 个（跳过 {} 个）",
                outcome.detail.removed,
                outcome.detail.restored,
                outcome.detail.skipped.len()
            )
        };
        state.update_task_with_detail(
            &task_id,
            TaskStatus::Succeeded,
            Some(100),
            message,
            Some(detail_value),
        );
    } else {
        state.update_task_with_detail(
            &task_id,
            TaskStatus::Failed,
            Some(100),
            format!(
                "纹理回滚失败：{} 个文件未能恢复",
                outcome.detail.failed.len()
            ),
            Some(detail_value),
        );
    }
}

/// 把暂存 DDS 原子替换到目标：同目录临时文件 → （覆盖时）移走旧目标 → rename。
/// 返回固定原因码（`encode_failed` / `io_error`），不暴露路径。
fn publish_dds(staged_dds: &Path, target: &Path, task_id: &str) -> Result<(), &'static str> {
    let meta = std::fs::symlink_metadata(staged_dds).map_err(|_| "encode_failed")?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err("encode_failed");
    }
    let Some(parent) = target.parent() else {
        return Err("io_error");
    };
    let Some(name) = target
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
    else {
        return Err("io_error");
    };
    let temp = parent.join(format!(".{name}.riman-tmp-{task_id}"));
    if std::fs::copy(staged_dds, &temp).is_err() {
        let _ = std::fs::remove_file(&temp);
        return Err("io_error");
    }
    if target.exists() && std::fs::remove_file(target).is_err() {
        let _ = std::fs::remove_file(&temp);
        return Err("io_error");
    }
    if std::fs::rename(&temp, target).is_err() {
        let _ = std::fs::remove_file(&temp);
        return Err("io_error");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::rust_progress_percent;

    #[test]
    fn rust_progress_spans_prepare_range_without_reaching_terminal() {
        assert_eq!(rust_progress_percent(0, 4), 10);
        assert_eq!(rust_progress_percent(1, 4), 30);
        assert_eq!(rust_progress_percent(2, 4), 50);
        assert_eq!(rust_progress_percent(3, 4), 70);
        assert_eq!(rust_progress_percent(4, 4), 90);
        assert_eq!(rust_progress_percent(99, 4), 90);
        assert_eq!(rust_progress_percent(0, 0), 100);
    }
}
