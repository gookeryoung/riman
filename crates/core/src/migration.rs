//! 用户数据根目录迁移（ADR 0014）。
//!
//! 旧默认根（Python 版平台目录 / 0.1.x 的 `~/.rimsort-rs`）只读复制到新的 `~/.riman`：
//! 先写同父目录的暂存目录，校验通过后原子 rename；旧根全程不修改，失败只清理暂存。
//! 迁移报告同时作为新根的 `migration.json` 清单。

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::paths::Paths;

/// 迁移清单文件名（位于新根根目录，仅迁移后存在）。
pub const MANIFEST_FILE: &str = "migration.json";
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

/// 迁移模式：完整复制，或只搬配置与用户数据（ADR 0014 D4）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MigrationMode {
    Full,
    Config,
}

impl MigrationMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Config => "config",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "full" => Some(Self::Full),
            "config" => Some(Self::Config),
            _ => None,
        }
    }
}

/// 旧根的待复制规模（完整模式口径），用于向导与 CLI 提示。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LegacyStats {
    pub files: u64,
    pub bytes: u64,
}

/// 当前数据根与旧根的探测结果（只读，不写盘）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MigrationStatus {
    pub target_root: PathBuf,
    pub initialized: bool,
    pub required: bool,
    pub pending_legacy: Option<PathBuf>,
    /// 含 `settings.json` 的旧根候选，按 `settings.json` 修改时间从新到旧。
    pub legacy_roots: Vec<PathBuf>,
    pub legacy_stats: Option<LegacyStats>,
}

/// `settings.json` 中被改写的单条路径。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathRewrite {
    pub field: String,
    pub from: String,
    pub to: String,
}

/// 迁移结果与 `migration.json` 清单（字段口径见 ADR 0014 方案 §迁移流程）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReport {
    pub schema_version: u32,
    pub migrated_at: String,
    pub source_root: String,
    pub target_root: String,
    pub mode: MigrationMode,
    pub files: u64,
    pub bytes: u64,
    pub rewritten: Vec<PathRewrite>,
    pub warnings: Vec<String>,
}

/// 迁移进度（server 经 SSE `migration_progress` 转发）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MigrationProgress {
    pub phase: &'static str,
    pub copied_bytes: u64,
    pub total_bytes: u64,
    pub files_done: u64,
    pub files_total: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum MigrationError {
    #[error("读写失败 {path}：{source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("另一个迁移正在进行（{path}）")]
    Locked { path: PathBuf },
    #[error("目标数据目录已初始化，拒绝覆盖：{path}")]
    AlreadyInitialized { path: PathBuf },
    #[error("目标路径不是空目录，无法迁移：{path}")]
    TargetNotEmpty { path: PathBuf },
    #[error("旧数据目录缺少 settings.json：{path}")]
    SourceMissing { path: PathBuf },
    #[error("旧 settings.json 无法解析：{message}")]
    InvalidSettings { message: String },
    #[error("初始化设置失败：{message}")]
    Settings { message: String },
    #[error("JSON 序列化失败：{message}")]
    Json { message: String },
    #[error("校验失败：{message}")]
    Verify { message: String },
}

impl MigrationError {
    /// 与 server 错误码对齐的分类（S0001 §6）。
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Locked { .. } | Self::AlreadyInitialized { .. } | Self::TargetNotEmpty { .. } => {
                "conflict"
            }
            Self::SourceMissing { .. } => "not_found",
            Self::InvalidSettings { .. } => "parse_error",
            Self::Json { .. } | Self::Settings { .. } | Self::Verify { .. } | Self::Io { .. } => {
                "internal"
            }
        }
    }
}

