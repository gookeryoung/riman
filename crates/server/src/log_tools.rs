//! 日志页工具端点（ADR 0019 P0）：ACF 读取、文件搜索与 token 打开。
//!
//! 装配层只做协议、路径 token 与脱敏；匹配 / 过滤 / 正则判定在
//! `rimsort_core::search`，ACF 解析在 `rimsort_integrations::steam::acf`，
//! 系统打开在 `rimsort_integrations::shell`（H5）。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use axum::Json;
use axum::extract::State;
use rimsort_core::search::{
    DEFAULT_RESULTS_LIMIT, FileSearchReport, MAX_RESULTS_LIMIT, SearchError, SearchOptions,
    SearchRoot, search_files as search_core,
};
use rimsort_core::{ListedMod, Paths, SettingsStore};
use rimsort_integrations::steam::acf::AcfWorkshop;
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::state::AppState;
use crate::steam::steamcmd_acf_path;

// ---- ACF 读取 ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AcfLogReport {
    pub items: Vec<AcfEntry>,
    pub sources: Vec<AcfSourceStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AcfSourceStatus {
    pub key: &'static str,
    pub available: bool,
    pub count: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AcfEntry {
    pub pfid: String,
    pub sources: Vec<&'static str>,
    pub name: Option<String>,
    pub authors: Vec<String>,
    pub package_id: Option<String>,
    pub mod_id: Option<String>,
    pub folder_token: Option<String>,
    pub active: bool,
    pub valid: bool,
    pub time_updated: Option<i64>,
    pub size: Option<u64>,
    pub manifest_id: Option<String>,
    pub workshop_url: String,
}

struct EntryBuilder {
    pfid: String,
    sources: Vec<&'static str>,
    time_updated: Option<i64>,
    size: Option<u64>,
    manifest_id: Option<String>,
}

impl EntryBuilder {
    fn merge_from(
        &mut self,
        source: &'static str,
        item: &rimsort_integrations::steam::acf::WorkshopItem,
    ) {
        if !self.sources.contains(&source) {
            self.sources.push(source);
        }
        self.time_updated = match (self.time_updated, item.time_updated) {
            (Some(current), Some(incoming)) => Some(current.max(incoming)),
            (current, incoming) => current.or(incoming),
        };
        self.size = match (self.size, item.size) {
            (Some(current), Some(incoming)) => Some(current.max(incoming)),
            (current, incoming) => current.or(incoming),
        };
        if self.manifest_id.is_none() {
            self.manifest_id = item.manifest_id.clone();
        }
    }
}

/// `GET /api/logs/acf`：合并 SteamCMD 与 Steam 客户端 ACF 的工坊条目并关联已扫模组。
pub async fn acf_log(State(state): State<AppState>) -> Result<Json<AcfLogReport>, ApiError> {
    let report = tokio::task::spawn_blocking(move || build_acf_report(&state))
        .await
        .map_err(|error| ApiError::internal(format!("读取 ACF 失败：{error}")))?;
    Ok(Json(report))
}

fn build_acf_report(state: &AppState) -> AcfLogReport {
    let (steamcmd_path, steam_path) = resolve_acf_paths(state.paths());
    let mut merged: BTreeMap<String, EntryBuilder> = BTreeMap::new();
    let mut sources = Vec::with_capacity(2);
    read_acf_source(
        "steamcmd",
        steamcmd_path.as_deref(),
        &mut merged,
        &mut sources,
    );
    read_acf_source("steam", steam_path.as_deref(), &mut merged, &mut sources);

    let mods = state.mods();
    let active = state.active_set();
    let by_pfid = index_mods_by_pfid(&mods);

    let mut items: Vec<AcfEntry> = merged
        .into_values()
        .map(|builder| {
            let matched = by_pfid.get(builder.pfid.as_str()).copied();
            let folder_token = matched
                .filter(|item| item.path.is_dir())
                .map(|item| state.register_file_token(item.path.clone()));
            AcfEntry {
                pfid: builder.pfid.clone(),
                sources: builder.sources,
                name: matched.map(|item| item.name().to_string()),
                authors: matched
                    .and_then(|item| item.about.as_ref())
                    .map(|about| about.authors.clone())
                    .unwrap_or_default(),
                package_id: matched
                    .and_then(|item| item.package_id())
                    .map(|package_id| package_id.as_str().to_string()),
                mod_id: matched.map(|item| item.path_hash.clone()),
                folder_token,
                active: matched.is_some_and(|item| active.contains(&item.path)),
                valid: matched.is_some_and(|item| item.valid),
                time_updated: builder.time_updated,
                size: builder.size,
                manifest_id: builder.manifest_id,
                workshop_url: format!(
                    "https://steamcommunity.com/sharedfiles/filedetails/?id={}",
                    builder.pfid
                ),
            }
        })
        .collect();
    items.sort_by(|left, right| {
        right
            .time_updated
            .unwrap_or(0)
            .cmp(&left.time_updated.unwrap_or(0))
            .then_with(|| left.pfid.cmp(&right.pfid))
    });
    AcfLogReport { items, sources }
}

fn resolve_acf_paths(paths: &Paths) -> (Option<PathBuf>, Option<PathBuf>) {
    let Ok(loaded) = SettingsStore::new(paths.clone()).load() else {
        return (None, None);
    };
    let mut settings = loaded.settings;
    settings.ensure_instance_defaults(paths.root());
    let Some(instance) = settings.active_instance() else {
        return (None, None);
    };

    let raw_steamcmd = instance.steamcmd_install_path.trim();
    let install_dir = if raw_steamcmd.is_empty() {
        instance.resolved_folder(paths.root())
    } else {
        PathBuf::from(raw_steamcmd)
    };
    let steamcmd = install_dir
        .is_absolute()
        .then(|| steamcmd_acf_path(&install_dir));

    let raw_workshop = instance.workshop_folder.trim();
    let steam = if raw_workshop.is_empty() {
        None
    } else {
        let workshop = PathBuf::from(raw_workshop);
        if !workshop.is_absolute() {
            None
        } else {
            // `<steamapps>/workshop/content/294100` → `<steamapps>/workshop/appworkshop_294100.acf`
            workshop
                .parent()
                .and_then(Path::parent)
                .map(|directory| directory.join("appworkshop_294100.acf"))
        }
    };
    (steamcmd, steam)
}

fn read_acf_source(
    key: &'static str,
    path: Option<&Path>,
    merged: &mut BTreeMap<String, EntryBuilder>,
    sources: &mut Vec<AcfSourceStatus>,
) {
    let Some(path) = path else {
        sources.push(AcfSourceStatus {
            key,
            available: false,
            count: 0,
            error: None,
        });
        return;
    };
    if !path.is_file() {
        sources.push(AcfSourceStatus {
            key,
            available: false,
            count: 0,
            error: None,
        });
        return;
    }
    let acf = match AcfWorkshop::from_file(path) {
        Ok(acf) => acf,
        Err(_) => {
            sources.push(AcfSourceStatus {
                key,
                available: false,
                count: 0,
                error: Some("ACF 解析失败".to_string()),
            });
            return;
        }
    };
    let items = acf.workshop_items();
    for item in &items {
        if !is_numeric_pfid(&item.published_file_id) {
            continue;
        }
        let builder = merged
            .entry(item.published_file_id.clone())
            .or_insert_with(|| EntryBuilder {
                pfid: item.published_file_id.clone(),
                sources: Vec::new(),
                time_updated: None,
                size: None,
                manifest_id: None,
            });
        builder.merge_from(key, item);
    }
    sources.push(AcfSourceStatus {
        key,
        available: true,
        count: items.len(),
        error: None,
    });
}

fn is_numeric_pfid(pfid: &str) -> bool {
    !pfid.is_empty() && pfid.bytes().all(|byte| byte.is_ascii_digit())
}

fn index_mods_by_pfid(mods: &[ListedMod]) -> HashMap<&str, &ListedMod> {
    let mut by_pfid = HashMap::new();
    for item in mods {
        if let Some(pfid) = item
            .published_file_id
            .as_deref()
            .filter(|pfid| is_numeric_pfid(pfid))
        {
            by_pfid.entry(pfid).or_insert(item);
        }
        if let Some(folder) = item
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|folder| is_numeric_pfid(folder))
        {
            by_pfid.entry(folder).or_insert(item);
        }
    }
    by_pfid
}

