//! `settings.json` 的模型、迁移与持久化（ADR 0008）。
//!
//! 三条不变量决定了这里的实现形状：
//!
//! - **I1 幂等**：同一份配置重复加载，第二次不产生新备份、不改内容。判断依据是
//!   「迁移后的文档」与「磁盘上的 JSON」语义相等，而不是文件字节相等——用户手写的
//!   缩进不该被无意义地重排。
//! - **I2 可回滚**：任何一次会改内容的写回之前，先把原文件整份复制到
//!   `backups/settings/settings-<时间戳>.json`，保留最近 10 份。
//! - **I4 未知字段存活**：模型只覆盖自己认识的字段，其余键值放在 `original` 里，
//!   写回时按原顺序合并。
//!
//! 写盘统一走 [`crate::fs::atomic_write`]（H9）：先写同目录临时文件再 rename，
//! 失败时旧文件保持完整。

mod backup;
mod error;
mod migrate;
mod ui_prefs;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::instances::{DEFAULT_INSTANCE_NAME, Instance, Instances};
use crate::paths::Paths;

pub use error::{SettingsError, SettingsResult};
pub use ui_prefs::{UiPrefs, UiPrefsStore, UiTheme};

/// 当前设置结构版本。新增字段不升版本；改变字段形状或语义才升。
pub const SCHEMA_VERSION: u32 = 1;

/// 一条不致命的问题：字段类型不符、旧格式被归一化。`field` 只写键名，不写值（H12）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub field: String,
    pub detail: String,
}

impl Warning {
    pub(crate) fn wrong_type(field: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            detail: "类型不符：运行时使用默认值，磁盘上的原值保持不变".to_owned(),
        }
    }

    pub(crate) fn normalized(field: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            detail: detail.into(),
        }
    }
}

