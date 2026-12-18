//! 单一应用状态（ADR 0001 D4）。
//!
//! 面板不各持副本：扫描结果、激活顺序、任务都挂在同一个 `AppState` 上，
//! 写操作只经 core 的用例函数，server 只做装配。事件总线是 `broadcast`，
//! 订阅者（SSE）落后时丢事件不阻塞写路径——任务真值以 `GET /api/tasks` 为准。

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

use riman_core::bisect::BisectSession;
use riman_core::migration::{self, LegacyStats, MigrationStatus};
use riman_core::settings::{UiPrefs, UiPrefsStore};
use riman_core::{
    ListedMod, LoadStatus, ModSummary, Paths, SettingsStore, ToddsConvertedEntry,
    ToddsConvertedSource, ToddsConvertedState,
};
use riman_integrations::autodetect::{self, DetectedPaths};
use riman_integrations::cancel::CancelToken;
use riman_integrations::cnb::DEFAULT_BASE_URL as CNB_BASE_URL;
use riman_integrations::github::DEFAULT_BASE_URL as GITHUB_BASE_URL;
use riman_integrations::github::Release as GitHubRelease;
use riman_integrations::rentry::DEFAULT_BASE_URL as RENTRY_BASE_URL;
use riman_integrations::steam::availability;
use riman_integrations::steam::webapi::DEFAULT_BASE_URL;
use riman_integrations::steam::worker;
use riman_integrations::update::PreparedUpdate;
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch};

use crate::event::ServerEvent;
use crate::settings::SettingsSummary;
use crate::task::{Task, TaskStatus, now_secs};
use crate::token::Token;

/// 事件缓冲：UI 断线重连期间允许落后 64 条，再多就丢。
const EVENT_BUFFER: usize = 64;
/// GitHub Release 持久化缓存 schema 版本（ADR 0028 P1）。
const GITHUB_RELEASES_CACHE_SCHEMA_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct GitHubReleaseCacheFile {
    schema_version: u32,
    entries: BTreeMap<String, Vec<GitHubRelease>>,
}

fn load_github_releases_cache(path: &Path) -> BTreeMap<String, Vec<GitHubRelease>> {
    match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice::<GitHubReleaseCacheFile>(&bytes) {
            Ok(file) if file.schema_version == GITHUB_RELEASES_CACHE_SCHEMA_VERSION => file.entries,
            Ok(file) => {
                tracing::warn!(
                    schema_version = file.schema_version,
                    "GitHub Release 缓存版本不匹配，已忽略"
                );
                BTreeMap::new()
            }
            Err(_) => {
                tracing::warn!("GitHub Release 缓存无法解析，已忽略");
                BTreeMap::new()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
        Err(_) => {
            tracing::warn!("GitHub Release 缓存无法读取，已忽略");
            BTreeMap::new()
        }
    }
}

fn save_github_releases_cache(
    path: &Path,
    entries: &BTreeMap<String, Vec<GitHubRelease>>,
) -> std::io::Result<()> {
    let payload = serde_json::to_vec_pretty(&GitHubReleaseCacheFile {
        schema_version: GITHUB_RELEASES_CACHE_SCHEMA_VERSION,
        entries: entries.clone(),
    })
    .map_err(std::io::Error::other)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, payload)?;
    if let Err(error) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(())
}

#[derive(Clone)]
pub struct AppState {
    inner: Arc<Inner>,
}

/// Steamworks 就绪状态。
///
/// 不持有原生客户端：Steam 客户端按进程追踪 App Running，长期驻留的 server 一旦初始化
/// Steamworks，取消订阅清理会被推迟到进程退出。实际原生调用都放在一次性子进程里执行。
#[derive(Debug, Clone, Default)]
enum SteamworksState {
    /// 尚未探测，或 Steam 客户端已停止（旧的 ready 缓存已失效）。
    #[default]
    Uninitialized,
    /// feature 未编译或当前实例未启用集成。
    Disabled,
    /// 已尝试探测但初始化失败（原因供门控提示）。
    Unavailable(String),
    /// 最近一次探测初始化成功。
    Ready,
}

/// `/api/settings/health` 的载荷：只报状态与路径，不回传设置值（H12）。
#[derive(Debug, Clone, Serialize)]
pub struct SettingsHealth {
    pub schema_version: u32,
    pub status: &'static str,
    pub read_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub settings_file: String,
    pub backup_dir: String,
    pub warnings: Vec<SettingsWarning>,
    /// 当前解析的数据根（ADR 0014）。
    pub data_root: String,
    /// 数据根来源：`env` / `dev` / `default` / `fallback`。
    pub root_source: String,
    /// 旧根存在且新根未初始化：桌面壳 / serve 进入迁移模式。
    pub migration_required: bool,
    /// 探测到的旧根候选（含 `settings.json`，按修改时间从新到旧）。
    pub legacy_roots: Vec<String>,
    /// 默认旧根（多候选取最新）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_legacy: Option<String>,
    /// 默认旧根的待复制规模（`migration_required` 时给出）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy_stats: Option<LegacyStats>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SettingsWarning {
    pub field: String,
    pub detail: String,
}

/// 启动时解析出来的实例上下文：扫描根与 `ModsConfig.xml` 的位置。
///
/// 只有装配层用：路径来自 `settings.json` 的 active instance，领域层不读设置（I3）。
#[derive(Debug, Clone)]
pub struct InstanceRuntime {
    pub name: String,
    pub config_folder: PathBuf,
    pub mods_config: PathBuf,
    pub local_folder: Option<PathBuf>,
    pub workshop_folder: Option<PathBuf>,
    pub game_folder: Option<PathBuf>,
}

/// 启动游戏的请求；测试用 [`AppState::set_launch_handler`] 捕获，不真正拉起进程。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchRequest {
    SteamProtocol { app_id: u32, args: String },
    Direct { game_folder: PathBuf, args: String },
}

impl LaunchRequest {
    pub fn via_protocol(&self) -> bool {
        matches!(self, Self::SteamProtocol { .. })
    }
}

pub type LaunchFuture = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;
pub type LaunchHandler = Arc<dyn Fn(LaunchRequest) -> LaunchFuture + Send + Sync>;

/// RimWorld 路径自动探测（默认走平台探测；测试注入 `|| None`，H14）。
pub type AutodetectProbe = Arc<dyn Fn() -> Option<DetectedPaths> + Send + Sync>;

/// 设置页可用性检测的目标：HTTP(S) 下载地址或 Git 仓库地址（ADR 0026）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeTarget {
    Http(String),
    GitRepo(String),
}

/// 可用性探测结果：只带稳定原因码，不含 URL / 路径 / 响应体（H12）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOutcome {
    pub reachable: bool,
    pub reason: Option<&'static str>,
}

impl ProbeOutcome {
    pub fn ok() -> Self {
        Self {
            reachable: true,
            reason: None,
        }
    }

    pub fn failed(reason: &'static str) -> Self {
        Self {
            reachable: false,
            reason: Some(reason),
        }
    }
}

pub type AvailabilityProbeFuture = Pin<Box<dyn Future<Output = ProbeOutcome> + Send>>;
pub type AvailabilityProbe = Arc<dyn Fn(ProbeTarget) -> AvailabilityProbeFuture + Send + Sync>;

/// Steam 进程探测（默认读真实进程；测试注入固定值，H14）。
pub type SteamProbe = Arc<dyn Fn() -> bool + Send + Sync>;

/// 拉起 Steam 客户端（默认按平台拉起；测试注入，H14）。
pub type SteamLauncher = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

/// 安装后执行一次 `steamcmd +quit` 自更新（默认走 integrations；测试注入，H14）。
pub type SteamCmdSelfUpdateFuture = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;
pub type SteamCmdSelfUpdate =
    Arc<dyn Fn(PathBuf, CancelToken) -> SteamCmdSelfUpdateFuture + Send + Sync>;

/// Steamworks 一次性探测（默认走 `steamworks-worker probe`；测试注入，H14）。
pub type SteamworksProbe = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

