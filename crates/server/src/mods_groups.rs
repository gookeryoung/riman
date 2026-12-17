//! 模组分组、联动与标签管理端点（ADR 0031 D3 / D4、ADR 0032 D7）。
//!
//! 三张 Rust 专属表（`mod_groups` / `mod_group_members` / `mod_links`）都在
//! `dbs/aux.db`；不写 `ModsConfig.xml`、不参与排序计算（H7 / H8）。
//! 读端点对缺失 / 打不开的 aux.db 回落空列表，写端点先过只读守卫（409）。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path as FsPath, PathBuf};

use axum::Json;
use axum::extract::{Path, State};
use rimsort_core::{AuxStore, ListedMod};
use serde::Serialize;
use serde_json::Value;

use crate::error::ApiError;
use crate::mods_delete::is_official_expansion;
use crate::state::AppState;

const MAX_GROUP_NAME_CHARS: usize = 40;

#[derive(Debug, Serialize)]
pub struct GroupItem {
    pub id: i64,
    pub name: String,
    pub color: Option<String>,
    pub sort_order: i64,
    pub count: usize,
}

#[derive(Debug, Serialize)]
pub struct GroupList {
    pub items: Vec<GroupItem>,
}

#[derive(Debug, Serialize)]
pub struct GroupDeleted {
    pub deleted: bool,
}

#[derive(Debug, Serialize)]
pub struct Updated {
    pub updated: usize,
}

#[derive(Debug, Serialize)]
pub struct LinkItem {
    pub link_id: i64,
    pub ids: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct LinkList {
    pub items: Vec<LinkItem>,
}

#[derive(Debug, Serialize)]
pub struct TagItem {
    pub tag: String,
    pub count: usize,
}

#[derive(Debug, Serialize)]
pub struct TagList {
    pub items: Vec<TagItem>,
}

#[derive(Debug, Serialize)]
pub struct TagRenamed {
    pub renamed: usize,
}

#[derive(Debug, Serialize)]
pub struct TagDeleted {
    pub deleted: usize,
}

/// 本次请求的扫描结果索引（`state.mods()` 快照）。
struct Scanned {
    mods: Vec<ListedMod>,
    by_hash: HashMap<String, usize>,
    hash_by_path: HashMap<String, String>,
}

impl Scanned {
    fn load(state: &AppState) -> Self {
        let mods = state.mods();
        let mut by_hash = HashMap::with_capacity(mods.len());
        let mut hash_by_path = HashMap::with_capacity(mods.len());
        for (index, item) in mods.iter().enumerate() {
            by_hash.insert(item.path_hash.clone(), index);
            hash_by_path.insert(path_key(item), item.path_hash.clone());
        }
        Self {
            mods,
            by_hash,
            hash_by_path,
        }
    }

    fn item(&self, path_hash: &str) -> Option<&ListedMod> {
        self.by_hash.get(path_hash).map(|index| &self.mods[*index])
    }
}

fn path_key(item: &ListedMod) -> String {
    item.path.to_string_lossy().into_owned()
}

fn aux_db_path(state: &AppState) -> PathBuf {
    state.paths().dbs_dir().join("aux.db")
}

fn ensure_writable(state: &AppState) -> Result<(), ApiError> {
    let health = state.settings_health();
    if health.read_only {
        let reason = health.reason.clone().unwrap_or_default();
        return Err(ApiError::conflict(format!("设置处于只读模式：{reason}")));
    }
    Ok(())
}

fn aux_error(error: rimsort_core::DbError) -> ApiError {
    tracing::warn!(%error, "读写 aux 元数据失败");
    ApiError::internal("读写 aux 元数据失败")
}

/// 只读打开已存在的 aux.db；文件缺失或打不开返回 `None`（读端点回落空列表）。
fn open_read(db_path: &FsPath) -> Option<AuxStore> {
    if !db_path.is_file() {
        return None;
    }
    AuxStore::open_read_only(db_path).ok()
}

fn parse_object<'a>(
    body: &'a Value,
    allowed: &[&str],
) -> Result<&'a serde_json::Map<String, Value>, ApiError> {
    let Some(object) = body.as_object() else {
        return Err(ApiError::invalid_request("请求体必须是 JSON 对象"));
    };
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(ApiError::invalid_request(format!("未知字段：{key}")));
    }
    Ok(object)
}

