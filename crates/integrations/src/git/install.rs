//! 模组安装（ADR 0006 D6）。
//!
//! 两条来源共用同一套「先落到临时目录，校验通过后再移入目标」的流程：
//! - Git 仓库：clone 到临时目录（默认浅克隆）；
//! - GitHub Release 压缩包：解压到临时目录，做 zip-slip 防护并尝试拆掉单层包装目录。
//!
//! 失败时临时目录由 `TempDir` 清理，目标目录不会被创建成半成品。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::{BasicCredentials, CloneOptions, GitError, GitErrorKind, GitOptions, clone_repo};
use crate::cancel::CancelToken;

#[derive(Debug, Clone)]
pub struct InstallOptions {
    pub branch: Option<String>,
    /// `None` = 完整克隆；默认 `Some(1)`。
    pub depth: Option<u32>,
    pub credentials: Option<BasicCredentials>,
    pub git: GitOptions,
}

impl Default for InstallOptions {
    fn default() -> Self {
        Self {
            branch: None,
            depth: Some(1),
            credentials: None,
            git: GitOptions::default(),
        }
    }
}

impl InstallOptions {
    pub fn new() -> Self {
        Self::default()
    }

    /// 需要完整历史时显式选择（ADR 0006「浅克隆策略」）。
    pub fn full_history(mut self) -> Self {
        self.depth = None;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledMod {
    pub path: PathBuf,
    /// Git 安装时是 HEAD 的提交 id；ZIP 安装为 `None`。
    pub commit: Option<String>,
}

/// 从 Git 仓库安装模组。
pub fn install_from_git(
    url: &str,
    target: &Path,
    options: &InstallOptions,
) -> Result<InstalledMod, GitError> {
    let parent = target_parent(target);
    fs::create_dir_all(parent).map_err(|e| GitError::io(parent, e))?;

    let staging = tempfile::Builder::new()
        .prefix(".rimsort-install-")
        .tempdir_in(parent)
        .map_err(|e| GitError::io(parent, e))?;
    let checkout = staging.path().join("checkout");

    let clone_options = CloneOptions {
        branch: options.branch.clone(),
        depth: options.depth,
        credentials: options.credentials.clone(),
        git: options.git.clone(),
    };
    let cloned = clone_repo(url, &checkout, &clone_options)?;

    ensure_mod_root(&checkout)?;
    move_into_place(&checkout, target)?;

    Ok(InstalledMod {
        path: target.to_path_buf(),
        commit: cloned.head.map(|head| head.id),
    })
}

/// 从 Release ZIP 安装模组。
pub fn install_from_zip(zip_path: &Path, target: &Path) -> Result<InstalledMod, GitError> {
    let parent = target_parent(target);
    fs::create_dir_all(parent).map_err(|e| GitError::io(parent, e))?;

    let staging = tempfile::Builder::new()
        .prefix(".rimsort-install-")
        .tempdir_in(parent)
        .map_err(|e| GitError::io(parent, e))?;
    let extracted = staging.path().join("extract");
    fs::create_dir_all(&extracted).map_err(|e| GitError::io(&extracted, e))?;

    extract_zip(zip_path, &extracted)?;
    unwrap_single_directory(&extracted)?;
    ensure_mod_root(&extracted)?;
    move_into_place(&extracted, target)?;

    Ok(InstalledMod {
        path: target.to_path_buf(),
        commit: None,
    })
}

/// 解压 ZIP，跳过越界路径与符号链接（共享实现见 [`crate::archive`]）。
fn extract_zip(zip_path: &Path, destination: &Path) -> Result<(), GitError> {
    crate::archive::extract_zip_lenient(zip_path, destination).map_err(|error| match error {
        crate::Error::Io { path, source } => GitError::io(path, source),
        other => GitError::with_detail(GitErrorKind::InvalidArchive, other.to_string()),
    })
}

/// 很多 Release ZIP 会多包一层 `ModName-1.2.3/About/...`；能确定是单层包装时拆掉。
fn unwrap_single_directory(root: &Path) -> Result<(), GitError> {
    if has_about_xml(root) {
        return Ok(());
    }

    let mut directories = Vec::new();
    for entry in fs::read_dir(root).map_err(|e| GitError::io(root, e))? {
        let entry = entry.map_err(|e| GitError::io(root, e))?;
        let file_type = entry.file_type().map_err(|e| GitError::io(root, e))?;
        if file_type.is_dir() && entry.file_name() != "__MACOSX" {
            directories.push(entry.path());
        }
    }

    if directories.len() != 1 || !has_about_xml(&directories[0]) {
        return Ok(());
    }

    let wrapper = &directories[0];
    for entry in fs::read_dir(wrapper).map_err(|e| GitError::io(wrapper, e))? {
        let entry = entry.map_err(|e| GitError::io(wrapper, e))?;
        let from = entry.path();
        let to = root.join(entry.file_name());
        fs::rename(&from, &to).map_err(|e| GitError::io(&from, e))?;
    }
    fs::remove_dir(wrapper).map_err(|e| GitError::io(wrapper, e))?;
    Ok(())
}

fn ensure_mod_root(directory: &Path) -> Result<(), GitError> {
    if has_about_xml(directory) {
        Ok(())
    } else {
        Err(GitError::with_detail(
            GitErrorKind::MissingAboutXml,
            directory.display().to_string(),
        ))
    }
}

/// `About/About.xml`，目录名与文件名都按大小写不敏感匹配（Windows / Linux 都需要）。
fn has_about_xml(directory: &Path) -> bool {
    let direct = directory.join("About");
    let about_dir = if direct.is_dir() {
        Some(direct)
    } else {
        fs::read_dir(directory).ok().and_then(|entries| {
            entries
                .filter_map(Result::ok)
                .find(|entry| {
                    entry.file_type().map(|t| t.is_dir()).unwrap_or(false)
                        && entry
                            .file_name()
                            .to_string_lossy()
                            .eq_ignore_ascii_case("about")
                })
                .map(|entry| entry.path())
        })
    };

    let Some(about_dir) = about_dir else {
        return false;
    };

    fs::read_dir(about_dir)
        .map(|entries| {
            entries.filter_map(Result::ok).any(|entry| {
                entry.file_type().map(|t| t.is_file()).unwrap_or(false)
                    && entry
                        .file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case("about.xml")
            })
        })
        .unwrap_or(false)
}

/// 目标目录只允许「不存在」或「空目录」；非空时拒绝，绝不覆盖用户文件。
fn move_into_place(source: &Path, target: &Path) -> Result<(), GitError> {
    if target.exists() {
        if !target.is_dir() {
            return Err(GitError::with_detail(
                GitErrorKind::PathNotDirectory,
                target.display().to_string(),
            ));
        }
        let mut entries = fs::read_dir(target).map_err(|e| GitError::io(target, e))?;
        if entries.next().is_some() {
            return Err(GitError::with_detail(
                GitErrorKind::PathNotEmpty,
                target.display().to_string(),
            ));
        }
        fs::remove_dir(target).map_err(|e| GitError::io(target, e))?;
    }

    fs::rename(source, target).map_err(|e| GitError::io(target, e))
}

fn target_parent(target: &Path) -> &Path {
    target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// ZIP 安装遇到同名目标目录时的冲突策略（ADR 0022 D5 / D6）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZipConflictPolicy {
    Abort,
    Skip,
    Overwrite,
}

impl ZipConflictPolicy {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "abort" => Some(Self::Abort),
            "skip" => Some(Self::Skip),
            "overwrite" => Some(Self::Overwrite),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipInstallOutcome {
    pub installed: Vec<String>,
    pub skipped_files: usize,
    pub overwritten_files: usize,
    pub backup_name: Option<String>,
}

/// ZIP 安装错误：冲突需要结构化冲突目录名，其它沿用 [`GitError`]。
#[derive(Debug)]
pub enum ZipInstallError {
    Conflict { conflicts: Vec<String> },
    Cancelled,
    Git(GitError),
}

impl From<GitError> for ZipInstallError {
    fn from(error: GitError) -> Self {
        Self::Git(error)
    }
}

impl std::fmt::Display for ZipInstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict { conflicts } => {
                write!(f, "目标目录冲突：{}", conflicts.join("、"))
            }
            Self::Cancelled => f.write_str("操作已取消"),
            Self::Git(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ZipInstallError {}

/// 安装 ZIP 模组包（ADR 0022 D6）。
///
/// 支持三种布局：根目录裸模组（用 `bare_name`）、单层包装目录、多模组顶层目录；
/// 先解压到 `local_folder` 下的临时目录，再按 `policy` 合并 / 备份 / 回滚。
pub fn install_zip_package(
    zip_path: &Path,
    local_folder: &Path,
    bare_name: Option<&str>,
    policy: ZipConflictPolicy,
    backup_base: &Path,
    cancel: Option<&CancelToken>,
) -> Result<ZipInstallOutcome, ZipInstallError> {
    if !local_folder.is_dir() {
        return Err(GitError::new(GitErrorKind::PathNotDirectory).into());
    }
    let staging = tempfile::Builder::new()
        .prefix(".rimsort-zip-")
        .tempdir_in(local_folder)
        .map_err(|error| GitError::io(local_folder, error))?;
    let extracted = staging.path().join("extract");
    fs::create_dir_all(&extracted).map_err(|error| GitError::io(&extracted, error))?;
    extract_zip(zip_path, &extracted)?;
    let roots = detect_zip_mod_roots(&extracted, bare_name)?;

    let mut seen = HashSet::new();
    for (_, name) in &roots {
        if !is_safe_dir_name(name) || !seen.insert(name.clone()) {
            return Err(GitError::with_detail(
                GitErrorKind::InvalidArchive,
                "压缩包包含非法或重复的模组目录名",
            )
            .into());
        }
    }

    let conflicts: Vec<String> = roots
        .iter()
        .filter(|(_, name)| existing_non_empty(&local_folder.join(name)))
        .map(|(_, name)| name.clone())
        .collect();
    if policy == ZipConflictPolicy::Abort && !conflicts.is_empty() {
        return Err(ZipInstallError::Conflict { conflicts });
    }

    let mut backup_dir: Option<PathBuf> = None;
    let mut backup_name: Option<String> = None;
    if policy == ZipConflictPolicy::Overwrite && !conflicts.is_empty() {
        fs::create_dir_all(backup_base).map_err(|error| GitError::io(backup_base, error))?;
        let name = unique_backup_name(backup_base);
        let dir = backup_base.join(&name);
        fs::create_dir_all(&dir).map_err(|error| GitError::io(&dir, error))?;
        for conflict in &conflicts {
            let source = local_folder.join(conflict);
            let dest = dir.join(conflict);
            if let Err(error) = copy_tree(&source, &dest) {
                let _ = fs::remove_dir_all(&dir);
                return Err(error.into());
            }
        }
        backup_dir = Some(dir);
        backup_name = Some(name);
    }

    let mut outcome = ZipInstallOutcome {
        installed: Vec::new(),
        skipped_files: 0,
        overwritten_files: 0,
        backup_name: backup_name.clone(),
    };
    let mut created_targets: Vec<PathBuf> = Vec::new();
    let mut created_files: Vec<PathBuf> = Vec::new();
    let mut modified_targets: Vec<String> = Vec::new();

    let apply_result = (|| -> Result<(), ZipInstallError> {
        for (source, name) in &roots {
            if cancel.is_some_and(CancelToken::is_cancelled) {
                return Err(ZipInstallError::Cancelled);
            }
            let target = local_folder.join(name);
            if existing_non_empty(&target) {
                match policy {
                    ZipConflictPolicy::Abort => {
                        return Err(ZipInstallError::Conflict {
                            conflicts: vec![name.clone()],
                        });
                    }
                    ZipConflictPolicy::Skip => {
                        merge_skip(
                            source,
                            &target,
                            &mut outcome.skipped_files,
                            &mut created_files,
                            cancel,
                        )?;
                    }
                    ZipConflictPolicy::Overwrite => {
                        if backup_dir.is_none() {
                            return Err(GitError::io(
                                &target,
                                std::io::Error::other("覆盖模式缺少备份目录"),
                            )
                            .into());
                        }
                        modified_targets.push(name.clone());
                        merge_overwrite(
                            source,
                            &target,
                            &mut outcome.overwritten_files,
                            &mut created_files,
                            cancel,
                        )?;
                    }
                }
            } else {
                install_new_target(source, &target)?;
                created_targets.push(target);
            }
            outcome.installed.push(name.clone());
        }
        Ok(())
    })();

    if let Err(error) = apply_result {
        rollback_zip_changes(
            local_folder,
            &created_targets,
            &created_files,
            &modified_targets,
            backup_dir.as_deref(),
        );
        if let Some(dir) = backup_dir {
            let _ = fs::remove_dir_all(dir);
        }
        return Err(error);
    }

    Ok(outcome)
}

fn detect_zip_mod_roots(
    extracted: &Path,
    bare_name: Option<&str>,
) -> Result<Vec<(PathBuf, String)>, GitError> {
    if has_about_xml(extracted) {
        let Some(name) = bare_name.filter(|name| is_safe_dir_name(name)) else {
            return Err(GitError::with_detail(
                GitErrorKind::InvalidArchive,
                "裸模组压缩包缺少有效的目录名",
            ));
        };
        return Ok(vec![(extracted.to_path_buf(), name.to_string())]);
    }
    let mut directories: Vec<PathBuf> = fs::read_dir(extracted)
        .map_err(|error| GitError::io(extracted, error))?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false)
                && !entry
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("__MACOSX")
        })
        .map(|entry| entry.path())
        .collect();
    directories.sort();
    let mut roots = Vec::new();
    for directory in directories {
        if has_about_xml(&directory) {
            let name = directory
                .file_name()
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_default();
            roots.push((directory, name));
        }
    }
    if roots.is_empty() {
        return Err(GitError::new(GitErrorKind::MissingAboutXml));
    }
    Ok(roots)
}

fn is_safe_dir_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 128
        && name != "."
        && name != ".."
        && !name.contains("..")
        && !name.contains('/')
        && !name.contains('\\')
        && !name.chars().any(char::is_control)
}

