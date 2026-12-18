//! 应用自身更新（ADR 0006 D7 / ADR 0034）。
//!
//! 只负责「查最新 release → 选平台资产 → 下载 → 校验 sha256 → 交给平台安装器」的前半段；
//! 发布源为 CNB 自有仓库的公开 Release 页（`crates/integrations/src/cnb.rs`）。
//! 真正替换正在运行的程序属于桌面壳（Windows 退出后替换、Linux AppImage 自替换），
//! 这里返回 `PreparedUpdate`，由壳决定怎么安装。

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::cancel::CancelToken;
use crate::cnb::{CnbError, CnbReleaseClient};
use crate::github::{Release, ReleaseAsset};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    Linux,
    MacOs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Platform {
    pub os: Os,
    pub arch: Arch,
}

impl Platform {
    pub fn current() -> Self {
        let os = if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::MacOs
        } else {
            Os::Linux
        };
        let arch = if cfg!(target_arch = "aarch64") {
            Arch::Aarch64
        } else if cfg!(target_arch = "x86_64") {
            Arch::X86_64
        } else {
            Arch::Other
        };
        Self { os, arch }
    }
}

/// 下载完成后由壳执行的安装方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallerKind {
    WindowsExe,
    WindowsMsi,
    AppImage,
    Deb,
    Dmg,
    Zip,
    Unknown,
}

impl InstallerKind {
    pub fn from_asset_name(name: &str) -> Self {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".exe") {
            Self::WindowsExe
        } else if lower.ends_with(".msi") {
            Self::WindowsMsi
        } else if lower.ends_with(".appimage") {
            Self::AppImage
        } else if lower.ends_with(".deb") {
            Self::Deb
        } else if lower.ends_with(".dmg") {
            Self::Dmg
        } else if lower.ends_with(".zip") {
            Self::Zip
        } else {
            Self::Unknown
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::WindowsExe => "windows-exe",
            Self::WindowsMsi => "windows-msi",
            Self::AppImage => "appimage",
            Self::Deb => "deb",
            Self::Dmg => "dmg",
            Self::Zip => "zip",
            Self::Unknown => "unknown",
        }
    }
}

/// 单个应用更新安装包的最大字节数（ADR 0027 D2）。
pub const MAX_APP_UPDATE_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error(transparent)]
    Cnb(#[from] CnbError),
    #[error("release 资产缺少 sha256 摘要，拒绝下载")]
    MissingDigest,
    #[error("校验失败：期望 {expected}，实际 {actual}")]
    ChecksumMismatch { expected: String, actual: String },
    #[error("安装包超过上限 {limit} 字节")]
    TooLarge { limit: u64 },
    #[error("没有匹配当前平台的安装包")]
    NoAssetForPlatform,
    #[error("文件操作失败：{message}")]
    Io { message: String },
    #[error("更新已取消")]
    Cancelled,
}

impl UpdateError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Cnb(err) => err.code(),
            Self::MissingDigest => "update.missing_digest",
            Self::ChecksumMismatch { .. } => "update.checksum_mismatch",
            Self::TooLarge { .. } => "update.too_large",
            Self::NoAssetForPlatform => "update.no_asset",
            Self::Io { .. } => "update.io",
            Self::Cancelled => "update.cancelled",
        }
    }
}

/// 是否支持应用内自动安装（ADR 0027）：Windows exe / msi 与 Linux AppImage。
pub fn is_install_supported(kind: InstallerKind) -> bool {
    matches!(
        kind,
        InstallerKind::WindowsExe | InstallerKind::WindowsMsi | InstallerKind::AppImage
    )
}

/// 已经下载并通过 sha256 校验的安装包。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedUpdate {
    pub path: PathBuf,
    pub asset_name: String,
    pub sha256: String,
    pub installer: InstallerKind,
}

/// 查最新 release；仅当 tag 比 `current` 新时返回。
pub async fn check_for_app_update(
    client: &CnbReleaseClient,
    org: &str,
    repo: &str,
    current: &str,
) -> Result<Option<Release>, UpdateError> {
    let Some(release) = client.latest_release(org, repo).await? else {
        return Ok(None);
    };
    if !release.is_stable() {
        return Ok(None);
    }
    match is_newer(current, &release.tag_name) {
        Some(true) => Ok(Some(release)),
        _ => Ok(None),
    }
}

