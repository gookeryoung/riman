//! 问题排查：只读审计与带确认 / 备份的修复动作（ADR 0019 P2 / D7）。
//!
//! 所有响应只返回状态、计数与固定说明，不回显实例路径或文件路径（H12）。
//! 破坏性动作必须先创建 `backups/troubleshoot/` 下的备份，再执行清理或写回；
//! 设置只读时 `POST /api/troubleshoot/apply` 返回 `409 conflict`。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use axum::Json;
use axum::extract::State;
use riman_core::backups::timestamp_name;
use riman_core::mods::ModsConfig;
use riman_core::{Instance, Paths, SettingsStore};
use riman_integrations::steam::acf::AcfWorkshop;
use riman_integrations::steam::acf_ops;
use serde::Serialize;
use serde_json::Value;

use crate::error::ApiError;
use crate::state::AppState;
use crate::steam::{steamcmd_acf_path, steamcmd_depotcache_dir, steamcmd_workshop_content_dir};

const CORE_PACKAGE_ID: &str = "ludeon.rimworld";
const DEFAULT_GAME_VERSION: &str = "1.4";
const VALIDATE_GAME_URI: &str = "steam://validate/294100";
const ITEMS_INSTALLED: &str = "WorkshopItemsInstalled";
const ITEM_DETAILS: &str = "WorkshopItemDetails";

/// `GET /api/troubleshoot/audit` 的响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TroubleshootReport {
    pub checks: Vec<TroubleshootCheck>,
}

/// 单个检查项：只含键、状态、可选计数与固定说明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TroubleshootCheck {
    pub key: &'static str,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<&'static str>,
}

/// `POST /api/troubleshoot/apply` 的响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TroubleshootApplyResult {
    pub action: &'static str,
    pub message: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    ClearDepotcache,
    CleanupOrphans,
    ResetModsConfig,
    VerifyGameFiles,
    ClearMods,
}

impl Action {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "clear_depotcache" => Some(Self::ClearDepotcache),
            "cleanup_orphans" => Some(Self::CleanupOrphans),
            "reset_mods_config" => Some(Self::ResetModsConfig),
            "verify_game_files" => Some(Self::VerifyGameFiles),
            "clear_mods" => Some(Self::ClearMods),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::ClearDepotcache => "clear_depotcache",
            Self::CleanupOrphans => "cleanup_orphans",
            Self::ResetModsConfig => "reset_mods_config",
            Self::VerifyGameFiles => "verify_game_files",
            Self::ClearMods => "clear_mods",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
    Invalid(&'static str),
    Internal(&'static str),
}

impl Failure {
    fn into_api(self) -> ApiError {
        match self {
            Self::Invalid(message) => ApiError::invalid_request(message),
            Self::Internal(message) => ApiError::internal(message),
        }
    }
}

fn check_ok(key: &'static str, detail: &'static str) -> TroubleshootCheck {
    TroubleshootCheck {
        key,
        status: "ok",
        count: None,
        detail: Some(detail),
    }
}

fn check_ok_count(key: &'static str, count: u64, detail: &'static str) -> TroubleshootCheck {
    TroubleshootCheck {
        key,
        status: "ok",
        count: Some(count),
        detail: Some(detail),
    }
}

fn check_warning(key: &'static str, count: Option<u64>, detail: &'static str) -> TroubleshootCheck {
    TroubleshootCheck {
        key,
        status: "warning",
        count,
        detail: Some(detail),
    }
}

fn check_error(key: &'static str, detail: &'static str) -> TroubleshootCheck {
    TroubleshootCheck {
        key,
        status: "error",
        count: None,
        detail: Some(detail),
    }
}

fn check_skipped(key: &'static str, detail: &'static str) -> TroubleshootCheck {
    TroubleshootCheck {
        key,
        status: "skipped",
        count: None,
        detail: Some(detail),
    }
}

fn load_active_instance(paths: &Paths) -> Option<Instance> {
    let mut settings = SettingsStore::new(paths.clone()).load_read_only().ok()?;
    settings.ensure_instance_defaults(paths.root());
    settings.active_instance().cloned()
}

fn config_folder(instance: &Instance, root: &Path) -> PathBuf {
    let raw = instance.config_folder.trim();
    if raw.is_empty() {
        instance.resolved_folder(root)
    } else {
        PathBuf::from(raw)
    }
}

fn configured_absolute(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    path.is_absolute().then_some(path)
}

fn steamcmd_install_dir(instance: &Instance, root: &Path) -> Option<PathBuf> {
    let raw = instance.steamcmd_install_path.trim();
    let path = if raw.is_empty() {
        instance.resolved_folder(root)
    } else {
        PathBuf::from(raw)
    };
    path.is_absolute().then_some(path)
}

fn workshop_sources(instance: &Instance, root: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut sources = Vec::new();
    let mut seen = BTreeSet::new();

    if let Some(content) = configured_absolute(&instance.workshop_folder)
        && let Some(appworkshop) = content.parent().and_then(Path::parent)
    {
        let acf = appworkshop.join("appworkshop_294100.acf");
        if seen.insert(acf.clone()) {
            sources.push((acf, content));
        }
    }
    if let Some(install_dir) = steamcmd_install_dir(instance, root) {
        let acf = steamcmd_acf_path(&install_dir);
        let content = steamcmd_workshop_content_dir(&install_dir);
        if seen.insert(acf.clone()) {
            sources.push((acf, content));
        }
    }
    sources
}

fn count_files(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            total += count_files(&entry.path());
        } else if file_type.is_file() {
            total += 1;
        }
    }
    total
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<u64, Failure> {
    fs::create_dir_all(dst).map_err(|_| Failure::Internal("创建备份目录失败"))?;
    let mut total = 0;
    let entries = fs::read_dir(src).map_err(|_| Failure::Internal("读取待备份目录失败"))?;
    for entry in entries {
        let entry = entry.map_err(|_| Failure::Internal("读取待备份目录失败"))?;
        let file_type = entry
            .file_type()
            .map_err(|_| Failure::Internal("读取待备份文件类型失败"))?;
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            total += copy_dir_recursive(&entry.path(), &target)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &target).map_err(|_| Failure::Internal("写入备份文件失败"))?;
            total += 1;
        }
    }
    Ok(total)
}

