//! 目录扫描：一个模组根目录 → 一组 [`ListedMod`]。
//!
//! 只读三类文件（ADR 0002 D8）：`About/About.xml`、`About/PublishedFileId.txt`，
//! 不递归读 `Textures/` 之类的重目录；2000 个模组的预算见 H3。
//! 扫描过程不创建 / 修改 / 删除任何文件（ADR 0002 I4）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rayon::prelude::*;

use crate::error::{CoreError, CoreResult};
use crate::hash::path_hash;
use crate::xml;

use super::about::{self, AboutOptions};
use super::model::{InvalidReason, ListedMod, ModType};

/// 扫描参数。
#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub about: AboutOptions,
    /// Linux 上文件名大小写常被解压工具改掉；开启后按小写回退查找。
    pub case_insensitive_about: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            about: AboutOptions::default(),
            case_insensitive_about: default_case_insensitive_about(),
        }
    }
}

/// Linux 上文件名大小写常被解压工具改掉，默认开启回退；其他平台保持精确匹配。
fn default_case_insensitive_about() -> bool {
    cfg!(target_os = "linux")
}

impl ScanOptions {
    pub fn new(target_version: impl Into<String>) -> Self {
        Self {
            about: AboutOptions::new(target_version),
            ..Self::default()
        }
    }
}

/// 扫描一个模组根目录：每个子目录是一个模组。
///
/// 一次性扫描，不带缓存；重复扫描同一目录请用 [`ModScanner`]（ADR 0002 D8）。
/// 结果按目录名排序（内部并行，但输出顺序稳定），保证同样的目录两次扫描结果一致。
pub fn scan_root(root: &Path, mod_type: ModType, opts: &ScanOptions) -> CoreResult<Vec<ListedMod>> {
    ModScanner::new().scan_root(root, mod_type, opts)
}

/// 带解析缓存的扫描器（ADR 0002 D8）。
///
/// 缓存键是 `(path, mtime)`，再叠一份「解析参数 + 根目录来源」指纹：换目标版本、
/// 换 `prefer_versioned`、把同一目录按另一种来源扫时都不会命中旧结果。
/// 扫描仍然只读，不碰磁盘上的任何文件（ADR 0002 I4）。
#[derive(Debug, Default)]
pub struct ModScanner {
    cache: HashMap<PathBuf, CachedMod>,
}

#[derive(Debug, Clone)]
struct CachedMod {
    mtime_ms: u128,
    fingerprint: u64,
    listed: ListedMod,
}

impl ModScanner {
    pub fn new() -> Self {
        Self::default()
    }

    /// 已缓存的模组数量（诊断用；目录消失时旧条目不会再被命中）。
    pub fn cached_mods(&self) -> usize {
        self.cache.len()
    }

    pub fn scan_root(
        &mut self,
        root: &Path,
        mod_type: ModType,
        opts: &ScanOptions,
    ) -> CoreResult<Vec<ListedMod>> {
        let mut dirs = read_subdirs(root)?;
        dirs.sort();

        let fingerprint = fingerprint_of(mod_type, opts);
        let cache = &self.cache;
        let scanned: Vec<(PathBuf, u128, ListedMod, bool)> = dirs
            .par_iter()
            .map(|dir| {
                let mtime_ms = mtime_ms(dir);
                if let Some(entry) = cache.get(dir)
                    && entry.mtime_ms == mtime_ms
                    && entry.fingerprint == fingerprint
                {
                    return (dir.clone(), mtime_ms, entry.listed.clone(), true);
                }
                (
                    dir.clone(),
                    mtime_ms,
                    scan_mod_dir(dir, mod_type, opts),
                    false,
                )
            })
            .collect();

        let mut mods = Vec::with_capacity(scanned.len());
        for (path, mtime_ms, listed, from_cache) in scanned {
            if !from_cache {
                self.cache.insert(
                    path,
                    CachedMod {
                        mtime_ms,
                        fingerprint,
                        listed: listed.clone(),
                    },
                );
            }
            mods.push(listed);
        }
        Ok(mods)
    }
}

fn read_subdirs(root: &Path) -> CoreResult<Vec<PathBuf>> {
    let entries = std::fs::read_dir(root).map_err(|e| CoreError::io(root, e))?;
    let mut dirs = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| CoreError::io(root, e))?;
        let path = entry.path();
        if entry
            .file_type()
            .map_err(|e| CoreError::io(&path, e))?
            .is_dir()
        {
            dirs.push(path);
        }
    }
    Ok(dirs)
}

