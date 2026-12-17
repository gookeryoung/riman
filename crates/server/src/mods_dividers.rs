//! 活动列表分隔线：`GET/PUT /api/mods/dividers`（ADR 0030 D5 / D6）。
//!
//! 分隔线只持久化到 `settings.json` 的 `active_mods_dividers`，不写 `ModsConfig.xml`、
//! 不参与排序 / 导出 / 启动；响应只回 `{id,label,after}`。

use std::collections::HashSet;

use axum::Json;
use axum::extract::State;
use rimsort_core::SettingsStore;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::ApiError;
use crate::state::AppState;

const MAX_ID_CHARS: usize = 128;
const MAX_LABEL_CHARS: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Divider {
    pub id: String,
    pub label: String,
    /// `path_hash`；`null` 表示放在激活列表最前。
    pub after: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DividerList {
    pub items: Vec<Divider>,
}

fn parse_stored(value: &Value) -> Option<Divider> {
    let object = value.as_object()?;
    let id = object.get("id")?.as_str()?;
    let label = object.get("label")?.as_str()?;
    let after = match object.get("after") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        _ => return None,
    };
    if id.is_empty() || id.chars().count() > MAX_ID_CHARS {
        return None;
    }
    if label.chars().count() > MAX_LABEL_CHARS {
        return None;
    }
    Some(Divider {
        id: id.to_string(),
        label: label.to_string(),
        after,
    })
}

fn parse_request(value: &Value) -> Result<Vec<Divider>, ApiError> {
    let Some(object) = value.as_object() else {
        return Err(ApiError::invalid_request("请求体必须是 JSON 对象"));
    };
    if let Some(key) = object.keys().find(|key| key.as_str() != "items") {
        return Err(ApiError::invalid_request(format!("未知字段：{key}")));
    }
    let Some(raw_items) = object.get("items").and_then(Value::as_array) else {
        return Err(ApiError::invalid_request("items 必须是数组"));
    };
    let mut items = Vec::with_capacity(raw_items.len());
    let mut seen = HashSet::new();
    for (index, raw) in raw_items.iter().enumerate() {
        let Some(map) = raw.as_object() else {
            return Err(ApiError::invalid_request(format!(
                "items[{index}] 必须是对象"
            )));
        };
        if let Some(key) = map
            .keys()
            .find(|key| !matches!(key.as_str(), "id" | "label" | "after"))
        {
            return Err(ApiError::invalid_request(format!(
                "items[{index}] 含未知字段：{key}"
            )));
        }
        let id = map
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| ApiError::invalid_request(format!("items[{index}].id 不能为空")))?;
        if id.chars().count() > MAX_ID_CHARS || id.chars().any(char::is_control) {
            return Err(ApiError::invalid_request(format!(
                "items[{index}].id 非法或超过 {MAX_ID_CHARS} 字符"
            )));
        }
        if !seen.insert(id.to_string()) {
            return Err(ApiError::invalid_request(format!(
                "items[{index}].id 重复：{id}"
            )));
        }
        let label = map.get("label").and_then(Value::as_str).ok_or_else(|| {
            ApiError::invalid_request(format!("items[{index}].label 必须是字符串"))
        })?;
        if label.chars().count() > MAX_LABEL_CHARS || label.chars().any(char::is_control) {
            return Err(ApiError::invalid_request(format!(
                "items[{index}].label 不能含控制字符且最多 {MAX_LABEL_CHARS} 字符"
            )));
        }
        let after = match map.get("after") {
            Some(Value::Null) | None => None,
            Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
            _ => {
                return Err(ApiError::invalid_request(format!(
                    "items[{index}].after 必须是 path_hash 字符串或 null"
                )));
            }
        };
        items.push(Divider {
            id: id.to_string(),
            label: label.to_string(),
            after,
        });
    }
    Ok(items)
}

fn active_path_hashes(state: &AppState) -> HashSet<String> {
    state
        .mods_in_active_order()
        .into_iter()
        .map(|item| item.path_hash)
        .collect()
}

fn validate_after(items: &[Divider], active: &HashSet<String>) -> Result<(), ApiError> {
    for (index, item) in items.iter().enumerate() {
        if let Some(after) = &item.after
            && !active.contains(after)
        {
            return Err(ApiError::invalid_request(format!(
                "items[{index}].after 必须属于当前激活列表"
            )));
        }
    }
    Ok(())
}

/// `GET /api/mods/dividers`：只读返回已保存的分隔线。
pub async fn get(State(state): State<AppState>) -> Result<Json<DividerList>, ApiError> {
    let paths = state.paths().clone();
    let items = tokio::task::spawn_blocking(move || {
        let settings = SettingsStore::new(paths)
            .load_read_only()
            .map_err(|_| ApiError::internal("读取分隔线失败"))?;
        Ok::<_, ApiError>(
            settings
                .active_mods_dividers
                .iter()
                .filter_map(parse_stored)
                .collect::<Vec<_>>(),
        )
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取分隔线失败：{error}")))??;
    Ok(Json(DividerList { items }))
}

/// `PUT /api/mods/dividers`：整份替换分隔线并写回 `settings.json`。
pub async fn put(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<DividerList>, ApiError> {
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.clone().unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }
    if state.tasks().iter().any(|task| !task.status.is_terminal()) {
        return Err(ApiError::conflict("有任务正在运行，暂不能修改分隔线"));
    }
    let items = parse_request(&body)?;
    validate_after(&items, &active_path_hashes(&state))?;
    let paths = state.paths().clone();
    let saved = items.clone();
    tokio::task::spawn_blocking(move || {
        let store = SettingsStore::new(paths);
        let mut settings = store
            .load_read_only()
            .map_err(|_| ApiError::internal("读取设置失败"))?;
        settings.active_mods_dividers = saved
            .iter()
            .map(|item| {
                let mut map = Map::new();
                map.insert("id".to_string(), Value::String(item.id.clone()));
                map.insert("label".to_string(), Value::String(item.label.clone()));
                map.insert(
                    "after".to_string(),
                    item.after.clone().map(Value::String).unwrap_or(Value::Null),
                );
                Value::Object(map)
            })
            .collect();
        store
            .save_with_backup(&settings)
            .map_err(|_| ApiError::internal("保存分隔线失败"))
    })
    .await
    .map_err(|_| ApiError::internal("保存分隔线失败"))??;
    Ok(Json(DividerList { items }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_request_rejects_duplicate_ids_and_bad_label() {
        let dup = json!({"items":[
            {"id":"a","label":"一","after":null},
            {"id":"a","label":"二","after":null}
        ]});
        assert!(parse_request(&dup).is_err());
        let long_label = "x".repeat(81);
        let long = json!({"items":[{"id":"a","label":long_label,"after":null}]});
        assert!(parse_request(&long).is_err());
        let ok = json!({"items":[{"id":"a","label":"中文分隔线","after":null}]});
        let parsed = parse_request(&ok).expect("合法分隔线");
        assert_eq!(parsed[0].label, "中文分隔线");
    }

    #[test]
    fn validate_after_requires_active_hash() {
        let active: HashSet<String> = ["h1".to_string()].into_iter().collect();
        let ok = vec![Divider {
            id: "a".into(),
            label: "x".into(),
            after: Some("h1".into()),
        }];
        assert!(validate_after(&ok, &active).is_ok());
        let bad = vec![Divider {
            id: "a".into(),
            label: "x".into(),
            after: Some("missing".into()),
        }];
        assert!(validate_after(&bad, &active).is_err());
    }
}