/// Steamworks 自动探测冷却：Steam 持续运行时，失败后至少间隔这么久再试（ADR 0024）。
const STEAMWORKS_AUTO_PROBE_COOLDOWN: Duration = Duration::from_secs(10);

/// 用系统程序打开文件 / 目录（默认走 `integrations::shell::open_path`；测试注入，H14）。
pub type OpenPathHandler = Arc<dyn Fn(&Path, bool) -> Result<(), String> + Send + Sync>;

impl SettingsHealth {
    fn from_loaded(loaded: riman_core::LoadedSettings) -> Self {
        let status = match loaded.status {
            LoadStatus::Created => "created",
            LoadStatus::Unchanged => "unchanged",
            LoadStatus::Migrated { .. } => "migrated",
            LoadStatus::Normalized => "normalized",
        };
        let (read_only, reason) = match loaded.read_only {
            Some(read_only) => (true, Some(read_only.reason)),
            None => (false, None),
        };
        Self {
            schema_version: loaded.schema_version,
            status,
            read_only,
            reason,
            settings_file: String::new(),
            backup_dir: String::new(),
            warnings: loaded
                .warnings
                .into_iter()
                .map(|warning| SettingsWarning {
                    field: warning.field,
                    detail: warning.detail,
                })
                .collect(),
            data_root: String::new(),
            root_source: String::new(),
            migration_required: false,
            legacy_roots: Vec::new(),
            pending_legacy: None,
            legacy_stats: None,
        }
    }

    /// 读取设置失败（JSON 损坏 / 未来版本 / IO）：仍然给出可展示的状态，不阻断启动。
    fn unavailable(paths: &Paths, reason: String) -> Self {
        Self {
            schema_version: 0,
            status: "error",
            read_only: true,
            reason: Some(reason),
            settings_file: paths.settings_file().display().to_string(),
            backup_dir: paths.settings_backups_dir().display().to_string(),
            warnings: Vec::new(),
            data_root: String::new(),
            root_source: String::new(),
            migration_required: false,
            legacy_roots: Vec::new(),
            pending_legacy: None,
            legacy_stats: None,
        }
    }

    /// 迁移态：不读取也不创建任何数据文件（ADR 0014 D3）。
    fn migration_required(paths: &Paths, status: &MigrationStatus) -> Self {
        Self {
            schema_version: 0,
            status: "migration_required",
            read_only: true,
            reason: Some("检测到旧数据目录，需要先迁移或选择全新开始".to_string()),
            settings_file: String::new(),
            backup_dir: String::new(),
            warnings: Vec::new(),
            data_root: String::new(),
            root_source: String::new(),
            migration_required: true,
            legacy_roots: Vec::new(),
            pending_legacy: None,
            legacy_stats: None,
        }
        .with_paths(paths)
        .with_context(paths, status)
    }

    fn with_paths(mut self, paths: &Paths) -> Self {
        self.settings_file = paths.settings_file().display().to_string();
        self.backup_dir = paths.settings_backups_dir().display().to_string();
        self
    }

    fn with_context(mut self, paths: &Paths, status: &MigrationStatus) -> Self {
        self.data_root = paths.root().display().to_string();
        self.root_source = paths.root_source().as_str().to_string();
        self.migration_required = status.required;
        self.legacy_roots = status
            .legacy_roots
            .iter()
            .map(|root| root.display().to_string())
            .collect();
        self.pending_legacy = status
            .pending_legacy
            .as_ref()
            .map(|root| root.display().to_string());
        self.legacy_stats = status.legacy_stats;
        self
    }
}

/// 启动时装载设置健康与摘要；迁移态只探测、不写盘，不调用 `SettingsStore::load`。
fn load_health_and_summary(paths: &Paths) -> (SettingsHealth, SettingsSummary) {
    let status = migration::inspect(paths);
    if status.required {
        return (
            SettingsHealth::migration_required(paths, &status),
            SettingsSummary::defaults(&UiPrefs::default()),
        );
    }
    let prefs = UiPrefsStore::new(paths).load();
    match SettingsStore::new(paths.clone()).load() {
        Ok(loaded) => {
            if loaded.read_only.is_none() {
                seed_community_rules_from_source(paths, &loaded.settings);
            }
            let summary = SettingsSummary::from_settings(&loaded.settings, &prefs);
            (
                SettingsHealth::from_loaded(loaded)
                    .with_paths(paths)
                    .with_context(paths, &status),
                summary,
            )
        }
        Err(error) => (
            SettingsHealth::unavailable(paths, error.to_string())
                .with_paths(paths)
                .with_context(paths, &status),
            SettingsSummary::defaults(&prefs),
        ),
    }
}

/// 规范库 `dbs/communityRules.json` 不存在时，从设置解析出的来源文件导入一份
/// （Python 版 `dbs/<仓库名>/communityRules.json` 或 `Configured file path`）。
/// 只写入 Rust 规范路径，不改写来源文件（H10）；解析失败只告警不阻断启动。
fn seed_community_rules_from_source(paths: &Paths, settings: &riman_core::Settings) {
    let target = riman_core::db::db_path(&paths.dbs_dir(), riman_core::db::DbKind::CommunityRules);
    if target.is_file() {
        return;
    }
    let source_path = match riman_core::db::source::resolve_external_db_path(
        &paths.dbs_dir(),
        &settings.external_community_rules_metadata_source,
        &settings.external_community_rules_file_path,
        &settings.external_community_rules_repo,
        "communityRules.json",
    ) {
        Ok(Some(path)) if path.is_file() && path != target => path,
        _ => return,
    };
    let rules = match riman_core::db::load_external_rules(&source_path) {
        Ok(rules) => rules,
        Err(error) => {
            tracing::warn!(%error, "跳过导入已有社区规则库：来源文件无法解析");
            return;
        }
    };
    if let Err(error) = riman_core::db::save_external_rules(&target, &rules) {
        tracing::warn!(%error, "导入社区规则库失败");
    }
}

