//! SteamCMD 托管安装（ADR 0024）。
//!
//! 只负责「下载官方压缩包 → 安全解压到暂存目录 → 校验可执行文件 → 原子换入托管目录」。
//! 目标目录固定由调用方给出（`<数据根>/steamcmd`）；用户自定义路径走 `settings.json` 的
//! `steamcmd_path`，不会被这里改写或删除。
//!
//! 网络下载复用 [`crate::http::HttpClient`]（限速 / 重试 / 大小上限）；解压复用
//! [`crate::archive::extract_zip_strict`]（越界路径 / 符号链接 / 体积上限整包拒绝）。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::archive::{self, ExtractLimits};
use crate::cancel::CancelToken;
use crate::http::{ConditionalHeaders, DownloadOutcome, HttpClient, HttpClientConfig};
use crate::{Error, Result};

/// 下载进度回调：已接收字节（每次尝试从 0 重新计数）与 `Content-Length`（缺失时 `None`）。
pub type DownloadProgress<'a> = dyn FnMut(u64, Option<u64>) + Send + 'a;

/// 安装完成后的首次 `steamcmd +quit` 自更新超时（ADR 0024 P1）。
pub const SELF_UPDATE_TIMEOUT: Duration = Duration::from_secs(180);

/// 官方 Windows 压缩包地址（与 Python 版 setup_steamcmd 一致）。
pub const WINDOWS_URL: &str = "https://steamcdn-a.akamaihd.net/client/installer/steamcmd.zip";
/// 官方 Linux 压缩包地址。
pub const LINUX_URL: &str =
    "https://steamcdn-a.akamaihd.net/client/installer/steamcmd_linux.tar.gz";
/// 官方 macOS 压缩包地址。
pub const MACOS_URL: &str = "https://steamcdn-a.akamaihd.net/client/installer/steamcmd_osx.tar.gz";

/// 单次下载上限：64 MiB（官方压缩包约 4–6 MiB）。
pub const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
/// 解压上限：2000 条目 / 256 MiB。
pub const STEAMCMD_ARCHIVE_LIMITS: ExtractLimits = ExtractLimits {
    max_entries: 2_000,
    max_total_bytes: 256 * 1024 * 1024,
};

/// 按当前平台选官方下载地址。
pub fn default_download_url() -> &'static str {
    if cfg!(windows) {
        WINDOWS_URL
    } else if cfg!(target_os = "macos") {
        MACOS_URL
    } else {
        LINUX_URL
    }
}

/// 托管目录里的可执行文件名。
pub fn executable_name() -> &'static str {
    if cfg!(windows) {
        "steamcmd.exe"
    } else {
        "steamcmd.sh"
    }
}

/// 安装参数。
#[derive(Debug, Clone)]
pub struct SteamCmdInstallOptions {
    /// 压缩包地址（生产用官方地址或镜像，测试指向本地回环 stub）。
    pub url: String,
    /// 托管安装目录（`<数据根>/steamcmd`）。
    pub destination: PathBuf,
    /// 已存在安装时是否允许整目录替换。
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

/// 安装 / 重装 SteamCMD 到托管目录，返回可执行文件路径。
///
/// 已有安装且 `reinstall = false` 时直接报错（`SteamCmdInstall`）；替换只发生在
/// 新文件完整解压并校验通过之后，失败时旧安装保持原样。
pub async fn install_steamcmd(
    options: SteamCmdInstallOptions,
    on_progress: Option<&mut DownloadProgress<'_>>,
) -> Result<PathBuf> {
    if !(options.url.starts_with("https://") || options.url.starts_with("http://")) {
        return Err(Error::SteamCmdInstall {
            message: "下载地址必须以 http:// 或 https:// 开头".to_string(),
        });
    }
    let destination = options.destination.clone();
    let installed = destination.join(executable_name()).is_file();
    if installed && !options.reinstall {
        return Err(Error::SteamCmdInstall {
            message: "SteamCMD 已安装；如需替换请选择重新安装".to_string(),
        });
    }

    let suffix = unique_suffix();
    let archive_path = destination
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".steamcmd-{suffix}.download"));
    let staging = destination
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".steamcmd-{suffix}.staging"));

    let config = HttpClientConfig {
        request_timeout: std::time::Duration::from_secs(120),
        task_deadline: std::time::Duration::from_secs(300),
        proxy: options.proxy.clone(),
        ..HttpClientConfig::default()
    };
    let client = HttpClient::new(config, options.cancel.clone(), None)?;
    let outcome = match on_progress {
        Some(progress) => {
            client
                .download_to_file_with_progress(
                    &options.url,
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
                    &options.url,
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
            return Err(Error::SteamCmdInstall {
                message: "下载地址返回 304，无法取得压缩包".to_string(),
            });
        }
        Err(error) => {
            let _ = fs::remove_file(&archive_path);
            return Err(error);
        }
    }

    let url = options.url.clone();
    let blocking_archive = archive_path.clone();
    let result = tokio::task::spawn_blocking(move || {
        extract_and_install(&blocking_archive, &staging, &destination, &url)
    })
    .await;
    let _ = fs::remove_file(&archive_path);
    match result {
        Ok(inner) => inner,
        Err(error) => Err(Error::SteamCmdInstall {
            message: format!("解压任务异常：{error}"),
        }),
    }
}

