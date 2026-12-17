//! TODDS 托管安装 / 更新（ADR 0024）。
//!
//! 与 SteamCMD 同形：从 GitHub 最新 release 选择当前平台资产（只支持官方发布的
//! Windows / Linux x86_64 / macOS 包），下载 ZIP 到临时文件，严格解压到暂存目录，
//! 校验 `todds(.exe)` 后原子替换托管目录 `<数据根>/todds/`；失败 / 取消保留旧安装。
//! 版本号写在托管目录的 `.riman-version` 文件里，供更新检查比较。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::archive::{self, ExtractLimits};
use crate::cancel::CancelToken;
use crate::github::{GitHubClient, GitHubConfig};
use crate::http::{ConditionalHeaders, DownloadOutcome, HttpClient, HttpClientConfig};
use crate::{Error, Result};

/// TODDS 官方仓库（与 Python 版 distribute.py 一致）。
pub const RELEASE_OWNER: &str = "todds-encoder";
/// TODDS 官方仓库名。
pub const RELEASE_REPO: &str = "todds";
/// 托管目录中的版本标记文件。
pub const VERSION_FILE: &str = ".riman-version";
/// 更名前（RimSort 时期）的版本标记文件；只读兼容，避免老托管安装被当成未安装（ADR 0033）。
pub const LEGACY_VERSION_FILE: &str = ".rimsort-version";
/// 单次下载上限：64 MiB（官方压缩包约 2–4 MiB）。
pub const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
/// 解压上限：2000 条目 / 256 MiB。
pub const TODDS_ARCHIVE_LIMITS: ExtractLimits = ExtractLimits {
    max_entries: 2_000,
    max_total_bytes: 256 * 1024 * 1024,
};

/// 托管目录里的可执行文件名。
pub fn executable_name() -> &'static str {
    if cfg!(windows) { "todds.exe" } else { "todds" }
}

/// 选中的 TODDS release 资产。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToddsRelease {
    /// release tag（如 `0.4.1`），同时写入版本标记文件。
    pub version: String,
    /// 资产文件名（如 `todds_Windows_0.4.1.zip`）。
    pub asset_name: String,
    /// 资产下载地址（GitHub release asset URL）。
    pub download_url: String,
}

/// 按平台 / 架构选择官方 release 资产文件名。
///
/// 命名来自 Python 版 `distribute.py` / TODDS 官方 release：
/// `todds_Windows_<tag>.zip`、`todds_Linux_x86_64_<tag>.zip`、
/// `todds_Darwin_arm_<tag>.zip`（Apple Silicon）、`todds_Darwin_i386_<tag>.zip`（Intel）。
pub fn select_asset_name(tag: &str, os: &str, arch: &str) -> Option<String> {
    let tag = tag.trim();
    if tag.is_empty() || tag.chars().any(char::is_control) {
        return None;
    }
    match (os, arch) {
        ("windows", _) => Some(format!("todds_Windows_{tag}.zip")),
        ("linux", "x86_64") => Some(format!("todds_Linux_x86_64_{tag}.zip")),
        ("macos", "aarch64") => Some(format!("todds_Darwin_arm_{tag}.zip")),
        ("macos", "x86_64") => Some(format!("todds_Darwin_i386_{tag}.zip")),
        _ => None,
    }
}

/// 查询 GitHub 最新 TODDS release 并挑出当前平台资产。
///
/// 失败返回面向用户的简短原因（不含 token / 本机路径）。
pub async fn latest_release(
    github_base: &str,
    proxy: Option<&str>,
) -> std::result::Result<ToddsRelease, String> {
    let mut config = GitHubConfig::new()
        .with_base_url_str(github_base)
        .map_err(|error| format!("GitHub API 地址无效：{error}"))?;
    config.request_timeout = Duration::from_secs(15);
    config.proxy = proxy
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let client = GitHubClient::new(config).map_err(|error| error.to_string())?;
    let release = client
        .latest_release(RELEASE_OWNER, RELEASE_REPO)
        .await
        .map_err(|error| format!("获取最新版本失败：{error}"))?
        .ok_or_else(|| "未找到 TODDS 发布版本".to_string())?;
    let version = release.tag_name.trim().to_string();
    let asset_name = select_asset_name(&version, std::env::consts::OS, std::env::consts::ARCH)
        .ok_or_else(|| {
            format!(
                "当前平台（{}/{}）没有可用的 TODDS 发布包",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        })?;
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == asset_name)
        .ok_or_else(|| format!("TODDS {version} 未提供 {asset_name}"))?;
    if !(asset.browser_download_url.starts_with("https://")
        || asset.browser_download_url.starts_with("http://"))
    {
        return Err("TODDS 下载地址必须以 http:// 或 https:// 开头".to_string());
    }
    Ok(ToddsRelease {
        version,
        asset_name,
        download_url: asset.browser_download_url.clone(),
    })
}

