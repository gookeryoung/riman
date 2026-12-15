//! `settings.json` 的版本迁移与结构归一化（ADR 0008 D3 / P1）。
//!
//! 分两层，职责不同：
//!
//! - [`migrate`]：按 `schema_version` 逐级升级，只做**版本相关**的形状变化；
//! - [`normalize`]：任何版本都要做的结构修复——缺 `instances`、旧数组形态的
//!   `run_args`、失效的当前实例。它同时服务首次迁移和「用户手改坏了文件」，
//!   因此必须幂等：同一份文档跑两次，第二次不产生任何变化（I1）。
//!
//! 两条底线：不删除用户数据（I3）；不猜路径——只填空值，原值一律保留（D8）。

use std::path::Path;

use serde_json::{Map, Value};

use super::{SCHEMA_VERSION, Warning};
use crate::instances::DEFAULT_INSTANCE_NAME;

/// 按版本号逐级升级。当前只有 0 → 1：引入 `schema_version` 与实例结构。
pub(crate) fn migrate(map: &mut Map<String, Value>, from: u32) -> Vec<Warning> {
    let mut warnings = Vec::new();
    if from < 1 {
        migrate_0_to_1(map, &mut warnings);
    }
    map.insert("schema_version".to_owned(), Value::from(SCHEMA_VERSION));
    warnings
}

fn migrate_0_to_1(_map: &mut Map<String, Value>, _warnings: &mut Vec<Warning>) {
    // 0 → 1 只涉及两件事：写入 schema_version（由 migrate 统一做），以及把旧版
    // 扁平字段整理成 instances（由 normalize 统一做）。这里留空，给后续版本
    // 一个明确的落点，而不是把结构修复复制两份。
}

/// 结构归一化；可重复执行。
pub(crate) fn normalize(map: &mut Map<String, Value>, root: &Path, warnings: &mut Vec<Warning>) {
    ensure_instances(map, root, warnings);
    normalize_run_args(map, warnings);
    ensure_current_instance(map, root, warnings);
}

/// 旧版把游戏目录直接放在顶层；新版要求 `instances` 字典。缺字典时用顶层字段
/// 拼出 `Default` 实例，顶层字段本身保留（I3）。
fn ensure_instances(map: &mut Map<String, Value>, root: &Path, warnings: &mut Vec<Warning>) {
    let has_instances = map
        .get("instances")
        .and_then(Value::as_object)
        .is_some_and(|instances| !instances.is_empty());
    if has_instances {
        return;
    }

    let mut instance = Map::new();
    instance.insert("name".to_owned(), Value::from(DEFAULT_INSTANCE_NAME));
    for key in [
        "game_folder",
        "config_folder",
        "local_folder",
        "workshop_folder",
    ] {
        if let Some(value) = map.get(key) {
            instance.insert(key.to_owned(), value.clone());
        }
    }
    if let Some(run_args) = map.get("run_args").and_then(normalize_run_args_value) {
        instance.insert("run_args".to_owned(), Value::from(run_args));
    }
    instance.insert(
        "steamcmd_install_path".to_owned(),
        Value::from(instance_folder(root, DEFAULT_INSTANCE_NAME)),
    );

    let mut instances = Map::new();
    instances.insert(DEFAULT_INSTANCE_NAME.to_owned(), Value::Object(instance));
    map.insert("instances".to_owned(), Value::Object(instances));
    warnings.push(Warning::normalized(
        "instances",
        "旧版顶层目录字段已整理为 Default 实例；原字段保留",
    ));
}

/// Python 版历史上存过 `[]`、`["-a","-b"]`、`["-a,-b"]` 三种数组形态，统一成字符串。
fn normalize_run_args(map: &mut Map<String, Value>, warnings: &mut Vec<Warning>) {
    let Some(instances) = map.get_mut("instances").and_then(Value::as_object_mut) else {
        return;
    };

    for (name, value) in instances.iter_mut() {
        let Value::Object(instance) = value else {
            warnings.push(Warning::wrong_type(format!("instances.{name}")));
            continue;
        };
        let Some(raw) = instance.get("run_args") else {
            continue;
        };
        match normalize_run_args_value(raw) {
            Some(normalized) => {
                if raw.as_str() != Some(normalized.as_str()) {
                    instance.insert("run_args".to_owned(), Value::from(normalized));
                    warnings.push(Warning::normalized(
                        format!("instances.{name}.run_args"),
                        "旧版数组已合并为单个字符串",
                    ));
                }
            }
            None => warnings.push(Warning::wrong_type(format!("instances.{name}.run_args"))),
        }
    }
}

fn normalize_run_args_value(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(items) => {
            let mut parts = Vec::with_capacity(items.len());
            for item in items {
                parts.push(item.as_str()?.to_owned());
            }
            if parts.len() == 1 && parts[0].contains(',') {
                return Some(
                    parts[0]
                        .split(',')
                        .map(str::trim)
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join(" "),
                );
            }
            Some(parts.join(" "))
        }
        _ => None,
    }
}

/// `current_instance` 必须指向存在的实例；`current_instance_path` 为空时补默认位置。
fn ensure_current_instance(map: &mut Map<String, Value>, root: &Path, warnings: &mut Vec<Warning>) {
    let names: Vec<String> = map
        .get("instances")
        .and_then(Value::as_object)
        .map(|instances| instances.keys().cloned().collect())
        .unwrap_or_default();

    let current = map
        .get("current_instance")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();

    let chosen = if names.iter().any(|name| name == &current) {
        current
    } else {
        let fallback = if names.iter().any(|name| name == DEFAULT_INSTANCE_NAME) {
            DEFAULT_INSTANCE_NAME.to_owned()
        } else {
            names
                .first()
                .cloned()
                .unwrap_or_else(|| DEFAULT_INSTANCE_NAME.to_owned())
        };
        map.insert("current_instance".to_owned(), Value::from(fallback.clone()));
        warnings.push(Warning::normalized(
            "current_instance",
            "当前实例不存在，已切到现有实例",
        ));
        fallback
    };

    let path_is_set = map
        .get("current_instance_path")
        .and_then(Value::as_str)
        .is_some_and(|path| !path.trim().is_empty());
    if !path_is_set {
        let override_path = map
            .get("instances")
            .and_then(Value::as_object)
            .and_then(|instances| instances.get(&chosen))
            .and_then(Value::as_object)
            .and_then(|instance| instance.get("instance_folder_override"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(str::to_owned);
        let path = override_path.unwrap_or_else(|| instance_folder(root, &chosen));
        map.insert("current_instance_path".to_owned(), Value::from(path));
        warnings.push(Warning::normalized(
            "current_instance_path",
            "当前实例目录为空，已补默认位置",
        ));
    }
}

fn instance_folder(root: &Path, name: &str) -> String {
    root.join("instances").join(name).display().to_string()
}