fn existing_non_empty(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::read_dir(path)
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(true),
        Ok(_) => true,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

fn unique_backup_name(backup_base: &Path) -> String {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let mut suffix = 0u32;
    loop {
        let name = if suffix == 0 {
            format!("zip-{stamp}")
        } else {
            format!("zip-{stamp}-{suffix}")
        };
        if !backup_base.join(&name).exists() {
            return name;
        }
        suffix += 1;
    }
}

fn copy_tree(source: &Path, target: &Path) -> Result<(), GitError> {
    let metadata = fs::symlink_metadata(source).map_err(|error| GitError::io(source, error))?;
    if metadata.is_dir() {
        fs::create_dir_all(target).map_err(|error| GitError::io(target, error))?;
        for entry in fs::read_dir(source).map_err(|error| GitError::io(source, error))? {
            let entry = entry.map_err(|error| GitError::io(source, error))?;
            copy_tree(&entry.path(), &target.join(entry.file_name()))?;
        }
    } else if metadata.is_file() {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| GitError::io(parent, error))?;
        }
        fs::copy(source, target).map_err(|error| GitError::io(source, error))?;
    }
    Ok(())
}

fn install_new_target(source: &Path, target: &Path) -> Result<(), GitError> {
    let parent = target_parent(target);
    fs::create_dir_all(parent).map_err(|error| GitError::io(parent, error))?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let temp = parent.join(format!(".rimsort-zip-new-{}-{nanos}", std::process::id()));
    if temp.exists() {
        let _ = fs::remove_dir_all(&temp);
    }
    let result = (|| -> Result<(), GitError> {
        copy_tree(source, &temp)?;
        if target.exists() {
            fs::remove_dir(target).map_err(|error| GitError::io(target, error))?;
        }
        fs::rename(&temp, target).map_err(|error| GitError::io(target, error))
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&temp);
    }
    result
}