fn mtime_ms(path: &Path) -> u128 {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

fn fingerprint_of(mod_type: ModType, opts: &ScanOptions) -> u64 {
    use std::hash::{Hash, Hasher};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    mod_type.as_str().hash(&mut hasher);
    opts.about.target_version.hash(&mut hasher);
    opts.about.prefer_versioned.hash(&mut hasher);
    opts.case_insensitive_about.hash(&mut hasher);
    hasher.finish()
}

/// 本地根目录下进一步区分 Git / SteamCMD / Local。
///
/// 与 Python 版 `_set_mod_type` 同口径：模组根目录有 `.git` 视为 Git，
/// 有 `About/PublishedFileId.txt` 视为 SteamCMD，否则 Local。
/// Workshop / Ludeon 由调用方按根目录给定，不在这里猜。
pub fn detect_mod_type(dir: &Path) -> ModType {
    if dir.join(".git").exists() {
        return ModType::Git;
    }
    if dir.join("About").join("PublishedFileId.txt").is_file() {
        return ModType::SteamCmd;
    }
    ModType::Local
}

fn resolve_mod_type(dir: &Path, given: ModType) -> ModType {
    match given {
        ModType::Local => detect_mod_type(dir),
        other => other,
    }
}

/// 扫描单个模组目录。错误一律落成 `invalid_reason`，不让一个坏模组中断整批。
pub fn scan_mod_dir(dir: &Path, mod_type: ModType, opts: &ScanOptions) -> ListedMod {
    let mod_type = resolve_mod_type(dir, mod_type);
    let about_path = find_about(dir, opts.case_insensitive_about);
    let published_file_id = read_published_file_id(dir, opts.case_insensitive_about);

    let mut listed = ListedMod {
        path: dir.to_path_buf(),
        path_hash: path_hash(dir),
        mod_type,
        published_file_id,
        about: None,
        valid: false,
        invalid_reason: None,
    };

    let Some(about_path) = about_path else {
        listed.invalid_reason = Some(InvalidReason::MissingAbout);
        return listed;
    };

    let bytes = match std::fs::read(&about_path) {
        Ok(bytes) => bytes,
        Err(err) => {
            listed.invalid_reason = Some(InvalidReason::BrokenXml {
                message: format!("读取 {} 失败：{err}", about_path.display()),
            });
            return listed;
        }
    };

    let root = match xml::parse(&bytes, &about_path) {
        Ok(root) => root,
        Err(err) => {
            listed.invalid_reason = Some(InvalidReason::BrokenXml {
                message: err.to_string(),
            });
            return listed;
        }
    };

    let parsed = about::parse(&root, &opts.about);
    listed.valid = parsed.invalid.is_none();
    listed.invalid_reason = parsed.invalid;
    listed.about = Some(parsed.about);
    listed
}

/// 按需找 `<mod>/About/Preview.png`（ADR 0002 D8）。
///
/// 与 Python 版同口径：`About` 目录与 `Preview.png` 都按大小写不敏感匹配，
/// 不递归 `Textures/` 等重目录。文件不存在时返回 `None`，由调用方决定占位。
pub fn find_preview(dir: &Path, case_insensitive: bool) -> Option<PathBuf> {
    let exact = dir.join("About").join("Preview.png");
    if exact.is_file() {
        return Some(exact);
    }
    if !case_insensitive {
        return None;
    }
    let about_dir = find_child_ignore_case(dir, "about")?;
    find_child_ignore_case(&about_dir, "preview.png").filter(|path| path.is_file())
}

/// 找 `<mod>/About/About.xml`。
///
/// 以 `About/About.xml` 为准（ADR 0002 边界）：同目录另有 `About.xml` 时不采用。
pub(crate) fn find_about(dir: &Path, case_insensitive: bool) -> Option<PathBuf> {
    let exact = dir.join("About").join("About.xml");
    if exact.is_file() {
        return Some(exact);
    }
    if !case_insensitive {
        return None;
    }

    let about_dir = find_child_ignore_case(dir, "about")?;
    find_child_ignore_case(&about_dir, "about.xml")
}

fn read_published_file_id(dir: &Path, case_insensitive: bool) -> Option<String> {
    let path = if case_insensitive {
        find_child_ignore_case(dir, "about")
            .and_then(|about| find_child_ignore_case(&about, "publishedfileid.txt"))
    } else {
        Some(dir.join("About").join("PublishedFileId.txt")).filter(|p| p.is_file())
    }?;

    std::fs::read_to_string(path)
        .ok()
        // 文本编辑器与 SteamCMD 都可能留下 BOM。
        .map(|text| text.trim_start_matches('\u{feff}').trim().to_string())
        .filter(|text| !text.is_empty())
}

fn find_child_ignore_case(dir: &Path, name_lower: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    entries.filter_map(Result::ok).find_map(|entry| {
        let name = entry.file_name();
        let name = name.to_str()?;
        name.eq_ignore_ascii_case(name_lower).then(|| entry.path())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_mod(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("系统时间应晚于 UNIX_EPOCH")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "rimsort-preview-{tag}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn find_preview_matches_exact_and_case_insensitive() {
        let root = temp_mod("case");
        let about = root.join("about");
        std::fs::create_dir_all(&about).expect("建 About 目录");
        let file = about.join("preview.PNG");
        std::fs::write(&file, b"png").expect("写预览图");

        // Windows 文件系统本身大小写不敏感，`case_insensitive=false` 也会命中；
        // 这里只验证开启回退时能找到小写目录 / 大写文件名。
        let found = find_preview(&root, true).expect("应找到预览图");
        assert!(found.is_file());
        assert!(
            found
                .file_name()
                .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("preview.png"))
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn find_preview_returns_none_without_file() {
        let root = temp_mod("missing");
        std::fs::create_dir_all(root.join("About")).expect("建 About 目录");
        assert!(find_preview(&root, true).is_none());
        std::fs::remove_dir_all(&root).ok();
    }
}
