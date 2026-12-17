//! 设置页「RimWorld 路径 / 数据库来源」的可用性与可访问性标签（ADR 0026）。
//!
//! - `GET /api/settings/availability`：只读 `<root>/availability.json` 快照，指纹与当前
//!   配置不一致或超过 TTL 时标 `stale = true`，由前端触发重新检测；不联网。
//! - `POST /api/settings/availability/check`：重新检测并持久化快照。路径与本地文件在
//!   `spawn_blocking` 里检查；URL / Git 仓库通过可注入的探测函数并发探测（默认走
//!   integrations，测试注入，H14）。
//!
//! 响应与状态文件都只出现稳定状态码与原因码，不回传路径 / URL / 仓库地址（H12 / I1）。

use std::collections::BTreeMap;
use std::path::Path;

use axum::Json;
use axum::extract::State;
use futures_util::future::join_all;
use rimsort_core::availability::{
    AVAILABILITY_SCHEMA_VERSION, AvailabilityRecord, AvailabilitySnapshot, AvailabilityStatus,
    instance_paths_fingerprint, load_availability_file, save_availability_file, source_fingerprint,
};
use rimsort_core::db::source::{
    external_repo_dir_name, is_configured_file_source, is_disabled_source,
};
use rimsort_core::{Instance, Paths, Settings, SettingsStore, has_rimworld_executable};
use serde::Serialize;

use crate::api::{validate_download_url, validate_git_repo_url};
use crate::error::ApiError;
use crate::instance_paths::{current_instance, same_path};
use crate::state::{AppState, ProbeTarget};
use crate::task::now_secs;

/// 快照新鲜度：超过该时长后 GET 标 `stale`，前端自动重新检测。
pub const AVAILABILITY_TTL_SECS: u64 = 60;

pub const PATH_KEYS: [&str; 4] = [
    "game_folder",
    "config_folder",
    "local_folder",
    "workshop_folder",
];

/// 单个路径字段 / 数据库来源的标签数据。
#[derive(Debug, Clone, Serialize)]
pub struct AvailabilityItem {
    /// `available` / `unavailable` / `disabled` / `unset` / `unknown`。
    pub state: &'static str,
    /// 稳定原因码（如 `no_executable` / `missing_file` / `not_found`），由前端翻译。
    pub reason: Option<String>,
    /// 该条记录最近一次检测的 Unix 秒；未检测时为 `null`。
    pub checked_at: Option<u64>,
}

/// `GET /api/settings/availability` 与 `POST /api/settings/availability/check` 的响应。
#[derive(Debug, Clone, Serialize)]
pub struct AvailabilityReport {
    /// 已知条目里最近一次检测时间；全部未检测时为 `null`。
    pub checked_at: Option<u64>,
    /// 是否有条目未检测、配置已变更或已超过 TTL。
    pub stale: bool,
    pub paths: BTreeMap<String, AvailabilityItem>,
    pub sources: BTreeMap<String, AvailabilityItem>,
}

struct CurrentConfig {
    instance: Instance,
    settings: Settings,
}

struct SourceFields<'a> {
    key: &'static str,
    source: &'a str,
    file_path: &'a str,
    url: &'a str,
    repo: &'a str,
    url_field: &'static str,
    repo_field: &'static str,
}

enum SourceCheck {
    Done(AvailabilityStatus, Option<&'static str>),
    Probe(ProbeTarget),
}

struct PreparedSource {
    key: &'static str,
    fingerprint: String,
    check: SourceCheck,
}

type PreparedCheck = (
    CurrentConfig,
    BTreeMap<String, AvailabilityRecord>,
    Vec<PreparedSource>,
);

pub async fn get(State(state): State<AppState>) -> Result<Json<AvailabilityReport>, ApiError> {
    let paths = state.paths().clone();
    let report = tokio::task::spawn_blocking(move || -> Result<AvailabilityReport, ApiError> {
        let config = load_current_config(&paths)?;
        let snapshot = match load_availability_file(&paths.availability_file()) {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) => AvailabilitySnapshot::new(),
            Err(reason) => {
                tracing::warn!(%reason, "可用性状态文件无法读取，按未检测降级");
                AvailabilitySnapshot::new()
            }
        };
        Ok(build_report(&snapshot, &config, now_secs()))
    })
    .await
    .map_err(|error| ApiError::internal(format!("读取可用性状态失败：{error}")))??;
    Ok(Json(report))
}

