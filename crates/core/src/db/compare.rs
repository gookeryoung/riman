//! Steam 数据库依赖比较（ADR 0016 D6，对齐 Python `db_builder.py:292-386`）。
//!
//! 只读两份 JSON：从 `database` 对象提取每个模组的依赖集合（兼容数组与对象两种写法），
//! 遍历 B 的条目，跳过 A 中标记 `unpublished` 的项；A 依赖非空且与 B 不同才记差异。

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompareDiscrepancy {
    pub mod_id: String,
    pub name: String,
    pub deps_a: Vec<String>,
    pub deps_b: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CompareReport {
    pub total_a: usize,
    pub total_b: usize,
    pub discrepancies: Vec<CompareDiscrepancy>,
}

pub fn compare_steam_databases(a: &Value, b: &Value) -> CompareReport {
    let database_a = database_map(a);
    let database_b = database_map(b);
    let total_a = database_a.len();
    let total_b = database_b.len();
    let deps_a = extract_dependencies(&database_a);

    let mut discrepancies = Vec::new();
    for (mod_id, entry_b) in &database_b {
        let unpublished = database_a
            .get(mod_id)
            .and_then(|entry| entry.get("unpublished"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if unpublished {
            continue;
        }
        let Some(set_a) = deps_a.get(mod_id) else {
            continue;
        };
        if set_a.is_empty() {
            continue;
        }
        let set_b = dependencies_of(entry_b);
        if set_a == &set_b {
            continue;
        }
        let name = entry_b
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Unknown")
            .to_string();
        discrepancies.push(CompareDiscrepancy {
            mod_id: mod_id.clone(),
            name,
            deps_a: set_a.iter().cloned().collect(),
            deps_b: set_b.iter().cloned().collect(),
        });
    }
    discrepancies.sort_by(|left, right| left.mod_id.cmp(&right.mod_id));

    CompareReport {
        total_a,
        total_b,
        discrepancies,
    }
}

fn database_map(value: &Value) -> BTreeMap<String, Value> {
    value
        .get("database")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default()
}

fn extract_dependencies(database: &BTreeMap<String, Value>) -> BTreeMap<String, BTreeSet<String>> {
    database
        .iter()
        .map(|(mod_id, entry)| (mod_id.clone(), dependencies_of(entry)))
        .collect()
}

fn dependencies_of(entry: &Value) -> BTreeSet<String> {
    match entry.get("dependencies") {
        Some(Value::Object(map)) => map.keys().cloned().collect(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(text) => Some(text.clone()),
                Value::Number(number) => Some(number.to_string()),
                _ => None,
            })
            .collect(),
        _ => BTreeSet::new(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn compares_arrays_and_objects_and_skips_unpublished_and_empty() {
        let a = json!({
            "database": {
                "111": {"name": "A", "dependencies": ["dep.one"]},
                "222": {"name": "B", "dependencies": []},
                "333": {"name": "C", "unpublished": true, "dependencies": ["old.dep"]},
                "444": {"name": "D", "dependencies": {"dep.one": {}, "dep.two": {}}}
            }
        });
        let b = json!({
            "database": {
                "111": {"name": "Mod One", "dependencies": {"dep.one": {}}},
                "222": {"name": "Mod Two", "dependencies": ["new.dep"]},
                "333": {"name": "Mod Three", "dependencies": ["new.dep"]},
                "444": {"name": "Mod Four", "dependencies": ["dep.one"]},
                "555": {"name": "Missing in A", "dependencies": ["x"]}
            }
        });
        let report = compare_steam_databases(&a, &b);
        assert_eq!(report.total_a, 4);
        assert_eq!(report.total_b, 5);
        assert_eq!(report.discrepancies.len(), 1);
        assert_eq!(report.discrepancies[0].mod_id, "444");
        assert_eq!(report.discrepancies[0].name, "Mod Four");
        assert_eq!(
            report.discrepancies[0].deps_a,
            vec!["dep.one".to_string(), "dep.two".to_string()]
        );
        assert_eq!(report.discrepancies[0].deps_b, vec!["dep.one".to_string()]);
    }

    #[test]
    fn missing_database_is_empty_and_name_defaults_to_unknown() {
        let report = compare_steam_databases(&json!({}), &json!({"database": {"1": {}}}));
        assert_eq!(report.total_a, 0);
        assert_eq!(report.total_b, 1);
        assert!(report.discrepancies.is_empty());

        let report = compare_steam_databases(
            &json!({"database": {"1": {"dependencies": {"a": {}}}}}),
            &json!({"database": {"1": {"dependencies": ["b"]}}}),
        );
        assert_eq!(report.discrepancies.len(), 1);
        assert_eq!(report.discrepancies[0].name, "Unknown");
    }
}