/// 探测当前根与旧根候选；仅在「新根未初始化且存在旧根」时计算旧根规模（ADR 0014 D3）。
pub fn inspect(paths: &Paths) -> MigrationStatus {
    let initialized = paths.settings_file().is_file();
    let mut candidates: Vec<(PathBuf, SystemTime)> = paths
        .legacy_roots()
        .iter()
        .filter(|root| root.join("settings.json").is_file())
        .map(|root| {
            let modified = fs::metadata(root.join("settings.json"))
                .and_then(|meta| meta.modified())
                .unwrap_or(UNIX_EPOCH);
            (root.clone(), modified)
        })
        .collect();
    candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.1));
    let legacy_roots: Vec<PathBuf> = candidates.into_iter().map(|(root, _)| root).collect();
    let pending_legacy = if initialized {
        None
    } else {
        legacy_roots.first().cloned()
    };
    let required = !initialized && pending_legacy.is_some();
    let legacy_stats = if required {
        pending_legacy.as_deref().and_then(|root| {
            let mut warnings = Vec::new();
            collect_entries(root, MigrationMode::Full, &mut warnings)
                .ok()
                .map(|entries| LegacyStats {
                    files: entries.len() as u64,
                    bytes: entries.iter().map(|entry| entry.size).sum(),
                })
        })
    } else {
        None
    };
    MigrationStatus {
        target_root: paths.root().to_path_buf(),
        initialized,
        required,
        pending_legacy,
        legacy_roots,
        legacy_stats,
    }
}