// ---- 文件搜索 ----

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchRequest {
    pub query: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub use_regex: bool,
    #[serde(default = "default_true")]
    pub xml_only: bool,
    #[serde(default = "default_true")]
    pub skip_translations: bool,
    #[serde(default = "default_true")]
    pub skip_git: bool,
    #[serde(default = "default_true")]
    pub skip_source: bool,
    #[serde(default = "default_true")]
    pub skip_textures: bool,
    #[serde(default)]
    pub limit: Option<usize>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileSearchResponse {
    pub results: Vec<FileSearchHitResponse>,
    pub scanned_files: usize,
    pub skipped_files: usize,
    pub truncated: bool,
    pub took_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileSearchHitResponse {
    pub root_id: String,
    pub root_name: String,
    pub relative_path: String,
    pub file_name: String,
    pub line_number: usize,
    pub preview: String,
    pub file_token: String,
    pub folder_token: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchScope {
    Active,
    Inactive,
    All,
    Configs,
}

impl SearchScope {
    fn parse(raw: Option<&str>) -> Result<Self, ApiError> {
        match raw.unwrap_or("all") {
            "active" => Ok(Self::Active),
            "inactive" => Ok(Self::Inactive),
            "all" => Ok(Self::All),
            "configs" => Ok(Self::Configs),
            other => Err(ApiError::invalid_request(format!(
                "scope 只能是 active / inactive / all / configs，收到 {other}"
            ))),
        }
    }
}

/// `POST /api/search/files`：在当前实例的模组或配置目录中做只读文本搜索。
pub async fn search_files(
    State(state): State<AppState>,
    Json(request): Json<SearchRequest>,
) -> Result<Json<FileSearchResponse>, ApiError> {
    let scope = SearchScope::parse(request.scope.as_deref())?;
    let limit = request.limit.unwrap_or(DEFAULT_RESULTS_LIMIT);
    if !(1..=MAX_RESULTS_LIMIT).contains(&limit) {
        return Err(ApiError::invalid_request(format!(
            "limit 必须在 1–{MAX_RESULTS_LIMIT} 之间"
        )));
    }
    let options = SearchOptions {
        query: request.query,
        case_sensitive: request.case_sensitive,
        use_regex: request.use_regex,
        xml_only: request.xml_only,
        skip_translations: request.skip_translations,
        skip_git: request.skip_git,
        skip_source: request.skip_source,
        skip_textures: request.skip_textures,
        limit,
    };
    let state_for_search = state.clone();
    let response =
        tokio::task::spawn_blocking(move || run_search(&state_for_search, scope, &options))
            .await
            .map_err(|error| ApiError::internal(format!("搜索失败：{error}")))??;
    Ok(Json(response))
}

fn run_search(
    state: &AppState,
    scope: SearchScope,
    options: &SearchOptions,
) -> Result<FileSearchResponse, ApiError> {
    let roots = resolve_roots(state, scope);
    let report = search_core(&roots, options).map_err(map_search_error)?;
    let hits = attach_tokens(state, &roots, report)?;
    Ok(hits)
}

fn map_search_error(error: SearchError) -> ApiError {
    match error {
        SearchError::EmptyQuery | SearchError::QueryTooLong | SearchError::InvalidPattern(_) => {
            ApiError::invalid_request(error.to_string())
        }
    }
}

fn resolve_roots(state: &AppState, scope: SearchScope) -> Vec<SearchRoot> {
    if scope == SearchScope::Configs {
        return state
            .instance()
            .map(|instance| SearchRoot {
                root_id: "configs".to_string(),
                root_name: "configs".to_string(),
                path: instance.config_folder,
            })
            .into_iter()
            .collect();
    }
    let active = state.active_set();
    state
        .mods()
        .into_iter()
        .filter(|item| match scope {
            SearchScope::Active => active.contains(&item.path),
            SearchScope::Inactive => !active.contains(&item.path),
            SearchScope::All => true,
            SearchScope::Configs => false,
        })
        .map(|item| SearchRoot {
            root_id: item.path_hash.clone(),
            root_name: item.name().to_string(),
            path: item.path.clone(),
        })
        .collect()
}

fn attach_tokens(
    state: &AppState,
    roots: &[SearchRoot],
    report: FileSearchReport,
) -> Result<FileSearchResponse, ApiError> {
    let by_id: HashMap<&str, &SearchRoot> = roots
        .iter()
        .map(|root| (root.root_id.as_str(), root))
        .collect();
    let mut results = Vec::with_capacity(report.results.len());
    for hit in report.results {
        let Some(root) = by_id.get(hit.root_id.as_str()).copied() else {
            continue;
        };
        let file_path = resolve_relative(&root.path, &hit.relative_path);
        let Some(file_path) = file_path else {
            continue;
        };
        if !is_within_root(&root.path, &file_path) {
            continue;
        }
        let folder_path = file_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(&root.path)
            .to_path_buf();
        let file_token = state.register_file_token(file_path);
        let folder_token = state.register_file_token(folder_path);
        results.push(FileSearchHitResponse {
            root_id: hit.root_id,
            root_name: hit.root_name,
            relative_path: hit.relative_path,
            file_name: hit.file_name,
            line_number: hit.line_number,
            preview: hit.preview,
            file_token,
            folder_token,
        });
    }
    Ok(FileSearchResponse {
        results,
        scanned_files: report.scanned_files,
        skipped_files: report.skipped_files,
        truncated: report.truncated,
        took_ms: report.took_ms,
    })
}

fn resolve_relative(root: &Path, relative: &str) -> Option<PathBuf> {
    if relative.is_empty() || relative.starts_with('/') || relative.contains('\\') {
        return None;
    }
    let mut path = root.to_path_buf();
    for segment in relative.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return None;
        }
        path.push(segment);
    }
    Some(path)
}

fn is_within_root(root: &Path, path: &Path) -> bool {
    let Ok(root) = std::fs::canonicalize(root) else {
        return false;
    };
    let Ok(path) = std::fs::canonicalize(path) else {
        return false;
    };
    path.starts_with(root)
}

// ---- token 打开 ----

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenFileRequest {
    pub token: String,
    #[serde(default)]
    pub reveal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OpenFileResponse {
    pub opened: bool,
}

/// `POST /api/files/open`：按搜索 / ACF 端点签发的 token 打开文件或目录。
pub async fn open_file(
    State(state): State<AppState>,
    Json(request): Json<OpenFileRequest>,
) -> Result<Json<OpenFileResponse>, ApiError> {
    let token = request.token.trim();
    if token.is_empty() || token.len() > 64 {
        return Err(ApiError::invalid_request("token 不能为空或过长"));
    }
    let Some(path) = state.resolve_file_token(token) else {
        return Err(ApiError::not_found("文件 token 无效或已过期"));
    };
    let reveal = request.reveal;
    tokio::task::spawn_blocking(move || state.open_path(&path, reveal))
        .await
        .map_err(|error| ApiError::internal(format!("打开失败：{error}")))?
        .map_err(|error| ApiError::internal(format!("无法打开目标：{error}")))?;
    Ok(Json(OpenFileResponse { opened: true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pfid_must_be_numeric() {
        assert!(is_numeric_pfid("123456"));
        assert!(!is_numeric_pfid(""));
        assert!(!is_numeric_pfid("../123"));
        assert!(!is_numeric_pfid("abc"));
    }

    #[test]
    fn relative_paths_reject_traversal_and_absolute_values() {
        let root = Path::new("/tmp/mod");
        assert_eq!(
            resolve_relative(root, "About/About.xml"),
            Some(root.join("About").join("About.xml"))
        );
        assert_eq!(resolve_relative(root, "../secret"), None);
        assert_eq!(resolve_relative(root, "/etc/passwd"), None);
        assert_eq!(resolve_relative(root, "About\\About.xml"), None);
        assert_eq!(resolve_relative(root, "About//About.xml"), None);
    }

    #[test]
    fn search_scope_parsing_is_strict() {
        assert_eq!(
            SearchScope::parse(None).expect("默认 all"),
            SearchScope::All
        );
        assert_eq!(
            SearchScope::parse(Some("configs")).expect("configs"),
            SearchScope::Configs
        );
        assert!(SearchScope::parse(Some("bogus")).is_err());
    }
}
