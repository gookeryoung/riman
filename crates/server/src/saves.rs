//! 只读存档视图（ADR 0039 D5–D8）。
//!
//! `GET /api/saves` 扫描当前实例 `config_folder` 父目录下的 `Saves/*.rws`，
//! 每个文件只读最多 8 MiB 的 `<meta>` 前缀；`GET /api/saves/detail` 按当前
//! 模组扫描结果给出四组分类与可应用的 `active_order`。不写 `.rws`、不返回绝对路径。

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use riman_core::{ListedMod, SaveMeta, parse_save_meta};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::state::AppState;

/// 单个存档只读前缀上限（与 ADR 0012 / `mods_compare` 一致）。
const MAX_META_BYTES: u64 = 8 * 1024 * 1024;
/// 存档列表最多返回条数。
const MAX_SAVES: usize = 200;

/// 列表项（不含绝对路径、不含 `<game>` 正文）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SaveListItem {
    pub id: String,
    pub name: String,
    pub colony: String,
    pub modified_at: i64,
    pub size: u64,
    pub game_version: Option<String>,
    pub mod_count: usize,
}

/// `GET /api/saves` 响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SaveListResponse {
    pub available: bool,
    pub items: Vec<SaveListItem>,
}

/// 存档模组相对当前列表的分组。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveModGroup {
    Same,
    OrderChanged,
    Disabled,
    Missing,
}

/// 详情里的单个存档模组条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SaveModItem {
    pub package_id: String,
    pub name: String,
    pub path_hash: Option<String>,
    pub group: SaveModGroup,
    pub invalid: bool,
}

/// `GET /api/saves/detail` 响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SaveDetail {
    pub id: String,
    pub name: String,
    pub colony: String,
    pub modified_at: i64,
    pub size: u64,
    pub game_version: Option<String>,
    pub mod_count: usize,
    pub mods: Vec<SaveModItem>,
    pub active_order: Vec<String>,
    pub extra_active_count: usize,
}

#[derive(Debug, Deserialize)]
pub struct SaveDetailQuery {
    pub id: Option<String>,
}

pub(crate) fn saves_dir(state: &AppState) -> Option<PathBuf> {
    let instance = state.instance()?;
    if instance.config_folder.as_os_str().is_empty() {
        return None;
    }
    instance
        .config_folder
        .parent()
        .map(|parent| parent.join("Saves"))
}

/// `id` 必须是纯 `.rws` 文件名：拒绝路径分隔符、`..`、控制字符与非法扩展名。
fn valid_save_id(id: &str) -> bool {
    if id.is_empty() || id == "." || id == ".." || id.contains("..") {
        return false;
    }
    if id.chars().any(|ch| {
        ch.is_control() || matches!(ch, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
    }) {
        return false;
    }
    Path::new(id)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rws"))
}

fn name_from_id(id: &str) -> String {
    Path::new(id)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(id)
        .to_string()
}

fn colony_from_name(name: &str) -> String {
    name.strip_suffix(" (Permadeath)")
        .unwrap_or(name)
        .to_string()
}

fn modified_secs(modified: Result<SystemTime, std::io::Error>) -> Option<i64> {
    let time = modified.ok()?;
    Some(match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_secs()).unwrap_or(i64::MAX),
        Err(_) => 0,
    })
}

fn read_prefix(path: &Path) -> std::io::Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    std::io::Read::take(file, MAX_META_BYTES).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn list_item(id: String, meta: &SaveMeta, modified_at: i64, size: u64) -> SaveListItem {
    let name = name_from_id(&id);
    let colony = colony_from_name(&name);
    SaveListItem {
        id,
        name,
        colony,
        modified_at,
        size,
        game_version: meta.game_version.clone(),
        mod_count: meta.mod_ids.len(),
    }
}

/// 扫描 Saves 目录；目录不存在 / 不可读返回 `None`（HTTP 层转成 `available=false`）。
fn scan_saves(dir: &Path) -> Option<Vec<SaveListItem>> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() || file_type.is_symlink() {
            continue;
        }
        let Ok(id) = entry.file_name().into_string() else {
            continue;
        };
        if !valid_save_id(&id) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let Some(modified_at) = modified_secs(metadata.modified()) else {
            continue;
        };
        candidates.push((id, modified_at, metadata.len(), entry.path()));
    }
    candidates.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let mut items = Vec::new();
    for (id, modified_at, size, path) in candidates {
        if items.len() >= MAX_SAVES {
            break;
        }
        let Ok(bytes) = read_prefix(&path) else {
            continue;
        };
        let Ok(meta) = parse_save_meta(&bytes, Path::new(&id)) else {
            continue;
        };
        items.push(list_item(id, &meta, modified_at, size));
    }
    Some(items)
}