pub async fn check(State(state): State<AppState>) -> Result<Json<AvailabilityReport>, ApiError> {
    let _guard = state.availability_check_lock().lock().await;
    let paths = state.paths().clone();
    let now = now_secs();

    let (config, path_records, prepared_sources) =
        tokio::task::spawn_blocking(move || -> Result<PreparedCheck, ApiError> {
            let config = load_current_config(&paths)?;
            let path_fingerprint = instance_paths_fingerprint(&config.instance);
            let path_records = evaluate_paths(&config.instance, &path_fingerprint, now);
            let prepared_sources = prepare_sources(&config.settings);
            Ok((config, path_records, prepared_sources))
        })
        .await
        .map_err(|error| ApiError::internal(format!("可用性检测失败：{error}")))??;

    let mut source_records = BTreeMap::new();
    let mut pending = Vec::new();
    for source in prepared_sources {
        match source.check {
            SourceCheck::Done(status, reason) => {
                source_records.insert(
                    source.key.to_string(),
                    AvailabilityRecord {
                        fingerprint: source.fingerprint,
                        state: status,
                        reason: reason.map(str::to_string),
                        checked_at: now,
                    },
                );
            }
            SourceCheck::Probe(target) => pending.push((source.key, source.fingerprint, target)),
        }
    }

    let probes = pending.into_iter().map(|(key, fingerprint, target)| {
        let state = state.clone();
        async move {
            let outcome = state.run_availability_probe(target).await;
            let (status, reason) = if outcome.reachable {
                (AvailabilityStatus::Available, None)
            } else {
                (
                    AvailabilityStatus::Unavailable,
                    Some(outcome.reason.unwrap_or("unreachable")),
                )
            };
            (
                key,
                AvailabilityRecord {
                    fingerprint,
                    state: status,
                    reason: reason.map(str::to_string),
                    checked_at: now,
                },
            )
        }
    });
    for (key, record) in join_all(probes).await {
        source_records.insert(key.to_string(), record);
    }

    let snapshot = AvailabilitySnapshot {
        schema_version: AVAILABILITY_SCHEMA_VERSION,
        paths: path_records,
        sources: source_records,
    };
    let report = build_report(&snapshot, &config, now);

    let availability_path = state.paths().availability_file();
    let snapshot_for_save = snapshot.clone();
    let saved = tokio::task::spawn_blocking(move || {
        save_availability_file(&availability_path, &snapshot_for_save)
    })
    .await;
    match saved {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::warn!(kind = error.kind(), "可用性状态快照写入失败"),
        Err(_) => tracing::warn!("可用性状态快照写入任务失败"),
    }

    Ok(Json(report))
}

fn load_current_config(paths: &Paths) -> Result<CurrentConfig, ApiError> {
    let loaded = SettingsStore::new(paths.clone())
        .load()
        .map_err(|error| ApiError::internal(format!("读取设置失败：{error}")))?;
    let instance = current_instance(&loaded.settings)?.clone();
    Ok(CurrentConfig {
        instance,
        settings: loaded.settings,
    })
}

