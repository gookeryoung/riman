//! Rentry.co 导入 / 上传 HTTP 面（ADR 0001 P3）。
//!
//! 网络与正文解析在 `riman-integrations::rentry`；这里只做设置读取、把导入
//! 结果映射成当前实例的激活 / 未激活列表，以及构建上传报告并调用客户端。
//! `rentry_auth_code` 只进内存请求头，不回显、不写日志（H12）。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use riman_core::{ListedMod, ModType, ModsConfig, Paths, SettingsStore};
use riman_integrations::CancelToken;
use riman_integrations::http::HttpClientConfig;
use riman_integrations::rentry::{
    RentryClient, RentryConfig, RentryError, RentryImport, validate_link,
};
use riman_integrations::secret::SecretToken;
use riman_integrations::steam::public_api::SteamPublicApi;
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::event::ServerEvent;
use crate::state::AppState;

/// Rentry 页面内容上限（与 Python 版 `calculate_rentry_max_mods` 默认值一致）。
pub const RENTRY_MAX_CHARS: usize = 200_000;
const PREVIEW_SUFFIX: &str = "?imw=100&imh=100&impolicy=Letterbox";
const DEFAULT_STEAM_ICON: &str =
    "https://github.com/RimSort/RimSort/blob/main/docs/rentry_steam_icon.png?raw=true";
const REPORT_PREVIEW_IMAGE: &str =
    "https://github.com/RimSort/RimSort/blob/main/docs/rentry_preview.png?raw=true";

const SOURCE_PRIORITY_STEAM: &[ModType] = &[
    ModType::SteamWorkshop,
    ModType::Local,
    ModType::SteamCmd,
    ModType::Git,
    ModType::Ludeon,
    ModType::Unknown,
];
const SOURCE_PRIORITY_DEFAULT: &[ModType] = &[
    ModType::Ludeon,
    ModType::Local,
    ModType::SteamCmd,
    ModType::Git,
    ModType::SteamWorkshop,
    ModType::Unknown,
];

/// `POST /api/rentry/import` 请求体。
#[derive(Debug, Deserialize)]
pub struct ImportRentryBody {
    /// Rentry 页面链接：`https://rentry.co/<名称>`。
    pub link: String,
}

/// `POST /api/rentry/import` 响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RentryImportResult {
    /// 正文中解析出的 packageId（原文顺序，可能重复）。
    pub package_ids: Vec<String>,
    /// 正文中解析出的 `?id=` 数字（原文顺序，可能重复）。
    pub published_file_ids: Vec<String>,
    /// 匹配并启用的模组（`path_hash`，按导入列表顺序去重）。
    pub active: Vec<String>,
    /// 其余已扫模组（`path_hash`，按扫描顺序）。
    pub inactive: Vec<String>,
    /// 导入列表里未匹配到任何已安装模组的 packageId（去重保序）。
    pub missing: Vec<String>,
    /// 页面里存在但当前未安装的 pfid（去重保序，可交给下载端点）。
    pub not_installed: Vec<String>,
    /// 已安装但扫描无效的 packageId（跳过，不启用；去重保序）。
    pub skipped_invalid: Vec<String>,
    /// 导入后的激活顺序与导入前不同；为 `false` 时前端不标未保存。
    pub changed: bool,
}

/// `POST /api/rentry/upload` 请求体。
#[derive(Debug, Default, Deserialize)]
pub struct UploadRentryBody {
    /// 报告超过 200,000 字符时是否截断到最大可上传模组数；默认拒绝。
    #[serde(default)]
    pub truncate: bool,
}

/// `POST /api/rentry/upload` 响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RentryUploadResult {
    pub url: String,
    /// 实际写入报告的模组数（截断后可能小于激活列表长度）。
    pub mod_count: usize,
    pub truncated: bool,
}

