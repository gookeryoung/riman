//! 最新存档与当前激活列表的只读对比（ADR 0030 D6）。
//!
//! 不写 `.rws`、不回显路径：响应只包含布尔与计数。

use std::collections::HashSet;
use std::io::Read;
use std::path::Path;
use std::time::SystemTime;

use rimsort_core::ListedMod;
use rimsort_core::parse_save_mod_ids;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SaveComparison {
    /// 是否找到并成功解析到至少一个 `.rws` 存档。
    pub has_save: bool,
    /// 存档与当前激活列表是否存在任意差异（缺失 / 多出 / 顺序不同）。
    pub differs: bool,
    /// 存档里有、当前激活列表没有的模组数。
    pub missing_in_active: usize,
    /// 当前激活列表有、存档里没有的模组数。
    pub extra_in_active: usize,
    /// 两边共有模组的相对顺序是否不同。
    pub order_changed: bool,
    /// 存档中的 modIds 数量。
    pub save_mod_count: usize,
    /// 当前激活列表的模组数量。
    pub active_mod_count: usize,
}

impl SaveComparison {
    fn empty() -> Self {
        Self {
            has_save: false,
            differs: false,
            missing_in_active: 0,
            extra_in_active: 0,
            order_changed: false,
            save_mod_count: 0,
            active_mod_count: 0,
        }
    }
}

fn latest_rws(saves_dir: &Path) -> Option<std::path::PathBuf> {
    let entries = std::fs::read_dir(saves_dir).ok()?;
    let mut best: Option<(SystemTime, std::path::PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("rws"))
        {
            continue;
        }
        let Ok(modified) = entry.metadata().and_then(|meta| meta.modified()) else {
            continue;
        };
        if best.as_ref().is_none_or(|(time, _)| modified > *time) {
            best = Some((modified, path));
        }
    }
    best.map(|(_, path)| path)
}

fn active_package_ids(active: &[ListedMod]) -> Vec<String> {
    active
        .iter()
        .filter_map(|item| item.about.as_ref())
        .map(|about| about.package_id.as_str().to_lowercase())
        .filter(|id| !id.is_empty())
        .collect()
}

/// 读取 `saves_dir` 下最新的 `.rws` 并和 `active` 比较；读不到 / 解析失败按无存档处理。
pub fn latest_save_comparison(saves_dir: &Path, active: &[ListedMod]) -> SaveComparison {
    let Some(path) = latest_rws(saves_dir) else {
        return SaveComparison::empty();
    };
    // RimWorld 存档的 `<meta><modIds>` 位于文件首部；限制读取上限，避免整份大存档进内存。
    const MAX_META_BYTES: u64 = 8 * 1024 * 1024;
    let Ok(file) = std::fs::File::open(&path) else {
        return SaveComparison::empty();
    };
    let mut bytes = Vec::new();
    if std::io::Read::take(file, MAX_META_BYTES)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return SaveComparison::empty();
    }
    let Ok(save_ids) = parse_save_mod_ids(&bytes, &path) else {
        return SaveComparison::empty();
    };
    compare_mod_ids(&save_ids, &active_package_ids(active))
}

fn compare_mod_ids(raw_save: &[String], raw_active: &[String]) -> SaveComparison {
    let save_ids: Vec<String> = raw_save.iter().map(|id| id.to_lowercase()).collect();
    let active_ids: Vec<String> = raw_active
        .iter()
        .map(|id| id.to_lowercase())
        .filter(|id| !id.is_empty())
        .collect();
    let save_set: HashSet<&str> = save_ids.iter().map(String::as_str).collect();
    let active_set: HashSet<&str> = active_ids.iter().map(String::as_str).collect();

    let missing_in_active = save_ids
        .iter()
        .filter(|id| !active_set.contains(id.as_str()))
        .collect::<HashSet<_>>()
        .len();
    let extra_in_active = active_ids
        .iter()
        .filter(|id| !save_set.contains(id.as_str()))
        .collect::<HashSet<_>>()
        .len();

    // 顺序比较只看共有模组；去重后保持原始相对顺序。
    let mut seen = HashSet::new();
    let save_common: Vec<&str> = save_ids
        .iter()
        .map(String::as_str)
        .filter(|id| active_set.contains(*id) && seen.insert(*id))
        .collect();
    seen.clear();
    let active_common: Vec<&str> = active_ids
        .iter()
        .map(String::as_str)
        .filter(|id| save_set.contains(*id) && seen.insert(*id))
        .collect();
    let order_changed = save_common != active_common;

    SaveComparison {
        has_save: true,
        differs: missing_in_active > 0 || extra_in_active > 0 || order_changed,
        missing_in_active,
        extra_in_active,
        order_changed,
        save_mod_count: save_ids.len(),
        active_mod_count: active_ids.len(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_reports_missing_extra_and_order_differences() {
        let save = vec![
            "b.mod".to_string(),
            "a.mod".to_string(),
            "ghost.mod".to_string(),
        ];
        let active = vec!["A.MOD".to_string(), "B.MOD".to_string()];
        let comparison = compare_mod_ids(&save, &active);
        assert!(comparison.has_save);
        assert!(comparison.differs);
        assert_eq!(comparison.missing_in_active, 1);
        assert_eq!(comparison.extra_in_active, 0);
        assert!(comparison.order_changed);
        assert_eq!(comparison.save_mod_count, 3);
        assert_eq!(comparison.active_mod_count, 2);
    }

    #[test]
    fn compare_same_order_is_not_different() {
        let save = vec!["a.mod".to_string(), "b.mod".to_string()];
        let active = vec!["A.MOD".to_string(), "B.MOD".to_string()];
        let comparison = compare_mod_ids(&save, &active);
        assert!(!comparison.differs);
        assert_eq!(comparison.missing_in_active, 0);
        assert_eq!(comparison.extra_in_active, 0);
        assert!(!comparison.order_changed);
    }
}