struct Inner {
    paths: Paths,
    token: Token,
    /// 设置健康与数据根状态；迁移 / 初始化完成后就地刷新，避免重启。
    settings: RwLock<SettingsHealth>,
    /// `/api/settings` 的内存快照；`PATCH` 成功落盘后同步更新。
    settings_summary: RwLock<SettingsSummary>,
    /// 迁移 / 初始化是否进行中（同一时刻只允许一个）。
    data_job_running: AtomicBool,
    autodetect: RwLock<AutodetectProbe>,
    mods: RwLock<Vec<ListedMod>>,
    /// 激活顺序即加载顺序（排序结果落这里）。
    active: RwLock<Vec<PathBuf>>,
    /// 进行中的二分排查会话（ADR 0042 F8）；只存 `path_hash`，持久化在 `sessions/bisect.json`。
    bisect: RwLock<Option<BisectSession>>,
    /// 串行化 start / answer / cancel，保证会话文件与内存状态不半写（ADR 0042 D5）。
    bisect_lock: Mutex<()>,
    /// 启动时解析的实例；没配置实例时为空（`POST /api/sort/apply` 会拒绝）。
    instance: RwLock<Option<InstanceRuntime>>,
    /// `Player.log` 的读取位置；`None` 时日志端点返回 `available = false`。
    player_log: RwLock<Option<PathBuf>>,
    /// Steam WebAPI / 公开详情端点的根地址；测试指向本地 stub，生产用官方地址。
    steam_base: RwLock<String>,
    /// SteamCMD 可执行文件覆盖值（CLI / 环境变量 / 测试注入）；`None` 时回退设置与托管目录。
    steamcmd: RwLock<Option<PathBuf>>,
    /// SteamCMD 托管安装的压缩包地址覆盖（测试指向本地 stub）；`None` 时按设置、再按平台官方地址。
    steamcmd_download_url: RwLock<Option<String>>,
    /// 安装后自更新实现；默认跑 `steamcmd +quit`，测试注入（H14）。
    steamcmd_self_update: RwLock<SteamCmdSelfUpdate>,
    /// Steam 进程探测；默认读真实进程，测试注入固定值（H14）。
    steam_probe: RwLock<SteamProbe>,
    /// 拉起 Steam 客户端；默认按平台拉起，测试注入（H14）。
    steam_launcher: RwLock<SteamLauncher>,
    /// 日志工具签发的只读文件打开 token → 已校验路径（ADR 0019 D5）。
    file_tokens: RwLock<BTreeMap<String, PathBuf>>,
    next_file_token: AtomicU64,
    /// 用系统程序打开文件 / 目录；默认走 integrations，测试注入（H14）。
    open_path_handler: RwLock<OpenPathHandler>,
    /// 最近一次 Steamworks 探测结果；原生调用走一次性子进程，不在 server 进程内初始化。
    steamworks: RwLock<SteamworksState>,
    /// 串行化一次性子进程探测，避免并发状态请求重复初始化。
    steamworks_probe_lock: tokio::sync::Mutex<()>,
    /// 最近一次 Steamworks 探测时间（自动探测冷却，ADR 0024）。
    steamworks_last_probe: RwLock<Option<Instant>>,
    /// 上一次状态探测时 Steam 是否在运行（识别「未运行 → 运行」边沿，立即探测）。
    steamworks_was_running: AtomicBool,
    /// Steamworks 探测注入（测试用，H14）；`None` 走真实子进程。
    steamworks_probe: RwLock<Option<SteamworksProbe>>,
    /// TODDS 可执行文件；`None` 表示未配置（纹理优化入口关闭，H19）。
    todds: RwLock<Option<PathBuf>>,
    /// 是否允许 TODDS 自动识别扫描宿主路径（随包 / 旧数据根 / 常见目录 / PATH）；
    /// 默认 `true`，测试关闭以隔离本机安装（H14）。
    todds_host_autodetect: AtomicBool,
    /// TODDS 已转换模组状态（ADR 0025）；读取只比对指纹，不写盘。
    todds_converted_state: RwLock<ToddsConvertedState>,
    /// 串行化 `todds-converted.json` 的读-改-写（ADR 0025 D4）。
    todds_converted_lock: Mutex<()>,
    /// 数据库来源可访问性探测（ADR 0026）；默认走 integrations，测试注入（H14）。
    availability_probe: RwLock<AvailabilityProbe>,
    /// 串行化可用性检测与快照落盘（ADR 0026）。
    availability_check_lock: tokio::sync::Mutex<()>,
    /// 启动游戏的可注入实现；`None` 时走真实 Steam 协议 / 直启。
    launch_handler: RwLock<Option<LaunchHandler>>,
    /// 前端构建产物目录；`Some` 时由回退路由托管静态资源（`riman serve`）。
    static_dir: RwLock<Option<PathBuf>>,
    /// GitHub API 根地址；测试指向本地 stub，生产用官方地址。
    github_base: RwLock<String>,
    /// CNB 发布页根地址（应用更新源，ADR 0034）；测试指向本地 stub，生产用官方地址。
    cnb_base: RwLock<String>,
    /// Rentry 根地址；测试指向本地 stub，生产用官方地址。
    rentry_base: RwLock<String>,
    /// `RIMAN_GITHUB_TOKEN` 的启动快照；测试可显式覆盖，避免受宿主环境影响（H14）。
    github_env_token: RwLock<Option<String>>,
    /// 已下载并校验的应用更新安装包（ADR 0027）；仅内存态，桌面壳取走后清空。
    prepared_update: RwLock<Option<PreparedUpdate>>,
    /// GitHub Release 列表缓存（ADR 0028）：按 `owner/repo` 键，内存 + `cache/github-releases.json` 持久化。
    github_releases: RwLock<BTreeMap<String, Vec<GitHubRelease>>>,
    /// 串行化 Release 缓存的读-改-写与落盘（ADR 0028 P1）。
    github_releases_persist_lock: tokio::sync::Mutex<()>,
    tasks: RwLock<BTreeMap<String, Task>>,
    next_task: AtomicU64,
    events: broadcast::Sender<ServerEvent>,
    /// 优雅关闭信号：置 `true` 后 SSE 等长连接主动收尾，避免关闭被无限流卡住。
    shutting_down: watch::Sender<bool>,
    started: Instant,
}

impl AppState {
    /// 生成一次性 token 的常规入口。
    pub fn new(paths: Paths) -> Self {
        Self::with_token(paths, Token::generate())
    }

    /// 指定 token（CLI 打印 / 测试注入）。
    ///
    /// 启动时读一次设置快照：迁移与只读降级都发生在 `SettingsStore::load` 里，
    /// HTTP 面只负责把结果报给 UI（ADR 0008 D5 / P2）。读取失败不阻断启动，
    /// 记成 `status = "error"` 交给前端提示。
    pub fn with_token(paths: Paths, token: Token) -> Self {
        let (health, summary) = load_health_and_summary(&paths);
        let todds_converted_state =
            match riman_core::load_todds_converted_file(&paths.todds_converted_file()) {
                Ok(Some(state)) => state,
                Ok(None) => ToddsConvertedState::new(),
                Err(reason) => {
                    tracing::warn!(%reason, "TODDS 转换状态文件无法读取，已降级为空状态");
                    ToddsConvertedState::new()
                }
            };
        let cached_github_releases =
            load_github_releases_cache(&paths.github_releases_cache_file());
        let (events, _receiver) = broadcast::channel(EVENT_BUFFER);
        let (shutting_down, _shutdown_receiver) = watch::channel(false);
        let availability_probe = default_availability_probe();
        Self {
            inner: Arc::new(Inner {
                paths,
                token,
                settings: RwLock::new(health),
                settings_summary: RwLock::new(summary),
                data_job_running: AtomicBool::new(false),
                autodetect: RwLock::new(Arc::new(autodetect::detect)),
                mods: RwLock::new(Vec::new()),
                active: RwLock::new(Vec::new()),
                bisect: RwLock::new(None),
                bisect_lock: Mutex::new(()),
                instance: RwLock::new(None),
                player_log: RwLock::new(None),
                steam_base: RwLock::new(DEFAULT_BASE_URL.to_string()),
                steamcmd: RwLock::new(None),
                steamcmd_download_url: RwLock::new(None),
                steamcmd_self_update: RwLock::new(Arc::new(|executable, cancel| {
                    Box::pin(async move {
                        riman_integrations::steam::install::run_self_update(&executable, &cancel)
                            .await
                            .map_err(|error| error.to_string())
                    })
                })),
                steam_probe: RwLock::new(Arc::new(availability::is_steam_running)),
                steam_launcher: RwLock::new(Arc::new(|| {
                    availability::launch_steam().map_err(|error| error.to_string())
                })),
                file_tokens: RwLock::new(BTreeMap::new()),
                next_file_token: AtomicU64::new(0),
                open_path_handler: RwLock::new(Arc::new(|path, reveal| {
                    riman_integrations::shell::open_path(path, reveal)
                        .map_err(|error| error.to_string())
                })),
                steamworks: RwLock::new(SteamworksState::Uninitialized),
                steamworks_probe_lock: tokio::sync::Mutex::new(()),
                steamworks_last_probe: RwLock::new(None),
                steamworks_was_running: AtomicBool::new(false),
                steamworks_probe: RwLock::new(None),
                todds: RwLock::new(None),
                todds_host_autodetect: AtomicBool::new(true),
                todds_converted_state: RwLock::new(todds_converted_state),
                todds_converted_lock: Mutex::new(()),
                availability_probe: RwLock::new(availability_probe),
                availability_check_lock: tokio::sync::Mutex::new(()),
                launch_handler: RwLock::new(None),
                static_dir: RwLock::new(None),
                github_base: RwLock::new(GITHUB_BASE_URL.to_string()),
                cnb_base: RwLock::new(CNB_BASE_URL.to_string()),
                rentry_base: RwLock::new(RENTRY_BASE_URL.to_string()),
                github_env_token: RwLock::new(riman_integrations::github::env_token()),
                prepared_update: RwLock::new(None),
                github_releases: RwLock::new(cached_github_releases),
                github_releases_persist_lock: tokio::sync::Mutex::new(()),
                tasks: RwLock::new(BTreeMap::new()),
                next_task: AtomicU64::new(0),
                events,
                shutting_down,
                started: Instant::now(),
            }),
        }
    }

