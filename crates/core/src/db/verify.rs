//! 只读体检（ADR 0004 D9、S0004 §8）。
//!
//! `rimsort db verify` 的判定逻辑放在领域层，CLI 只负责打印与退出码：
//! 这样同一套口径能被 server / UI 复用，也不会因为「命令行里手写一遍」而漂移。
//! 这里**只读**——发现问题不修，修不修是用户的事。

use std::collections::BTreeSet;
use std::path::Path;

use super::error::DbResult;
use super::model::SteamDbEntry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbKind {
    Steam,
    CommunityRules,
    UserRules,
}

impl DbKind {
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Steam => "steamDB.json",
            Self::CommunityRules => "communityRules.json",
            Self::UserRules => "userRules.json",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Steam => "steam",
            Self::CommunityRules => "community",
            Self::UserRules => "user",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "steam" => Some(Self::Steam),
            "community" => Some(Self::CommunityRules),
            "user" => Some(Self::UserRules),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VerifyReport {
    pub entries: usize,
    /// 规范化（小写）后重复的键，去重且排序。
    pub duplicate_keys: Vec<String>,
    /// 模型未识别的字段名，去重且排序。
    pub unknown_fields: Vec<String>,
    pub empty_package_id: usize,
    pub invalid_url: usize,
}

impl VerifyReport {
    /// 有问题但可修复；解析失败是另一类，由调用方区分。
    pub fn has_issues(&self) -> bool {
        !self.duplicate_keys.is_empty() || self.empty_package_id > 0 || self.invalid_url > 0
    }
}

/// 校验单份库文件。文件不存在 / 不可解析都返回错误（退出码 2）。
pub fn verify(kind: DbKind, path: &Path) -> DbResult<VerifyReport> {
    match kind {
        DbKind::Steam => verify_steam(path),
        DbKind::CommunityRules | DbKind::UserRules => verify_rules(path),
    }
}

fn verify_steam(path: &Path) -> DbResult<VerifyReport> {
    let mut report = VerifyReport::default();
    let mut seen = std::collections::HashMap::<String, usize>::new();
    let mut unknown = BTreeSet::new();

    // 大库（> 100 MB）不整库反序列化：按条目流式扫描，内存只与单条大小相关（ADR 0004 P2）。
    super::stream::for_each_steam_entry(path, |key, entry| {
        report.entries += 1;
        *seen.entry(key.to_lowercase()).or_insert(0) += 1;
        for (field, _) in &entry.extra {
            unknown.insert(field.clone());
        }
        collect_entry_problems(&entry, &mut report);
        Ok(())
    })?;

    report.duplicate_keys = seen
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(key, _)| key)
        .collect();
    report.duplicate_keys.sort();
    report.unknown_fields = unknown.into_iter().collect();
    Ok(report)
}

fn collect_entry_problems(entry: &SteamDbEntry, report: &mut VerifyReport) {
    if !entry.is_appid_entry() && entry.package_id.trim().is_empty() {
        report.empty_package_id += 1;
    }
    if !entry.url.is_empty() && !is_http_url(&entry.url) {
        report.invalid_url += 1;
    }
}

fn verify_rules(path: &Path) -> DbResult<VerifyReport> {
    let rules = super::io::load_external_rules(path)?;
    let mut report = VerifyReport {
        entries: rules.rules.len(),
        ..VerifyReport::default()
    };

    let mut seen = std::collections::HashMap::<String, usize>::new();
    let mut unknown = BTreeSet::new();
    for (key, rule) in &rules.rules {
        *seen.entry(key.to_lowercase()).or_insert(0) += 1;
        if key.trim().is_empty() {
            report.empty_package_id += 1;
        }
        for (field, _) in &rule.extra {
            unknown.insert(field.clone());
        }
    }

    report.duplicate_keys = seen
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(key, _)| key)
        .collect();
    report.duplicate_keys.sort();
    report.unknown_fields = unknown.into_iter().collect();
    Ok(report)
}

fn is_http_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn temp_file(name: &str, contents: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-verify-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("时间")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("建目录");
        let path = dir.join(name);
        std::fs::write(&path, contents).expect("写");
        path
    }

    #[test]
    fn reports_duplicates_empty_ids_and_bad_urls() {
        let path = temp_file(
            "steamDB.json",
            r#"{
                "version": 0,
                "database": {
                    "A": {"packageId": "p", "url": "https://example.com", "future": 1},
                    "a": {"packageId": "", "url": "example.com"},
                    "294100": {"appid": true, "packageid": "ludeon.rimworld", "url": "https://store.steampowered.com/app/294100"}
                }
            }"#,
        );
        let report = verify(DbKind::Steam, &path).expect("校验");
        assert_eq!(report.entries, 3);
        assert_eq!(report.duplicate_keys, vec!["a".to_string()]);
        assert_eq!(report.empty_package_id, 1);
        assert_eq!(report.invalid_url, 1);
        assert_eq!(report.unknown_fields, vec!["future".to_string()]);
        assert!(report.has_issues());
        std::fs::remove_dir_all(path.parent().expect("父目录")).ok();
    }

    #[test]
    fn clean_library_has_no_issues() {
        let path = temp_file(
            "steamDB.json",
            r#"{"version": 1, "database": {"1": {"packageId": "a.b", "url": "https://x"}}}"#,
        );
        let report = verify(DbKind::Steam, &path).expect("校验");
        assert!(!report.has_issues());
        std::fs::remove_dir_all(path.parent().expect("父目录")).ok();
    }
}