/// `GET /api/saves`：列出当前实例的顶层 `.rws` 存档（只读、有界、跳过损坏项）。
pub async fn list_saves(State(state): State<AppState>) -> Result<Json<SaveListResponse>, ApiError> {
    let dir = saves_dir(&state);
    let result = match dir {
        Some(dir) => tokio::task::spawn_blocking(move || scan_saves(&dir))
            .await
            .unwrap_or(None),
        None => None,
    };
    let (available, items) = match result {
        Some(items) => (true, items),
        None => (false, Vec::new()),
    };
    Ok(Json(SaveListResponse { available, items }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DetailFailure {
    NotFound,
    Unprocessable,
    Io,
}

fn read_save_file(dir: &Path, id: &str) -> Result<(SaveMeta, i64, u64), DetailFailure> {
    let path = dir.join(id);
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(DetailFailure::NotFound);
        }
        Err(_) => return Err(DetailFailure::Io),
    };
    if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
        return Err(DetailFailure::NotFound);
    }
    let modified_at = modified_secs(metadata.modified()).ok_or(DetailFailure::Io)?;
    let size = metadata.len();
    let bytes = match read_prefix(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(DetailFailure::NotFound);
        }
        Err(_) => return Err(DetailFailure::Io),
    };
    let meta = parse_save_meta(&bytes, Path::new(id)).map_err(|_| DetailFailure::Unprocessable)?;
    Ok((meta, modified_at, size))
}

struct BuiltMod {
    item: SaveModItem,
    valid_path: Option<PathBuf>,
    active: bool,
}

fn pick_name(installed: Option<&ListedMod>, saved: Option<&str>, package_id: &str) -> String {
    if let Some(mod_item) = installed {
        let name = mod_item.name().trim();
        if !name.is_empty() {
            return name.to_string();
        }
    }
    if let Some(name) = saved.map(str::trim).filter(|name| !name.is_empty()) {
        return name.to_string();
    }
    package_id.to_string()
}