/// 同步落盘步骤：严格解压到暂存目录 → 校验可执行文件 → 替换托管目录。
fn extract_and_install(
    archive_path: &Path,
    staging: &Path,
    destination: &Path,
    url: &str,
) -> Result<PathBuf> {
    let mut staging_guard = DirGuard::new(staging);
    fs::create_dir_all(staging).map_err(|error| Error::io(staging, error))?;

    if url.to_ascii_lowercase().ends_with(".zip") {
        archive::extract_zip_strict(archive_path, staging, &STEAMCMD_ARCHIVE_LIMITS)?;
    } else {
        extract_tar_gz(archive_path, staging)?;
    }

    let staged_executable = staging.join(executable_name());
    if !staged_executable.is_file() {
        return Err(Error::SteamCmdInstall {
            message: format!("压缩包中缺少 {}", executable_name()),
        });
    }
    mark_executable(&staged_executable)?;

    if destination.exists() {
        fs::remove_dir_all(destination).map_err(|error| Error::io(destination, error))?;
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|error| Error::io(parent, error))?;
    }
    fs::rename(staging, destination).map_err(|error| Error::io(destination, error))?;
    staging_guard.disarm();
    Ok(destination.join(executable_name()))
}

/// `.tar.gz` 解压：先列条目拒绝越界路径，再调用系统 `tar`（不拼 shell）。
fn extract_tar_gz(archive_path: &Path, staging: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let listing = std::process::Command::new("tar")
            .arg("-tzf")
            .arg(archive_path)
            .output()
            .map_err(|error| Error::SteamCmdInstall {
                message: format!("无法运行 tar：{error}"),
            })?;
        if !listing.status.success() {
            return Err(Error::InvalidArchive {
                message: "tar 无法读取压缩包".to_string(),
            });
        }
        let names = String::from_utf8_lossy(&listing.stdout);
        for name in names.lines() {
            if !safe_tar_entry(name) {
                return Err(Error::InvalidArchive {
                    message: format!("条目路径越界：{name}"),
                });
            }
        }
        let status = std::process::Command::new("tar")
            .arg("-xzf")
            .arg(archive_path)
            .arg("-C")
            .arg(staging)
            .status()
            .map_err(|error| Error::SteamCmdInstall {
                message: format!("无法运行 tar：{error}"),
            })?;
        if !status.success() {
            return Err(Error::InvalidArchive {
                message: "tar 解压失败".to_string(),
            });
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (archive_path, staging);
        Err(Error::SteamCmdInstall {
            message: "当前平台只支持 .zip 形式的 SteamCMD 压缩包".to_string(),
        })
    }
}

/// 拒绝绝对路径、Windows 盘符与任意 `..` 路径段。
#[cfg_attr(not(any(unix, test)), allow(dead_code))]
fn safe_tar_entry(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return false;
    }
    if trimmed.as_bytes().get(1) == Some(&b':') {
        return false;
    }
    !trimmed
        .split(['/', '\\'])
        .any(|component| component == "..")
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