/// 从一批资产里挑当前平台最合适的安装包。
///
/// 先按平台关键词过滤，再按扩展名与架构打分；自动生成的 source 包永远不选。
pub fn select_asset(assets: &[ReleaseAsset], platform: Platform) -> Option<&ReleaseAsset> {
    assets
        .iter()
        .filter(|asset| !is_source_archive(&asset.name))
        .filter_map(|asset| score_asset(asset, platform).map(|score| (score, asset)))
        .max_by_key(|(score, _)| *score)
        .map(|(_, asset)| asset)
}

fn is_source_archive(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("source code") || lower.starts_with("source-code")
}

fn score_asset(asset: &ReleaseAsset, platform: Platform) -> Option<i32> {
    let name = asset.name.to_ascii_lowercase();
    let extension = InstallerKind::from_asset_name(&name);

    let (os_match, extension_score) = match platform.os {
        Os::Windows => (
            name.contains("windows") || name.contains("win-") || name.contains("win64"),
            match extension {
                InstallerKind::WindowsExe => 4,
                InstallerKind::WindowsMsi => 3,
                InstallerKind::Zip => 1,
                _ => return None,
            },
        ),
        Os::Linux => (
            name.contains("linux")
                || extension == InstallerKind::AppImage
                || extension == InstallerKind::Deb,
            match extension {
                InstallerKind::AppImage => 4,
                InstallerKind::Deb => 3,
                InstallerKind::Zip => 1,
                _ => return None,
            },
        ),
        Os::MacOs => (
            name.contains("macos")
                || name.contains("darwin")
                || name.contains("osx")
                || extension == InstallerKind::Dmg,
            match extension {
                InstallerKind::Dmg => 4,
                InstallerKind::Zip => 1,
                _ => return None,
            },
        ),
    };

    if !os_match {
        return None;
    }

    let mut score = extension_score;
    let arm_hint = name.contains("aarch64") || name.contains("arm64");
    let x86_hint = name.contains("x86_64") || name.contains("x64") || name.contains("amd64");
    match platform.arch {
        Arch::Aarch64 => {
            if arm_hint {
                score += 3;
            } else if x86_hint {
                score -= 4;
            }
        }
        Arch::X86_64 => {
            if x86_hint {
                score += 3;
            } else if arm_hint {
                score -= 4;
            }
        }
        Arch::Other => {}
    }
    Some(score)
}

/// 下载并校验。`expected_sha256` 优先于 release 自带的 digest（允许调用方钉死版本）。
pub async fn download_and_prepare(
    client: &CnbReleaseClient,
    asset: &ReleaseAsset,
    directory: &Path,
    expected_sha256: Option<&str>,
    cancel: Option<&CancelToken>,
) -> Result<PreparedUpdate, UpdateError> {
    if let Some(size) = asset.size
        && size > MAX_APP_UPDATE_BYTES
    {
        return Err(UpdateError::TooLarge {
            limit: MAX_APP_UPDATE_BYTES,
        });
    }

    let expected = expected_sha256
        .map(normalize_digest)
        .or_else(|| asset.sha256().map(normalize_digest))
        .ok_or(UpdateError::MissingDigest)?;

    std::fs::create_dir_all(directory).map_err(|err| UpdateError::Io {
        message: err.to_string(),
    })?;

    let file_name = Path::new(&asset.name)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "riman-update.bin".to_string());
    let destination = directory.join(&file_name);
    let part = part_path(&destination);

    let url = url::Url::parse(&asset.browser_download_url).map_err(|err| {
        UpdateError::Cnb(CnbError::Validation {
            message: format!("资产下载地址无效：{err}"),
        })
    })?;

    if let Err(err) = client.download(&url, &part, cancel).await {
        cleanup_download(&destination, &part);
        return Err(err.into());
    }

    let size = match std::fs::metadata(&part) {
        Ok(metadata) => metadata.len(),
        Err(err) => {
            cleanup_download(&destination, &part);
            return Err(UpdateError::Io {
                message: err.to_string(),
            });
        }
    };
    if size > MAX_APP_UPDATE_BYTES {
        cleanup_download(&destination, &part);
        return Err(UpdateError::TooLarge {
            limit: MAX_APP_UPDATE_BYTES,
        });
    }

    let actual = match sha256_file(&part) {
        Ok(actual) => actual,
        Err(err) => {
            cleanup_download(&destination, &part);
            return Err(UpdateError::Io {
                message: err.to_string(),
            });
        }
    };
    if !actual.eq_ignore_ascii_case(&expected) {
        cleanup_download(&destination, &part);
        return Err(UpdateError::ChecksumMismatch { expected, actual });
    }

    // Windows 上 rename 不能覆盖已存在目标；先删旧文件（忽略 NotFound）。
    if let Err(err) = std::fs::remove_file(&destination)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        cleanup_download(&destination, &part);
        return Err(UpdateError::Io {
            message: err.to_string(),
        });
    }
    if let Err(err) = std::fs::rename(&part, &destination) {
        cleanup_download(&destination, &part);
        return Err(UpdateError::Io {
            message: err.to_string(),
        });
    }

    Ok(PreparedUpdate {
        path: destination,
        asset_name: asset.name.clone(),
        sha256: actual,
        installer: InstallerKind::from_asset_name(&asset.name),
    })
}