fn build_detail(
    id: String,
    meta: SaveMeta,
    modified_at: i64,
    size: u64,
    mods: &[ListedMod],
    active: &[PathBuf],
) -> SaveDetail {
    let name = name_from_id(&id);
    let colony = colony_from_name(&name);
    let mod_count = meta.mod_ids.len();
    let active_paths: HashSet<PathBuf> = active.iter().cloned().collect();

    let mut valid_by_id: HashMap<String, Vec<&ListedMod>> = HashMap::new();
    let mut invalid_by_id: HashMap<String, Vec<&ListedMod>> = HashMap::new();
    for mod_item in mods {
        let Some(package_id) = mod_item.package_id() else {
            continue;
        };
        let key = package_id.key().to_string();
        if key.is_empty() {
            continue;
        }
        if mod_item.valid {
            valid_by_id.entry(key).or_default().push(mod_item);
        } else {
            invalid_by_id.entry(key).or_default().push(mod_item);
        }
    }

    let mut built = Vec::new();
    let mut seen_ids = HashSet::new();
    for (index, raw_id) in meta.mod_ids.iter().enumerate() {
        let key = raw_id.trim().to_lowercase();
        if key.is_empty() || !seen_ids.insert(key.clone()) {
            continue;
        }
        let saved_name = meta.mod_names.get(index).map(String::as_str);
        if let Some(candidates) = valid_by_id.get(&key) {
            let chosen = candidates
                .iter()
                .find(|candidate| active_paths.contains(&candidate.path))
                .copied()
                .unwrap_or(candidates[0]);
            let is_active = active_paths.contains(&chosen.path);
            let package_id = chosen
                .package_id()
                .map(|value| value.as_str().to_string())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| raw_id.clone());
            built.push(BuiltMod {
                item: SaveModItem {
                    name: pick_name(Some(chosen), saved_name, &package_id),
                    package_id,
                    path_hash: Some(chosen.path_hash.clone()),
                    group: if is_active {
                        SaveModGroup::Same
                    } else {
                        SaveModGroup::Disabled
                    },
                    invalid: false,
                },
                valid_path: Some(chosen.path.clone()),
                active: is_active,
            });
        } else if let Some(candidates) = invalid_by_id.get(&key) {
            let chosen = candidates[0];
            let package_id = chosen
                .package_id()
                .map(|value| value.as_str().to_string())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| raw_id.clone());
            built.push(BuiltMod {
                item: SaveModItem {
                    name: pick_name(Some(chosen), saved_name, &package_id),
                    package_id,
                    path_hash: Some(chosen.path_hash.clone()),
                    group: SaveModGroup::Missing,
                    invalid: true,
                },
                valid_path: None,
                active: false,
            });
        } else {
            built.push(BuiltMod {
                item: SaveModItem {
                    name: pick_name(None, saved_name, raw_id),
                    package_id: raw_id.clone(),
                    path_hash: None,
                    group: SaveModGroup::Missing,
                    invalid: false,
                },
                valid_path: None,
                active: false,
            });
        }
    }

    let save_active_paths: Vec<PathBuf> = built
        .iter()
        .filter(|entry| entry.active)
        .filter_map(|entry| entry.valid_path.clone())
        .collect();
    let matched_paths: HashSet<PathBuf> = built
        .iter()
        .filter_map(|entry| entry.valid_path.clone())
        .collect();
    let active_in_save: Vec<PathBuf> = active
        .iter()
        .filter(|path| matched_paths.contains(*path))
        .cloned()
        .collect();
    let order_changed = save_active_paths != active_in_save;
    for entry in &mut built {
        if entry.item.group == SaveModGroup::Same && order_changed {
            entry.item.group = SaveModGroup::OrderChanged;
        }
    }

    let active_order: Vec<String> = built
        .iter()
        .filter(|entry| entry.valid_path.is_some())
        .filter_map(|entry| entry.item.path_hash.clone())
        .collect();
    let extra_active_count = active
        .iter()
        .filter(|path| !matched_paths.contains(*path))
        .count();

    SaveDetail {
        id,
        name,
        colony,
        modified_at,
        size,
        game_version: meta.game_version,
        mod_count,
        mods: built.into_iter().map(|entry| entry.item).collect(),
        active_order,
        extra_active_count,
    }
}

