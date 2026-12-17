//! GitHub Release 模组辅助（ADR 0028）：地址解析、Release / 资产选择与目录原子替换。
//!
//! 只放纯逻辑与文件操作，不访问网络；HTTP 与任务接线在 `crates/server/src/github_mods.rs`。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::Release;
use super::ReleaseAsset;
use crate::git::parse_repo_url;

pub use url::Url;

/// Release ZIP 单文件下载上限，与 `zip-install` 对齐。
pub const MAX_RELEASE_ZIP_BYTES: u64 = 64 * 1024 * 1024;

/// 解析后的 GitHub 仓库引用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubRepoRef {
    pub owner: String,
    pub repo: String,
    /// `owner/repo`，用作 GitHub API 与跟踪表键。
    pub owner_repo: String,
    /// 规范化的 HTTPS clone 地址。
    pub clone_url: String,
    /// 本地模组目录名（已去掉 `.git` 并校验 Windows 保留名）。
    pub repo_name: String,
}

/// 解析 GitHub 仓库地址；只接受 `github.com` / `www.github.com` 的 owner/repo。
pub fn parse_github_repo(input: &str) -> Option<GitHubRepoRef> {
    let parsed = parse_repo_url(input)?;
    let clone = parsed.clone_url.trim();
    let (owner, repo) = if let Some(rest) = clone
        .strip_prefix("git@github.com:")
        .or_else(|| clone.strip_prefix("git@www.github.com:"))
    {
        split_owner_repo(rest)?
    } else {
        let url = url::Url::parse(clone).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        if !matches!(url.host_str(), Some("github.com" | "www.github.com")) {
            return None;
        }
        let segments: Vec<String> = url
            .path_segments()?
            .filter(|segment| !segment.is_empty())
            .map(str::to_string)
            .collect();
        if segments.len() < 2 {
            return None;
        }
        let owner = segments[0].clone();
        let repo = segments[1].strip_suffix(".git").unwrap_or(&segments[1]);
        (owner, repo.to_string())
    };
    if !valid_slug(&owner) || !valid_slug(&repo) {
        return None;
    }
    if parsed.repo_name != repo {
        return None;
    }
    Some(GitHubRepoRef {
        owner_repo: format!("{owner}/{repo}"),
        clone_url: format!("https://github.com/{owner}/{repo}"),
        owner,
        repo,
        repo_name: parsed.repo_name,
    })
}

fn split_owner_repo(rest: &str) -> Option<(String, String)> {
    let path = rest.trim_end_matches('/');
    let mut parts = path.split('/');
    let owner = parts.next()?.trim();
    let repo = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    Some((
        owner.to_string(),
        repo.strip_suffix(".git").unwrap_or(repo).to_string(),
    ))
}

fn valid_slug(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value.len() <= 100
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Release 自定义 ZIP 资产：以 `.zip` 结尾且不是 GitHub 自动生成的源码包。
pub fn is_custom_zip_asset(asset: &ReleaseAsset) -> bool {
    let lower = asset.name.to_ascii_lowercase();
    lower.ends_with(".zip") && !lower.starts_with("source code")
}

/// 最新稳定版：非 prerelease / draft 中发布时间最新者；没有稳定版时回退列表首个。
pub fn latest_stable_release(releases: &[Release]) -> Option<&Release> {
    let mut stable: Vec<&Release> = releases
        .iter()
        .filter(|release| release.is_stable())
        .collect();
    if stable.is_empty() {
        return releases.first();
    }
    stable.sort_by(|left, right| {
        right
            .published_at
            .as_deref()
            .unwrap_or("")
            .cmp(left.published_at.as_deref().unwrap_or(""))
    });
    stable.first().copied()
}

/// 按 tag 精确查找 Release。
pub fn find_release<'a>(releases: &'a [Release], tag: &str) -> Option<&'a Release> {
    releases.iter().find(|release| release.tag_name == tag)
}

/// 资产选择失败原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetSelection {
    /// 多个自定义 ZIP 但没有指定资产名。
    Multiple { count: usize },
    /// 指定资产名不在自定义 ZIP 列表中。
    NotFound,
    /// Release 没有任何自定义 ZIP。
    NoAsset,
}