fn part_path(destination: &Path) -> PathBuf {
    let mut name = destination.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}

/// 失败或取消时同时删 `.part` 与可能存在的旧最终文件，缓存里不留下不可信安装包。
fn cleanup_download(destination: &Path, part: &Path) {
    let _ = std::fs::remove_file(part);
    let _ = std::fs::remove_file(destination);
}

/// 比较 `v1.2.3` 形式的版本号。任一侧无法解析时返回 `None`（不据此提示更新）。
pub fn is_newer(current: &str, latest: &str) -> Option<bool> {
    let current = parse_version(current)?;
    let latest = parse_version(latest)?;
    Some(latest > current)
}

fn parse_version(value: &str) -> Option<Vec<u64>> {
    let trimmed = value.trim().trim_start_matches(['v', 'V']);
    let core = trimmed
        .split(['-', '+'])
        .next()
        .filter(|core| !core.is_empty())?;
    let mut parts = Vec::new();
    for segment in core.split('.') {
        let digits: String = segment.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            return None;
        }
        parts.push(digits.parse::<u64>().ok()?);
    }
    if parts.is_empty() {
        None
    } else {
        while parts.len() < 3 {
            parts.push(0);
        }
        Some(parts)
    }
}

fn normalize_digest(digest: &str) -> String {
    digest
        .trim()
        .strip_prefix("sha256:")
        .unwrap_or(digest.trim())
        .to_ascii_lowercase()
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(to_hex(&hasher.finalize()))
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cnb::CnbConfig;

    fn asset(name: &str) -> ReleaseAsset {
        ReleaseAsset {
            name: name.to_string(),
            browser_download_url: format!("https://example.com/{name}"),
            size: Some(10),
            digest: Some("sha256:00".to_string()),
        }
    }

    #[test]
    fn compares_versions_with_optional_v_prefix() {
        assert_eq!(is_newer("0.1.0", "v0.2.0"), Some(true));
        assert_eq!(is_newer("v1.2.3", "1.2.3"), Some(false));
        assert_eq!(is_newer("1.2.3", "1.2"), Some(false));
        assert_eq!(is_newer("1.2.3", "nightly"), None);
    }

    #[test]
    fn selects_windows_installer_over_zip() {
        let assets = vec![
            asset("riman-windows-x64.zip"),
            asset("riman-windows-x64.exe"),
            asset("source code.zip"),
        ];
        let selected = select_asset(
            &assets,
            Platform {
                os: Os::Windows,
                arch: Arch::X86_64,
            },
        )
        .expect("应选中 exe");
        assert_eq!(selected.name, "riman-windows-x64.exe");
    }

    #[test]
    fn prefers_appimage_on_linux() {
        let assets = vec![
            asset("riman-linux-x86_64.zip"),
            asset("riman-linux-x86_64.AppImage"),
        ];
        let selected = select_asset(
            &assets,
            Platform {
                os: Os::Linux,
                arch: Arch::X86_64,
            },
        )
        .expect("应选中 AppImage");
        assert_eq!(selected.name, "riman-linux-x86_64.AppImage");
    }

    #[test]
    fn avoids_arm_asset_on_x86() {
        let assets = vec![
            asset("riman-macos-arm64.dmg"),
            asset("riman-macos-x86_64.dmg"),
        ];
        let selected = select_asset(
            &assets,
            Platform {
                os: Os::MacOs,
                arch: Arch::X86_64,
            },
        )
        .expect("应选中 x86 包");
        assert_eq!(selected.name, "riman-macos-x86_64.dmg");
    }

    #[test]
    fn installer_kind_from_extension() {
        assert_eq!(
            InstallerKind::from_asset_name("a.exe"),
            InstallerKind::WindowsExe
        );
        assert_eq!(
            InstallerKind::from_asset_name("a.AppImage"),
            InstallerKind::AppImage
        );
        assert_eq!(
            InstallerKind::from_asset_name("a.tar.gz"),
            InstallerKind::Unknown
        );
    }

    #[test]
    fn normalizes_digest_prefix_and_case() {
        assert_eq!(normalize_digest("sha256:ABCD"), "abcd");
        assert_eq!(normalize_digest("abcd"), "abcd");
    }

    fn dummy_client() -> CnbReleaseClient {
        CnbReleaseClient::new(CnbConfig::new()).expect("默认配置应可建客户端")
    }

    #[test]
    fn install_support_covers_only_exe_msi_and_appimage() {
        assert!(is_install_supported(InstallerKind::WindowsExe));
        assert!(is_install_supported(InstallerKind::WindowsMsi));
        assert!(is_install_supported(InstallerKind::AppImage));
        assert!(!is_install_supported(InstallerKind::Zip));
        assert!(!is_install_supported(InstallerKind::Deb));
        assert!(!is_install_supported(InstallerKind::Dmg));
        assert!(!is_install_supported(InstallerKind::Unknown));
    }

    #[tokio::test]
    async fn rejects_oversized_asset_before_creating_files() {
        let dir = tempfile::tempdir().expect("临时目录");
        let mut oversized = asset("riman-windows-x64.exe");
        oversized.size = Some(MAX_APP_UPDATE_BYTES + 1);
        let err = download_and_prepare(&dummy_client(), &oversized, dir.path(), None, None)
            .await
            .expect_err("超限资产应拒绝");
        assert!(matches!(err, UpdateError::TooLarge { .. }), "{err}");
        assert_eq!(err.code(), "update.too_large");
        assert!(
            std::fs::read_dir(dir.path())
                .expect("读目录")
                .next()
                .is_none(),
            "超限拒绝不应写任何文件"
        );
    }

    #[tokio::test]
    async fn cleans_part_file_on_checksum_mismatch() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let payload = b"fake installer bytes".to_vec();
        Mock::given(method("GET"))
            .and(path("/asset.exe"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.clone()))
            .mount(&server)
            .await;
        let mut candidate = asset("riman-windows-x64.exe");
        candidate.browser_download_url = format!("{}/asset.exe", server.uri());
        candidate.size = Some(payload.len() as u64);
        candidate.digest = Some("sha256:0000".to_string());
        let dir = tempfile::tempdir().expect("临时目录");
        let err = download_and_prepare(&dummy_client(), &candidate, dir.path(), None, None)
            .await
            .expect_err("摘要不匹配应失败");
        assert!(matches!(err, UpdateError::ChecksumMismatch { .. }), "{err}");
        assert_eq!(err.code(), "update.checksum_mismatch");
        assert!(
            std::fs::read_dir(dir.path())
                .expect("读目录")
                .next()
                .is_none(),
            "校验失败不能留下 .part 或最终文件"
        );
    }

    #[tokio::test]
    async fn verifies_digest_and_finalizes_installer() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let payload = b"fake installer bytes".to_vec();
        Mock::given(method("GET"))
            .and(path("/asset.exe"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.clone()))
            .mount(&server)
            .await;
        let mut candidate = asset("riman-windows-x64.exe");
        candidate.browser_download_url = format!("{}/asset.exe", server.uri());
        candidate.size = Some(payload.len() as u64);
        candidate.digest = Some(format!("sha256:{}", to_hex(&Sha256::digest(&payload))));
        let dir = tempfile::tempdir().expect("临时目录");
        let prepared = download_and_prepare(&dummy_client(), &candidate, dir.path(), None, None)
            .await
            .expect("下载并校验应成功");
        assert_eq!(prepared.installer, InstallerKind::WindowsExe);
        assert_eq!(prepared.path, dir.path().join("riman-windows-x64.exe"));
        assert_eq!(std::fs::read(&prepared.path).expect("读文件"), payload);
        assert!(!dir.path().join("riman-windows-x64.exe.part").exists());
    }
}
