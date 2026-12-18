//! `/api/mods/relations`：选中模组的依赖 / 被依赖 / 同联动集 / 参考翻译线索（ADR 0040 D4）。
//!
//! 纯只读：从当前扫描快照与 aux 联动归属装配条目，调用 core 纯函数计算；
//! 响应只含 `path_hash`，不回显名称、路径或 About 正文。

use axum::Json;
use axum::extract::{Query, State};
use riman_core::{AuxStore, ModRelations, ModType, RelationEntry, compute_relations};
use serde::Deserialize;

use crate::error::ApiError;
use crate::mods_groups::AuxMembership;
use crate::state::AppState;

#[derive(Debug, Default, Deserialize)]
pub struct RelationsQuery {
    pub id: Option<String>,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

pub async fn get(
    State(state): State<AppState>,
    Query(query): Query<RelationsQuery>,
) -> Result<Json<ModRelations>, ApiError> {
    let id = query.id.unwrap_or_default();
    if !valid_id(&id) {
        return Err(ApiError::invalid_request("id 参数缺失或包含非法字符"));
    }
    let mods = state.mods();
    if !mods.iter().any(|item| item.path_hash == id) {
        return Err(ApiError::not_found("没有匹配的模组"));
    }
    let db_path = state.paths().dbs_dir().join("aux.db");
    let relations = tokio::task::spawn_blocking(move || {
        let membership = if db_path.is_file() {
            AuxStore::open_read_only(&db_path)
                .map(|store| AuxMembership::from_store(&store))
                .unwrap_or_default()
        } else {
            AuxMembership::default()
        };
        let entries: Vec<RelationEntry> = mods
            .iter()
            .map(|item| {
                let package_id = item
                    .package_id()
                    .map(|package| package.as_str().to_string());
                let (dependency_ids, alternative_package_ids) = match item.about.as_ref() {
                    Some(about) => {
                        let mut primaries = Vec::new();
                        let mut alternatives = Vec::new();
                        for dependency in &about.rules.dependencies {
                            primaries.push(dependency.package_id.as_str().to_string());
                            for alternative in &dependency.alternative_package_ids {
                                alternatives.push(alternative.as_str().to_string());
                            }
                        }
                        (primaries, alternatives)
                    }
                    None => (Vec::new(), Vec::new()),
                };
                let key = item.path.to_string_lossy();
                RelationEntry {
                    path_hash: item.path_hash.clone(),
                    name: item.name().to_string(),
                    package_id,
                    dependency_ids,
                    alternative_package_ids,
                    link_id: membership.link_by_path.get(key.as_ref()).copied(),
                    official: matches!(item.mod_type, ModType::Ludeon),
                    valid: item.valid,
                }
            })
            .collect();
        compute_relations(&entries, &id)
    })
    .await
    .map_err(|error| ApiError::internal(format!("计算模组关系失败：{error}")))?
    .ok_or_else(|| ApiError::not_found("没有匹配的模组"))?;
    Ok(Json(relations))
}