    pub fn paths(&self) -> &Paths {
        &self.inner.paths
    }

    /// 记下启动时解析的实例，`POST /api/sort/apply` 靠它找 `ModsConfig.xml`。
    pub fn set_instance(&self, instance: InstanceRuntime) {
        *write_lock(&self.inner.instance) = Some(instance);
        self.clear_file_tokens();
    }

    pub fn instance(&self) -> Option<InstanceRuntime> {
        read_lock(&self.inner.instance).clone()
    }

    /// 日志端点读哪个文件；桌面壳启动时按平台目录注入，测试里指到临时文件。
    pub fn set_player_log(&self, path: Option<PathBuf>) {
        *write_lock(&self.inner.player_log) = path;
    }

    pub fn player_log(&self) -> Option<PathBuf> {
        read_lock(&self.inner.player_log).clone()
    }

    /// 覆盖 Steam WebAPI 根地址（只给测试 / 代理用）。
    pub fn set_steam_base(&self, base: impl Into<String>) {
        *write_lock(&self.inner.steam_base) = base.into();
    }

    pub fn steam_base(&self) -> String {
        read_lock(&self.inner.steam_base).clone()
    }

    /// 注入 SteamCMD 可执行文件覆盖值（CLI `--steamcmd` / 环境变量 / 测试）；`None` 回退设置与托管目录。
    pub fn set_steamcmd(&self, executable: Option<PathBuf>) {
        *write_lock(&self.inner.steamcmd) = executable;
    }

    /// 解析 SteamCMD 可执行文件（ADR 0024）：
    /// CLI / 环境变量注入 > `settings.json` 的 `steamcmd_path` > 自动识别
    /// （当前实例 `steamcmd/`、托管目录、旧数据根、PATH、常见安装位置）。
    pub fn steamcmd(&self) -> Option<PathBuf> {
        if let Some(path) = read_lock(&self.inner.steamcmd).clone() {
            return Some(path);
        }
        let settings = self.load_tool_settings();
        let configured = settings.steamcmd_path.trim();
        if !configured.is_empty() {
            return Some(crate::steam::resolve_steamcmd(configured));
        }
        crate::steam::autodetect_steamcmd(&self.inner.paths, &settings)
    }

    /// 托管安装目录里的 SteamCMD 可执行文件路径（不保证存在）。
    pub fn managed_steamcmd_executable(&self) -> PathBuf {
        self.inner
            .paths
            .steamcmd_dir()
            .join(crate::steam::steamcmd_exe_name())
    }

    /// 覆盖 SteamCMD 托管安装使用的压缩包地址（测试指向回环 stub）。
    pub fn set_steamcmd_download_url(&self, url: impl Into<String>) {
        *write_lock(&self.inner.steamcmd_download_url) = Some(url.into());
    }

    /// 清掉测试覆盖值，回到设置 / 平台默认地址。
    pub fn clear_steamcmd_download_url(&self) {
        *write_lock(&self.inner.steamcmd_download_url) = None;
    }

    /// 解析 SteamCMD 压缩包地址（ADR 0024 P1）：测试覆盖 > 设置 `steamcmd_download_url`
    /// > 平台官方地址。
    pub fn steamcmd_download_url(&self) -> String {
        if let Some(url) = read_lock(&self.inner.steamcmd_download_url).clone() {
            return url;
        }
        let settings = self.load_tool_settings();
        let configured = settings.steamcmd_download_url.trim();
        if !configured.is_empty() {
            return configured.to_string();
        }
        riman_integrations::steam::install::default_download_url().to_string()
    }

    /// 显式下载代理（设置 `download_proxy`）；空串返回 `None`（跟随系统 / 环境变量）。
    pub fn download_proxy(&self) -> Option<String> {
        let settings = self.load_tool_settings();
        let proxy = settings.download_proxy.trim();
        (!proxy.is_empty()).then(|| proxy.to_string())
    }

    /// 注入安装后自更新实现（测试用，H14）。
    pub fn set_steamcmd_self_update<F>(&self, handler: F)
    where
        F: Fn(PathBuf, CancelToken) -> SteamCmdSelfUpdateFuture + Send + Sync + 'static,
    {
        *write_lock(&self.inner.steamcmd_self_update) = Arc::new(handler);
    }

    /// 安装后执行一次 `steamcmd +quit` 自更新。
    pub async fn run_steamcmd_self_update(
        &self,
        executable: PathBuf,
        cancel: CancelToken,
    ) -> Result<(), String> {
        let handler = read_lock(&self.inner.steamcmd_self_update).clone();
        handler(executable, cancel).await
    }