/// 把任意 IO 错误归入安装错误文案（供 server 任务消息使用）。
pub fn install_error_message(error: &Error) -> String {
    match error {
        Error::Io { source, .. } => format!("文件操作失败：{source}"),
        other => other.to_string(),
    }
}

/// 安装后首次自更新使用的参数（ADR 0024 P1）：让 SteamCMD 自检并拉取最新组件后退出。
pub fn self_update_args() -> &'static [&'static str] {
    &["+quit"]
}

/// 在托管安装目录执行一次 `steamcmd +quit`（ADR 0024 P1）。
pub async fn run_self_update(executable: &Path, cancel: &CancelToken) -> Result<()> {
    run_process(executable, self_update_args(), cancel, SELF_UPDATE_TIMEOUT).await
}

/// 启动子进程并等待退出；取消时终止子进程，超时返回失败。错误文案不含可执行文件路径（H12）。
async fn run_process(
    program: &Path,
    args: &[&str],
    cancel: &CancelToken,
    timeout: Duration,
) -> Result<()> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Some(dir) = program.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        command.current_dir(dir);
    }
    let mut child = command.spawn().map_err(|error| Error::SteamCmdInstall {
        message: format!("无法启动 SteamCMD 自更新进程（{}）", error.kind()),
    })?;
    let waited = tokio::select! {
        () = cancel.cancelled() => {
            let _ = child.kill().await;
            return Err(Error::Cancelled);
        }
        result = tokio::time::timeout(timeout, child.wait()) => result,
    };
    match waited {
        Err(_) => {
            let _ = child.kill().await;
            Err(Error::SteamCmdInstall {
                message: "SteamCMD 自更新超时".to_string(),
            })
        }
        Ok(Err(error)) => Err(Error::SteamCmdInstall {
            message: format!("等待 SteamCMD 自更新进程失败（{}）", error.kind()),
        }),
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(status)) => Err(Error::SteamCmdInstall {
            message: format!(
                "SteamCMD 自更新返回非零退出码（{}）",
                status
                    .code()
                    .map_or_else(|| "信号终止".to_string(), |code| code.to_string())
            ),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-steamcmd-{tag}-{}-{}",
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

    #[test]
    fn extracts_zip_and_installs_into_destination() {
        let root = temp_root("zip");
        let archive_path = root.join("steamcmd.zip");
        write_zip(
            &archive_path,
            &[
                (executable_name(), b"@echo off\r\n"),
                ("steamclient.dll", b"dll"),
            ],
        );
        let staging = root.join(".staging");
        let destination = root.join("steamcmd");
        let installed = extract_and_install(
            &archive_path,
            &staging,
            &destination,
            "http://127.0.0.1/steamcmd.zip",
        )
        .expect("应安装成功");
        assert_eq!(installed, destination.join(executable_name()));
        assert!(installed.is_file());
        assert!(destination.join("steamclient.dll").is_file());
        assert!(!staging.exists(), "暂存目录应被移走");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn rejects_zip_without_executable_and_keeps_old_install() {
        let root = temp_root("missing-exe");
        let destination = root.join("steamcmd");
        fs::create_dir_all(&destination).expect("建旧目录");
        fs::write(destination.join(executable_name()), b"old").expect("写旧文件");
        let archive_path = root.join("steamcmd.zip");
        write_zip(&archive_path, &[("readme.txt", b"hi")]);
        let staging = root.join(".staging");
        let error = extract_and_install(
            &archive_path,
            &staging,
            &destination,
            "http://127.0.0.1/steamcmd.zip",
        )
        .expect_err("缺少可执行文件应失败");
        assert!(error.to_string().contains("缺少"), "{error}");
        assert!(
            destination.join(executable_name()).is_file(),
            "旧安装应保留"
        );
        assert!(!staging.exists(), "失败应清理暂存目录");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn rejects_zip_slip_and_cleans_staging() {
        let root = temp_root("slip");
        let archive_path = root.join("evil.zip");
        write_zip(&archive_path, &[("../escape.txt", b"x")]);
        let staging = root.join(".staging");
        let destination = root.join("steamcmd");
        let error = extract_and_install(
            &archive_path,
            &staging,
            &destination,
            "http://127.0.0.1/steamcmd.zip",
        )
        .expect_err("越界路径应失败");
        assert!(error.to_string().contains("压缩包无效"), "{error}");
        assert!(!root.join("escape.txt").exists());
        assert!(!staging.exists());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn rejects_tar_entries_that_escape_destination() {
        assert!(safe_tar_entry("steamcmd.sh"));
        assert!(safe_tar_entry("linux32/steamcmd"));
        assert!(!safe_tar_entry("/etc/passwd"));
        assert!(!safe_tar_entry("../escape"));
        assert!(!safe_tar_entry("linux32/../../escape"));
        assert!(!safe_tar_entry("C:\\Windows\\system32"));
    }

    #[tokio::test]
    async fn install_refuses_non_http_url_and_existing_install_without_reinstall() {
        let root = temp_root("guard");
        let destination = root.join("steamcmd");
        let error = install_steamcmd(
            SteamCmdInstallOptions {
                url: "file:///tmp/steamcmd.zip".to_string(),
                destination: destination.clone(),
                reinstall: false,
                proxy: None,
                cancel: CancelToken::new(),
            },
            None,
        )
        .await
        .expect_err("非 http(s) 地址应拒绝");
        assert!(error.to_string().contains("http"), "{error}");

        fs::create_dir_all(&destination).expect("建托管目录");
        fs::write(destination.join(executable_name()), b"existing").expect("写可执行文件");
        let error = install_steamcmd(
            SteamCmdInstallOptions {
                url: "http://127.0.0.1:1/steamcmd.zip".to_string(),
                destination: destination.clone(),
                reinstall: false,
                proxy: None,
                cancel: CancelToken::new(),
            },
            None,
        )
        .await
        .expect_err("已安装且未要求重装应拒绝");
        assert!(error.to_string().contains("已安装"), "{error}");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn self_update_runs_quit_once() {
        assert_eq!(self_update_args(), ["+quit"]);
    }

    #[tokio::test]
    async fn run_process_reports_exit_code_and_cancel_without_path() {
        let root = temp_root("process");
        let script = root.join("fake-steamcmd");
        fs::write(&script, b"").expect("写占位文件");

        if cfg!(windows) {
            let error = run_process(
                Path::new("cmd"),
                &["/C", "exit 7"],
                &CancelToken::new(),
                Duration::from_secs(10),
            )
            .await
            .expect_err("非零退出码应失败");
            assert!(error.to_string().contains('7'), "{error}");
            assert!(!error.to_string().contains("cmd"), "{error}");
            run_process(
                Path::new("cmd"),
                &["/C", "exit 0"],
                &CancelToken::new(),
                Duration::from_secs(10),
            )
            .await
            .expect("成功退出码");
            let missing = root.join("missing-steamcmd");
            let error = run_process(
                &missing,
                &["+quit"],
                &CancelToken::new(),
                Duration::from_secs(10),
            )
            .await
            .expect_err("缺失可执行文件应失败");
            assert!(
                !error.to_string().contains(&root.display().to_string()),
                "错误文案不应泄露路径：{error}"
            );
        } else {
            run_process(
                Path::new("/bin/sh"),
                &["-c", "exit 0"],
                &CancelToken::new(),
                Duration::from_secs(10),
            )
            .await
            .expect("成功退出码");
            let error = run_process(
                Path::new("/bin/sh"),
                &["-c", "exit 7"],
                &CancelToken::new(),
                Duration::from_secs(10),
            )
            .await
            .expect_err("非零退出码应失败");
            assert!(error.to_string().contains('7'), "{error}");
            let cancel = CancelToken::new();
            cancel.cancel();
            let error = run_process(
                Path::new("/bin/sh"),
                &["-c", "sleep 5"],
                &cancel,
                Duration::from_secs(10),
            )
            .await
            .expect_err("已取消应立即失败");
            assert!(matches!(error, Error::Cancelled), "{error}");
        }
        fs::remove_dir_all(&root).ok();
    }
}