/// 选择 Release 的自定义 ZIP 资产。
pub fn select_zip_asset<'a>(
    release: &'a Release,
    asset_name: Option<&str>,
) -> Result<&'a ReleaseAsset, AssetSelection> {
    let zips: Vec<&ReleaseAsset> = release
        .assets
        .iter()
        .filter(|asset| is_custom_zip_asset(asset))
        .collect();
    if zips.is_empty() {
        return Err(AssetSelection::NoAsset);
    }
    match asset_name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => zips
            .into_iter()
            .find(|asset| asset.name == name)
            .ok_or(AssetSelection::NotFound),
        None if zips.len() == 1 => Ok(zips[0]),
        None => Err(AssetSelection::Multiple { count: zips.len() }),
    }
}

/// 更新资格：按 Release 发布时间比较；`HEAD` 或找不到已装 tag 时视为有更新。
pub fn has_update(releases: &[Release], installed_version: &str) -> bool {
    let Some(latest) = latest_stable_release(releases) else {
        return false;
    };
    if installed_version == "HEAD" {
        return true;
    }
    let Some(installed) = find_release(releases, installed_version) else {
        return true;
    };
    match (
        latest.published_at.as_deref().filter(|v| !v.is_empty()),
        installed.published_at.as_deref().filter(|v| !v.is_empty()),
    ) {
        (Some(latest_at), Some(installed_at)) => latest_at > installed_at,
        _ => latest.tag_name != installed.tag_name,
    }
}

/// 备份目录：`<parent>/<name>.rimsort_backup`（与 Python 版一致）。
pub fn backup_path_for(target: &Path) -> Option<PathBuf> {
    let parent = target.parent()?;
    let name = target.file_name()?.to_string_lossy();
    Some(parent.join(format!("{name}.rimsort_backup")))
}

/// 用已校验的 `staged` 目录原子替换 `target`；失败时恢复原目录。
pub fn swap_mod_directory(staged: &Path, target: &Path) -> io::Result<()> {
    if !staged.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "staged mod directory is missing",
        ));
    }
    let backup = backup_path_for(target)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid mod target"))?;
    if backup.exists() {
        remove_path(&backup)?;
    }
    let had_target = target.exists();
    if had_target {
        if !target.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "mod target is not a directory",
            ));
        }
        fs::rename(target, &backup)?;
    }
    if let Err(error) = fs::rename(staged, target) {
        if had_target {
            let _ = fs::rename(&backup, target);
        }
        return Err(error);
    }
    if had_target {
        // 替换已成功；备份清理失败不把任务标记为失败，下次替换会先清理旧备份。
        let _ = remove_path(&backup);
    }
    Ok(())
}