/// 读取新根的迁移清单（不存在或损坏时返回 `None`）。
pub fn read_manifest(root: &Path) -> Option<MigrationReport> {
    let text = fs::read_to_string(root.join(MANIFEST_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

/// 把旧根（`from`）只读复制到 `paths.root()`。
///
/// `dry_run = true` 只扫描并返回计划（规模、路径改写），不获取迁移锁、不写任何文件。
pub fn migrate(
    paths: &Paths,
    from: &Path,
    mode: MigrationMode,
    dry_run: bool,
    progress: Option<&dyn Fn(MigrationProgress)>,
) -> Result<MigrationReport, MigrationError> {
    let source_root = std::path::absolute(from).map_err(|e| io_err(from, e))?;
    let target_root = std::path::absolute(paths.root()).map_err(|e| io_err(paths.root(), e))?;
    if !source_root.join("settings.json").is_file() {
        return Err(MigrationError::SourceMissing { path: source_root });
    }
    if target_root.join("settings.json").is_file() {
        return Err(MigrationError::AlreadyInitialized { path: target_root });
    }
    if dry_run {
        notify(progress, "scanning", 0, 0, 0, 0);
        let mut warnings = Vec::new();
        let entries = collect_entries(&source_root, mode, &mut warnings)?;
        let total_bytes: u64 = entries.iter().map(|entry| entry.size).sum();
        let settings_source = source_root.join("settings.json");
        let text = fs::read_to_string(&settings_source).map_err(|e| io_err(&settings_source, e))?;
        let mut document: Value =
            serde_json::from_str(&text).map_err(|e| MigrationError::InvalidSettings {
                message: e.to_string(),
            })?;
        let rewritten = rewrite_settings_document(&mut document, &source_root, &target_root)?;
        return Ok(MigrationReport {
            schema_version: MANIFEST_SCHEMA_VERSION,
            migrated_at: rfc3339_now(),
            source_root: source_root.display().to_string(),
            target_root: target_root.display().to_string(),
            mode,
            files: entries.len() as u64,
            bytes: total_bytes,
            rewritten,
            warnings,
        });
    }

    let lock = acquire_lock(&paths.migration_lock_file())?;
    let staging = paths.migration_staging_dir();
    remove_path_if_exists(&staging)?;
    let result = migrate_locked(&source_root, &target_root, &staging, mode, progress);
    drop(lock);
    if result.is_err() {
        let _ = remove_path_if_exists(&staging);
    }
    result
}

fn migrate_locked(
    source_root: &Path,
    target_root: &Path,
    staging: &Path,
    mode: MigrationMode,
    progress: Option<&dyn Fn(MigrationProgress)>,
) -> Result<MigrationReport, MigrationError> {
    if target_root.join("settings.json").is_file() {
        return Err(MigrationError::AlreadyInitialized {
            path: target_root.to_path_buf(),
        });
    }
    ensure_target_empty_or_missing(target_root)?;

    notify(progress, "scanning", 0, 0, 0, 0);
    let mut warnings = Vec::new();
    let entries = collect_entries(source_root, mode, &mut warnings)?;
    let total_bytes: u64 = entries.iter().map(|entry| entry.size).sum();
    let files_total = entries.len() as u64;

    fs::create_dir_all(staging).map_err(|e| io_err(staging, e))?;
    set_owner_only(staging);

    let mut copied_bytes = 0_u64;
    notify(progress, "copying", 0, total_bytes, 0, files_total);
    for (index, entry) in entries.iter().enumerate() {
        let source = source_root.join(&entry.rel);
        let destination = staging.join(&entry.rel);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
        }
        let copied = fs::copy(&source, &destination).map_err(|e| io_err(&source, e))?;
        copied_bytes += copied;
        notify(
            progress,
            "copying",
            copied_bytes,
            total_bytes,
            index as u64 + 1,
            files_total,
        );
    }

    notify(
        progress,
        "rewriting",
        copied_bytes,
        total_bytes,
        files_total,
        files_total,
    );
    let settings_path = staging.join("settings.json");
    let settings_source = source_root.join("settings.json");
    let text = fs::read_to_string(&settings_path).map_err(|e| io_err(&settings_source, e))?;
    let mut document: Value =
        serde_json::from_str(&text).map_err(|e| MigrationError::InvalidSettings {
            message: e.to_string(),
        })?;
    let rewritten = rewrite_settings_document(&mut document, source_root, target_root)?;
    let settings_rewritten = !rewritten.is_empty();
    if settings_rewritten {
        let bytes = to_pretty_json_bytes(&document, b"    ")?;
        fs::write(&settings_path, bytes).map_err(|e| io_err(&settings_path, e))?;
    }

    // 补齐标准目录（logs/ 等旧根可能没有的目录），保证迁移后布局完整。
    for dir in [
        staging.join("dbs"),
        staging.join("instances"),
        staging.join("modlists"),
        staging.join("backups").join("settings"),
        staging.join("cache"),
        staging.join("logs"),
    ] {
        fs::create_dir_all(&dir).map_err(|e| io_err(&dir, e))?;
    }

    notify(
        progress,
        "verifying",
        copied_bytes,
        total_bytes,
        files_total,
        files_total,
    );
    verify_staging(staging, &entries, settings_rewritten)?;

    let report = MigrationReport {
        schema_version: MANIFEST_SCHEMA_VERSION,
        migrated_at: rfc3339_now(),
        source_root: source_root.display().to_string(),
        target_root: target_root.display().to_string(),
        mode,
        files: files_total,
        bytes: total_bytes,
        rewritten,
        warnings,
    };
    let manifest_bytes = to_pretty_json_bytes(&report, b"  ")?;
    let manifest_path = staging.join(MANIFEST_FILE);
    fs::write(&manifest_path, manifest_bytes).map_err(|e| io_err(&manifest_path, e))?;

    notify(
        progress,
        "committing",
        copied_bytes,
        total_bytes,
        files_total,
        files_total,
    );
    if target_root.is_dir() {
        fs::remove_dir(target_root).map_err(|e| io_err(target_root, e))?;
    }
    fs::rename(staging, target_root).map_err(|e| io_err(target_root, e))?;
    Ok(report)
}

/// 全新开始：在空根创建默认设置与标准目录（请求迁移模式下的「跳过旧数据」）。
pub fn initialize_fresh(paths: &Paths) -> Result<(), MigrationError> {
    let target = paths.root().to_path_buf();
    if target.join("settings.json").is_file() {
        return Err(MigrationError::AlreadyInitialized { path: target });
    }
    let _lock = acquire_lock(&paths.migration_lock_file())?;
    if target.join("settings.json").is_file() {
        return Err(MigrationError::AlreadyInitialized { path: target });
    }
    ensure_target_empty_or_missing(&target)?;
    paths
        .ensure_layout()
        .map_err(|error| MigrationError::Settings {
            message: error.to_string(),
        })?;
    crate::settings::SettingsStore::new(paths.clone())
        .load()
        .map_err(|error| MigrationError::Settings {
            message: error.to_string(),
        })?;
    Ok(())
}

fn ensure_target_empty_or_missing(target: &Path) -> Result<(), MigrationError> {
    match fs::symlink_metadata(target) {
        Ok(meta) => {
            if !meta.is_dir() {
                return Err(MigrationError::TargetNotEmpty {
                    path: target.to_path_buf(),
                });
            }
            let empty = fs::read_dir(target)
                .map_err(|e| io_err(target, e))?
                .next()
                .is_none();
            if empty {
                Ok(())
            } else {
                Err(MigrationError::TargetNotEmpty {
                    path: target.to_path_buf(),
                })
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_err(target, error)),
    }
}

struct MigrationLock {
    file: File,
}

impl Drop for MigrationLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

fn acquire_lock(path: &Path) -> Result<MigrationLock, MigrationError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
    }
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|e| io_err(path, e))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => {
            return Err(MigrationError::Locked {
                path: path.to_path_buf(),
            });
        }
        Err(fs::TryLockError::Error(error)) => return Err(io_err(path, error)),
    }
    file.set_len(0).ok();
    let _ = writeln!(file, "pid={}", std::process::id());
    Ok(MigrationLock { file })
}