/// 安装 / 更新参数。
#[derive(Debug, Clone)]
pub struct ToddsInstallOptions {
    /// 已解析的官方 release 资产。
    pub release: ToddsRelease,
    /// 托管安装目录（`<数据根>/todds`）。
    pub destination: PathBuf,
    /// 已存在安装时是否允许整目录替换（更新 / 重装）。
    pub reinstall: bool,
    /// 显式下载代理（`http://` / `https://`）；`None` 跟随系统 / 环境变量。
    pub proxy: Option<String>,
    /// 取消令牌（由任务取消 watcher 触发）。
    pub cancel: CancelToken,
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_suffix() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{}-{nanos}-{seq}", std::process::id())
}

fn install_error(message: impl Into<String>) -> Error {
    Error::ToddsInstall {
        message: message.into(),
    }
}

/// 安装 / 更新 TODDS 到托管目录，返回可执行文件路径。
///
/// 已有安装且 `reinstall = false` 时报错；新包解压、校验并写入版本标记后才替换，
/// 失败时旧安装保持原样。
pub async fn install_todds(
    options: ToddsInstallOptions,
    on_progress: Option<&mut crate::steam::install::DownloadProgress<'_>>,
) -> Result<PathBuf> {
    if !(options.release.download_url.starts_with("https://")
        || options.release.download_url.starts_with("http://"))
    {
        return Err(install_error("下载地址必须以 http:// 或 https:// 开头"));
    }
    if options.release.version.is_empty()
        || options.release.version.len() > 64
        || options.release.version.chars().any(char::is_control)
    {
        return Err(install_error("TODDS 版本号无效"));
    }
    let destination = options.destination.clone();
    if destination.join(executable_name()).is_file() && !options.reinstall {
        return Err(install_error("TODDS 已安装；如需更新或重装请选择更新"));
    }

    let suffix = unique_suffix();
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    let archive_path = parent.join(format!(".todds-{suffix}.download"));
    let staging = parent.join(format!(".todds-{suffix}.staging"));

    let config = HttpClientConfig {
        request_timeout: Duration::from_secs(120),
        task_deadline: Duration::from_secs(300),
        proxy: options.proxy.clone(),
        ..HttpClientConfig::default()
    };
    let client = HttpClient::new(config, options.cancel.clone(), None)?;
    let outcome = match on_progress {
        Some(progress) => {
            client
                .download_to_file_with_progress(
                    &options.release.download_url,
                    &ConditionalHeaders::default(),
                    MAX_ARCHIVE_BYTES,
                    &archive_path,
                    progress,
                )
                .await
        }
        None => {
            client
                .download_to_file(
                    &options.release.download_url,
                    &ConditionalHeaders::default(),
                    MAX_ARCHIVE_BYTES,
                    &archive_path,
                )
                .await
        }
    };
    match outcome {
        Ok(DownloadOutcome::Downloaded(_)) => {}
        Ok(DownloadOutcome::NotModified) => {
            let _ = fs::remove_file(&archive_path);
            return Err(install_error("下载地址返回 304，无法取得压缩包"));
        }
        Err(error) => {
            let _ = fs::remove_file(&archive_path);
            return Err(error);
        }
    }

    let version = options.release.version.clone();
    let blocking_archive = archive_path.clone();
    let result = tokio::task::spawn_blocking(move || {
        extract_and_install(&blocking_archive, &staging, &destination, &version)
    })
    .await;
    let _ = fs::remove_file(&archive_path);

    match result {
        Ok(Ok(path)) => Ok(path),
        Ok(Err(error)) => Err(error),
        Err(error) => Err(install_error(format!("解压任务失败：{error}"))),
    }
}