fn create_backup_dir(paths: &Paths, action: &'static str) -> Result<PathBuf, Failure> {
    let now = SystemTime::now();
    let stamp = timestamp_name(now);
    let nanos = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos())
        .unwrap_or(0);
    let dir = paths
        .backups_dir()
        .join("troubleshoot")
        .join(format!("{stamp}-{action}-{nanos}"));
    fs::create_dir_all(&dir).map_err(|_| Failure::Internal("创建排查备份目录失败"))?;
    Ok(dir)
}

fn backup_file(source: &Path, backup_dir: &Path, name: &str) -> Result<bool, Failure> {
    if !source.is_file() {
        return Ok(false);
    }
    fs::copy(source, backup_dir.join(name)).map_err(|_| Failure::Internal("写入排查备份失败"))?;
    Ok(true)
}

fn workshop_orphan_count(document: &AcfWorkshop, content_dir: &Path) -> u64 {
    let mut installed: BTreeSet<String> = BTreeSet::new();
    if let Ok(entries) = fs::read_dir(content_dir) {
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit()) {
                installed.insert(name);
            }
        }
    }

    let mut recorded: BTreeSet<String> = BTreeSet::new();
    if let Some(workshop) = document.app_workshop() {
        for section_name in [ITEMS_INSTALLED, ITEM_DETAILS] {
            if let Some(section) = workshop
                .get_ci(section_name)
                .and_then(|value| value.as_map())
            {
                for (key, _) in section.entries() {
                    recorded.insert(key.clone());
                }
            }
        }
    }
    recorded.difference(&installed).count() as u64
}