/// `POST /api/rentry/import`：抓取 Rentry 页面并按导入顺序替换激活列表。
///
/// 空 / 非法链接、缺少 packageId、设置读取失败 `400 invalid_request`；
/// Rentry 网络 / 非 200 / 解析失败 `502 upstream_error`。
pub async fn import(
    State(state): State<AppState>,
    Json(body): Json<ImportRentryBody>,
) -> Result<Json<RentryImportResult>, ApiError> {
    crate::bisect::ensure_not_active(&state)?;
    let link = body.link.trim();
    if link.is_empty() {
        return Err(ApiError::invalid_request(
            "Rentry 链接不能为空：请输入 https://rentry.co/<名称> 链接",
        ));
    }
    validate_link(link).map_err(api_error_from_rentry)?;
    let client = build_client(&state).await?;
    let fetched = client.import(link).await.map_err(api_error_from_rentry)?;
    if fetched.package_ids.is_empty() {
        return Err(ApiError::invalid_request(
            "Rentry 页面未包含 packageid，无法导入模组列表",
        ));
    }
    Ok(Json(apply_import(&state, fetched)))
}

/// `POST /api/rentry/upload`：构建当前激活列表的 Rentry 报告并上传。
///
/// 激活列表为空、超过字符上限且未传 `truncate: true`、首条即超限 `400`；
/// Rentry 网络 / 上传被拒 / 响应解析失败 `502 upstream_error`。
pub async fn upload(
    State(state): State<AppState>,
    Json(body): Json<UploadRentryBody>,
) -> Result<Json<RentryUploadResult>, ApiError> {
    let mods: Vec<ListedMod> = state
        .mods_in_active_order()
        .into_iter()
        .filter(|item| item.package_id().is_some())
        .collect();
    if mods.is_empty() {
        return Err(ApiError::invalid_request(
            "当前激活列表为空，无法上传到 Rentry",
        ));
    }

    let previews = fetch_previews(&state, &mods).await;
    let game_version = resolve_game_version(&state).await;
    let app_version = env!("CARGO_PKG_VERSION");
    let mut report = build_rentry_report(&mods, &previews, app_version, &game_version, false);
    let mut mod_count = mods.len();
    let mut truncated = false;

    let report_chars = char_len(&report);
    if report_chars > RENTRY_MAX_CHARS {
        if !body.truncate {
            return Err(ApiError::invalid_request(format!(
                "Rentry 报告超过 200,000 字符限制（当前 {report_chars} 字符）；可传 truncate: true 截断后上传"
            )));
        }
        let max_mods = calculate_rentry_max_mods(
            &mods,
            &previews,
            app_version,
            &game_version,
            RENTRY_MAX_CHARS,
        );
        if max_mods == 0 {
            return Err(ApiError::invalid_request(
                "首个模组即超过 200,000 字符限制，无法上传到 Rentry",
            ));
        }
        report = build_rentry_report(
            &mods[..max_mods],
            &previews,
            app_version,
            &game_version,
            true,
        );
        mod_count = max_mods;
        truncated = true;
    }

    let client = build_client(&state).await?;
    let url = client
        .upload(&report)
        .await
        .map_err(api_error_from_rentry)?;
    Ok(Json(RentryUploadResult {
        url,
        mod_count,
        truncated,
    }))
}

async fn build_client(state: &AppState) -> Result<RentryClient, ApiError> {
    let paths = state.paths().clone();
    let auth = tokio::task::spawn_blocking(move || load_rentry_auth(&paths))
        .await
        .map_err(|error| ApiError::internal(format!("读取 Rentry 设置失败：{error}")))?
        .map_err(ApiError::invalid_request)?;
    let mut config = RentryConfig::new()
        .with_base_url_str(&state.rentry_base())
        .map_err(api_error_from_rentry)?;
    config.request_timeout = Duration::from_secs(15);
    if let Some(code) = auth {
        config = config.with_auth_code(code);
    }
    RentryClient::new(config).map_err(api_error_from_rentry)
}

fn load_rentry_auth(paths: &Paths) -> Result<Option<SecretToken>, String> {
    let loaded = SettingsStore::new(paths.clone())
        .load()
        .map_err(|error| format!("读取设置失败：{error}"))?;
    let code = loaded.settings.rentry_auth_code.trim();
    Ok((!code.is_empty()).then(|| SecretToken::new(code.to_string())))
}