fn extract_and_install(
    archive_path: &Path,
    staging: &Path,
    destination: &Path,
    version: &str,
) -> Result<PathBuf> {
    if let Some(parent) = staging.parent() {
        fs::create_dir_all(parent).map_err(|error| Error::io(parent, error))?;
    }
    fs::create_dir_all(staging).map_err(|error| Error::io(staging, error))?;
    let mut guard = DirGuard::new(staging);

    archive::extract_zip_strict(archive_path, staging, &TODDS_ARCHIVE_LIMITS)?;
    let staged_executable = staging.join(executable_name());
    if !staged_executable.is_file() {
        return Err(install_error(format!("压缩包中缺少 {}", executable_name())));
    }
    mark_executable(&staged_executable)?;
    let version_path = staging.join(VERSION_FILE);
    fs::write(&version_path, format!("{version}\n"))
        .map_err(|error| Error::io(&version_path, error))?;

    if destination.exists() {
        fs::remove_dir_all(destination).map_err(|error| Error::io(destination, error))?;
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|error| Error::io(parent, error))?;
    }
    fs::rename(staging, destination).map_err(|error| Error::io(destination, error))?;
    guard.disarm();
    Ok(destination.join(executable_name()))
}

#[cfg(unix)]
fn mark_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(path)
        .map_err(|error| Error::io(path, error))?
        .permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions).map_err(|error| Error::io(path, error))
}

#[cfg(not(unix))]
fn mark_executable(_path: &Path) -> Result<()> {
    Ok(())
}

struct DirGuard {
    path: PathBuf,
    armed: bool,
}