fn build_report(paths: &Paths) -> TroubleshootReport {
    let mut loaded_settings = SettingsStore::new(paths.clone()).load_read_only().ok();
    if let Some(settings) = loaded_settings.as_mut() {
        settings.ensure_instance_defaults(paths.root());
    }
    let instance = loaded_settings
        .as_ref()
        .and_then(|settings| settings.active_instance())
        .cloned();

    let mut checks = Vec::new();
    let Some(instance) = instance else {
        checks.push(check_error("instance_paths", "无法读取实例设置"));
        checks.push(check_skipped("mods_config", "未加载实例设置"));
        checks.push(check_skipped("steamcmd_depotcache", "未加载实例设置"));
        checks.push(check_skipped("workshop_orphans", "未加载实例设置"));
        checks.push(check_skipped("acf_readable", "未加载实例设置"));
        return TroubleshootReport { checks };
    };

    let config_dir = config_folder(&instance, paths.root());
    let mut missing_dirs = 0u64;
    if !config_dir.is_dir() {
        missing_dirs += 1;
    }
    for raw in [
        &instance.game_folder,
        &instance.local_folder,
        &instance.workshop_folder,
    ] {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !Path::new(trimmed).is_dir() {
            missing_dirs += 1;
        }
    }
    if !config_dir.is_dir() {
        checks.push(check_warning(
            "instance_paths",
            Some(missing_dirs),
            "实例配置目录不存在",
        ));
    } else if missing_dirs > 0 {
        checks.push(check_warning(
            "instance_paths",
            Some(missing_dirs),
            "部分实例目录不存在",
        ));
    } else {
        checks.push(check_ok("instance_paths", "实例路径可用"));
    }

    let mods_config_path = config_dir.join("ModsConfig.xml");
    if !mods_config_path.is_file() {
        checks.push(check_warning("mods_config", None, "ModsConfig.xml 不存在"));
    } else {
        match ModsConfig::from_file(&mods_config_path) {
            Ok(config) => checks.push(check_ok_count(
                "mods_config",
                config.active_mods().len() as u64,
                "ModsConfig.xml 可读",
            )),
            Err(_) => checks.push(check_warning(
                "mods_config",
                None,
                "ModsConfig.xml 解析失败",
            )),
        }
    }

    match steamcmd_install_dir(&instance, paths.root()) {
        None => checks.push(check_error("steamcmd_depotcache", "SteamCMD 目录配置无效")),
        Some(install_dir) if !install_dir.is_dir() => {
            checks.push(check_warning(
                "steamcmd_depotcache",
                None,
                "SteamCMD 目录不存在",
            ));
        }
        Some(install_dir) => {
            let depotcache = steamcmd_depotcache_dir(&install_dir);
            if !depotcache.is_dir() {
                checks.push(check_warning(
                    "steamcmd_depotcache",
                    Some(0),
                    "depotcache 不存在",
                ));
            } else {
                checks.push(check_ok_count(
                    "steamcmd_depotcache",
                    count_files(&depotcache),
                    "depotcache 存在",
                ));
            }
        }
    }

    let sources = workshop_sources(&instance, paths.root());
    let mut checked_sources = 0u64;
    let mut parse_failed = false;
    let mut orphan_total = 0u64;
    for (acf, content) in &sources {
        if !acf.is_file() || !content.is_dir() {
            continue;
        }
        checked_sources += 1;
        match AcfWorkshop::from_file(acf) {
            Ok(document) => orphan_total += workshop_orphan_count(&document, content),
            Err(_) => parse_failed = true,
        }
    }
    if checked_sources == 0 {
        checks.push(check_warning(
            "workshop_orphans",
            Some(0),
            "缺少可用的 Workshop ACF 或内容目录",
        ));
    } else if orphan_total > 0 {
        checks.push(check_warning(
            "workshop_orphans",
            Some(orphan_total),
            if parse_failed {
                "存在孤儿条目且部分 ACF 解析失败"
            } else {
                "存在孤儿条目"
            },
        ));
    } else if parse_failed {
        checks.push(check_warning(
            "workshop_orphans",
            Some(0),
            "部分 Workshop ACF 解析失败",
        ));
    } else {
        checks.push(check_ok_count("workshop_orphans", 0, "无孤儿条目"));
    }

    let mut acf_files = 0u64;
    let mut readable = 0u64;
    for (acf, _) in &sources {
        if !acf.is_file() {
            continue;
        }
        acf_files += 1;
        if AcfWorkshop::from_file(acf).is_ok() {
            readable += 1;
        }
    }
    if acf_files == 0 {
        checks.push(check_warning("acf_readable", Some(0), "未找到 ACF 文件"));
    } else if readable == acf_files {
        checks.push(check_ok_count("acf_readable", readable, "ACF 可读"));
    } else if readable > 0 {
        checks.push(check_warning(
            "acf_readable",
            Some(readable),
            "部分 ACF 无法解析",
        ));
    } else {
        checks.push(TroubleshootCheck {
            key: "acf_readable",
            status: "error",
            count: Some(0),
            detail: Some("ACF 解析失败"),
        });
    }

    TroubleshootReport { checks }
}