fn apply_import(state: &AppState, fetched: RentryImport) -> RentryImportResult {
    let RentryImport {
        package_ids,
        published_file_ids,
    } = fetched;
    let mods = state.mods();
    let previous_order = state.active_order();
    let mut active_paths: Vec<std::path::PathBuf> = Vec::new();
    let mut active_hashes = Vec::new();
    let mut active_path_set: BTreeSet<std::path::PathBuf> = BTreeSet::new();
    let mut missing = Vec::new();
    let mut missing_seen = HashSet::new();
    let mut skipped_invalid = Vec::new();
    let mut skipped_seen = HashSet::new();

    for raw_id in &package_ids {
        let normalized = raw_id.to_lowercase();
        let is_steam = normalized.contains("_steam");
        let target = normalized.replace("_steam", "");
        let mut candidates: Vec<&ListedMod> = mods
            .iter()
            .filter(|item| item.valid && mod_matches(item, &normalized, &target, is_steam))
            .collect();
        if candidates.is_empty() {
            let invalid = mods
                .iter()
                .any(|item| !item.valid && mod_matches(item, &normalized, &target, is_steam));
            if invalid {
                if skipped_seen.insert(normalized) {
                    skipped_invalid.push(raw_id.clone());
                }
            } else if missing_seen.insert(normalized) {
                missing.push(raw_id.clone());
            }
            continue;
        }
        let priority = if is_steam {
            SOURCE_PRIORITY_STEAM
        } else {
            SOURCE_PRIORITY_DEFAULT
        };
        candidates.sort_by(|left, right| {
            let left_rank = priority
                .iter()
                .position(|kind| *kind == left.mod_type)
                .unwrap_or(priority.len());
            let right_rank = priority
                .iter()
                .position(|kind| *kind == right.mod_type)
                .unwrap_or(priority.len());
            left_rank
                .cmp(&right_rank)
                .then_with(|| left.path.cmp(&right.path))
        });
        let chosen = candidates[0];
        if active_path_set.insert(chosen.path.clone()) {
            active_paths.push(chosen.path.clone());
            active_hashes.push(chosen.path_hash.clone());
        }
    }

    let inactive = mods
        .iter()
        .filter(|item| !active_path_set.contains(&item.path))
        .map(|item| item.path_hash.clone())
        .collect();

    let mut not_installed = Vec::new();
    let mut seen_pfids = HashSet::new();
    for pfid in &published_file_ids {
        if !seen_pfids.insert(pfid.as_str()) {
            continue;
        }
        let installed = mods
            .iter()
            .any(|item| item.published_file_id.as_deref() == Some(pfid.as_str()));
        if !installed {
            not_installed.push(pfid.clone());
        }
    }

    let changed = previous_order != active_paths;
    if changed {
        state.set_active_order(active_paths);
        state.emit(ServerEvent::ModsChanged {
            lists: vec!["active".to_string(), "inactive".to_string()],
        });
    }

    RentryImportResult {
        package_ids,
        published_file_ids,
        active: active_hashes,
        inactive,
        missing,
        not_installed,
        skipped_invalid,
        changed,
    }
}

fn mod_matches(item: &ListedMod, normalized: &str, target: &str, is_steam: bool) -> bool {
    let Some(package_id) = item.package_id() else {
        return false;
    };
    let lower = package_id.as_str().to_lowercase();
    lower == normalized || (is_steam && lower == target)
}

async fn fetch_previews(state: &AppState, mods: &[ListedMod]) -> HashMap<String, String> {
    let mut pfids = Vec::new();
    let mut seen = HashSet::new();
    for item in mods {
        if !matches!(item.mod_type, ModType::SteamCmd | ModType::SteamWorkshop) {
            continue;
        }
        if let Some(pfid) = item
            .published_file_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            && seen.insert(pfid.to_string())
        {
            pfids.push(pfid.to_string());
        }
    }
    if pfids.is_empty() {
        return HashMap::new();
    }
    let api = match SteamPublicApi::new(
        state.steam_base(),
        HttpClientConfig::default(),
        CancelToken::new(),
    ) {
        Ok(api) => api,
        Err(error) => {
            tracing::warn!(%error, "初始化 Steam 公开详情客户端失败，Rentry 报告使用默认图标");
            return HashMap::new();
        }
    };
    match api.get_details(&pfids).await {
        Ok(details) => details
            .into_iter()
            .filter(|detail| detail.result == 1 && !detail.preview_url.trim().is_empty())
            .map(|detail| (detail.publishedfileid, detail.preview_url))
            .collect(),
        Err(error) => {
            tracing::warn!(%error, "拉取 Steam 预览图失败，Rentry 报告使用默认图标");
            HashMap::new()
        }
    }
}