#[derive(Debug, Clone)]
struct FileEntry {
    rel: PathBuf,
    size: u64,
}

fn collect_entries(
    root: &Path,
    mode: MigrationMode,
    warnings: &mut Vec<String>,
) -> Result<Vec<FileEntry>, MigrationError> {
    let mut out = Vec::new();
    walk_entries(root, Path::new(""), mode, &mut out, warnings)?;
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

fn walk_entries(
    dir: &Path,
    rel_prefix: &Path,
    mode: MigrationMode,
    out: &mut Vec<FileEntry>,
    warnings: &mut Vec<String>,
) -> Result<(), MigrationError> {
    let mut children: Vec<fs::DirEntry> = fs::read_dir(dir)
        .map_err(|e| io_err(dir, e))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| io_err(dir, e))?;
    children.sort_by_key(|entry| entry.file_name());
    for entry in children {
        let name = entry.file_name();
        let rel = rel_prefix.join(&name);
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|e| io_err(&path, e))?;
        if meta.file_type().is_symlink() {
            warnings.push(format!("跳过符号链接：{}", rel.display()));
            continue;
        }
        if meta.is_dir() {
            if include_dir(&rel, mode) {
                walk_entries(&path, &rel, mode, out, warnings)?;
            }
        } else if meta.is_file() && include_file(&rel, mode) {
            out.push(FileEntry {
                rel,
                size: meta.len(),
            });
        }
    }
    Ok(())
}

fn rel_names(rel: &Path) -> Vec<String> {
    rel.components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

fn is_excluded_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case("cache")
        || name.eq_ignore_ascii_case("logs")
        || name.eq_ignore_ascii_case("browser")
}

fn include_dir(rel: &Path, mode: MigrationMode) -> bool {
    let names = rel_names(rel);
    let Some(first) = names.first().map(String::as_str) else {
        return false;
    };
    match mode {
        MigrationMode::Full => !is_excluded_dir(first),
        MigrationMode::Config => match first {
            "dbs" | "modlists" | "themes" => true,
            "backups" => names.len() == 1 || names.get(1).map(String::as_str) == Some("settings"),
            _ => false,
        },
    }
}

fn include_file(rel: &Path, mode: MigrationMode) -> bool {
    let names = rel_names(rel);
    let Some(last) = names.last() else {
        return false;
    };
    if last.to_ascii_lowercase().ends_with(".tmp") {
        return false;
    }
    let Some(first) = names.first().map(String::as_str) else {
        return false;
    };
    match mode {
        MigrationMode::Full => {
            if names.len() == 1 && last == "instances.lock" {
                return false;
            }
            !is_excluded_dir(first)
        }
        MigrationMode::Config => {
            if names.len() == 1 && (first == "settings.json" || first == "ui-prefs.json") {
                return true;
            }
            if matches!(first, "dbs" | "modlists" | "themes") {
                return true;
            }
            first == "backups" && names.len() >= 3 && names[1] == "settings"
        }
    }
}