fn parse_apply_request(body: &Value) -> Result<Action, ApiError> {
    let Some(object) = body.as_object() else {
        return Err(ApiError::invalid_request("请求体必须是 JSON 对象"));
    };
    if object.len() != 2 || !object.contains_key("action") || !object.contains_key("confirm") {
        return Err(ApiError::invalid_request(
            "请求体必须且只能包含 action 与 confirm",
        ));
    }
    let Some(action_raw) = object.get("action").and_then(Value::as_str) else {
        return Err(ApiError::invalid_request("action 必须是字符串"));
    };
    let Some(action) = Action::parse(action_raw) else {
        return Err(ApiError::invalid_request("不支持的排查动作"));
    };
    let Some(confirm) = object.get("confirm").and_then(Value::as_bool) else {
        return Err(ApiError::invalid_request("confirm 必须是布尔值"));
    };
    if !confirm {
        return Err(ApiError::invalid_request("执行排查动作需要 confirm: true"));
    }
    Ok(action)
}

fn write_vanilla_config(path: &Path) -> Result<(), Failure> {
    match ModsConfig::from_file(path) {
        Ok(mut config) => {
            let expansions: Vec<String> = config
                .known_expansions()
                .iter()
                .map(|entry| entry.as_str().to_string())
                .collect();
            config.set_active_mods([CORE_PACKAGE_ID]);
            config.set_known_expansions(expansions);
            config
                .write_to(path)
                .map_err(|_| Failure::Internal("写入 ModsConfig.xml 失败"))
        }
        Err(_) => {
            let mut config = ModsConfig::new(DEFAULT_GAME_VERSION);
            config.set_active_mods([CORE_PACKAGE_ID]);
            config
                .write_to(path)
                .map_err(|_| Failure::Internal("写入 ModsConfig.xml 失败"))
        }
    }
}