fn valid_hex_color(raw: &str) -> bool {
    raw.len() == 7 && raw.starts_with('#') && raw[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn parse_group_name(value: Option<&Value>) -> Result<String, ApiError> {
    let Some(Value::String(raw)) = value else {
        return Err(ApiError::invalid_request("name 必须是字符串"));
    };
    let name = raw.trim();
    if name.is_empty() {
        return Err(ApiError::invalid_request("name 不能为空"));
    }
    if name.chars().count() > MAX_GROUP_NAME_CHARS {
        return Err(ApiError::invalid_request(format!(
            "name 不能超过 {MAX_GROUP_NAME_CHARS} 个字符"
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(ApiError::invalid_request("name 不能包含控制字符"));
    }
    Ok(name.to_string())
}

fn parse_group_color(value: &Value) -> Result<Option<String>, ApiError> {
    match value {
        Value::Null => Ok(None),
        Value::String(text) if valid_hex_color(text) => Ok(Some(text.clone())),
        _ => Err(ApiError::invalid_request("color 必须是 #rrggbb 或 null")),
    }
}

/// 解析 `ids`（`path_hash` 数组）：非空、字符串、去重保序。
fn parse_ids(value: Option<&Value>) -> Result<Vec<String>, ApiError> {
    let Some(Value::Array(items)) = value else {
        return Err(ApiError::invalid_request("ids 必须是字符串数组"));
    };
    if items.is_empty() {
        return Err(ApiError::invalid_request("ids 不能为空"));
    }
    let mut out: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        let Some(text) = item.as_str() else {
            return Err(ApiError::invalid_request("ids 必须是字符串数组"));
        };
        if text.is_empty() {
            return Err(ApiError::invalid_request("ids 不能包含空字符串"));
        }
        if !out.iter().any(|existing| existing == text) {
            out.push(text.to_string());
        }
    }
    Ok(out)
}

/// 把 `path_hash` 映射成 aux.db 里的 `path`；未知 id 或（`forbid_official` 时）官方内容 → 400。
fn resolve_targets(
    scanned: &Scanned,
    ids: &[String],
    forbid_official: bool,
) -> Result<Vec<String>, ApiError> {
    let mut paths = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(item) = scanned.item(id) else {
            return Err(ApiError::invalid_request(format!("未知的模组 id：{id}")));
        };
        if forbid_official && is_official_expansion(item) {
            return Err(ApiError::invalid_request(format!(
                "官方内容（本体与 DLC）不能加入分组或联动：{id}"
            )));
        }
        paths.push(path_key(item));
    }
    Ok(paths)
}

fn scanned_paths(scanned: &Scanned) -> HashSet<String> {
    scanned.mods.iter().map(path_key).collect()
}

fn group_items(store: &AuxStore, scanned: &Scanned) -> Result<Vec<GroupItem>, ApiError> {
    let groups = store.groups().map_err(aux_error)?;
    let memberships = store.group_memberships().map_err(aux_error)?;
    let current = scanned_paths(scanned);
    let mut counts: HashMap<i64, usize> = HashMap::new();
    for (path, group_id) in memberships {
        if current.contains(&path) {
            *counts.entry(group_id).or_insert(0) += 1;
        }
    }
    Ok(groups
        .into_iter()
        .map(|group| GroupItem {
            count: counts.get(&group.id).copied().unwrap_or(0),
            id: group.id,
            name: group.name,
            color: group.color_hex,
            sort_order: group.sort_order,
        })
        .collect())
}

fn link_snapshot(store: &AuxStore, scanned: &Scanned) -> Result<Vec<LinkItem>, ApiError> {
    let rows = store.mod_links().map_err(aux_error)?;
    let mut sets: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for (path, link_id) in rows {
        if let Some(hash) = scanned.hash_by_path.get(&path) {
            sets.entry(link_id).or_default().push(hash.clone());
        }
    }
    Ok(sets
        .into_iter()
        .filter(|(_, ids)| ids.len() >= 2)
        .map(|(link_id, mut ids)| {
            ids.sort();
            LinkItem { link_id, ids }
        })
        .collect())
}

fn tag_snapshot(store: &AuxStore) -> Result<Vec<TagItem>, ApiError> {
    let refs = store.tag_refs().map_err(aux_error)?;
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for (tag, _path) in refs {
        *counts.entry(tag).or_insert(0) += 1;
    }
    Ok(counts
        .into_iter()
        .map(|(tag, count)| TagItem { tag, count })
        .collect())
}

/// 列表契约（`ModSummary.group_id` / `link_id`、`group` 过滤与 `group` 排序）用到的映射（ADR 0031 D6）。
/// 键是 aux.db 里的 `path`（模组相对 / 绝对路径字符串）。
#[derive(Debug, Default, Clone)]
pub(crate) struct AuxMembership {
    /// `path` → 分组 id。
    pub group_by_path: HashMap<String, i64>,
    /// `path` → 联动集 id。
    pub link_by_path: HashMap<String, i64>,
    /// 分组 id → `sort_order`。
    pub group_order: HashMap<i64, i64>,
}

impl AuxMembership {
    /// 从已打开的 aux 连接读全表；任一查询失败按空映射处理（不使列表失败）。
    pub(crate) fn from_store(store: &AuxStore) -> Self {
        let mut membership = Self::default();
        if let Ok(groups) = store.groups() {
            membership.group_order = groups
                .into_iter()
                .map(|group| (group.id, group.sort_order))
                .collect();
        }
        if let Ok(rows) = store.group_memberships() {
            membership.group_by_path = rows.into_iter().collect();
        }
        if let Ok(rows) = store.mod_links() {
            membership.link_by_path = rows.into_iter().collect();
        }
        membership
    }
}

// ---- 分组端点 ----

/// `GET /api/groups`：全部分组及成员数（`count` 只计当前扫描到的模组）。
pub async fn list_groups(State(state): State<AppState>) -> Result<Json<GroupList>, ApiError> {
    let db_path = aux_db_path(&state);
    let scanned = Scanned::load(&state);
    let items = tokio::task::spawn_blocking(move || match open_read(&db_path) {
        Some(store) => group_items(&store, &scanned).unwrap_or_else(|error| {
            tracing::warn!(?error, "读取分组失败");
            Vec::new()
        }),
        None => Vec::new(),
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取分组失败：{error}")))?;
    Ok(Json(GroupList { items }))
}

/// `POST /api/groups`：新建分组（名称唯一，`sort_order = max + 1`）。
pub async fn create_group(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<GroupItem>, ApiError> {
    ensure_writable(&state)?;
    let object = parse_object(&body, &["name", "color"])?;
    let name = parse_group_name(object.get("name"))?;
    let color = match object.get("color") {
        None => None,
        Some(value) => parse_group_color(value)?,
    };
    let db_path = aux_db_path(&state);
    let item = tokio::task::spawn_blocking(move || -> Result<GroupItem, ApiError> {
        let store = AuxStore::open(&db_path).map_err(aux_error)?;
        let existing = store.groups().map_err(aux_error)?;
        if existing.iter().any(|group| group.name == name) {
            return Err(ApiError::invalid_request(format!("分组名称已存在：{name}")));
        }
        let group = match store.create_group(&name, color.as_deref()) {
            Ok(group) => group,
            Err(error) => {
                let duplicate = store
                    .groups()
                    .map(|groups| groups.iter().any(|group| group.name == name))
                    .unwrap_or(false);
                if duplicate {
                    return Err(ApiError::invalid_request(format!("分组名称已存在：{name}")));
                }
                return Err(aux_error(error));
            }
        };
        Ok(GroupItem {
            id: group.id,
            name: group.name,
            color: group.color_hex,
            sort_order: group.sort_order,
            count: 0,
        })
    })
    .await
    .map_err(|error| ApiError::internal(format!("保存分组失败：{error}")))??;
    Ok(Json(item))
}

/// `PATCH /api/groups/{id}`：改名称 / 颜色（至少一个字段；`color: null` 清除颜色）。
pub async fn update_group(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Result<Json<GroupItem>, ApiError> {
    ensure_writable(&state)?;
    let object = parse_object(&body, &["name", "color"])?;
    let name = match object.get("name") {
        Some(value) => Some(parse_group_name(Some(value))?),
        None => None,
    };
    let color = match object.get("color") {
        Some(value) => Some(parse_group_color(value)?),
        None => None,
    };
    if name.is_none() && color.is_none() {
        return Err(ApiError::invalid_request("至少提供 name 或 color 之一"));
    }
    let db_path = aux_db_path(&state);
    let scanned = Scanned::load(&state);
    let item = tokio::task::spawn_blocking(move || -> Result<GroupItem, ApiError> {
        let store = AuxStore::open(&db_path).map_err(aux_error)?;
        let groups = store.groups().map_err(aux_error)?;
        if !groups.iter().any(|group| group.id == id) {
            return Err(ApiError::not_found(format!("没有 id = {id} 的分组")));
        }
        if let Some(name) = &name {
            if groups
                .iter()
                .any(|group| group.id != id && &group.name == name)
            {
                return Err(ApiError::invalid_request(format!("分组名称已存在：{name}")));
            }
        }
        let updated = store
            .update_group(
                id,
                name.as_deref(),
                color.as_ref().map(|value| value.as_deref()),
            )
            .map_err(aux_error)?;
        let Some(group) = updated else {
            return Err(ApiError::not_found(format!("没有 id = {id} 的分组")));
        };
        let memberships = store.group_memberships().map_err(aux_error)?;
        let current = scanned_paths(&scanned);
        let count = memberships
            .iter()
            .filter(|(path, group_id)| *group_id == id && current.contains(path))
            .count();
        Ok(GroupItem {
            id: group.id,
            name: group.name,
            color: group.color_hex,
            sort_order: group.sort_order,
            count,
        })
    })
    .await
    .map_err(|error| ApiError::internal(format!("保存分组失败：{error}")))??;
    Ok(Json(item))
}

/// `DELETE /api/groups/{id}`：删除分组，成员归属随之删除（成员变未分组）。
pub async fn delete_group(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<GroupDeleted>, ApiError> {
    ensure_writable(&state)?;
    let db_path = aux_db_path(&state);
    let removed = tokio::task::spawn_blocking(move || -> Result<bool, ApiError> {
        let store = AuxStore::open(&db_path).map_err(aux_error)?;
        store.delete_group(id).map_err(aux_error)
    })
    .await
    .map_err(|error| ApiError::internal(format!("删除分组失败：{error}")))??;
    if !removed {
        return Err(ApiError::not_found(format!("没有 id = {id} 的分组")));
    }
    Ok(Json(GroupDeleted { deleted: true }))
}

/// `PUT /api/groups/order`：按 `ids` 重排；未列出的现存组按原相对顺序追加在后。
pub async fn reorder_groups(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<GroupList>, ApiError> {
    ensure_writable(&state)?;
    let object = parse_object(&body, &["ids"])?;
    let Some(Value::Array(raw_ids)) = object.get("ids") else {
        return Err(ApiError::invalid_request("ids 必须是整数数组"));
    };
    let mut ids: Vec<i64> = Vec::with_capacity(raw_ids.len());
    for raw in raw_ids {
        let Some(value) = raw.as_i64() else {
            return Err(ApiError::invalid_request("ids 必须是整数数组"));
        };
        if ids.contains(&value) {
            return Err(ApiError::invalid_request(format!(
                "ids 含重复分组：{value}"
            )));
        }
        ids.push(value);
    }
    let db_path = aux_db_path(&state);
    let scanned = Scanned::load(&state);
    let items = tokio::task::spawn_blocking(move || -> Result<Vec<GroupItem>, ApiError> {
        let store = AuxStore::open(&db_path).map_err(aux_error)?;
        let existing = store.groups().map_err(aux_error)?;
        if let Some(missing) = ids
            .iter()
            .find(|id| !existing.iter().any(|group| group.id == **id))
        {
            return Err(ApiError::not_found(format!("没有 id = {missing} 的分组")));
        }
        store.reorder_groups(&ids).map_err(aux_error)?;
        group_items(&store, &scanned)
    })
    .await
    .map_err(|error| ApiError::internal(format!("保存分组顺序失败：{error}")))??;
    Ok(Json(GroupList { items }))
}

/// `POST /api/mods/group`：批量设组（`group_id: null` 清除归属）；返回去重后的有效 id 数。
pub async fn set_mod_group(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<Updated>, ApiError> {
    ensure_writable(&state)?;
    let object = parse_object(&body, &["ids", "group_id"])?;
    let ids = parse_ids(object.get("ids"))?;
    let group_value = object
        .get("group_id")
        .ok_or_else(|| ApiError::invalid_request("缺少 group_id"))?;
    let group_id = match group_value {
        Value::Null => None,
        value => match value.as_i64() {
            Some(id) => Some(id),
            None => return Err(ApiError::invalid_request("group_id 必须是整数或 null")),
        },
    };
    let scanned = Scanned::load(&state);
    let paths = resolve_targets(&scanned, &ids, true)?;
    let db_path = aux_db_path(&state);
    let updated = tokio::task::spawn_blocking(move || -> Result<usize, ApiError> {
        let store = AuxStore::open(&db_path).map_err(aux_error)?;
        if let Some(group_id) = group_id {
            let groups = store.groups().map_err(aux_error)?;
            if !groups.iter().any(|group| group.id == group_id) {
                return Err(ApiError::not_found(format!("没有 id = {group_id} 的分组")));
            }
        }
        store.set_mod_group(&paths, group_id).map_err(aux_error)
    })
    .await
    .map_err(|error| ApiError::internal(format!("保存分组归属失败：{error}")))??;
    Ok(Json(Updated { updated }))
}

// ---- 联动端点 ----

/// `GET /api/mod-links`：当前扫描到的模组组成的联动集（按 `link_id` 排序）。
pub async fn list_mod_links(State(state): State<AppState>) -> Result<Json<LinkList>, ApiError> {
    let db_path = aux_db_path(&state);
    let scanned = Scanned::load(&state);
    let items = tokio::task::spawn_blocking(move || match open_read(&db_path) {
        Some(store) => link_snapshot(&store, &scanned).unwrap_or_else(|error| {
            tracing::warn!(?error, "读取联动失败");
            Vec::new()
        }),
        None => Vec::new(),
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取联动失败：{error}")))?;
    Ok(Json(LinkList { items }))
}

/// `POST /api/mod-links`：把所选模组设为同一联动集（并入既有集合，取最小既有 `link_id`）。
pub async fn link_mods(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<LinkList>, ApiError> {
    ensure_writable(&state)?;
    let object = parse_object(&body, &["ids"])?;
    let ids = parse_ids(object.get("ids"))?;
    if ids.len() < 2 {
        return Err(ApiError::invalid_request("联动至少需要 2 个不同的模组"));
    }
    let scanned = Scanned::load(&state);
    let paths = resolve_targets(&scanned, &ids, true)?;
    let db_path = aux_db_path(&state);
    let items = tokio::task::spawn_blocking(move || -> Result<Vec<LinkItem>, ApiError> {
        let store = AuxStore::open(&db_path).map_err(aux_error)?;
        store.link_mods(&paths).map_err(aux_error)?;
        link_snapshot(&store, &scanned)
    })
    .await
    .map_err(|error| ApiError::internal(format!("保存联动失败：{error}")))??;
    Ok(Json(LinkList { items }))
}

/// `POST /api/mod-links/unlink`：解除所选模组的联动；剩余不足 2 个成员的集合清除。
pub async fn unlink_mods(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<LinkList>, ApiError> {
    ensure_writable(&state)?;
    let object = parse_object(&body, &["ids"])?;
    let ids = parse_ids(object.get("ids"))?;
    let scanned = Scanned::load(&state);
    let paths = resolve_targets(&scanned, &ids, false)?;
    let db_path = aux_db_path(&state);
    let items = tokio::task::spawn_blocking(move || -> Result<Vec<LinkItem>, ApiError> {
        let store = AuxStore::open(&db_path).map_err(aux_error)?;
        store.unlink_mods(&paths).map_err(aux_error)?;
        link_snapshot(&store, &scanned)
    })
    .await
    .map_err(|error| ApiError::internal(format!("解除联动失败：{error}")))??;
    Ok(Json(LinkList { items }))
}

// ---- 标签管理端点（ADR 0032 D7）----

/// `GET /api/tags`：全部标签及关联模组数。
pub async fn list_tags(State(state): State<AppState>) -> Result<Json<TagList>, ApiError> {
    let db_path = aux_db_path(&state);
    let items = tokio::task::spawn_blocking(move || match open_read(&db_path) {
        Some(store) => tag_snapshot(&store).unwrap_or_else(|error| {
            tracing::warn!(?error, "读取标签失败");
            Vec::new()
        }),
        None => Vec::new(),
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取标签失败：{error}")))?;
    Ok(Json(TagList { items }))
}

/// `POST /api/tags/rename`：重命名标签（`to` 去空白转小写；已存在则合并去重）。
pub async fn rename_tag(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<TagRenamed>, ApiError> {
    ensure_writable(&state)?;
    let object = parse_object(&body, &["from", "to"])?;
    let Some(Value::String(from)) = object.get("from") else {
        return Err(ApiError::invalid_request("from 必须是字符串"));
    };
    let Some(Value::String(to)) = object.get("to") else {
        return Err(ApiError::invalid_request("to 必须是字符串"));
    };
    if from.trim().is_empty() {
        return Err(ApiError::invalid_request("from 不能为空"));
    }
    if to.trim().is_empty() {
        return Err(ApiError::invalid_request("to 不能为空"));
    }
    let from = from.clone();
    let to = to.clone();
    let db_path = aux_db_path(&state);
    let renamed = tokio::task::spawn_blocking(move || -> Result<usize, ApiError> {
        let store = AuxStore::open(&db_path).map_err(aux_error)?;
        store.rename_tag(&from, &to).map_err(aux_error)
    })
    .await
    .map_err(|error| ApiError::internal(format!("重命名标签失败：{error}")))??;
    Ok(Json(TagRenamed { renamed }))
}

/// `POST /api/tags/delete`：删除标签及其全部引用；`deleted` 为删除的引用数。
pub async fn delete_tag(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<TagDeleted>, ApiError> {
    ensure_writable(&state)?;
    let object = parse_object(&body, &["tag"])?;
    let Some(Value::String(tag)) = object.get("tag") else {
        return Err(ApiError::invalid_request("tag 必须是字符串"));
    };
    if tag.trim().is_empty() {
        return Err(ApiError::invalid_request("tag 不能为空"));
    }
    let tag = tag.clone();
    let db_path = aux_db_path(&state);
    let deleted = tokio::task::spawn_blocking(move || -> Result<usize, ApiError> {
        let store = AuxStore::open(&db_path).map_err(aux_error)?;
        store.delete_tag(&tag).map_err(aux_error)
    })
    .await
    .map_err(|error| ApiError::internal(format!("删除标签失败：{error}")))??;
    Ok(Json(TagDeleted { deleted }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_group_name_trims_and_validates() {
        assert_eq!(
            parse_group_name(Some(&json!("  界面  "))).expect("合法"),
            "界面"
        );
        assert!(parse_group_name(Some(&json!("   "))).is_err());
        assert!(parse_group_name(Some(&json!(1))).is_err());
        assert!(parse_group_name(None).is_err());
        let long = "字".repeat(41);
        assert!(parse_group_name(Some(&json!(long))).is_err());
        let ok = "字".repeat(40);
        assert!(parse_group_name(Some(&json!(ok))).is_ok());
    }

    #[test]
    fn parse_group_color_accepts_hex_or_null() {
        assert_eq!(
            parse_group_color(&json!("#4c9aff")).expect("颜色"),
            Some("#4c9aff".to_string())
        );
        assert_eq!(parse_group_color(&json!(null)).expect("空色"), None);
        assert!(parse_group_color(&json!("4c9aff")).is_err());
        assert!(parse_group_color(&json!("#4c9af")).is_err());
        assert!(parse_group_color(&json!(123)).is_err());
    }

    #[test]
    fn parse_ids_requires_non_empty_unique_strings() {
        assert_eq!(
            parse_ids(Some(&json!(["a", "b", "a"]))).expect("合法"),
            vec!["a".to_string(), "b".to_string()]
        );
        assert!(parse_ids(Some(&json!([]))).is_err());
        assert!(parse_ids(Some(&json!(["a", 1]))).is_err());
        assert!(parse_ids(Some(&json!([""]))).is_err());
        assert!(parse_ids(None).is_err());
    }

    #[test]
    fn parse_object_rejects_unknown_fields() {
        let ok = json!({"name": "x"});
        assert!(parse_object(&ok, &["name", "color"]).is_ok());
        let extra = json!({"name": "x", "sort_order": 0});
        assert!(parse_object(&extra, &["name", "color"]).is_err());
        assert!(parse_object(&json!([]), &["name"]).is_err());
    }
}