fn walk_files(
    current: &Path,
    relative: &Path,
    cancel: Option<&CancelToken>,
    visit: &mut impl FnMut(&Path, &Path) -> Result<(), ZipInstallError>,
) -> Result<(), ZipInstallError> {
    if cancel.is_some_and(CancelToken::is_cancelled) {
        return Err(ZipInstallError::Cancelled);
    }
    for entry in fs::read_dir(current).map_err(|error| GitError::io(current, error))? {
        let entry = entry.map_err(|error| GitError::io(current, error))?;
        let kind = entry
            .file_type()
            .map_err(|error| GitError::io(entry.path(), error))?;
        let next_relative = relative.join(entry.file_name());
        if kind.is_dir() {
            walk_files(&entry.path(), &next_relative, cancel, visit)?;
        } else if kind.is_file() {
            visit(&entry.path(), &next_relative)?;
        }
    }
    Ok(())
}

fn merge_skip(
    source: &Path,
    target: &Path,
    skipped_files: &mut usize,
    created_files: &mut Vec<PathBuf>,
    cancel: Option<&CancelToken>,
) -> Result<(), ZipInstallError> {
    walk_files(source, Path::new(""), cancel, &mut |src, rel| {
        let dest = target.join(rel);
        if dest.exists() {
            *skipped_files += 1;
            return Ok(());
        }
        if let Some(parent) = dest.parent() {
            if parent.exists() && !parent.is_dir() {
                *skipped_files += 1;
                return Ok(());
            }
            fs::create_dir_all(parent).map_err(|error| GitError::io(parent, error))?;
        }
        fs::copy(src, &dest).map_err(|error| GitError::io(src, error))?;
        created_files.push(dest);
        Ok(())
    })
}