fn apply_with_opener<F>(
    paths: &Paths,
    action: Action,
    open_uri: &F,
) -> Result<TroubleshootApplyResult, Failure>
where
    F: Fn(&str) -> Result<(), String>,
{
    if action == Action::VerifyGameFiles {
        let backup_dir = create_backup_dir(paths, "verify_game_files")?;
        fs::write(
            backup_dir.join("verify_game_files.txt"),
            "action=verify_game_files\ntarget=steam://validate/294100\n",
        )
        .map_err(|_| Failure::Internal("写入排查备份失败"))?;
        open_uri(VALIDATE_GAME_URI)
            .map_err(|_| Failure::Internal("无法请求 Steam 校验游戏文件"))?;
        return Ok(TroubleshootApplyResult {
            action: action.as_str(),
            message: "已请求 Steam 校验游戏文件",
            detail: None,
        });
    }

    let instance = load_active_instance(paths).ok_or(Failure::Invalid("无法读取当前实例设置"))?;
    let root = paths.root();

    match action {
        Action::ClearDepotcache => {
            let install_dir = steamcmd_install_dir(&instance, root)
                .ok_or(Failure::Invalid("SteamCMD 内容目录未配置或无效"))?;
            if !install_dir.is_dir() {
                return Err(Failure::Invalid("SteamCMD 内容目录不存在"));
            }
            let depotcache = steamcmd_depotcache_dir(&install_dir);
            if !depotcache.is_dir() {
                return Ok(TroubleshootApplyResult {
                    action: action.as_str(),
                    message: "SteamCMD 下载缓存不存在，无需清理",
                    detail: None,
                });
            }
            let backup_dir = create_backup_dir(paths, "clear_depotcache")?;
            let backed_up = copy_dir_recursive(&depotcache, &backup_dir.join("depotcache"))?;
            let cleared = acf_ops::clear_depot_cache(&depotcache)
                .map_err(|_| Failure::Internal("清理 SteamCMD 下载缓存失败"))?;
            if !cleared {
                return Ok(TroubleshootApplyResult {
                    action: action.as_str(),
                    message: "SteamCMD 下载缓存已不存在",
                    detail: None,
                });
            }
            Ok(TroubleshootApplyResult {
                action: action.as_str(),
                message: "已清理 SteamCMD 下载缓存",
                detail: Some(format!("已备份 {backed_up} 个文件并移除 depotcache 目录")),
            })
        }
        Action::CleanupOrphans => {
            let sources: Vec<(PathBuf, PathBuf)> = workshop_sources(&instance, root)
                .into_iter()
                .filter(|(acf, content)| acf.is_file() && content.is_dir())
                .filter(|(acf, _)| AcfWorkshop::from_file(acf).is_ok())
                .collect();
            if sources.is_empty() {
                return Err(Failure::Invalid("未找到可清理的 Workshop ACF 或内容目录"));
            }
            let backup_dir = create_backup_dir(paths, "cleanup_orphans")?;
            for (index, (acf, _)) in sources.iter().enumerate() {
                backup_file(acf, &backup_dir, &format!("appworkshop_{index}.acf"))?;
            }
            let mut removed_total = 0usize;
            for (acf, content) in &sources {
                let report = acf_ops::cleanup_orphaned_items(acf, content)
                    .map_err(|_| Failure::Internal("清理 Workshop 孤儿条目失败"))?;
                removed_total += report.removed_pfids.len();
            }
            if removed_total == 0 {
                Ok(TroubleshootApplyResult {
                    action: action.as_str(),
                    message: "未发现需要清理的孤儿条目",
                    detail: Some(format!("已检查 {} 个 ACF 来源", sources.len())),
                })
            } else {
                Ok(TroubleshootApplyResult {
                    action: action.as_str(),
                    message: "已清理 Workshop 孤儿条目",
                    detail: Some(format!(
                        "已移除 {removed_total} 个孤儿条目（{} 个 ACF 来源）",
                        sources.len()
                    )),
                })
            }
        }
        Action::ResetModsConfig => {
            let config_dir = config_folder(&instance, root);
            if !config_dir.is_dir() {
                return Err(Failure::Invalid("配置目录不存在"));
            }
            let mods_config = config_dir.join("ModsConfig.xml");
            let backup_dir = create_backup_dir(paths, "reset_mods_config")?;
            let had_original = backup_file(&mods_config, &backup_dir, "ModsConfig.xml")?;
            write_vanilla_config(&mods_config)?;
            Ok(TroubleshootApplyResult {
                action: action.as_str(),
                message: "已重置 ModsConfig.xml 为原版基线",
                detail: Some(if had_original {
                    "激活列表仅保留 ludeon.rimworld；原配置已备份".to_string()
                } else {
                    "原 ModsConfig.xml 不存在，已创建原版基线配置".to_string()
                }),
            })
        }
        Action::ClearMods => {
            let game_dir = configured_absolute(&instance.game_folder)
                .ok_or(Failure::Invalid("游戏目录未配置或无效"))?;
            if !game_dir.is_dir() {
                return Err(Failure::Invalid("游戏目录不存在"));
            }
            let config_dir = config_folder(&instance, root);
            if !config_dir.is_dir() {
                return Err(Failure::Invalid("配置目录不存在"));
            }
            let mods_dir = game_dir.join("Mods");
            if mods_dir.exists() && !mods_dir.is_dir() {
                return Err(Failure::Invalid("本地 Mods 路径不是目录"));
            }
            let mods_config = config_dir.join("ModsConfig.xml");
            let backup_dir = create_backup_dir(paths, "clear_mods")?;
            let backed_up = if mods_dir.is_dir() {
                copy_dir_recursive(&mods_dir, &backup_dir.join("Mods"))?
            } else {
                0
            };
            backup_file(&mods_config, &backup_dir, "ModsConfig.xml")?;

            if mods_dir.is_dir() {
                let entries = fs::read_dir(&mods_dir)
                    .map_err(|_| Failure::Internal("读取本地 Mods 目录失败"))?;
                for entry in entries {
                    let entry = entry.map_err(|_| Failure::Internal("读取本地 Mods 目录失败"))?;
                    let file_type = entry
                        .file_type()
                        .map_err(|_| Failure::Internal("读取本地 Mods 文件类型失败"))?;
                    if file_type.is_dir() {
                        fs::remove_dir_all(entry.path())
                            .map_err(|_| Failure::Internal("清空本地 Mods 目录失败"))?;
                    } else {
                        fs::remove_file(entry.path())
                            .map_err(|_| Failure::Internal("清空本地 Mods 目录失败"))?;
                    }
                }
            } else {
                fs::create_dir_all(&mods_dir)
                    .map_err(|_| Failure::Internal("创建空 Mods 目录失败"))?;
            }
            write_vanilla_config(&mods_config)?;
            Ok(TroubleshootApplyResult {
                action: action.as_str(),
                message: "已清空本地模组并重置 ModsConfig.xml",
                detail: Some(format!(
                    "已备份 {backed_up} 个本地模组文件；激活列表仅保留 ludeon.rimworld"
                )),
            })
        }
        Action::VerifyGameFiles => unreachable!("handled above"),
    }
}