    /// 注入 Steam 进程探测（测试用，H14）。
    pub fn set_steam_probe<F>(&self, probe: F)
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        *write_lock(&self.inner.steam_probe) = Arc::new(probe);
    }

    /// 当前 Steam 客户端是否运行（只读探测，不拉起）。
    pub fn steam_is_running(&self) -> bool {
        let probe = read_lock(&self.inner.steam_probe).clone();
        probe()
    }

    /// 注入拉起 Steam 客户端的实现（测试用，H14）。
    pub fn set_steam_launcher<F>(&self, launcher: F)
    where
        F: Fn() -> Result<(), String> + Send + Sync + 'static,
    {
        *write_lock(&self.inner.steam_launcher) = Arc::new(launcher);
    }

    /// 拉起 Steam 客户端（是否等待由调用方决定）。
    pub fn launch_steam_client(&self) -> Result<(), String> {
        let launcher = read_lock(&self.inner.steam_launcher).clone();
        launcher()
    }

    /// 签发一个进程内文件打开 token（ADR 0019 D5）；上限 4096，超过时整体清空。
    pub fn register_file_token(&self, path: PathBuf) -> String {
        let next = self.inner.next_file_token.fetch_add(1, Ordering::Relaxed) + 1;
        let token = format!("f{next:x}");
        let mut tokens = write_lock(&self.inner.file_tokens);
        if tokens.len() >= 4096 {
            tokens.clear();
        }
        tokens.insert(token.clone(), path);
        token
    }

    /// 按 token 取回路径；未知或已过期返回 `None`。
    pub fn resolve_file_token(&self, token: &str) -> Option<PathBuf> {
        read_lock(&self.inner.file_tokens).get(token).cloned()
    }

    /// 扫描结果 / 实例切换时让旧 token 全部失效。
    pub fn clear_file_tokens(&self) {
        write_lock(&self.inner.file_tokens).clear();
    }

    /// 注入系统打开实现（测试用，H14）；默认走 `integrations::shell::open_path`。
    pub fn set_open_path_handler<F>(&self, handler: F)
    where
        F: Fn(&Path, bool) -> Result<(), String> + Send + Sync + 'static,
    {
        *write_lock(&self.inner.open_path_handler) = Arc::new(handler);
    }

    /// 打开文件 / 目录（`reveal = true` 在文件管理器中定位）。
    pub fn open_path(&self, path: &Path, reveal: bool) -> Result<(), String> {
        let handler = read_lock(&self.inner.open_path_handler).clone();
        handler(path, reveal)
    }

    /// 注入 Steamworks 探测实现（测试用，H14）：注入后视为「支持 Steamworks」并复位探测缓存。
    pub fn set_steamworks_probe<F>(&self, probe: F)
    where
        F: Fn() -> Result<(), String> + Send + Sync + 'static,
    {
        *write_lock(&self.inner.steamworks_probe) = Some(Arc::new(probe));
        *write_lock(&self.inner.steamworks) = SteamworksState::Uninitialized;
        *write_lock(&self.inner.steamworks_last_probe) = None;
    }

    /// 是否支持 Steamworks：编译了 `steamworks` feature，或测试注入了探测实现。
    fn steamworks_supported(&self) -> bool {
        worker::feature_compiled() || read_lock(&self.inner.steamworks_probe).is_some()
    }

    /// 尝试探测并记录 Steamworks 是否可用；已就绪直接复用，失败时缓存原因供状态查询。
    ///
    /// 探测在一次性子进程里初始化 Steamworks 后立即退出，避免 server 进程被 Steam 当成
    /// 仍在运行 App 294100。
    pub fn init_steamworks(&self) -> Result<(), String> {
        if !self.settings_summary().steam_client_integration {
            *write_lock(&self.inner.steamworks) = SteamworksState::Disabled;
            return Err(
                "当前实例未启用 Steam 客户端集成（设置项 steam_client_integration）".to_string(),
            );
        }
        let injected = read_lock(&self.inner.steamworks_probe).clone();
        if injected.is_none() && !worker::feature_compiled() {
            *write_lock(&self.inner.steamworks) = SteamworksState::Disabled;
            return Err("Steamworks 支持未编译（需要用 --features steamworks 构建）".to_string());
        }
        if matches!(*read_lock(&self.inner.steamworks), SteamworksState::Ready) {
            return Ok(());
        }
        let outcome = match injected {
            Some(probe) => probe(),
            None => worker::probe(),
        };
        match outcome {
            Ok(()) => {
                *write_lock(&self.inner.steamworks) = SteamworksState::Ready;
                Ok(())
            }
            Err(reason) => {
                *write_lock(&self.inner.steamworks) = SteamworksState::Unavailable(reason.clone());
                Err(reason)
            }
        }
    }

    /// `GET /api/steam/status` / `GET /api/tools/status` 的 `steamworks` 三态（ADR 0018 D3 / ADR 0024）：
    /// `disabled` / `unavailable` / `ready`。未启用集成或未编译 feature 恒为 `disabled`。
    pub fn steamworks_state(&self) -> &'static str {
        if !self.settings_summary().steam_client_integration || !self.steamworks_supported() {
            return "disabled";
        }
        match &*read_lock(&self.inner.steamworks) {
            SteamworksState::Ready => "ready",
            // Disabled 可能是之前关着集成时缓存的结果；此刻集成与 feature 都满足，按未就绪报告。
            SteamworksState::Uninitialized
            | SteamworksState::Unavailable(_)
            | SteamworksState::Disabled => "unavailable",
        }
    }

    /// 同步门控（只看当前缓存状态）：未启用、未编译、未就绪或初始化失败都返回可读原因。
    pub fn require_steamworks(&self) -> Result<(), String> {
        if !self.settings_summary().steam_client_integration {
            return Err(
                "当前实例未启用 Steam 客户端集成（设置项 steam_client_integration）".to_string(),
            );
        }
        if !self.steamworks_supported() {
            return Err("Steamworks 支持未编译（需要用 --features steamworks 构建）".to_string());
        }
        match &*read_lock(&self.inner.steamworks) {
            SteamworksState::Ready => Ok(()),
            SteamworksState::Unavailable(reason) => Err(format!("Steamworks 未就绪：{reason}")),
            SteamworksState::Disabled | SteamworksState::Uninitialized => {
                Err("Steamworks 未就绪：Steam 客户端集成尚未完成探测".to_string())
            }
        }
    }

    /// 异步门控（ADR 0024）：Steam 客户端已经在运行但尚未探测时，先探测一次再判定。
    ///
    /// 这修复了「Steam 已启动却仍提示需启用集成并保持 Steam 运行」：之前只有
    /// `POST /api/steam/ensure` 会触发探测，且 Steam 在运行时该入口被禁用。
    pub async fn require_steamworks_ready(&self) -> Result<(), String> {
        if !self.settings_summary().steam_client_integration {
            return Err(
                "当前实例未启用 Steam 客户端集成（设置项 steam_client_integration）".to_string(),
            );
        }
        if !self.steamworks_supported() {
            return Err("Steamworks 支持未编译（需要用 --features steamworks 构建）".to_string());
        }
        let probe_state = self.clone();
        let running = tokio::task::spawn_blocking(move || probe_state.steam_is_running())
            .await
            .unwrap_or(false);
        if !running {
            self.inner
                .steamworks_was_running
                .store(false, Ordering::SeqCst);
            let mut state = write_lock(&self.inner.steamworks);
            if matches!(
                *state,
                SteamworksState::Ready | SteamworksState::Unavailable(_)
            ) {
                *state = SteamworksState::Uninitialized;
            }
            return Err("Steamworks 未就绪：Steam 客户端未运行，请先启动 Steam 客户端".to_string());
        }
        if self.steamworks_state() != "ready" {
            self.inner
                .steamworks_was_running
                .store(true, Ordering::SeqCst);
            self.probe_steamworks(1).await;
        }
        self.require_steamworks()
    }

    /// 带串行化与冷却的 Steamworks 一次性子进程探测（`attempts` 次，间隔 1 秒）。
    pub async fn probe_steamworks(&self, attempts: u32) {
        let _guard = self.inner.steamworks_probe_lock.lock().await;
        let worker = self.clone();
        let attempts = attempts.max(1);
        let _ = tokio::task::spawn_blocking(move || {
            for attempt in 0..attempts {
                if worker.init_steamworks().is_ok() {
                    break;
                }
                if worker.steamworks_state() == "disabled" {
                    break;
                }
                if attempt + 1 < attempts {
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        })
        .await;
        *write_lock(&self.inner.steamworks_last_probe) = Some(Instant::now());
    }

    /// 只读探测 Steam 进程并同步 Steamworks 状态（状态端点共用，ADR 0024）。
    ///
    /// - Steam 不在运行：把缓存的 `ready` / `unavailable` 复位为未初始化（旧结果已失效）；
    /// - Steam 在运行且启用集成、支持 Steamworks：未就绪时自动探测一次
    ///   （「未运行 → 运行」边沿立即探测；其余按 10 秒冷却重试，不拉起 Steam）。
    pub async fn refresh_steam_status(&self) -> bool {
        let probe_state = self.clone();
        let running = tokio::task::spawn_blocking(move || probe_state.steam_is_running())
            .await
            .unwrap_or(false);
        if !running {
            self.inner
                .steamworks_was_running
                .store(false, Ordering::SeqCst);
            let mut state = write_lock(&self.inner.steamworks);
            if matches!(
                *state,
                SteamworksState::Ready | SteamworksState::Unavailable(_)
            ) {
                *state = SteamworksState::Uninitialized;
            }
            return false;
        }
        let transitioned = !self
            .inner
            .steamworks_was_running
            .swap(true, Ordering::SeqCst);
        if !self.settings_summary().steam_client_integration || !self.steamworks_supported() {
            return true;
        }
        if self.steamworks_state() == "ready" {
            return true;
        }
        if !transitioned && !self.steamworks_probe_cooldown_elapsed() {
            return true;
        }
        let _guard = self.inner.steamworks_probe_lock.lock().await;
        if self.steamworks_state() == "ready" {
            return true;
        }
        if !transitioned && !self.steamworks_probe_cooldown_elapsed() {
            return true;
        }
        let worker = self.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _ = worker.init_steamworks();
        })
        .await;
        *write_lock(&self.inner.steamworks_last_probe) = Some(Instant::now());
        true
    }

    fn steamworks_probe_cooldown_elapsed(&self) -> bool {
        match *read_lock(&self.inner.steamworks_last_probe) {
            Some(at) => at.elapsed() >= STEAMWORKS_AUTO_PROBE_COOLDOWN,
            None => true,
        }
    }

    /// 注入 TODDS 可执行文件（CLI `--todds` / 环境变量 / 测试）；`None` 回退设置与自动识别。
    pub fn set_todds(&self, executable: Option<PathBuf>) {
        *write_lock(&self.inner.todds) = executable;
    }

    /// 是否让 TODDS 自动识别查询宿主路径（默认 `true`）；测试设 `false` 隔离本机安装（H14）。
    pub fn set_todds_host_autodetect(&self, enabled: bool) {
        self.inner
            .todds_host_autodetect
            .store(enabled, Ordering::Relaxed);
    }

    /// 解析 TODDS 可执行文件（ADR 0024）：
    /// CLI / 环境变量注入 > `settings.json` 的 `todds_path` > 自动识别
    /// （随包目录、当前实例 `todds/`、数据根、旧数据根、PATH）。
    pub fn todds(&self) -> Option<PathBuf> {
        if let Some(path) = read_lock(&self.inner.todds).clone() {
            return Some(path);
        }
        let settings = self.load_tool_settings();
        let configured = settings.todds_path.trim();
        if !configured.is_empty() {
            return Some(crate::todds::resolve_todds(configured));
        }
        crate::todds::autodetect_todds(
            &self.inner.paths,
            &settings,
            self.inner.todds_host_autodetect.load(Ordering::Relaxed),
        )
    }

    /// 工具探测（SteamCMD / TODDS）读取当前设置；读盘失败时退回默认设置。
    fn load_tool_settings(&self) -> riman_core::settings::Settings {
        let mut settings = match riman_core::SettingsStore::new(self.inner.paths.clone()).load() {
            Ok(loaded) => loaded.settings,
            Err(_) => riman_core::settings::Settings::defaults_for(self.inner.paths.root()),
        };
        settings.ensure_instance_defaults(self.inner.paths.root());
        settings
    }

    /// 注入启动实现（测试用）；传 `None` 恢复真实启动。
    pub fn set_launch_handler(&self, handler: Option<LaunchHandler>) {
        *write_lock(&self.inner.launch_handler) = handler;
    }

    pub fn launch_handler(&self) -> Option<LaunchHandler> {
        read_lock(&self.inner.launch_handler).clone()
    }

    /// 前端构建产物目录（含 `index.html`）；`None` 时未知路径直接 404。
    pub fn set_static_dir(&self, dir: Option<PathBuf>) {
        *write_lock(&self.inner.static_dir) = dir;
    }

    pub fn static_dir(&self) -> Option<PathBuf> {
        read_lock(&self.inner.static_dir).clone()
    }

    /// 覆盖 GitHub API 根地址（只给测试 / 代理用）。
    pub fn set_github_base(&self, base: impl Into<String>) {
        *write_lock(&self.inner.github_base) = base.into();
    }

    pub fn github_base(&self) -> String {
        read_lock(&self.inner.github_base).clone()
    }

    /// 覆盖 CNB 发布页根地址（只给测试 / 代理用）。
    pub fn set_cnb_base(&self, base: impl Into<String>) {
        *write_lock(&self.inner.cnb_base) = base.into();
    }

    pub fn cnb_base(&self) -> String {
        read_lock(&self.inner.cnb_base).clone()
    }

    /// 覆盖 Rentry 根地址（只给测试 / 代理用）。
    pub fn set_rentry_base(&self, base: impl Into<String>) {
        *write_lock(&self.inner.rentry_base) = base.into();
    }

    pub fn rentry_base(&self) -> String {
        read_lock(&self.inner.rentry_base).clone()
    }

    /// 覆盖 `RIMAN_GITHUB_TOKEN` 的启动快照；测试设为 `None` 保证确定性（H14）。
    pub fn set_github_env_token(&self, token: Option<String>) {
        *write_lock(&self.inner.github_env_token) = token;
    }

    pub fn github_env_token(&self) -> Option<String> {
        read_lock(&self.inner.github_env_token).clone()
    }

    /// 启动时读到的设置状态（`/api/settings/health`）。返回快照，避免持锁跨 await。
    pub fn settings_health(&self) -> SettingsHealth {
        read_lock(&self.inner.settings).clone()
    }

    /// 迁移 / 初始化完成后重读设置健康与摘要（调用方在 blocking 线程执行）。
    pub(crate) fn refresh_settings(&self) {
        let (health, summary) = load_health_and_summary(&self.inner.paths);
        *write_lock(&self.inner.settings) = health;
        *write_lock(&self.inner.settings_summary) = summary;
    }

    /// 占用数据目录迁移 / 初始化任务槽；已有任务进行中返回 `false`。
    pub(crate) fn try_begin_data_job(&self) -> bool {
        self.inner
            .data_job_running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub(crate) fn end_data_job(&self) {
        self.inner.data_job_running.store(false, Ordering::Release);
    }

    /// 注入自动探测实现（测试用 `|| None` 避免读取真实 Steam / 注册表，H14）。
    pub fn set_autodetect_probe<F>(&self, probe: F)
    where
        F: Fn() -> Option<DetectedPaths> + Send + Sync + 'static,
    {
        *write_lock(&self.inner.autodetect) = Arc::new(probe);
    }

    pub(crate) fn autodetect_probe(&self) -> AutodetectProbe {
        read_lock(&self.inner.autodetect).clone()
    }

    /// 注入数据库来源可达性探测（测试用，避免真实网络，H14）。
    pub fn set_availability_probe<F, Fut>(&self, probe: F)
    where
        F: Fn(ProbeTarget) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ProbeOutcome> + Send + 'static,
    {
        *write_lock(&self.inner.availability_probe) =
            Arc::new(move |target| Box::pin(probe(target)));
    }

    pub async fn run_availability_probe(&self, target: ProbeTarget) -> ProbeOutcome {
        let probe = read_lock(&self.inner.availability_probe).clone();
        probe(target).await
    }

    pub(crate) fn availability_check_lock(&self) -> &tokio::sync::Mutex<()> {
        &self.inner.availability_check_lock
    }

    /// `/api/settings` 与 `/api/bootstrap` 用的设置摘要快照。
    pub fn settings_summary(&self) -> SettingsSummary {
        read_lock(&self.inner.settings_summary).clone()
    }

    /// `PATCH /api/settings` 落盘成功后替换内存快照。
    pub fn set_settings_summary(&self, summary: SettingsSummary) {
        *write_lock(&self.inner.settings_summary) = summary;
    }

    /// 排序任务当前使用的算法（来自设置快照；越界值回落 `Topological`）。
    pub fn sorting_algorithm(&self) -> &'static str {
        match read_lock(&self.inner.settings_summary)
            .sorting_algorithm
            .as_str()
        {
            "Alphabetical" => "Alphabetical",
            _ => "Topological",
        }
    }

    pub fn token(&self) -> &Token {
        &self.inner.token
    }

    pub fn uptime(&self) -> Duration {
        self.inner.started.elapsed()
    }

    /// 用最新一次扫描结果替换列表，并把激活顺序重置为「全部有效模组」。
    ///
    /// 目前没有接 `ModsConfig.xml`（写回在 `POST /api/sort/apply`，尚未落地），
    /// 所以「扫描到的有效模组 = 启用」，顺序即扫描顺序；等激活列表接线后这里会改成
    /// 从 `ModsConfig` 恢复。无效模组（缺 About、缺 packageId、XML 损坏）不进激活列表：
    /// 它们无法参与排序，硬塞进去会让哨兵 packageId 互相撞车。
    pub fn set_mods(&self, mods: Vec<ListedMod>) {
        let order: Vec<PathBuf> = mods
            .iter()
            .filter(|item| item.valid)
            .map(|item| item.path.clone())
            .collect();
        *write_lock(&self.inner.mods) = mods;
        *write_lock(&self.inner.active) = order;
        self.clear_file_tokens();
    }

    /// 替换扫描结果，但保留内存里现有的激活顺序（只丢弃已不存在的路径）。
    ///
    /// 扫描开关变更后的重扫只改变解析结果，不应把用户尚未保存的排序 / 启用改动重置掉。
    pub fn replace_mods_keep_active(&self, mods: Vec<ListedMod>) {
        let kept: BTreeSet<PathBuf> = mods
            .iter()
            .filter(|item| item.valid)
            .map(|item| item.path.clone())
            .collect();
        // 锁顺序与 mods_in_active_order 一致：先 mods，再 active。
        let mut mods_guard = write_lock(&self.inner.mods);
        let mut active = write_lock(&self.inner.active);
        active.retain(|path| kept.contains(path));
        *mods_guard = mods;
        drop(active);
        drop(mods_guard);
        self.clear_file_tokens();
    }

    pub fn mods(&self) -> Vec<ListedMod> {
        read_lock(&self.inner.mods).clone()
    }

    /// TODDS 已转换状态的只读快照（列表 / 详情按指纹现算比对用）。
    pub fn todds_converted_state(&self) -> ToddsConvertedState {
        read_lock(&self.inner.todds_converted_state).clone()
    }

    /// 单个模组当前是否仍算「TODDS 已转换」。
    pub fn is_todds_converted(&self, item: &ListedMod) -> bool {
        read_lock(&self.inner.todds_converted_state).is_converted(item)
    }

    /// 单个模组当前有效的已转换记录（详情接口用）。
    pub fn todds_converted_entry(&self, item: &ListedMod) -> Option<ToddsConvertedEntry> {
        read_lock(&self.inner.todds_converted_state)
            .converted_entry(item)
            .cloned()
    }

    /// 标记一批模组为已转换（官方内容自动跳过），并原子落盘。
    pub fn mark_todds_converted(&self, items: &[ListedMod], source: ToddsConvertedSource) {
        if items.is_empty() {
            return;
        }
        self.mutate_todds_converted(|state| {
            let mut changed = false;
            let now = i64::try_from(now_secs()).unwrap_or(i64::MAX);
            for item in items {
                if riman_core::is_official_mod(item) {
                    continue;
                }
                changed |= state.mark(item, now, source);
            }
            changed
        });
    }

    /// 按 `path_hash` 清除记录（删除 / ZIP 安装 / Git 更新 / TODDS clean）。
    pub fn clear_todds_converted(&self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        self.mutate_todds_converted(|state| state.remove_many(ids.iter().map(String::as_str)));
    }

    /// 按 Workshop 文件编号清除记录（SteamCMD 下载完成 / 订阅变更）。
    pub fn clear_todds_converted_by_pfids(&self, pfids: &[String]) {
        if pfids.is_empty() {
            return;
        }
        self.mutate_todds_converted(|state| {
            state.remove_by_pfids(pfids.iter().map(String::as_str))
        });
    }

    fn mutate_todds_converted<F>(&self, mutate: F) -> bool
    where
        F: FnOnce(&mut ToddsConvertedState) -> bool,
    {
        let _guard = match self.inner.todds_converted_lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let mut guard = write_lock(&self.inner.todds_converted_state);
        if !mutate(&mut guard) {
            return false;
        }
        let path = self.inner.paths.todds_converted_file();
        match riman_core::save_todds_converted_file(&path, &guard) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(%error, "持久化 TODDS 转换状态失败");
                true
            }
        }
    }

    pub fn mod_summaries(&self) -> Vec<ModSummary> {
        read_lock(&self.inner.mods)
            .iter()
            .map(ListedMod::summary)
            .collect()
    }

    pub fn find_mod(&self, path_hash: &str) -> Option<ListedMod> {
        read_lock(&self.inner.mods)
            .iter()
            .find(|item| item.path_hash == path_hash)
            .cloned()
    }

    /// (总数, 有效数, 无效数)
    pub fn mod_counts(&self) -> (usize, usize, usize) {
        let mods = read_lock(&self.inner.mods);
        let total = mods.len();
        let valid = mods.iter().filter(|item| item.valid).count();
        (total, valid, total - valid)
    }

    /// 当前激活顺序（加载顺序）。
    pub fn active_order(&self) -> Vec<PathBuf> {
        read_lock(&self.inner.active).clone()
    }

    pub(crate) fn bisect_session(&self) -> Option<BisectSession> {
        read_lock(&self.inner.bisect).clone()
    }

    pub(crate) fn set_bisect_session(&self, session: Option<BisectSession>) {
        *write_lock(&self.inner.bisect) = session;
    }

    pub(crate) fn bisect_active(&self) -> bool {
        read_lock(&self.inner.bisect).is_some()
    }

    pub(crate) fn lock_bisect(&self) -> MutexGuard<'_, ()> {
        match self.inner.bisect_lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub fn active_set(&self) -> BTreeSet<PathBuf> {
        read_lock(&self.inner.active).iter().cloned().collect()
    }

    pub fn is_active(&self, path: &Path) -> bool {
        read_lock(&self.inner.active)
            .iter()
            .any(|item| item == path)
    }

    /// 排序结果落库：只换顺序，不增删成员。
    pub fn set_active_order(&self, order: Vec<PathBuf>) {
        *write_lock(&self.inner.active) = order;
    }

    /// 按激活顺序取模组；激活列表里已不存在的路径自动跳过。
    pub fn mods_in_active_order(&self) -> Vec<ListedMod> {
        let mods = read_lock(&self.inner.mods);
        let by_path: BTreeMap<&Path, &ListedMod> = mods
            .iter()
            .map(|item| (item.path.as_path(), item))
            .collect();
        read_lock(&self.inner.active)
            .iter()
            .filter_map(|path| by_path.get(path.as_path()).map(|item| (*item).clone()))
            .collect()
    }

    /// 未激活的模组，保持扫描顺序。
    ///
    /// 有效与无效都在内：无效模组不能参与排序（进不了 active），但要带着错误徽标
    /// 在未激活列表里出现，才和 `counts.inactive = total - active` 对得上（S0001 §4）。
    pub fn mods_not_active(&self) -> Vec<ListedMod> {
        let mods = read_lock(&self.inner.mods);
        let active = read_lock(&self.inner.active);
        mods.iter()
            .filter(|item| !active.iter().any(|path| path == &item.path))
            .cloned()
            .collect()
    }

    // ---- 事件总线 ----

    pub fn subscribe(&self) -> broadcast::Receiver<ServerEvent> {
        self.inner.events.subscribe()
    }

    /// 没有订阅者时发送失败属正常（UI 还没连上），不算错误。
    pub fn emit(&self, event: ServerEvent) {
        let _ = self.inner.events.send(event);
    }

    /// 订阅优雅关闭信号；值变为 `true`（或发送端释放）时长连接应主动结束。
    pub(crate) fn subscribe_shutdown(&self) -> watch::Receiver<bool> {
        self.inner.shutting_down.subscribe()
    }

    /// 通知所有长连接收尾，由 `serve_with_shutdown` 在关闭开始时调用。
    pub(crate) fn signal_shutdown(&self) {
        let _ = self.inner.shutting_down.send(true);
    }

    /// 最近一次下载并校验通过的应用更新包副本（ADR 0027）。
    pub fn prepared_update(&self) -> Option<PreparedUpdate> {
        read_lock(&self.inner.prepared_update).clone()
    }

    pub fn set_prepared_update(&self, update: PreparedUpdate) {
        *write_lock(&self.inner.prepared_update) = Some(update);
    }

    pub fn clear_prepared_update(&self) {
        *write_lock(&self.inner.prepared_update) = None;
    }

    /// 仅当当前 prepared 仍等于 `expected` 时清空，避免误清新任务的结果。
    pub fn clear_prepared_update_if(&self, expected: &PreparedUpdate) {
        let mut slot = write_lock(&self.inner.prepared_update);
        if slot.as_ref() == Some(expected) {
            *slot = None;
        }
    }

    /// 桌面壳消费 prepared 后清空；没有时返回 `None`。
    pub fn take_prepared_update(&self) -> Option<PreparedUpdate> {
        write_lock(&self.inner.prepared_update).take()
    }

    // ---- GitHub Release 缓存（ADR 0028）----

    pub fn cached_github_releases(&self, owner_repo: &str) -> Option<Vec<GitHubRelease>> {
        read_lock(&self.inner.github_releases)
            .get(owner_repo)
            .cloned()
    }

    pub async fn set_github_releases(
        &self,
        owner_repo: impl Into<String>,
        releases: Vec<GitHubRelease>,
    ) {
        let _guard = self.inner.github_releases_persist_lock.lock().await;
        let snapshot = {
            let mut cache = write_lock(&self.inner.github_releases);
            cache.insert(owner_repo.into(), releases);
            cache.clone()
        };
        let path = self.inner.paths.github_releases_cache_file();
        let written =
            tokio::task::spawn_blocking(move || save_github_releases_cache(&path, &snapshot)).await;
        if !matches!(written, Ok(Ok(()))) {
            tracing::warn!("写入 GitHub Release 缓存失败");
        }
    }

    // ---- 任务 ----

    /// 新建任务并立刻广播 `queued`。id 单调递增，列表按 id 倒序即「最新在前」。
    pub fn create_task(&self, kind: &str) -> Task {
        let seq = self.inner.next_task.fetch_add(1, Ordering::Relaxed) + 1;
        let task = Task::new(format!("task-{seq:06}"), kind);
        write_lock(&self.inner.tasks).insert(task.id.clone(), task.clone());
        self.emit(ServerEvent::Task { task: task.clone() });
        task
    }

    /// 同类任务没有进行中的时候才新建：下载等独占外部资源的任务用它避免并发争用。
    pub fn try_create_task(&self, kind: &str) -> Option<Task> {
        let task = {
            let mut tasks = write_lock(&self.inner.tasks);
            if tasks
                .values()
                .any(|task| task.kind == kind && !task.status.is_terminal())
            {
                return None;
            }
            let seq = self.inner.next_task.fetch_add(1, Ordering::Relaxed) + 1;
            let task = Task::new(format!("task-{seq:06}"), kind);
            tasks.insert(task.id.clone(), task.clone());
            task
        };
        self.emit(ServerEvent::Task { task: task.clone() });
        Some(task)
    }

    /// 同 [`AppState::try_create_task`]，但只要任一 `exclusive_kinds` 中的任务未终态就拒绝。
    ///
    /// Git 安装 / 检查 / 更新互斥时用：三类任务操作同一批仓库，不能并行。
    pub fn try_create_exclusive_task(&self, kind: &str, exclusive_kinds: &[&str]) -> Option<Task> {
        let task = {
            let mut tasks = write_lock(&self.inner.tasks);
            if tasks.values().any(|task| {
                !task.status.is_terminal() && exclusive_kinds.contains(&task.kind.as_str())
            }) {
                return None;
            }
            let seq = self.inner.next_task.fetch_add(1, Ordering::Relaxed) + 1;
            let task = Task::new(format!("task-{seq:06}"), kind);
            tasks.insert(task.id.clone(), task.clone());
            task
        };
        self.emit(ServerEvent::Task { task: task.clone() });
        Some(task)
    }

    pub fn task(&self, id: &str) -> Option<Task> {
        read_lock(&self.inner.tasks).get(id).cloned()
    }

    /// 最新在前。
    pub fn tasks(&self) -> Vec<Task> {
        read_lock(&self.inner.tasks)
            .values()
            .rev()
            .cloned()
            .collect()
    }

    /// 任务是否还在排队 / 运行（取消只能在终态之前生效）。
    pub fn task_is_active(&self, id: &str) -> bool {
        self.task(id).is_some_and(|task| !task.status.is_terminal())
    }

    /// 推进任务状态；任务已是终态时返回 `None`，迟到的结果不会覆盖终态。
    pub fn update_task(
        &self,
        id: &str,
        status: TaskStatus,
        progress: Option<u8>,
        message: impl Into<String>,
    ) -> Option<Task> {
        self.update_task_with_detail(id, status, progress, message, None)
    }

    /// 同 [`AppState::update_task`]，终态时可附带结构化 `detail`（如排序警告视图）。
    pub fn update_task_with_detail(
        &self,
        id: &str,
        status: TaskStatus,
        progress: Option<u8>,
        message: impl Into<String>,
        detail: Option<serde_json::Value>,
    ) -> Option<Task> {
        let snapshot = {
            let mut tasks = write_lock(&self.inner.tasks);
            let task = tasks.get_mut(id)?;
            if task.status.is_terminal() {
                return None;
            }
            task.status = status;
            task.progress = progress;
            task.message = message.into();
            if detail.is_some() {
                task.detail = detail;
            }
            if status.is_terminal() {
                task.finished_at = Some(now_secs());
            }
            task.clone()
        };
        self.emit(ServerEvent::Task {
            task: snapshot.clone(),
        });
        Some(snapshot)
    }

    /// 取消任务：未知 id 返回 `None`；已是终态则原样返回（幂等）。
    pub fn cancel_task(&self, id: &str) -> Option<Task> {
        let (snapshot, changed) = {
            let mut tasks = write_lock(&self.inner.tasks);
            let task = tasks.get_mut(id)?;
            let changed = !task.status.is_terminal();
            if changed {
                task.status = TaskStatus::Cancelled;
                task.progress = None;
                task.message = "已取消".to_string();
                task.finished_at = Some(now_secs());
            }
            (task.clone(), changed)
        };
        if changed {
            self.emit(ServerEvent::Task {
                task: snapshot.clone(),
            });
        }
        Some(snapshot)
    }
}