fn merge_overwrite(
    source: &Path,
    target: &Path,
    overwritten_files: &mut usize,
    created_files: &mut Vec<PathBuf>,
    cancel: Option<&CancelToken>,
) -> Result<(), ZipInstallError> {
    walk_files(source, Path::new(""), cancel, &mut |src, rel| {
        let dest = target.join(rel);
        let existed = dest.exists();
        if existed && !dest.is_file() {
            return Err(GitError::io(
                &dest,
                std::io::Error::new(std::io::ErrorKind::AlreadyExists, "目标同名路径不是文件"),
            )
            .into());
        }
        if let Some(parent) = dest.parent() {
            if parent.exists() && !parent.is_dir() {
                return Err(GitError::io(
                    parent,
                    std::io::Error::new(std::io::ErrorKind::AlreadyExists, "目标父路径不是目录"),
                )
                .into());
            }
            fs::create_dir_all(parent).map_err(|error| GitError::io(parent, error))?;
        }
        fs::copy(src, &dest).map_err(|error| GitError::io(src, error))?;
        if existed {
            *overwritten_files += 1;
        } else {
            created_files.push(dest);
        }
        Ok(())
    })
}

fn rollback_zip_changes(
    local_folder: &Path,
    created_targets: &[PathBuf],
    created_files: &[PathBuf],
    modified_targets: &[String],
    backup_dir: Option<&Path>,
) {
    for path in created_files.iter().rev() {
        let _ = fs::remove_file(path);
    }
    for path in created_targets.iter().rev() {
        let _ = fs::remove_dir_all(path);
        let _ = fs::remove_file(path);
    }
    if let Some(dir) = backup_dir {
        for name in modified_targets.iter().rev() {
            let target = local_folder.join(name);
            let backup = dir.join(name);
            if !backup.exists() {
                continue;
            }
            let _ = fs::remove_dir_all(&target);
            let _ = fs::remove_file(&target);
            let _ = copy_tree(&backup, &target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_about_xml_case_insensitively() {
        let dir = tempfile::tempdir().expect("tempdir");
        let about = dir.path().join("about");
        fs::create_dir(&about).expect("建目录");
        fs::write(about.join("About.XML"), b"<ModMetaData/>").expect("写文件");
        assert!(has_about_xml(dir.path()));
    }

    #[test]
    fn rejects_non_empty_target() {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = dir.path().join("source");
        let target = dir.path().join("target");
        fs::create_dir(&source).expect("source");
        fs::create_dir(&target).expect("target");
        fs::write(target.join("keep.txt"), b"keep").expect("写文件");

        let err = move_into_place(&source, &target).expect_err("不应覆盖");
        assert_eq!(err.kind(), GitErrorKind::PathNotEmpty);
        assert!(target.join("keep.txt").is_file());
    }
}
