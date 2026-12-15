//! 模组安装（ADR 0006 D6）。
//!
//! 两条来源共用同一套「先落到临时目录，校验通过后再移入目标」的流程：
//! - Git 仓库：clone 到临时目录（默认浅克隆）；
//! - GitHub Release 压缩包：解压到临时目录，做 zip-slip 防护并尝试拆掉单层包装目录。
//!
//! 失败时临时目录由 `TempDir` 清理，目标目录不会被创建成半成品。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{BasicCredentials, CloneOptions, GitError, GitErrorKind, GitOptions, clone_repo};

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

/// 解压 ZIP，跳过越界路径与符号链接（zip slip 防护）。
fn extract_zip(zip_path: &Path, destination: &Path) -> Result<(), GitError> {
    let file = fs::File::open(zip_path).map_err(|e| GitError::io(zip_path, e))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| GitError::with_detail(GitErrorKind::InvalidArchive, e.to_string()))?;

    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|e| GitError::with_detail(GitErrorKind::InvalidArchive, e.to_string()))?;

        // `enclosed_name` 会拒绝绝对路径与 `..`；不安全的条目直接跳过（与 Python 版一致）。
        let Some(relative) = entry.enclosed_name() else {
            continue;
        };
        let path = destination.join(relative);

        if entry.is_dir() {
            fs::create_dir_all(&path).map_err(|e| GitError::io(&path, e))?;
            continue;
        }
        if !entry.is_file() {
            // 符号链接 / 设备文件：不解压，避免把目标目录变成越界写入口。
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| GitError::io(parent, e))?;
        }
        let mut output = fs::File::create(&path).map_err(|e| GitError::io(&path, e))?;
        io::copy(&mut entry, &mut output).map_err(|e| GitError::io(&path, e))?;
    }
    Ok(())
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