fn build_report(
    snapshot: &AvailabilitySnapshot,
    config: &CurrentConfig,
    now: u64,
) -> AvailabilityReport {
    let path_fingerprint = instance_paths_fingerprint(&config.instance);
    let mut paths = BTreeMap::new();
    let mut sources = BTreeMap::new();
    let mut stale = false;
    let mut latest: Option<u64> = None;

    for key in PATH_KEYS {
        let item = item_for(
            snapshot.paths.get(key),
            &path_fingerprint,
            now,
            &mut stale,
            &mut latest,
        );
        paths.insert(key.to_string(), item);
    }
    for fields in source_fields(&config.settings) {
        let fingerprint =
            source_fingerprint(fields.source, fields.file_path, fields.url, fields.repo);
        let item = item_for(
            snapshot.sources.get(fields.key),
            &fingerprint,
            now,
            &mut stale,
            &mut latest,
        );
        sources.insert(fields.key.to_string(), item);
    }

    AvailabilityReport {
        checked_at: latest,
        stale,
        paths,
        sources,
    }
}

fn item_for(
    record: Option<&AvailabilityRecord>,
    fingerprint: &str,
    now: u64,
    stale: &mut bool,
    latest: &mut Option<u64>,
) -> AvailabilityItem {
    let Some(record) = record.filter(|record| record.fingerprint == fingerprint) else {
        *stale = true;
        return AvailabilityItem {
            state: "unknown",
            reason: None,
            checked_at: None,
        };
    };
    *latest = Some(latest.map_or(record.checked_at, |value| value.max(record.checked_at)));
    if now.saturating_sub(record.checked_at) > AVAILABILITY_TTL_SECS {
        *stale = true;
    }
    AvailabilityItem {
        state: record.state.as_str(),
        reason: record.reason.clone(),
        checked_at: Some(record.checked_at),
    }
}

fn record(
    fingerprint: &str,
    status: AvailabilityStatus,
    reason: Option<&str>,
    now: u64,
) -> AvailabilityRecord {
    AvailabilityRecord {
        fingerprint: fingerprint.to_string(),
        state: status,
        reason: reason.map(str::to_string),
        checked_at: now,
    }
}

fn evaluate_paths(
    instance: &Instance,
    fingerprint: &str,
    now: u64,
) -> BTreeMap<String, AvailabilityRecord> {
    let game = instance.game_folder.trim();
    let config = instance.config_folder.trim();
    let local = instance.local_folder.trim();
    let workshop = instance.workshop_folder.trim();

    let game_status = path_status(game, |path| {
        if !path.is_dir() {
            return Err("dir_missing");
        }
        if !has_rimworld_executable(path) {
            return Err("no_executable");
        }
        Ok(())
    });
    let config_status = path_status(config, |path| {
        if !path.is_dir() {
            return Err("dir_missing");
        }
        if !path.join("ModsConfig.xml").is_file() {
            return Err("no_mods_config");
        }
        Ok(())
    });
    let local_status = path_status(local, |path| {
        if !path.is_dir() {
            return Err("dir_missing");
        }
        let expected = (!game.is_empty()).then(|| Path::new(game).join("Mods"));
        if !expected
            .as_deref()
            .is_some_and(|expected| same_path(path, expected))
        {
            return Err("not_mods_subdir");
        }
        Ok(())
    });
    let workshop_status = path_status(workshop, |path| {
        if !path.is_dir() {
            return Err("dir_missing");
        }
        Ok(())
    });

    let mut records = BTreeMap::new();
    for (key, (status, reason)) in [
        ("game_folder", game_status),
        ("config_folder", config_status),
        ("local_folder", local_status),
        ("workshop_folder", workshop_status),
    ] {
        records.insert(key.to_string(), record(fingerprint, status, reason, now));
    }
    records
}

fn path_status(
    raw: &str,
    check: impl FnOnce(&Path) -> Result<(), &'static str>,
) -> (AvailabilityStatus, Option<&'static str>) {
    if raw.is_empty() {
        return (AvailabilityStatus::Unset, None);
    }
    let path = Path::new(raw);
    if !path.is_absolute() {
        return (AvailabilityStatus::Unavailable, Some("not_absolute"));
    }
    match check(path) {
        Ok(()) => (AvailabilityStatus::Available, None),
        Err(reason) => (AvailabilityStatus::Unavailable, Some(reason)),
    }
}