async fn resolve_game_version(state: &AppState) -> String {
    let Some(instance) = state.instance() else {
        return "Unknown".to_string();
    };
    let config_path = instance.mods_config;
    match tokio::task::spawn_blocking(move || ModsConfig::from_file(&config_path)).await {
        Ok(Ok(config)) => {
            let version = config.version().trim();
            if version.is_empty() {
                "Unknown".to_string()
            } else {
                version.to_string()
            }
        }
        Ok(Err(error)) => {
            tracing::warn!(%error, "读取 ModsConfig.xml 失败，Rentry 报告使用 Unknown 版本");
            "Unknown".to_string()
        }
        Err(error) => {
            tracing::warn!(%error, "读取 ModsConfig.xml 任务失败，Rentry 报告使用 Unknown 版本");
            "Unknown".to_string()
        }
    }
}

fn build_rentry_report(
    mods: &[ListedMod],
    previews: &HashMap<String, String>,
    app_version: &str,
    game_version: &str,
    truncated: bool,
) -> String {
    let truncated_note = if truncated { " (truncated)" } else { "" };
    let mut report = format!(
        "# RimWorld mod list       ![]({REPORT_PREVIEW_IMAGE})\nCreated with riman {app_version}\nMod list was created for game version: `{game_version}`\n!!! info Local mods are marked as yellow labels with packageid in brackets.\n\n\n\n!!! note Mod list length: `{}`{truncated_note}\n",
        mods.len()
    );
    for (index, item) in mods.iter().enumerate() {
        let Some(package_id) = item.package_id().map(|id| id.as_str()) else {
            continue;
        };
        let count = index + 1;
        let name = item.name();
        let name = if name.is_empty() {
            "No name specified"
        } else {
            name
        };
        let pfid = item
            .published_file_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let steam_url =
            pfid.map(|id| format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}"));
        let mod_url = item
            .about
            .as_ref()
            .and_then(|about| about.url.as_deref())
            .filter(|url| !url.is_empty())
            .map(str::to_string);
        let is_steam_mod =
            matches!(item.mod_type, ModType::SteamCmd | ModType::SteamWorkshop) && pfid.is_some();
        if is_steam_mod {
            let pfid = pfid.expect("pfid checked above");
            let preview_url = previews
                .get(pfid)
                .filter(|url| !url.is_empty())
                .map(|url| format!("{url}{PREVIEW_SUFFIX}"))
                .unwrap_or_else(|| DEFAULT_STEAM_ICON.to_string());
            let url = steam_url.or(mod_url);
            if let Some(url) = url {
                report.push_str(&format!(
                    "\n{count}. ![]({preview_url}) [{name}]({url} packageid: {package_id})"
                ));
            } else {
                report.push_str(&format!(
                    "\n{count}. ![]({preview_url}) {name} packageid: {package_id}"
                ));
            }
        } else {
            let url = mod_url.or(steam_url);
            if let Some(url) = url {
                report.push_str(&format!(
                    "\n!!! warning {count}. [{name}]({url}) {{packageid: {package_id}}} "
                ));
            } else {
                report.push_str(&format!(
                    "\n!!! warning {count}. {name} {{packageid: {package_id}}} "
                ));
            }
        }
    }
    report
}

fn calculate_rentry_max_mods(
    mods: &[ListedMod],
    previews: &HashMap<String, String>,
    app_version: &str,
    game_version: &str,
    max_chars: usize,
) -> usize {
    let mut max_mods = 0;
    for count in 1..=mods.len() {
        let report = build_rentry_report(&mods[..count], previews, app_version, game_version, true);
        if char_len(&report) > max_chars {
            break;
        }
        max_mods = count;
    }
    max_mods
}

fn char_len(text: &str) -> usize {
    text.chars().count()
}

