//! 外部库来源解析（对齐 Python 版 `_resolve_db_path`）。
//!
//! `settings.json` 里的 `external_*_metadata_source` 有四组取值：
//! `Configured URL` / `Configured file path` / `Configured git repository` / `Disabled`。
//! Python 版只在 `Configured file path` 时读 `_file_path`，其余非 `Disabled` 来源都落在
//! `dbs/<仓库名>/<文件名>`（URL 来源的压缩包解压目录或 git clone 目录）。
//! 这里只做纯路径解析，不读设置、不访问网络（H4）。

use std::path::{Path, PathBuf};

/// Python 版写入的是 `Configured file path`；`Configured Path` 是早期 Rust 文档 / 测试
/// 里的写法，保留兼容。
pub fn is_configured_file_source(source: &str) -> bool {
    matches!(source.trim(), "Configured file path" | "Configured Path")
}

pub fn is_disabled_source(source: &str) -> bool {
    source.trim() == "Disabled"
}

/// 从仓库地址取目录名：取最后一个路径段并去掉 `.git`，只接受安全目录名。
///
/// 返回 `None` 表示地址为空、解析不出名称，或名称含路径分隔符 / 特殊字符
/// （防止 `dbs/<仓库名>` 逃出 `dbs/`）。
pub fn external_repo_dir_name(repo_url: &str) -> Option<String> {
    let trimmed = repo_url.trim().trim_end_matches(['/', '\\']);
    let segment = trimmed.rsplit(['/', '\\', ':']).next()?.trim();
    let name = segment.strip_suffix(".git").unwrap_or(segment);
    if name.is_empty() || name.chars().all(|ch| ch == '.') {
        return None;
    }
    if !name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        return None;
    }
    Some(name.to_string())
}

/// 解析外部库的本地路径。`Ok(None)` 表示来源为 `Disabled`。
///
/// - `Configured file path`：`configured_file_path`（为空时报错）；
/// - `Configured URL` / `Configured git repository` / 其他非禁用值：
///   `dbs/<仓库名>/<file_name>`。
pub fn resolve_external_db_path(
    dbs_dir: &Path,
    source: &str,
    configured_file_path: &str,
    repo_url: &str,
    file_name: &str,
) -> Result<Option<PathBuf>, String> {
    if is_disabled_source(source) {
        return Ok(None);
    }
    if is_configured_file_source(source) {
        let trimmed = configured_file_path.trim();
        if trimmed.is_empty() {
            return Err("设置里没有配置文件路径（external_*_file_path 为空）".to_string());
        }
        return Ok(Some(PathBuf::from(trimmed)));
    }
    let repo_name = external_repo_dir_name(repo_url)
        .ok_or_else(|| format!("外部库仓库地址无法解析目录名：{repo_url}"))?;
    Ok(Some(dbs_dir.join(repo_name).join(file_name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_python_and_legacy_configured_file_spelling() {
        assert!(is_configured_file_source("Configured file path"));
        assert!(is_configured_file_source("  Configured file path  "));
        assert!(is_configured_file_source("Configured Path"));
        assert!(!is_configured_file_source("Configured URL"));
        assert!(!is_configured_file_source("Disabled"));
    }

    #[test]
    fn resolves_repo_sources_to_python_layout() {
        let dbs = Path::new("root").join("dbs");
        for url in [
            "https://github.com/example/Community-Rules-Database",
            "https://github.com/example/Community-Rules-Database/",
            "https://github.com/example/Community-Rules-Database.git",
            "git@github.com:example/Community-Rules-Database.git",
        ] {
            let resolved = resolve_external_db_path(
                &dbs,
                "Configured URL",
                "ignored.json",
                url,
                "communityRules.json",
            )
            .expect("仓库地址应可解析");
            assert_eq!(
                resolved,
                Some(
                    dbs.join("Community-Rules-Database")
                        .join("communityRules.json")
                ),
                "URL: {url}"
            );
        }
        let git = resolve_external_db_path(
            &dbs,
            "Configured git repository",
            "",
            "https://github.com/example/Community-Rules-Database",
            "communityRules.json",
        )
        .expect("git 来源应可解析");
        assert_eq!(
            git,
            Some(
                dbs.join("Community-Rules-Database")
                    .join("communityRules.json")
            )
        );
    }

    #[test]
    fn resolves_configured_file_and_disabled_sources() {
        let dbs = Path::new("root").join("dbs");
        let file = resolve_external_db_path(
            &dbs,
            "Configured file path",
            " /tmp/communityRules.json ",
            "https://github.com/example/Community-Rules-Database",
            "communityRules.json",
        )
        .expect("本地文件来源应可解析");
        assert_eq!(file, Some(PathBuf::from("/tmp/communityRules.json")));

        let disabled = resolve_external_db_path(
            &dbs,
            "Disabled",
            "/tmp/communityRules.json",
            "https://github.com/example/Community-Rules-Database",
            "communityRules.json",
        )
        .expect("禁用来源不是错误");
        assert_eq!(disabled, None);

        assert!(
            resolve_external_db_path(
                &dbs,
                "Configured file path",
                "  ",
                "",
                "communityRules.json"
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_unsafe_repo_names_and_empty_urls() {
        for url in [
            "",
            "   ",
            "https://github.com/example/..",
            "https://github.com/example/.",
            "https://github.com/example/a b",
            "https://github.com/example/repo?x=1",
        ] {
            assert_eq!(external_repo_dir_name(url), None, "URL: {url}");
        }
        assert!(
            resolve_external_db_path(
                &Path::new("root").join("dbs"),
                "Configured URL",
                "",
                "https://github.com/example/..",
                "communityRules.json"
            )
            .is_err()
        );
    }
}