fn source_fields(settings: &Settings) -> [SourceFields<'_>; 5] {
    [
        SourceFields {
            key: "steam",
            source: &settings.external_steam_metadata_source,
            file_path: &settings.external_steam_metadata_file_path,
            url: &settings.external_steam_metadata_url,
            repo: &settings.external_steam_metadata_repo,
            url_field: "external_steam_metadata_url",
            repo_field: "external_steam_metadata_repo",
        },
        SourceFields {
            key: "community_rules",
            source: &settings.external_community_rules_metadata_source,
            file_path: &settings.external_community_rules_file_path,
            url: &settings.external_community_rules_url,
            repo: &settings.external_community_rules_repo,
            url_field: "external_community_rules_url",
            repo_field: "external_community_rules_repo",
        },
        SourceFields {
            key: "no_version_warning",
            source: &settings.external_no_version_warning_metadata_source,
            file_path: &settings.external_no_version_warning_file_path,
            url: &settings.external_no_version_warning_url,
            repo: &settings.external_no_version_warning_repo_path,
            url_field: "external_no_version_warning_url",
            repo_field: "external_no_version_warning_repo_path",
        },
        SourceFields {
            key: "use_this_instead",
            source: &settings.external_use_this_instead_metadata_source,
            file_path: &settings.external_use_this_instead_file_path,
            url: &settings.external_use_this_instead_url,
            repo: &settings.external_use_this_instead_repo_path,
            url_field: "external_use_this_instead_url",
            repo_field: "external_use_this_instead_repo_path",
        },
        SourceFields {
            key: "rimworld_versions",
            source: &settings.external_rimworld_versions_metadata_source,
            file_path: &settings.external_rimworld_versions_file_path,
            url: &settings.external_rimworld_versions_url,
            repo: &settings.external_rimworld_versions_repo_path,
            url_field: "external_rimworld_versions_url",
            repo_field: "external_rimworld_versions_repo_path",
        },
    ]
}

fn prepare_sources(settings: &Settings) -> Vec<PreparedSource> {
    source_fields(settings)
        .into_iter()
        .map(|fields| {
            let fingerprint =
                source_fingerprint(fields.source, fields.file_path, fields.url, fields.repo);
            let check = evaluate_source_config(&fields);
            PreparedSource {
                key: fields.key,
                fingerprint,
                check,
            }
        })
        .collect()
}

