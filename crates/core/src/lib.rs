//! riman 领域层。
//!
//! 这层只依赖 serde / quick-xml / thiserror / tracing / rayon 一类的库，
//! 不出现 Tauri、axum、reqwest、tokio 运行时（H4，ADR 0001 I1）：
//! `cargo tree -p riman-core` 与 `scripts/check-deps.mjs` 一起守住这条边界。
//!
//! 当前落地的是 ADR 0001 的 P0：模组模型、About.xml 读取、扫描、错误模型，
//! 以及所有落盘要经过的路径 / 原子写基础设施（ADR 0001 I2）；
//! 存储层落在 ADR 0004：社区库读写、递归合并、`aux.db`（S0004）；
//! 排序落在 ADR 0003：规则编译、tier 0–3 划分、两种算法与环检测（S0003）。

pub mod aux_db;
pub mod availability;
pub mod backups;
pub mod bisect;
pub mod check;
pub mod crash_report;
pub mod db;
pub mod error;
pub mod fix_plan;
pub mod fs;
pub mod hash;
pub mod instances;
pub mod load_time;
pub mod logs;
pub mod migration;
pub mod mods;
pub mod paths;
pub mod search;
pub mod settings;
pub mod sort;
pub mod textures;
pub mod xml;

pub use aux_db::{AuxEntry, AuxStore, GitHubModEntry};
pub use availability::{
    AVAILABILITY_SCHEMA_VERSION, AvailabilityRecord, AvailabilitySnapshot, AvailabilityStatus,
    instance_paths_fingerprint, load_availability_file, save_availability_file, source_fingerprint,
};
pub use db::{DbError, DbResult};
pub use error::{CoreError, CoreResult};
pub use instances::{Instance, has_rimworld_executable, rimworld_executable};
pub use logs::{LogLevel, LogLine, LogStats, PlayerLogReport, analyze_player_log};
pub use mods::{
    AboutOptions, AboutXml, DeleteAction, DeleteError, DeleteOutcome, ImportMode, InvalidReason,
    ListedMod, ModDependency, ModEntry, ModImportItem, ModImportMissingItem, ModImportPlan,
    ModImportSummary, ModRelations, ModScanner, ModSummary, ModType, ModsConfig, PackageId,
    RelationEntry, Rules, SaveMeta, ScanOptions, ShareListEntry, ShareListError, WorkshopUpdate,
    WorkshopUpdateInput, WorkshopUpdateState, classify_workshop_updates, compute_relations,
    delete_mod_dir, detect_mod_type, find_preview, is_csharp_mod, parse_save_meta,
    parse_save_mod_ids, parse_share_list, render_share_list, resolve_import,
    resolve_import_with_mode, scan_mod_dir, scan_root,
};
pub use paths::{InstanceLock, Paths, RootSource};
pub use settings::{LoadStatus, LoadedSettings, Settings, SettingsStore};
pub use textures::estimate::{
    ModTextureEstimate, PNG_BPP, TextureEstimateItem, TextureEstimateResponse,
    build_estimate_response, dds_file_dimensions, dds_header_info, estimate_mod_textures,
    estimate_texture_bytes, png_dimensions,
};
pub use textures::manifest::{
    TEXTURE_MANIFEST_SCHEMA_VERSION, TEXTURE_MANIFEST_SOURCE, TextureManifest,
    TextureManifestEntry, TextureManifestMode, TextureManifestSummary, is_safe_backup_file,
    is_safe_texture_relative_path, is_valid_manifest_id, load_manifest_file, make_manifest_id,
    restore_file_atomic, save_manifest_file, sha256_bytes, sha256_file, write_backup_file,
};
pub use textures::state::{
    TODDS_CONVERTED_SCHEMA_VERSION, ToddsConvertedEntry, ToddsConvertedSource, ToddsConvertedState,
    load_todds_converted_file, mod_fingerprint, save_todds_converted_file,
};
pub use textures::{
    DdsFormat, ModTexturePlan, OverwritePolicy, TEXTURE_MAX_EDGES, TextureBackend,
    TextureConvertOptions, TextureJob, TextureSkip, is_official_mod, mod_has_png_textures,
    parse_texture_max_edge, plan_mod_textures,
};