/// `GET /api/saves/detail?id=<filename>`：只读返回存档元数据与相对当前列表的四组分类。
pub async fn save_detail(
    State(state): State<AppState>,
    Query(query): Query<SaveDetailQuery>,
) -> Result<Json<SaveDetail>, ApiError> {
    let id = query
        .id
        .ok_or_else(|| ApiError::invalid_request("缺少存档 id"))?;
    if !valid_save_id(&id) {
        return Err(ApiError::invalid_request("存档 id 非法"));
    }
    let Some(dir) = saves_dir(&state) else {
        return Err(ApiError::not_found("存档不存在"));
    };
    let mods = state.mods();
    let active = state.active_order();
    let detail = tokio::task::spawn_blocking(move || -> Result<SaveDetail, DetailFailure> {
        let (meta, modified_at, size) = read_save_file(&dir, &id)?;
        Ok(build_detail(id, meta, modified_at, size, &mods, &active))
    })
    .await
    .map_err(|_| ApiError::internal("读取存档详情失败"))?
    .map_err(|failure| match failure {
        DetailFailure::NotFound => ApiError::not_found("存档不存在"),
        DetailFailure::Unprocessable => ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "parse_error",
            "存档元数据损坏或超过读取上限",
        ),
        DetailFailure::Io => ApiError::internal("读取存档失败"),
    })?;
    Ok(Json(detail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use riman_core::{AboutXml, ModType, PackageId, Rules};

    fn listed(path: &str, package_id: &str, name: &str, valid: bool) -> ListedMod {
        ListedMod {
            path: PathBuf::from(path),
            path_hash: path.replace(['/', '\\'], "-"),
            mod_type: ModType::Local,
            published_file_id: None,
            about: Some(AboutXml {
                package_id: PackageId::new(package_id),
                name: name.to_string(),
                authors: Vec::new(),
                mod_version: None,
                supported_versions: Vec::new(),
                url: None,
                description: None,
                mod_icon_path: None,
                rules: Rules::default(),
            }),
            valid,
            invalid_reason: None,
        }
    }

    #[test]
    fn validates_save_ids_and_derives_names() {
        assert!(valid_save_id("Colony.rws"));
        assert!(valid_save_id("Colony (Permadeath).rws"));
        for bad in [
            "", "a/b.rws", "a\\b.rws", "../a.rws", "a..b.rws", "save.txt",
        ] {
            assert!(!valid_save_id(bad), "应拒绝 {bad}");
        }
        assert_eq!(name_from_id("My.Colony.rws"), "My.Colony");
        assert_eq!(colony_from_name("My Colony (Permadeath)"), "My Colony");
        assert_eq!(colony_from_name("My Colony"), "My Colony");
    }

    #[test]
    fn groups_save_mods_against_current_active_order() {
        let mods = vec![
            listed("C:/mods/Core", "ludeon.rimworld", "Core", true),
            listed("C:/mods/Harmony", "brrainz.harmony", "Harmony", true),
            listed("C:/mods/Tools", "bob.tools", "Tools", true),
            listed("C:/mods/Broken", "broken.mod", "Broken", false),
        ];
        let meta = SaveMeta {
            game_version: Some("1.5.4243".to_string()),
            mod_ids: vec![
                "ludeon.rimworld".to_string(),
                "brrainz.harmony".to_string(),
                "ghost.mod".to_string(),
                "broken.mod".to_string(),
                "BOB.TOOLS".to_string(),
                "bob.tools".to_string(),
            ],
            mod_names: vec![
                "Saved Core".to_string(),
                "Saved Harmony".to_string(),
                "Ghost Saved Name".to_string(),
                "Broken Saved Name".to_string(),
                "Saved Tools".to_string(),
                "Ignored Duplicate".to_string(),
            ],
        };
        let active = vec![
            PathBuf::from("C:/mods/Tools"),
            PathBuf::from("C:/mods/Core"),
            PathBuf::from("C:/mods/Extra"),
        ];
        let detail = build_detail(
            "Colony (Permadeath).rws".to_string(),
            meta,
            1_766_000_000,
            1024,
            &mods,
            &active,
        );
        assert_eq!(detail.name, "Colony (Permadeath)");
        assert_eq!(detail.colony, "Colony");
        assert_eq!(detail.game_version.as_deref(), Some("1.5.4243"));
        assert_eq!(detail.mod_count, 6);
        assert_eq!(detail.extra_active_count, 1);
        assert_eq!(
            detail.active_order,
            vec!["C:-mods-Core", "C:-mods-Harmony", "C:-mods-Tools",]
        );
        let groups: Vec<(&str, SaveModGroup, Option<&str>, bool, &str)> = detail
            .mods
            .iter()
            .map(|item| {
                (
                    item.package_id.as_str(),
                    item.group,
                    item.path_hash.as_deref(),
                    item.invalid,
                    item.name.as_str(),
                )
            })
            .collect();
        assert_eq!(
            groups,
            vec![
                (
                    "ludeon.rimworld",
                    SaveModGroup::OrderChanged,
                    Some("C:-mods-Core"),
                    false,
                    "Core"
                ),
                (
                    "brrainz.harmony",
                    SaveModGroup::Disabled,
                    Some("C:-mods-Harmony"),
                    false,
                    "Harmony"
                ),
                (
                    "ghost.mod",
                    SaveModGroup::Missing,
                    None,
                    false,
                    "Ghost Saved Name"
                ),
                (
                    "broken.mod",
                    SaveModGroup::Missing,
                    Some("C:-mods-Broken"),
                    true,
                    "Broken"
                ),
                (
                    "bob.tools",
                    SaveModGroup::OrderChanged,
                    Some("C:-mods-Tools"),
                    false,
                    "Tools"
                ),
            ]
        );

        // 子序列一致时全部归 same；未激活项仍是 disabled。
        let mods2 = vec![
            listed("C:/mods/Core", "ludeon.rimworld", "Core", true),
            listed("C:/mods/Tools", "bob.tools", "Tools", true),
        ];
        let meta2 = SaveMeta {
            game_version: None,
            mod_ids: vec!["ludeon.rimworld".to_string(), "bob.tools".to_string()],
            mod_names: Vec::new(),
        };
        let active2 = vec![
            PathBuf::from("C:/mods/Core"),
            PathBuf::from("C:/mods/Tools"),
        ];
        let detail2 = build_detail("Same.rws".to_string(), meta2, 0, 0, &mods2, &active2);
        assert!(
            detail2
                .mods
                .iter()
                .all(|item| item.group == SaveModGroup::Same)
        );
        assert_eq!(detail2.extra_active_count, 0);
    }
}