fn evaluate_source_config(fields: &SourceFields<'_>) -> SourceCheck {
    let source = fields.source.trim();
    if source.is_empty() {
        return SourceCheck::Done(AvailabilityStatus::Unset, None);
    }
    if is_disabled_source(source) {
        return SourceCheck::Done(AvailabilityStatus::Disabled, None);
    }
    if is_configured_file_source(source) {
        let raw = fields.file_path.trim();
        if raw.is_empty() {
            return SourceCheck::Done(AvailabilityStatus::Unavailable, Some("missing_file"));
        }
        let path = Path::new(raw);
        if !path.is_file() {
            return SourceCheck::Done(AvailabilityStatus::Unavailable, Some("missing_file"));
        }
        return match std::fs::File::open(path) {
            Ok(_) => SourceCheck::Done(AvailabilityStatus::Available, None),
            Err(_) => SourceCheck::Done(AvailabilityStatus::Unavailable, Some("unreadable_file")),
        };
    }
    if source == "Configured URL" {
        let Ok(url) = validate_download_url(fields.url, fields.url_field) else {
            return SourceCheck::Done(AvailabilityStatus::Unavailable, Some("invalid_url"));
        };
        if external_repo_dir_name(fields.repo).is_none() {
            return SourceCheck::Done(AvailabilityStatus::Unavailable, Some("invalid_repo"));
        }
        return SourceCheck::Probe(ProbeTarget::Http(url));
    }
    if source == "Configured git repository" {
        let Ok(repo) = validate_git_repo_url(fields.repo, fields.repo_field) else {
            return SourceCheck::Done(AvailabilityStatus::Unavailable, Some("invalid_repo"));
        };
        if external_repo_dir_name(&repo).is_none() {
            return SourceCheck::Done(AvailabilityStatus::Unavailable, Some("invalid_repo"));
        }
        return SourceCheck::Probe(ProbeTarget::GitRepo(repo));
    }
    SourceCheck::Done(AvailabilityStatus::Unavailable, Some("invalid_source"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-settings-availability-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn make_fake_game(dir: &Path) {
        std::fs::create_dir_all(dir).expect("mkdir game");
        #[cfg(windows)]
        std::fs::write(dir.join("RimWorldWin64.exe"), b"exe").expect("write exe");
        #[cfg(target_os = "macos")]
        {
            // macOS 只认 `*.app` 目录本身，调用方已把目录名设成 `RimWorld.app`。
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let exe = dir.join("RimWorldLinux");
            std::fs::write(&exe, b"exe").expect("write exe");
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
    }

    #[test]
    fn evaluates_paths_with_expected_statuses_and_reasons() {
        let root = temp_dir("paths");
        let game_name = if cfg!(target_os = "macos") {
            "RimWorld.app"
        } else {
            "RimWorld"
        };
        let game = root.join(game_name);
        make_fake_game(&game);
        let config = game.join("Config");
        std::fs::create_dir_all(&config).expect("mkdir config");
        std::fs::write(config.join("ModsConfig.xml"), "<ModsConfigData/>")
            .expect("write mods config");
        let local = game.join("Mods");
        std::fs::create_dir_all(&local).expect("mkdir local");
        let workshop = root.join("workshop");
        std::fs::create_dir_all(&workshop).expect("mkdir workshop");

        let mut instance = Instance::default();
        instance.game_folder = game.display().to_string();
        instance.config_folder = config.display().to_string();
        instance.local_folder = local.display().to_string();
        instance.workshop_folder = workshop.display().to_string();
        let fp = instance_paths_fingerprint(&instance);
        let records = evaluate_paths(&instance, &fp, 100);
        for key in PATH_KEYS {
            let record = records.get(key).expect("record");
            assert_eq!(record.state, AvailabilityStatus::Available, "{key}");
            assert_eq!(record.reason, None, "{key}");
            assert_eq!(record.checked_at, 100);
        }

        let mut missing = instance.clone();
        let absent = root.join("absent");
        missing.game_folder = absent.display().to_string();
        missing.config_folder = absent.display().to_string();
        missing.local_folder = absent.display().to_string();
        missing.workshop_folder = absent.display().to_string();
        let records = evaluate_paths(&missing, "fp", 1);
        assert_eq!(
            records["game_folder"].state,
            AvailabilityStatus::Unavailable
        );
        assert_eq!(
            records["game_folder"].reason.as_deref(),
            Some("dir_missing")
        );
        assert_eq!(
            records["workshop_folder"].reason.as_deref(),
            Some("dir_missing")
        );

        // 目录存在但缺可执行文件 / ModsConfig.xml / 不是 <game>/Mods。
        let empty_game = root.join("empty-game");
        let empty_config = root.join("empty-config");
        std::fs::create_dir_all(&empty_game).expect("mkdir");
        std::fs::create_dir_all(&empty_config).expect("mkdir");
        let mut bad = Instance::default();
        bad.game_folder = empty_game.display().to_string();
        bad.config_folder = empty_config.display().to_string();
        bad.local_folder = root.join("stray-mods").display().to_string();
        std::fs::create_dir_all(root.join("stray-mods")).expect("mkdir stray");
        let records = evaluate_paths(&bad, "fp", 1);
        assert_eq!(
            records["game_folder"].reason.as_deref(),
            Some("no_executable")
        );
        assert_eq!(
            records["config_folder"].reason.as_deref(),
            Some("no_mods_config")
        );
        assert_eq!(
            records["local_folder"].reason.as_deref(),
            Some("not_mods_subdir")
        );

        // 空路径 → unset；相对路径 → not_absolute。
        let empty = Instance::default();
        let records = evaluate_paths(&empty, "fp", 1);
        for key in PATH_KEYS {
            assert_eq!(records[key].state, AvailabilityStatus::Unset, "{key}");
        }
        let mut relative = Instance::default();
        relative.game_folder = "relative/game".to_string();
        let records = evaluate_paths(&relative, "fp", 1);
        assert_eq!(
            records["game_folder"].state,
            AvailabilityStatus::Unavailable
        );
        assert_eq!(
            records["game_folder"].reason.as_deref(),
            Some("not_absolute")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    fn fields<'a>(
        source: &'a str,
        file_path: &'a str,
        url: &'a str,
        repo: &'a str,
    ) -> SourceFields<'a> {
        SourceFields {
            key: "steam",
            source,
            file_path,
            url,
            repo,
            url_field: "url_field",
            repo_field: "repo_field",
        }
    }

    #[test]
    fn evaluates_source_configs_without_network() {
        let root = temp_dir("sources");
        let present = root.join("metadata.json");
        std::fs::write(&present, b"{}").expect("write metadata");

        assert!(matches!(
            evaluate_source_config(&fields("  ", "", "", "")),
            SourceCheck::Done(AvailabilityStatus::Unset, None)
        ));
        assert!(matches!(
            evaluate_source_config(&fields("Disabled", "", "", "")),
            SourceCheck::Done(AvailabilityStatus::Disabled, None)
        ));

        let present_str = present.to_string_lossy().to_string();
        assert!(matches!(
            evaluate_source_config(&fields("Configured file path", &present_str, "", "")),
            SourceCheck::Done(AvailabilityStatus::Available, None)
        ));
        assert!(matches!(
            evaluate_source_config(&fields(
                "Configured file path",
                &root.join("missing.json").display().to_string(),
                "",
                ""
            )),
            SourceCheck::Done(AvailabilityStatus::Unavailable, Some("missing_file"))
        ));

        assert!(matches!(
            evaluate_source_config(&fields(
                "Configured URL",
                "",
                "ftp://example.invalid/a.zip",
                "https://github.com/a/b"
            )),
            SourceCheck::Done(AvailabilityStatus::Unavailable, Some("invalid_url"))
        ));
        assert!(matches!(
            evaluate_source_config(&fields(
                "Configured URL",
                "",
                "https://example.invalid/a.zip",
                "not a repo"
            )),
            SourceCheck::Done(AvailabilityStatus::Unavailable, Some("invalid_repo"))
        ));
        match evaluate_source_config(&fields(
            "Configured URL",
            "",
            "https://example.invalid/a.zip",
            "https://github.com/example/ModDb",
        )) {
            SourceCheck::Probe(ProbeTarget::Http(url)) => {
                assert_eq!(url, "https://example.invalid/a.zip")
            }
            _ => panic!("Configured URL 应走 HTTP 探测"),
        }

        assert!(matches!(
            evaluate_source_config(&fields(
                "Configured git repository",
                "",
                "",
                "ftp://example.invalid/repo"
            )),
            SourceCheck::Done(AvailabilityStatus::Unavailable, Some("invalid_repo"))
        ));
        match evaluate_source_config(&fields(
            "Configured git repository",
            "",
            "",
            "https://github.com/example/ModDb",
        )) {
            SourceCheck::Probe(ProbeTarget::GitRepo(repo)) => {
                assert_eq!(repo, "https://github.com/example/ModDb")
            }
            _ => panic!("Configured git repository 应走 Git 探测"),
        }

        assert!(matches!(
            evaluate_source_config(&fields("Something else", "", "", "")),
            SourceCheck::Done(AvailabilityStatus::Unavailable, Some("invalid_source"))
        ));

        let _ = std::fs::remove_dir_all(&root);
    }
}