fn default_availability_probe() -> AvailabilityProbe {
    match riman_integrations::availability::ProbeClient::new() {
        Ok(client) => {
            let client = Arc::new(client);
            Arc::new(move |target| {
                let client = Arc::clone(&client);
                Box::pin(async move {
                    let outcome = match target {
                        ProbeTarget::Http(url) => client.probe_http(&url).await,
                        ProbeTarget::GitRepo(repo) => client.probe_git_repo(&repo).await,
                    };
                    ProbeOutcome {
                        reachable: outcome.reachable,
                        reason: outcome.reason,
                    }
                })
            })
        }
        Err(_) => Arc::new(|_| Box::pin(async { ProbeOutcome::failed("unreachable") })),
    }
}

fn read_lock<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    match lock.read() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn write_lock<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    match lock.write() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 数据目录指到临时目录：单测不碰真实用户数据（H14）。
    fn state() -> AppState {
        AppState::with_token(
            Paths::from_root(std::env::temp_dir().join("riman-state-unit")),
            Token::new("unit-token"),
        )
    }

    #[test]
    fn tasks_are_listed_newest_first() {
        let state = state();
        let first = state.create_task("sort");
        let second = state.create_task("sort");
        let ids: Vec<String> = state.tasks().into_iter().map(|task| task.id).collect();
        assert_eq!(ids, vec![second.id, first.id]);
    }

    #[test]
    fn terminal_status_wins_over_late_updates() {
        let state = state();
        let task = state.create_task("sort");
        assert!(
            state
                .update_task(&task.id, TaskStatus::Running, Some(10), "开始")
                .is_some()
        );
        let cancelled = state.cancel_task(&task.id).expect("任务应存在");
        assert_eq!(cancelled.status, TaskStatus::Cancelled);
        assert!(cancelled.finished_at.is_some());

        assert!(
            state
                .update_task(&task.id, TaskStatus::Succeeded, Some(100), "迟到的成功")
                .is_none(),
            "终态之后不再接受更新"
        );
        assert_eq!(
            state.task(&task.id).map(|task| task.status),
            Some(TaskStatus::Cancelled)
        );
        assert!(!state.task_is_active(&task.id));
    }

    #[test]
    fn cancelling_unknown_task_returns_none() {
        assert!(state().cancel_task("task-999999").is_none());
    }

    #[test]
    fn cancelling_a_finished_task_is_idempotent() {
        let state = state();
        let task = state.create_task("sort");
        state.update_task(&task.id, TaskStatus::Succeeded, Some(100), "完成");
        let again = state.cancel_task(&task.id).expect("任务应存在");
        assert_eq!(again.status, TaskStatus::Succeeded);
    }

    #[test]
    fn try_create_task_blocks_same_kind_until_terminal() {
        let state = state();
        let first = state.try_create_task("download").expect("首个下载任务");
        assert!(
            state.try_create_task("download").is_none(),
            "同类活动任务应拒绝"
        );
        let other = state.try_create_task("sort").expect("不同 kind 不冲突");
        assert_eq!(other.kind, "sort");

        state.cancel_task(&first.id);
        let second = state.try_create_task("download").expect("取消后可再建");
        assert_ne!(second.id, first.id);
    }
}
