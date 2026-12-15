//! 库更新时的递归合并（ADR 0004 D5、S0004 §7）。
//!
//! 语义逐条对齐 Python 版 `app/utils/dict_utils.py:recursively_update_dict`
//! （`db_builder_core.py:63` 的 update 分支）：
//!
//! - `recurse_exceptions` 里的键**整体替换**，不做深合并（规则列表要能被上游删条目）；
//! - 其余键：两边都是对象才递归，否则补丁值覆盖；
//! - 合并后清掉值为空对象的键，`prune_exceptions` 里的键除外（`database` / `rules` 允许为空）；
//! - `purge_keys` 无条件删除。
//!
//! 为什么不「全量重建」：社区库里有手工补充的字段与规则，重建会把它们抹掉。

use std::path::Path;

use serde_json::Value;

use super::error::DbResult;
use super::write::write_json_value;

/// `db_builder_core.output_database` 实际传入的两组例外（`app/utils/constants.py`）。
pub const DB_BUILDER_PRUNE_EXCEPTIONS: &[&str] = &["database", "rules"];
pub const DB_BUILDER_RECURSE_EXCEPTIONS: &[&str] = &[
    "incompatibleWith",
    "loadBefore",
    "loadAfter",
    "loadTop",
    "loadBottom",
];
/// 上游定义了但当前 update 流程没有启用的清理键；保留常量，供后续迁移复用。
pub const DB_BUILDER_PURGE_KEYS: &[&str] = &["external_time_created", "external_time_updated"];

#[derive(Debug, Clone)]
pub struct MergeOptions {
    pub prune_exceptions: Vec<String>,
    pub recurse_exceptions: Vec<String>,
    pub purge_keys: Vec<String>,
}

impl MergeOptions {
    /// DB Builder 的 update 语义：prune / recurse 例外与 Python 版一致，不 purge。
    pub fn db_builder() -> Self {
        Self {
            prune_exceptions: DB_BUILDER_PRUNE_EXCEPTIONS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            recurse_exceptions: DB_BUILDER_RECURSE_EXCEPTIONS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            purge_keys: Vec::new(),
        }
    }

    pub fn with_purge_keys(mut self, keys: &[&str]) -> Self {
        self.purge_keys = keys.iter().map(|s| (*s).to_string()).collect();
        self
    }

    fn is_prune_exception(&self, key: &str) -> bool {
        self.prune_exceptions.iter().any(|k| k == key)
    }

    fn is_recurse_exception(&self, key: &str) -> bool {
        self.recurse_exceptions.iter().any(|k| k == key)
    }
}

impl Default for MergeOptions {
    fn default() -> Self {
        Self::db_builder()
    }
}

/// 把 `patch` 递归合并进 `target`（原地修改）。
///
/// 任一侧不是对象时直接覆盖：Python 版在这种情况下会抛异常，这里选择「新数据赢」，
/// 避免一份被手改成数组的库把整次更新卡死。
pub fn merge_value(target: &mut Value, patch: &Value, options: &MergeOptions) {
    let (Some(target_map), Some(patch_map)) = (target.as_object_mut(), patch.as_object()) else {
        *target = patch.clone();
        return;
    };

    for (key, value) in patch_map {
        if options.is_recurse_exception(key) {
            target_map.insert(key.clone(), value.clone());
            continue;
        }
        match target_map.get_mut(key) {
            Some(existing) if existing.is_object() && value.is_object() => {
                merge_value(existing, value, options);
            }
            Some(existing) => *existing = value.clone(),
            None => {
                target_map.insert(key.clone(), value.clone());
            }
        }
    }

    let empty_keys: Vec<String> = target_map
        .iter()
        .filter(|(key, value)| {
            value.as_object().is_some_and(|map| map.is_empty()) && !options.is_prune_exception(key)
        })
        .map(|(key, _)| key.clone())
        .collect();
    for key in empty_keys {
        target_map.remove(&key);
    }

    for key in &options.purge_keys {
        target_map.remove(key);
    }
}

/// 读旧文件 → 合并 → 原子写。文件不存在时直接写入补丁（等价于全量新建）。
pub fn update_json_file(path: &Path, patch: &Value, options: &MergeOptions) -> DbResult<()> {
    if !path.exists() {
        return write_json_value(path, patch);
    }
    let mut target = super::io::read_json_value(path)?;
    merge_value(&mut target, patch, options);
    write_json_value(path, &target)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn merge(mut target: Value, patch: Value) -> Value {
        merge_value(&mut target, &patch, &MergeOptions::db_builder());
        target
    }

    #[test]
    fn nested_objects_are_merged_not_replaced() {
        let target = json!({"database": {"1": {"name": "old", "hand": "kept"}}});
        let patch = json!({"database": {"1": {"name": "new"}}});
        assert_eq!(
            merge(target, patch),
            json!({"database": {"1": {"name": "new", "hand": "kept"}}})
        );
    }

    #[test]
    fn recurse_exceptions_are_replaced_wholesale() {
        let target = json!({"rules": {"a.b": {"loadAfter": {"x.y": {"name": "X"}, "z.w": {}}}}});
        let patch = json!({"rules": {"a.b": {"loadAfter": {"x.y": {"name": "X2"}}}}});
        assert_eq!(
            merge(target, patch),
            json!({"rules": {"a.b": {"loadAfter": {"x.y": {"name": "X2"}}}}})
        );
    }

    #[test]
    fn empty_objects_are_pruned_except_whitelisted() {
        let target = json!({"database": {}, "rules": {}, "junk": {}});
        let patch = json!({"other": 1});
        assert_eq!(
            merge(target, patch),
            json!({"database": {}, "rules": {}, "other": 1})
        );
    }

    #[test]
    fn purge_keys_are_removed_everywhere() {
        let options = MergeOptions::db_builder().with_purge_keys(DB_BUILDER_PURGE_KEYS);
        let mut target = json!({"a": {"external_time_created": 1, "keep": 2}});
        merge_value(&mut target, &json!({"a": {"keep": 3}}), &options);
        assert_eq!(target, json!({"a": {"keep": 3}}));
    }

    #[test]
    fn non_object_is_overwritten() {
        let target = json!({"database": []});
        let patch = json!({"database": {"1": {}}});
        assert_eq!(merge(target, patch), json!({"database": {"1": {}}}));
    }
}