fn verify_staging(
    staging: &Path,
    entries: &[FileEntry],
    settings_rewritten: bool,
) -> Result<(), MigrationError> {
    let mut actual: BTreeMap<PathBuf, u64> = BTreeMap::new();
    collect_actual(staging, staging, &mut actual)?;
    if actual.len() != entries.len() {
        return Err(MigrationError::Verify {
            message: format!(
                "文件数不一致：源 {} 个，暂存 {} 个",
                entries.len(),
                actual.len()
            ),
        });
    }
    for entry in entries {
        let Some(actual_size) = actual.get(&entry.rel) else {
            return Err(MigrationError::Verify {
                message: format!("暂存缺少文件：{}", entry.rel.display()),
            });
        };
        let is_rewritten_settings = settings_rewritten && entry.rel == Path::new("settings.json");
        if !is_rewritten_settings && *actual_size != entry.size {
            return Err(MigrationError::Verify {
                message: format!(
                    "文件大小不一致：{}（源 {} 字节，暂存 {} 字节）",
                    entry.rel.display(),
                    entry.size,
                    actual_size
                ),
            });
        }
    }
    Ok(())
}

fn collect_actual(
    staging_root: &Path,
    dir: &Path,
    out: &mut BTreeMap<PathBuf, u64>,
) -> Result<(), MigrationError> {
    for entry in fs::read_dir(dir).map_err(|e| io_err(dir, e))? {
        let entry = entry.map_err(|e| io_err(dir, e))?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|e| io_err(&path, e))?;
        if meta.is_dir() {
            collect_actual(staging_root, &path, out)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(staging_root)
                .map_err(|_| MigrationError::Verify {
                    message: format!("暂存路径异常：{}", path.display()),
                })?
                .to_path_buf();
            out.insert(rel, meta.len());
        }
    }
    Ok(())
}

fn rewrite_settings_document(
    document: &mut Value,
    source_root: &Path,
    target_root: &Path,
) -> Result<Vec<PathRewrite>, MigrationError> {
    let Some(map) = document.as_object_mut() else {
        return Err(MigrationError::InvalidSettings {
            message: "settings.json 顶层必须是 JSON 对象".to_string(),
        });
    };
    let mut rewritten = Vec::new();
    rewrite_string_field(
        map,
        "current_instance_path",
        "current_instance_path",
        source_root,
        target_root,
        &mut rewritten,
    );
    if let Some(Value::Object(instances)) = map.get_mut("instances") {
        for (name, instance) in instances.iter_mut() {
            let Value::Object(fields) = instance else {
                continue;
            };
            for key in ["steamcmd_install_path", "instance_folder_override"] {
                rewrite_string_field(
                    fields,
                    key,
                    &format!("instances.{name}.{key}"),
                    source_root,
                    target_root,
                    &mut rewritten,
                );
            }
        }
    }
    let groups: Vec<String> = map
        .keys()
        .filter_map(|key| {
            key.strip_prefix("external_")
                .and_then(|rest| rest.strip_suffix("_file_path"))
                .map(str::to_owned)
        })
        .collect();
    for group in groups {
        let plain_source = format!("external_{group}_source");
        let metadata_source = format!("external_{group}_metadata_source");
        let source_key = if map.contains_key(&plain_source) {
            plain_source
        } else {
            metadata_source
        };
        let configured_file =
            map.get(&source_key).and_then(Value::as_str) == Some("Configured file path");
        if configured_file {
            let key = format!("external_{group}_file_path");
            let field = key.clone();
            rewrite_string_field(map, &key, &field, source_root, target_root, &mut rewritten);
        }
    }
    Ok(rewritten)
}

fn rewrite_string_field(
    map: &mut Map<String, Value>,
    key: &str,
    field: &str,
    source_root: &Path,
    target_root: &Path,
    out: &mut Vec<PathRewrite>,
) {
    let raw = match map.get(key) {
        Some(Value::String(value)) => value.clone(),
        _ => return,
    };
    let Some(next) = rewrite_path_value(&raw, source_root, target_root) else {
        return;
    };
    if next == raw {
        return;
    }
    map.insert(key.to_string(), Value::String(next.clone()));
    out.push(PathRewrite {
        field: field.to_string(),
        from: raw,
        to: next,
    });
}

fn rewrite_path_value(value: &str, source_root: &Path, target_root: &Path) -> Option<String> {
    if value.trim().is_empty() {
        return None;
    }
    let path = Path::new(value);
    if !path.is_absolute() {
        return None;
    }
    let rest = strip_prefix_path(path, source_root)?;
    let joined = if rest.as_os_str().is_empty() {
        target_root.to_path_buf()
    } else {
        target_root.join(rest)
    };
    Some(joined.to_string_lossy().into_owned())
}