fn remove_path(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(
        tag: &str,
        published: Option<&str>,
        prerelease: bool,
        assets: &[(&str, Option<u64>)],
    ) -> Release {
        Release {
            tag_name: tag.to_string(),
            name: Some(tag.to_string()),
            body: Some("notes".to_string()),
            prerelease,
            draft: false,
            published_at: published.map(str::to_string),
            assets: assets
                .iter()
                .map(|(name, size)| ReleaseAsset {
                    name: (*name).to_string(),
                    browser_download_url: format!("https://example.invalid/{name}"),
                    size: *size,
                    digest: None,
                })
                .collect(),
        }
    }

    #[test]
    fn parses_only_github_repo_urls() {
        let https = parse_github_repo("https://github.com/Owner/Repo.git").expect("https");
        assert_eq!(https.owner_repo, "Owner/Repo");
        assert_eq!(https.clone_url, "https://github.com/Owner/Repo");
        assert_eq!(https.repo_name, "Repo");

        let browse =
            parse_github_repo("https://www.github.com/Owner/Repo/tree/dev").expect("browse");
        assert_eq!(browse.owner_repo, "Owner/Repo");

        let scp = parse_github_repo("git@github.com:Owner/Repo.git").expect("scp");
        assert_eq!(scp.owner_repo, "Owner/Repo");

        assert!(parse_github_repo("https://gitlab.com/Owner/Repo").is_none());
        assert!(parse_github_repo("https://github.com.evil.invalid/Owner/Repo").is_none());
        assert!(parse_github_repo("https://github.com/owner").is_none());
        assert!(parse_github_repo("file:///tmp/Repo").is_none());
        assert!(parse_github_repo("https://github.com/Owner/CON").is_none());
    }

    #[test]
    fn selects_latest_stable_and_fallback() {
        let releases = vec![
            release("v2.0.0-beta", Some("2026-01-02T00:00:00Z"), true, &[]),
            release("v1.1.0", Some("2026-01-03T00:00:00Z"), false, &[]),
            release("v1.0.0", Some("2025-12-01T00:00:00Z"), false, &[]),
        ];
        assert_eq!(
            latest_stable_release(&releases).map(|r| r.tag_name.as_str()),
            Some("v1.1.0")
        );
        let prerelease_only = vec![release(
            "v2.0.0-beta",
            Some("2026-01-02T00:00:00Z"),
            true,
            &[],
        )];
        assert_eq!(
            latest_stable_release(&prerelease_only).map(|r| r.tag_name.as_str()),
            Some("v2.0.0-beta")
        );
    }

    #[test]
    fn selects_custom_zip_assets_and_rejects_source_archives() {
        let rel = release(
            "v1.0.0",
            Some("2026-01-01T00:00:00Z"),
            false,
            &[
                ("Source code (zip)", None),
                ("Source code (tar.gz)", None),
                ("Mod-1.0.0.zip", Some(10)),
                ("Mod-Patch.zip", Some(11)),
            ],
        );
        assert!(matches!(
            select_zip_asset(&rel, None),
            Err(AssetSelection::Multiple { count: 2 })
        ));
        let chosen = select_zip_asset(&rel, Some("Mod-Patch.zip")).expect("指定资产");
        assert_eq!(chosen.name, "Mod-Patch.zip");
        assert!(matches!(
            select_zip_asset(&rel, Some("Source code (zip)")),
            Err(AssetSelection::NotFound)
        ));
        let single = release(
            "v1",
            None,
            false,
            &[("Mod.zip", Some(1)), ("Source code.zip", None)],
        );
        assert_eq!(
            select_zip_asset(&single, None).expect("唯一").name,
            "Mod.zip"
        );
        let none = release("v1", None, false, &[("Source code (zip)", None)]);
        assert!(matches!(
            select_zip_asset(&none, None),
            Err(AssetSelection::NoAsset)
        ));
    }

    #[test]
    fn reports_updates_by_publish_time_and_head() {
        let releases = vec![
            release("v1.1.0", Some("2026-01-03T00:00:00Z"), false, &[]),
            release("v1.0.0", Some("2026-01-01T00:00:00Z"), false, &[]),
        ];
        assert!(!has_update(&releases, "v1.1.0"));
        assert!(has_update(&releases, "v1.0.0"));
        assert!(has_update(&releases, "v0.9.0"));
        assert!(has_update(&releases, "HEAD"));
        assert!(!has_update(&[], "HEAD"));
    }

    #[test]
    fn swap_replaces_target_and_cleans_backup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("Mod");
        let staged = dir.path().join("staged");
        fs::create_dir_all(target.join("About")).expect("old");
        fs::write(target.join("About/old.txt"), b"old").expect("old file");
        fs::create_dir_all(&staged).expect("staged");
        fs::write(staged.join("new.txt"), b"new").expect("new file");
        swap_mod_directory(&staged, &target).expect("swap");
        assert!(target.join("new.txt").is_file());
        assert!(!target.join("About/old.txt").exists());
        assert!(!backup_path_for(&target).expect("backup").exists());
        assert!(!staged.exists());
    }

    #[test]
    fn swap_failure_restores_backup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("Mod");
        fs::create_dir_all(&target).expect("old");
        fs::write(target.join("keep.txt"), b"keep").expect("old file");
        let missing_staged = dir.path().join("missing");
        assert!(swap_mod_directory(&missing_staged, &target).is_err());
        assert!(target.join("keep.txt").is_file());
        assert!(!backup_path_for(&target).expect("backup").exists());
    }
}