macro_rules! define_settings {
    ($( $(#[$attr:meta])* $field:ident : $ty:ty = $default:expr; )*) => {
        /// 全局设置。字段名与 Python 版 `Settings` 逐字一致（D2），新增字段只能追加。
        #[derive(Debug, Clone, PartialEq)]
        pub struct Settings {
            $( $(#[$attr])* pub $field: $ty, )*
            pub instances: Instances,
            /// 原始文档：未知字段与键顺序都靠它保留（I4）。
            original: Map<String, Value>,
            /// 类型不符的字段：运行时用默认值，但写回时跳过，磁盘原值不被覆盖（I3）。
            unreadable: BTreeSet<String>,
        }

        impl Default for Settings {
            fn default() -> Self {
                Self {
                    $( $field: $default, )*
                    instances: Instances::default(),
                    original: Map::new(),
                    unreadable: BTreeSet::new(),
                }
            }
        }

        impl Settings {
            /// 在 `base` 之上覆盖 `map` 里的已知字段；未知字段与问题字段记入 `original` /
            /// `unreadable`，由保存路径决定怎么处理。
            fn from_map(map: &Map<String, Value>, mut settings: Self) -> (Self, Vec<Warning>) {
                let mut warnings = Vec::new();
                $(
                    if let Some(value) = map.get(stringify!($field)) {
                        match serde_json::from_value::<$ty>(value.clone()) {
                            Ok(parsed) => settings.$field = parsed,
                            Err(_) => {
                                settings.unreadable.insert(stringify!($field).to_owned());
                                warnings.push(Warning::wrong_type(stringify!($field)));
                            }
                        }
                    }
                )*

                if let Some(value) = map.get("instances") {
                    match serde_json::from_value::<Instances>(value.clone()) {
                        Ok(mut parsed) => {
                            warnings.append(&mut parsed.take_warnings());
                            settings.instances = parsed;
                        }
                        Err(_) => {
                            settings.unreadable.insert("instances".to_owned());
                            warnings.push(Warning::wrong_type("instances"));
                        }
                    }
                }

                settings.original = map.clone();
                (settings, warnings)
            }

            fn apply_to(&self, document: &mut Map<String, Value>) {
                $(
                    if !self.unreadable.contains(stringify!($field)) {
                        if let Ok(value) = serde_json::to_value(&self.$field) {
                            document.insert(stringify!($field).to_owned(), value);
                        }
                    }
                )*

                if !self.unreadable.contains("instances") {
                    if let Ok(value) = serde_json::to_value(&self.instances) {
                        document.insert("instances".to_owned(), value);
                    }
                }
                document.insert("schema_version".to_owned(), Value::from(SCHEMA_VERSION));
            }
        }
    };
}

define_settings! {
    check_for_update_startup: bool = true;
    external_steam_metadata_source: String = String::from("Configured URL");
    external_steam_metadata_file_path: String = String::new();
    external_steam_metadata_repo: String = String::from("https://github.com/RimSort/Steam-Workshop-Database");
    external_steam_metadata_url: String = String::from("https://github.com/RimSort/Steam-Workshop-Database/archive/refs/heads/main.zip");
    external_community_rules_metadata_source: String = String::from("Configured URL");
    external_community_rules_file_path: String = String::new();
    external_community_rules_repo: String = String::from("https://github.com/RimSort/Community-Rules-Database");
    external_community_rules_url: String = String::from("https://github.com/RimSort/Community-Rules-Database/archive/refs/heads/main.zip");
    aux_db_time_limit: i64 = -1;
    external_no_version_warning_metadata_source: String = String::from("Configured URL");
    external_no_version_warning_file_path: String = String::new();
    external_no_version_warning_repo_path: String = String::from("https://github.com/emipa606/NoVersionWarning");
    external_no_version_warning_url: String = String::from("https://github.com/emipa606/NoVersionWarning/archive/refs/heads/main.zip");
    external_use_this_instead_metadata_source: String = String::from("Configured URL");
    external_use_this_instead_file_path: String = String::new();
    external_use_this_instead_repo_path: String = String::from("https://github.com/emipa606/UseThisInstead");
    external_use_this_instead_url: String = String::from("https://github.com/emipa606/UseThisInstead/archive/refs/heads/main.zip");
    external_rimworld_versions_metadata_source: String = String::from("Configured URL");
    external_rimworld_versions_file_path: String = String::new();
    external_rimworld_versions_repo_path: String = String::from("https://github.com/bukforks/rimworld-versions");
    external_rimworld_versions_url: String = String::from("https://github.com/bukforks/rimworld-versions/archive/refs/heads/main.zip");
    sorting_algorithm: String = String::from("Topological");
    // 字段名是 Python 版的原始拼写，也是用户配置里的键；不改名（D2）。
    #[allow(non_snake_case)]
    use_moddependencies_as_loadTheseBefore: bool = false;
    use_alternative_package_ids_as_satisfying_dependencies: bool = true;
    check_dependencies_on_sort: bool = true;
    prefer_versioned_about_tags: bool = true;
    render_unity_rich_text: bool = true;
    color_background_instead_of_text_toggle: bool = true;
    case_insensitive_about_xml_lookup: bool = cfg!(target_os = "linux");
    try_download_missing_mods: bool = true;
    duplicate_mods_warning: bool = true;
    mod_list_updated_indicator: bool = false;
    mod_list_updated_threshold_days: i64 = 3;
    mod_list_startup_impact: bool = false;
    mod_type_filter: bool = true;
    hide_invalid_mods_when_filtering: bool = false;
    save_inactive_mods_sort_state: bool = false;
    inactive_mods_sort_key: String = String::from("FILESYSTEM_MODIFIED_TIME");
    inactive_mods_sort_descending: bool = true;
    db_builder_include: String = String::from("all_mods");
    build_steam_database_dlc_data: bool = true;
    build_steam_database_update_toggle: bool = false;
    steam_apikey: String = String::new();
    database_expiry: i64 = 0;
    steamcmd_validate_downloads: bool = true;
    steamcmd_delete_before_update: bool = false;
    /// SteamCMD 可执行文件或安装目录；空串时回退托管目录 `<root>/steamcmd/`（ADR 0024）。
    steamcmd_path: String = String::new();
    /// 显式下载代理（`http://` / `https://`）；空串跟随系统 / 环境变量（ADR 0024 P1）。
    download_proxy: String = String::new();
    /// SteamCMD 压缩包镜像地址；空串使用平台官方地址（ADR 0024 P1）。
    steamcmd_download_url: String = String::new();
    /// TODDS 可执行文件或安装目录；空串时自动探测（实例 / 数据根 / 随包 / PATH，ADR 0024）。
    todds_path: String = String::new();
    todds_preset: String = String::from("optimized");
    todds_custom_command: String = String::new();
    todds_active_mods_target: bool = true;
    todds_dry_run: bool = false;
    todds_overwrite: bool = false;
    auto_delete_orphaned_dds: bool = false;
    auto_run_todds_before_launch: bool = false;
    text_editor_location: String = String::new();
    text_editor_folder_arg: String = String::new();
    text_editor_file_arg: String = String::new();
    enable_themes: bool = true;
    theme_name: String = String::from("RimPy");
    font_family: String = String::new();
    font_size: i64 = 12;
    language: String = String::from("en_US");
    constrain_dialogues_to_main_window_monitor: bool = false;
    main_window_launch_state: String = String::from("maximized");
    main_window_custom_width: i64 = 900;
    main_window_custom_height: i64 = 600;
    browser_window_launch_state: String = String::from("maximized");
    browser_window_custom_width: i64 = 900;
    browser_window_custom_height: i64 = 600;
    settings_window_custom_width: i64 = 900;
    settings_window_custom_height: i64 = 600;
    debug_logging_enabled: bool = false;
    watchdog_toggle: bool = true;
    backup_saves_on_launch: bool = false;
    last_backup_date: String = String::new();
    auto_backup_retention_count: i64 = 10;
    auto_backup_compression_count: i64 = 10;
    steam_mods_update_check: bool = false;
    update_databases_on_startup: bool = true;
    include_mod_notes_in_mod_name_filter: bool = false;
    show_save_comparison_indicators: bool = true;
    clear_moves_dlc: bool = false;
    enable_backup_before_update: bool = true;
    max_backups: i64 = 30;
    rentry_auth_code: String = String::new();
    github_username: String = String::new();
    github_token: String = String::new();
    github_update_check_enabled: bool = true;
    github_update_check_interval_hours: i64 = 24;
    enable_aux_db_behavior_editing: bool = false;
    auto_load_player_log_on_startup: bool = false;
    current_instance: String = String::from(DEFAULT_INSTANCE_NAME);
    current_instance_path: String = String::new();
    color_picker_custom_colors: Vec<String> = Vec::new();
    active_mods_dividers: Vec<Value> = Vec::new();
}

impl Settings {
    /// 首版默认设置：依赖数据根的路径与 `Default` 实例在这里补全。
    pub fn defaults_for(root: &Path) -> Self {
        let mut instances = Instances::default();
        instances.insert(
            DEFAULT_INSTANCE_NAME.to_owned(),
            Instance::new(DEFAULT_INSTANCE_NAME, root),
        );

        Self {
            external_steam_metadata_file_path: root.join("steamDB.json").display().to_string(),
            external_community_rules_file_path: root
                .join("communityRules.json")
                .display()
                .to_string(),
            external_no_version_warning_file_path: root
                .join("ModIdsToFix.xml")
                .display()
                .to_string(),
            external_use_this_instead_file_path: root
                .join("dbs")
                .join("UseThisInstead")
                .join("replacements.json.gz")
                .display()
                .to_string(),
            external_rimworld_versions_file_path: root
                .join("dbs")
                .join("rimworld-versions")
                .join("rimworld_versions.json")
                .display()
                .to_string(),
            instances,
            current_instance: DEFAULT_INSTANCE_NAME.to_owned(),
            current_instance_path: root
                .join("instances")
                .join(DEFAULT_INSTANCE_NAME)
                .display()
                .to_string(),
            ..Self::default()
        }
    }

    /// 当前实例；`current_instance` 指向不存在的名字时返回 `None`（迁移会先修正它）。
    pub fn active_instance(&self) -> Option<&Instance> {
        self.instances.get(&self.current_instance)
    }

    /// 用数据根补齐所有实例的空字段。只填空，不覆盖已有值（I3）。
    pub fn ensure_instance_defaults(&mut self, root: &Path) {
        for instance in self.instances.values_mut() {
            instance.fill_defaults(root);
        }
        if self.current_instance_path.trim().is_empty()
            && let Some(instance) = self.instances.get(&self.current_instance)
        {
            let folder = instance.resolved_folder(root);
            self.current_instance_path = folder.display().to_string();
        }
    }

    /// 生成写回磁盘的完整文档：已知字段覆盖在原始文档上，未知字段原样保留。
    pub fn to_document(&self) -> Map<String, Value> {
        let mut document = self.original.clone();
        self.apply_to(&mut document);
        document
    }
}

/// 一次加载的结果分类。`Migrated` / `Normalized` 都意味着磁盘文件被重写过。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadStatus {
    /// `settings.json` 不存在，已按默认值创建。
    Created,
    /// 语义未变，未写盘、未备份。
    Unchanged,
    /// 旧 schema 升级到当前版本。
    Migrated { from: u32, to: u32 },
    /// schema 已是最新，但缺字段 / 旧格式被补齐。
    Normalized,
}

/// 只读降级的原因与用户可操作的路径（D5）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOnly {
    pub reason: String,
    pub settings_file: PathBuf,
    pub backup_dir: PathBuf,
}

impl ReadOnly {
    fn new(reason: String, paths: &Paths) -> Self {
        Self {
            reason,
            settings_file: paths.settings_file(),
            backup_dir: paths.settings_backups_dir(),
        }
    }
}

/// [`SettingsStore::load`] 的完整结果。迁移失败时 `read_only` 有值，设置仍可用。
#[derive(Debug)]
pub struct LoadedSettings {
    pub settings: Settings,
    pub schema_version: u32,
    pub status: LoadStatus,
    pub backup: Option<PathBuf>,
    pub warnings: Vec<Warning>,
    pub read_only: Option<ReadOnly>,
}

impl LoadedSettings {
    pub fn is_read_only(&self) -> bool {
        self.read_only.is_some()
    }
}

/// 设置文件的读写入口。所有路径来自 [`Paths`]，不在这一层读环境变量。
#[derive(Debug, Clone)]
pub struct SettingsStore {
    paths: Paths,
    backup_limit: usize,
}

impl SettingsStore {
    pub fn new(paths: Paths) -> Self {
        Self {
            paths,
            backup_limit: 10,
        }
    }

    /// 备份保留份数，默认 10（D4）；测试用它压低数量。
    pub fn with_backup_limit(mut self, limit: usize) -> Self {
        self.backup_limit = limit.max(1);
        self
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// 读取设置；不存在时创建默认文件。损坏的 JSON 返回错误且不改写文件。
    pub fn load(&self) -> SettingsResult<LoadedSettings> {
        let path = self.paths.settings_file();
        match std::fs::read_to_string(&path) {
            Ok(text) => self.load_existing(&path, &text),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => self.create_defaults(),
            Err(err) => Err(SettingsError::Core(crate::error::CoreError::io(path, err))),
        }
    }

    /// 只读加载设置：缺失时返回默认值，不写 `settings.json`，不创建备份，也不迁移落盘。
    ///
    /// 供只读审计类端点使用（如问题排查 `GET /api/troubleshoot/audit`），确保只读语义。
    pub fn load_read_only(&self) -> SettingsResult<Settings> {
        let path = self.paths.settings_file();
        match std::fs::read_to_string(&path) {
            Ok(text) => self
                .parse_document(&path, &text)
                .map(|parsed| parsed.settings),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                Ok(Settings::defaults_for(self.paths.root()))
            }
            Err(err) => Err(SettingsError::Core(crate::error::CoreError::io(path, err))),
        }
    }

    /// 显式保存。只做原子替换，不额外备份——调用方负责在合并/导入前自行备份。
    pub fn save(&self, settings: &Settings) -> SettingsResult<()> {
        self.write(settings)
    }

    /// 用户在界面改设置：先把原文件整份备份进 `backups/settings/`（沿用 D4 的保留份数），
    /// 再原子写。原文件尚不存在时只写不备份。
    pub fn save_with_backup(&self, settings: &Settings) -> SettingsResult<()> {
        let path = self.paths.settings_file();
        if path.exists() {
            backup::create(&self.paths.settings_backups_dir(), &path, self.backup_limit)?;
        }
        self.write(settings)
    }

    fn create_defaults(&self) -> SettingsResult<LoadedSettings> {
        self.paths.ensure_layout()?;
        let settings = Settings::defaults_for(self.paths.root());
        self.write(&settings)?;
        Ok(LoadedSettings {
            settings,
            schema_version: SCHEMA_VERSION,
            status: LoadStatus::Created,
            backup: None,
            warnings: Vec::new(),
            read_only: None,
        })
    }

    fn load_existing(&self, path: &Path, text: &str) -> SettingsResult<LoadedSettings> {
        let ParsedDocument {
            settings,
            warnings,
            original,
            found,
        } = self.parse_document(path, text)?;

        let document = Value::Object(settings.to_document());
        let changed = document != original;
        let status = if found < SCHEMA_VERSION {
            LoadStatus::Migrated {
                from: found,
                to: SCHEMA_VERSION,
            }
        } else if changed {
            LoadStatus::Normalized
        } else {
            LoadStatus::Unchanged
        };

        if !changed {
            return Ok(LoadedSettings {
                settings,
                schema_version: SCHEMA_VERSION,
                status,
                backup: None,
                warnings,
                read_only: None,
            });
        }

        let backup =
            match backup::create(&self.paths.settings_backups_dir(), path, self.backup_limit) {
                Ok(created) => Some(created),
                Err(err) => {
                    return Ok(LoadedSettings {
                        settings,
                        schema_version: SCHEMA_VERSION,
                        status,
                        backup: None,
                        warnings,
                        read_only: Some(ReadOnly::new(err.to_string(), &self.paths)),
                    });
                }
            };

        if let Err(err) = self.write(&settings) {
            return Ok(LoadedSettings {
                settings,
                schema_version: SCHEMA_VERSION,
                status,
                backup,
                warnings,
                read_only: Some(ReadOnly::new(err.to_string(), &self.paths)),
            });
        }

        Ok(LoadedSettings {
            settings,
            schema_version: SCHEMA_VERSION,
            status,
            backup,
            warnings,
            read_only: None,
        })
    }

    fn write(&self, settings: &Settings) -> SettingsResult<()> {
        let bytes = to_json_bytes(&Value::Object(settings.to_document()))?;
        crate::fs::atomic_write(&self.paths.settings_file(), &bytes)?;
        Ok(())
    }

    /// 解析并迁移一份设置文档，但不写盘。加载与导入共用同一套口径。
    fn parse_document(&self, path: &Path, text: &str) -> SettingsResult<ParsedDocument> {
        let parsed: Value = serde_json::from_str(text).map_err(|err| SettingsError::Json {
            path: path.to_path_buf(),
            message: err.to_string(),
        })?;
        let Value::Object(mut map) = parsed else {
            return Err(SettingsError::NotAnObject {
                path: path.to_path_buf(),
            });
        };

        let original = Value::Object(map.clone());
        let found = read_schema_version(&map, path)?;
        if found > SCHEMA_VERSION {
            return Err(SettingsError::UnsupportedSchema {
                path: path.to_path_buf(),
                found,
                supported: SCHEMA_VERSION,
            });
        }

        let root = self.paths.root();
        let mut warnings = migrate::migrate(&mut map, found);
        migrate::normalize(&mut map, root, &mut warnings);

        let base = Settings::defaults_for(root);
        let (mut settings, mut type_warnings) = Settings::from_map(&map, base);
        warnings.append(&mut type_warnings);
        settings.ensure_instance_defaults(root);

        Ok(ParsedDocument {
            settings,
            warnings,
            original,
            found,
        })
    }

    /// 导出设置到独立文件（含未知字段与 `schema_version`），用于换机与排障（D9）。
    pub fn export_to(&self, settings: &Settings, target: &Path) -> SettingsResult<()> {
        let bytes = to_json_bytes(&Value::Object(settings.to_document()))?;
        crate::fs::atomic_write(target, &bytes)?;
        Ok(())
    }

    /// 从导出文件或另一台机器的 `settings.json` 导入：先备份现有文件，再原子替换（I2）。
    pub fn import_from(&self, source: &Path) -> SettingsResult<ImportOutcome> {
        let text = std::fs::read_to_string(source)
            .map_err(|err| SettingsError::Core(crate::error::CoreError::io(source, err)))?;
        let parsed = self.parse_document(source, &text)?;

        self.paths.ensure_layout()?;
        let current = self.paths.settings_file();
        let backup = if current.is_file() {
            Some(backup::create(
                &self.paths.settings_backups_dir(),
                &current,
                self.backup_limit,
            )?)
        } else {
            None
        };
        self.write(&parsed.settings)?;

        Ok(ImportOutcome {
            settings: parsed.settings,
            backup,
            warnings: parsed.warnings,
        })
    }
}

/// 解析阶段的结果：内存里的设置、告警、磁盘原文与识别到的 schema 版本。
struct ParsedDocument {
    settings: Settings,
    warnings: Vec<Warning>,
    original: Value,
    found: u32,
}

/// [`SettingsStore::import_from`] 的结果。
#[derive(Debug)]
pub struct ImportOutcome {
    pub settings: Settings,
    /// 导入前的 `settings.json` 备份；首次安装时为 `None`。
    pub backup: Option<PathBuf>,
    pub warnings: Vec<Warning>,
}

/// 与 Python 版 `json.dump(..., indent=4)` 对齐：四空格缩进、UTF-8、末尾换行、保持键序。
fn to_json_bytes(value: &Value) -> SettingsResult<Vec<u8>> {
    let mut buffer = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut serializer = serde_json::Serializer::with_formatter(&mut buffer, formatter);
    value
        .serialize(&mut serializer)
        .map_err(|err| SettingsError::Serialize {
            message: err.to_string(),
        })?;
    buffer.push(b'\n');
    Ok(buffer)
}

fn read_schema_version(map: &Map<String, Value>, path: &Path) -> SettingsResult<u32> {
    let Some(value) = map.get("schema_version") else {
        return Ok(0);
    };
    match value {
        Value::Number(number) => number
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| SettingsError::InvalidSchema {
                path: path.to_path_buf(),
                value: number.to_string(),
            }),
        other => Err(SettingsError::InvalidSchema {
            path: path.to_path_buf(),
            value: other.to_string(),
        }),
    }
}