/// `GET /api/troubleshoot/audit`：只读审计，不修改任何文件。
pub async fn audit(State(state): State<AppState>) -> Result<Json<TroubleshootReport>, ApiError> {
    let paths = state.paths().clone();
    let report = tokio::task::spawn_blocking(move || build_report(&paths))
        .await
        .map_err(|_| ApiError::internal("问题排查审计执行失败"))?;
    Ok(Json(report))
}

/// `POST /api/troubleshoot/apply`：严格校验 `{ action, confirm }`，只读模式 409。
pub async fn apply(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<TroubleshootApplyResult>, ApiError> {
    let action = parse_apply_request(&body)?;
    let health = state.settings_health();
    if health.read_only {
        return Err(ApiError::conflict("设置处于只读模式，无法执行排查动作"));
    }
    crate::bisect::ensure_not_active(&state)?;
    let paths = state.paths().clone();
    let result = tokio::task::spawn_blocking(move || {
        let opener =
            |uri: &str| riman_integrations::shell::open_uri(uri).map_err(|error| error.to_string());
        apply_with_opener(&paths, action, &opener)
    })
    .await
    .map_err(|_| ApiError::internal("排查动作执行失败"))?;
    result.map(Json).map_err(Failure::into_api)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn unique_root(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "riman-troubleshoot-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn verify_game_files_opens_fixed_uri_and_creates_backup_marker() {
        let root = unique_root("verify");
        fs::create_dir_all(&root).expect("建临时根目录");
        let paths = Paths::from_root(root.clone());
        let called = Mutex::new(Vec::<String>::new());
        let result = apply_with_opener(&paths, Action::VerifyGameFiles, &|uri| {
            called.lock().expect("锁调用记录").push(uri.to_string());
            Ok(())
        })
        .expect("校验动作应成功");
        assert_eq!(result.action, "verify_game_files");
        assert_eq!(
            called.lock().expect("读取调用记录").as_slice(),
            [VALIDATE_GAME_URI]
        );

        let backup_root = paths.backups_dir().join("troubleshoot");
        let entries: Vec<PathBuf> = fs::read_dir(&backup_root)
            .expect("读排查备份目录")
            .flatten()
            .map(|entry| entry.path())
            .collect();
        assert_eq!(entries.len(), 1, "应创建一份排查备份目录");
        assert!(
            entries[0].join("verify_game_files.txt").is_file(),
            "应写入校验动作备份标记"
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn audit_report_never_contains_absolute_paths() {
        let root = unique_root("audit");
        fs::create_dir_all(&root).expect("建临时根目录");
        let config_dir = root.join("Config");
        fs::create_dir_all(&config_dir).expect("建配置目录");
        let mut config = ModsConfig::new("1.4");
        config.set_active_mods([CORE_PACKAGE_ID]);
        config
            .write_to(&config_dir.join("ModsConfig.xml"))
            .expect("写 ModsConfig");
        let document = serde_json::json!({
            "schema_version": 1,
            "current_instance": "Default",
            "instances": {
                "Default": {
                    "name": "Default",
                    "config_folder": config_dir.display().to_string(),
                    "local_folder": ""
                }
            }
        });
        fs::write(root.join("settings.json"), document.to_string()).expect("写设置");
        let paths = Paths::from_root(root.clone());
        let report = build_report(&paths);
        let json = serde_json::to_string(&report).expect("序列化报告");
        assert!(
            !json.contains(root.to_string_lossy().as_ref()),
            "报告不应回显路径"
        );
        assert_eq!(report.checks.len(), 5);
        fs::remove_dir_all(&root).ok();
    }
}