/// 词法前缀匹配：Windows 忽略 ASCII 大小写；`..` 段一律视为不匹配（不向根外改写）。
fn strip_prefix_path(path: &Path, prefix: &Path) -> Option<PathBuf> {
    let path_parts: Vec<Component<'_>> = path.components().collect();
    let prefix_parts: Vec<Component<'_>> = prefix.components().collect();
    if prefix_parts.is_empty() || path_parts.len() < prefix_parts.len() {
        return None;
    }
    for (part, expected) in path_parts.iter().zip(prefix_parts.iter()) {
        if !component_eq(part, expected) {
            return None;
        }
    }
    let mut rest = PathBuf::new();
    for part in &path_parts[prefix_parts.len()..] {
        match part {
            Component::Normal(name) => rest.push(name),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(rest)
}

fn component_eq(a: &Component<'_>, b: &Component<'_>) -> bool {
    match (a, b) {
        (Component::Normal(x), Component::Normal(y)) => {
            #[cfg(windows)]
            {
                x.to_string_lossy()
                    .eq_ignore_ascii_case(&y.to_string_lossy())
            }
            #[cfg(not(windows))]
            {
                x == y
            }
        }
        (Component::Prefix(x), Component::Prefix(y)) => {
            #[cfg(windows)]
            {
                x.as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&y.as_os_str().to_string_lossy())
            }
            #[cfg(not(windows))]
            {
                x == y
            }
        }
        _ => a == b,
    }
}

fn notify(
    progress: Option<&dyn Fn(MigrationProgress)>,
    phase: &'static str,
    copied_bytes: u64,
    total_bytes: u64,
    files_done: u64,
    files_total: u64,
) {
    if let Some(callback) = progress {
        callback(MigrationProgress {
            phase,
            copied_bytes,
            total_bytes,
            files_done,
            files_total,
        });
    }
}

fn to_pretty_json_bytes<T: Serialize>(value: &T, indent: &[u8]) -> Result<Vec<u8>, MigrationError> {
    let mut buffer = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(indent);
    let mut serializer = serde_json::Serializer::with_formatter(&mut buffer, formatter);
    value
        .serialize(&mut serializer)
        .map_err(|error| MigrationError::Json {
            message: error.to_string(),
        })?;
    buffer.push(b'\n');
    Ok(buffer)
}

fn remove_path_if_exists(path: &Path) -> Result<(), MigrationError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.is_dir() {
                fs::remove_dir_all(path).map_err(|e| io_err(path, e))
            } else {
                fs::remove_file(path).map_err(|e| io_err(path, e))
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_err(path, error)),
    }
}

fn set_owner_only(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn io_err(path: &Path, source: std::io::Error) -> MigrationError {
    MigrationError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn rfc3339_now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    format_rfc3339(seconds)
}

fn format_rfc3339(unix_seconds: u64) -> String {
    let days = (unix_seconds / 86_400) as i64;
    let remainder = unix_seconds % 86_400;
    let hour = remainder / 3600;
    let minute = (remainder % 3600) / 60;
    let second = remainder % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant 的 civil_from_days：公历日期（无时区依赖）。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_formats_known_timestamps() {
        assert_eq!(format_rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_rfc3339(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(format_rfc3339(1_767_225_600), "2026-01-01T00:00:00Z");
    }

    #[test]
    fn rewrite_accepts_equal_roots_and_rejects_parent_segments() {
        let root = std::path::absolute(".").expect("绝对路径");
        assert_eq!(
            rewrite_path_value(&root.display().to_string(), &root, &root.join("new")),
            Some(root.join("new").display().to_string())
        );
        let escape = root.join("instances").join("..").join("other");
        assert_eq!(
            rewrite_path_value(&escape.display().to_string(), &root, &root.join("new")),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_prefix_match_ignores_ascii_case() {
        let prefix = Path::new(r"C:\Users\Tester\AppData\Local\RimSort");
        let value = r"c:\users\tester\appdata\local\RimSort\instances\Default";
        let rewritten = rewrite_path_value(value, prefix, Path::new(r"D:\new-root"));
        assert_eq!(rewritten.as_deref(), Some(r"D:\new-root\instances\Default"));
    }
}