impl DirGuard {
    fn new(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for DirGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

/// 读取托管目录中的版本标记；优先新标记，缺失时回退旧标记（ADR 0033）。
pub fn installed_version(destination: &Path) -> Option<String> {
    for name in [VERSION_FILE, LEGACY_VERSION_FILE] {
        let Ok(raw) = fs::read_to_string(destination.join(name)) else {
            continue;
        };
        let value = raw.trim();
        if !value.is_empty() && value.len() <= 64 && !value.chars().any(char::is_control) {
            return Some(value.to_string());
        }
    }
    None
}

/// 把集成层错误归入安装任务消息（`ToddsInstall` 已带前缀，其余补前缀）。
pub fn install_error_message(error: &Error) -> String {
    match error {
        Error::ToddsInstall { .. } => error.to_string(),
        other => format!("TODDS 安装失败：{other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "riman-todds-install-{tag}-{}-{}",
            std::process::id(),
            unique_suffix()
        ));
        fs::create_dir_all(&dir).expect("建临时目录");
        dir
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = fs::File::create(path).expect("建 zip");
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in entries {
            writer.start_file(*name, options).expect("写条目");
            writer.write_all(bytes).expect("写内容");
        }
        writer.finish().expect("完成 zip");
    }

    fn release_for(version: &str) -> ToddsRelease {
        ToddsRelease {
            version: version.to_string(),
            asset_name: format!("todds_test_{version}.zip"),
            download_url: "http://127.0.0.1:1/unused.zip".to_string(),
        }
    }

    #[test]
    fn select_asset_name_matches_official_release_names() {
        assert_eq!(
            select_asset_name("0.4.1", "windows", "x86_64").as_deref(),
            Some("todds_Windows_0.4.1.zip")
        );
        assert_eq!(
            select_asset_name("0.4.1", "linux", "x86_64").as_deref(),
            Some("todds_Linux_x86_64_0.4.1.zip")
        );
        assert_eq!(
            select_asset_name("0.4.1", "macos", "aarch64").as_deref(),
            Some("todds_Darwin_arm_0.4.1.zip")
        );
        assert_eq!(
            select_asset_name("0.4.1", "macos", "x86_64").as_deref(),
            Some("todds_Darwin_i386_0.4.1.zip")
        );
        assert_eq!(select_asset_name("0.4.1", "linux", "aarch64"), None);
        assert_eq!(select_asset_name("0.4.1", "android", "x86_64"), None);
        assert_eq!(select_asset_name("", "windows", "x86_64"), None);
        assert_eq!(select_asset_name("0.4\n1", "windows", "x86_64"), None);
    }

    #[test]
    fn installed_version_reads_legacy_marker_when_new_marker_absent() {
        let root = temp_root("legacy-version");
        fs::write(root.join(LEGACY_VERSION_FILE), "0.3.2\n").expect("写旧版本标记");
        assert_eq!(installed_version(&root).as_deref(), Some("0.3.2"));
        fs::write(root.join(VERSION_FILE), "0.4.1\n").expect("写新版本标记");
        assert_eq!(
            installed_version(&root).as_deref(),
            Some("0.4.1"),
            "新标记优先于旧标记"
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn extract_rejects_traversal_missing_executable_and_preserves_old_install() {
        let root = temp_root("extract");
        let destination = root.join("todds");
        fs::create_dir_all(&destination).expect("建旧托管目录");
        fs::write(destination.join(executable_name()), b"old").expect("写旧可执行文件");
        fs::write(destination.join(VERSION_FILE), "0.1.0\n").expect("写旧版本");

        let missing = root.join("missing.zip");
        write_zip(&missing, &[("README.md", b"readme")]);
        let error = extract_and_install(
            &missing,
            &root.join(".missing.staging"),
            &destination,
            "0.2.0",
        )
        .expect_err("缺可执行文件应拒绝");
        assert!(error.to_string().contains("缺少"), "{error}");
        assert_eq!(
            fs::read(destination.join(executable_name())).expect("旧安装保留"),
            b"old"
        );

        let traversal = root.join("traversal.zip");
        write_zip(&traversal, &[("../escape.txt", b"bad")]);
        let error = extract_and_install(
            &traversal,
            &root.join(".traversal.staging"),
            &destination,
            "0.2.0",
        )
        .expect_err("越界路径应拒绝");
        assert!(error.to_string().contains("压缩包"), "{error}");
        assert_eq!(
            fs::read(destination.join(executable_name())).expect("旧安装保留"),
            b"old"
        );

        let good = root.join("good.zip");
        write_zip(
            &good,
            &[(executable_name(), b"new"), ("license.txt", b"mit")],
        );
        let exe = extract_and_install(&good, &root.join(".good.staging"), &destination, "0.4.1")
            .expect("正常安装");
        assert_eq!(fs::read(&exe).expect("新可执行文件"), b"new");
        assert_eq!(installed_version(&destination).as_deref(), Some("0.4.1"));
        assert!(!root.join(".good.staging").exists());
        assert!(!destination.join("README.md").exists());
        fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn install_rejects_existing_without_reinstall_and_invalid_url() {
        let root = temp_root("reject");
        let destination = root.join("todds");
        fs::create_dir_all(&destination).expect("建托管目录");
        fs::write(destination.join(executable_name()), b"old").expect("写旧可执行文件");
        let file = root.join("todds.zip");
        write_zip(&file, &[(executable_name(), b"new")]);

        let options = ToddsInstallOptions {
            release: release_for("0.4.1"),
            destination: destination.clone(),
            reinstall: false,
            proxy: None,
            cancel: CancelToken::new(),
        };
        let error = install_todds(options, None)
            .await
            .expect_err("已安装应拒绝");
        assert!(error.to_string().contains("已安装"), "{error}");

        let options = ToddsInstallOptions {
            release: ToddsRelease {
                version: "0.4.1".to_string(),
                asset_name: "x.zip".to_string(),
                download_url: "file:///tmp/todds.zip".to_string(),
            },
            destination,
            reinstall: true,
            proxy: None,
            cancel: CancelToken::new(),
        };
        let error = install_todds(options, None)
            .await
            .expect_err("非 http 地址应拒绝");
        assert!(error.to_string().contains("http"), "{error}");
        fs::remove_dir_all(&root).ok();
    }
}