fn api_error_from_rentry(error: RentryError) -> ApiError {
    match error {
        RentryError::InvalidLink(_) | RentryError::Validation { .. } => {
            ApiError::invalid_request(error.to_string())
        }
        RentryError::Network { .. }
        | RentryError::HttpStatus { .. }
        | RentryError::Decode { .. }
        | RentryError::UploadRejected { .. }
        | RentryError::InvalidResultUrl => ApiError::upstream(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use riman_core::{AboutXml, PackageId, Rules};
    use std::path::PathBuf;

    fn listed(
        package_id: &str,
        name: &str,
        mod_type: ModType,
        pfid: Option<&str>,
        url: Option<&str>,
    ) -> ListedMod {
        ListedMod {
            path: PathBuf::from(format!("C:/mods/{package_id}")),
            path_hash: format!("C:-mods-{package_id}"),
            mod_type,
            published_file_id: pfid.map(str::to_string),
            about: Some(AboutXml {
                package_id: PackageId::new(package_id),
                name: name.to_string(),
                authors: vec!["tester".to_string()],
                mod_version: None,
                supported_versions: vec!["1.5".to_string()],
                url: url.map(str::to_string),
                description: None,
                mod_icon_path: None,
                rules: Rules::default(),
            }),
            valid: true,
            invalid_reason: None,
        }
    }

    #[test]
    fn rentry_report_matches_python_template() {
        let mods = vec![
            listed(
                "Bob.Tools",
                "Tools",
                ModType::SteamWorkshop,
                Some("111"),
                Some("https://example.com/bob"),
            ),
            listed(
                "Alice.Util",
                "Util",
                ModType::Local,
                None,
                Some("https://example.com/alice"),
            ),
            listed("Dry.Local", "Dry", ModType::Local, None, None),
        ];
        let mut previews = HashMap::new();
        previews.insert("111".to_string(), "https://img.example/bob.jpg".to_string());
        let report = build_rentry_report(&mods, &previews, "0.1.0", "1.5.4408", false);
        let expected = concat!(
            "# RimWorld mod list       ![](https://github.com/RimSort/RimSort/blob/main/docs/rentry_preview.png?raw=true)\n",
            "Created with riman 0.1.0\n",
            "Mod list was created for game version: `1.5.4408`\n",
            "!!! info Local mods are marked as yellow labels with packageid in brackets.\n\n\n\n",
            "!!! note Mod list length: `3`\n\n1. ![](https://img.example/bob.jpg?imw=100&imh=100&impolicy=Letterbox) [Tools](https://steamcommunity.com/sharedfiles/filedetails/?id=111 packageid: Bob.Tools)\n",
            "!!! warning 2. [Util](https://example.com/alice) {packageid: Alice.Util} \n",
            "!!! warning 3. Dry {packageid: Dry.Local} "
        );
        assert_eq!(report, expected);
    }

    #[test]
    fn rentry_report_uses_fallback_icon_and_no_name() {
        let mods = vec![listed(
            "Bob.Tools",
            "",
            ModType::SteamCmd,
            Some("111"),
            None,
        )];
        let report = build_rentry_report(&mods, &HashMap::new(), "0.1.0", "Unknown", false);
        assert!(report.contains(
            "1. ![](https://github.com/RimSort/RimSort/blob/main/docs/rentry_steam_icon.png?raw=true) [No name specified](https://steamcommunity.com/sharedfiles/filedetails/?id=111 packageid: Bob.Tools)"
        ));
    }

    #[test]
    fn truncation_respects_character_limit() {
        let mods = vec![
            listed("A.One", "One", ModType::Local, None, None),
            listed("B.Two", "Two", ModType::Local, None, None),
        ];
        let previews = HashMap::new();
        let one_report = build_rentry_report(&mods[..1], &previews, "0.1.0", "1.5", true);
        let one_limit = char_len(&one_report);
        assert_eq!(
            calculate_rentry_max_mods(&mods, &previews, "0.1.0", "1.5", one_limit),
            1
        );
        let full_report = build_rentry_report(&mods, &previews, "0.1.0", "1.5", true);
        assert_eq!(
            calculate_rentry_max_mods(&mods, &previews, "0.1.0", "1.5", char_len(&full_report)),
            2
        );
        assert_eq!(
            calculate_rentry_max_mods(&mods, &previews, "0.1.0", "1.5", 0),
            0
        );
    }
}
