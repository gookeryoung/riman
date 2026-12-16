//! 只读体检（ADR 0004 D9、S0004 §8）。
//!
//! `rimsort db verify` 的判定逻辑放在领域层，CLI 只负责打印与退出码：
//! 这样同一套口径能被 server / UI 复用，也不会因为「命令行里手写一遍」而漂移。
//! 这里**只读**——发现问题不修，修不修是用户的事。

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use serde_json::Value;

use super::error::{DbError, DbResult};
use super::model::SteamDbEntry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbKind {
    Steam,
    CommunityRules,
    UserRules,
    NoVersionWarning,
    UseThisInstead,
    RimworldVersions,
}

impl DbKind {
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Steam => "steamDB.json",
            Self::CommunityRules => "communityRules.json",
            Self::UserRules => "userRules.json",
            Self::NoVersionWarning => "ModIdsToFix.xml",
            Self::UseThisInstead => "UseThisInstead/replacements.json.gz",
            Self::RimworldVersions => "rimworld-versions/rimworld_versions.json",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Steam => "steam",
            Self::CommunityRules => "community",
            Self::UserRules => "user",
            Self::NoVersionWarning => "no_version_warning",
            Self::UseThisInstead => "use_this_instead",
            Self::RimworldVersions => "rimworld_versions",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "steam" => Some(Self::Steam),
            "community" | "community_rules" => Some(Self::CommunityRules),
            "user" | "user_rules" => Some(Self::UserRules),
            "no_version_warning" | "no-version-warning" => Some(Self::NoVersionWarning),
            "use_this_instead" | "use-this-instead" => Some(Self::UseThisInstead),
            "rimworld_versions" | "rimworld-versions" => Some(Self::RimworldVersions),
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
        DbKind::NoVersionWarning => verify_mod_ids_to_fix(path),
        DbKind::UseThisInstead => verify_replacements(path),
        DbKind::RimworldVersions => verify_rimworld_versions(path),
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

fn verify_mod_ids_to_fix(path: &Path) -> DbResult<VerifyReport> {
    let bytes = super::io::read_bytes(path)?;
    let bytes = super::io::decode(path, &bytes)?;
    let (ids, empty) = super::io::parse_mod_ids_with_empty(path, &bytes)?;
    let mut seen = HashMap::<String, usize>::new();
    for id in &ids {
        *seen.entry(id.clone()).or_insert(0) += 1;
    }
    let report = VerifyReport {
        entries: ids.len(),
        duplicate_keys: sorted_duplicates(seen),
        unknown_fields: Vec::new(),
        empty_package_id: empty,
        invalid_url: 0,
    };
    Ok(report)
}

fn verify_replacements(path: &Path) -> DbResult<VerifyReport> {
    let replacements = super::io::load_replacements(path)?;
    let raw = super::io::read_json_value(path)?;
    let mut report = VerifyReport {
        entries: replacements.len(),
        ..VerifyReport::default()
    };
    for replacement in replacements.values() {
        if replacement.new_package_id.trim().is_empty() {
            report.empty_package_id += 1;
        }
    }
    if let Some(rules) = raw
        .as_object()
        .and_then(|object| object.get("rules"))
        .and_then(Value::as_array)
    {
        let mut seen = HashMap::<String, usize>::new();
        for item in rules {
            if let Some(old_id) = item
                .as_object()
                .and_then(|object| object.get("oldWorkshopId"))
                .and_then(workshop_id_text)
            {
                *seen.entry(old_id).or_insert(0) += 1;
            }
        }
        report.duplicate_keys = sorted_duplicates(seen);
    }
    Ok(report)
}

fn workshop_id_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn verify_rimworld_versions(path: &Path) -> DbResult<VerifyReport> {
    let value = super::io::read_json_value(path)?;
    if !value.is_object() && !value.is_array() {
        return Err(DbError::schema(path, "顶层必须是对象或数组"));
    }
    Ok(VerifyReport {
        entries: super::io::json_entry_count(&value),
        ..VerifyReport::default()
    })
}

fn sorted_duplicates(seen: HashMap<String, usize>) -> Vec<String> {
    let mut keys: Vec<String> = seen
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(key, _)| key)
        .collect();
    keys.sort();
    keys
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

    #[test]
    fn verifies_mod_ids_with_duplicates_and_empty_items() {
        let path = temp_file(
            "ModIdsToFix.xml",
            "<modIds><li>Author.Mod</li><li>author.mod</li><li> </li></modIds>",
        );
        let report = verify(DbKind::NoVersionWarning, &path).expect("校验");
        assert_eq!(report.entries, 2);
        assert_eq!(report.duplicate_keys, vec!["author.mod".to_string()]);
        assert_eq!(report.empty_package_id, 1);
        assert!(report.has_issues());
        std::fs::remove_dir_all(path.parent().expect("父目录")).ok();
    }

    #[test]
    fn verifies_replacements_upstream_rules() {
        let path = temp_file(
            "replacements.json",
            r#"{"version":"1","rules":[
                {"oldWorkshopId":"111","newPackageId":"a.b"},
                {"oldWorkshopId":"111","newPackageId":""},
                {"oldWorkshopId":222,"newPackageId":"c.d"}
            ]}"#,
        );
        let report = verify(DbKind::UseThisInstead, &path).expect("校验");
        assert_eq!(report.entries, 2);
        assert_eq!(report.duplicate_keys, vec!["111".to_string()]);
        assert_eq!(report.empty_package_id, 1);
        assert!(report.has_issues());
        std::fs::remove_dir_all(path.parent().expect("父目录")).ok();
    }

    #[test]
    fn verifies_rimworld_versions_top_level_shape() {
        let path = temp_file(
            "rimworld_versions.json",
            r#"{"1.5":["a.b"],"1.6":["a.b","c.d"]}"#,
        );
        let report = verify(DbKind::RimworldVersions, &path).expect("校验");
        assert_eq!(report.entries, 2);
        assert!(!report.has_issues());
        std::fs::remove_dir_all(path.parent().expect("父目录")).ok();

        let bad = temp_file("bad_versions.json", r#"["1.5"]"#);
        let report = verify(DbKind::RimworldVersions, &bad).expect("数组顶层也接受");
        assert_eq!(report.entries, 1);
        std::fs::remove_dir_all(bad.parent().expect("父目录")).ok();

        let scalar = temp_file("scalar_versions.json", r#""1.5""#);
        let err = verify(DbKind::RimworldVersions, &scalar).expect_err("标量顶层应报错");
        assert_eq!(err.kind(), "parse_error");
        std::fs::remove_dir_all(scalar.parent().expect("父目录")).ok();
    }

    #[test]
    fn file_names_follow_canonical_layout() {
        assert_eq!(DbKind::NoVersionWarning.file_name(), "ModIdsToFix.xml");
        assert_eq!(
            DbKind::UseThisInstead.file_name(),
            "UseThisInstead/replacements.json.gz"
        );
        assert_eq!(
            DbKind::RimworldVersions.file_name(),
            "rimworld-versions/rimworld_versions.json"
        );
        assert_eq!(
            DbKind::parse("community_rules"),
            Some(DbKind::CommunityRules)
        );
        assert_eq!(
            DbKind::parse("use_this_instead"),
            Some(DbKind::UseThisInstead)
        );
    }
}
