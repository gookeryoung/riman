//! 元数据库与本地存储（ADR 0004、S0004）。
//!
//! 这里处理的是**社区协作数据**：`steamDB.json`、`communityRules.json`、`userRules.json`、
//! `ModIdsToFix.xml`、`replacements.json.gz`、`ignore.json`。本机辅助数据（颜色 / 标签 / 备注）
//! 在 [`crate::aux_db`]。
//!
//! 分层：
//!
//! | 模块 | 职责 |
//! |---|---|
//! | [`model`] | 强类型结构 + 未知字段保留 |
//! | [`io`] | 读取（gzip 魔数、BOM、XML、错误定位） |
//! | [`write`] | 序列化与原子写 |
//! | [`merge`] | 库更新时的递归合并 |
//! | [`stream`] | 大库流式更新与只读遍历（P2） |
//! | [`verify`] | `rimsort db verify` 的只读体检 |
//!
//! 目录布局由调用方给：`dbs/` 的解析在 [`crate::paths::Paths`]，这一层不读环境变量。

use std::path::{Path, PathBuf};

pub mod builder;
pub mod compare;
pub mod error;
pub mod io;
pub mod merge;
pub mod model;
pub mod source;
pub mod stream;
pub mod verify;
pub mod write;

pub use builder::{
    DlcMetadata, RIMWORLD_DLC_METADATA, WorkshopDetail, apply_workshop_details, dlc_by_package_id,
    dlc_metadata, merge_app_dependencies, pfids_needing_dlc_deps, skeleton_steam_db, workshop_url,
};
pub use compare::{CompareDiscrepancy, CompareReport, compare_steam_databases};
pub use error::{DbError, DbResult};
pub use io::{
    json_entry_count, load_external_rules, load_ignore, load_mod_ids_to_fix, load_replacements,
    load_steam_db, read_json_value,
};
pub use merge::{DB_BUILDER_RECURSE_EXCEPTIONS, MergeOptions, merge_value, update_json_file};
pub use model::{
    Dependency, DependencyDetail, ExternalRule, ExternalRules, GameVersions, IgnoreFile,
    IgnoreList, Replacement, Replacements, SteamDb, SteamDbEntry, SubExternalBoolRule,
    SubExternalRule, Tag, TextOrList,
};
pub use stream::{SteamDbScan, UpdateOutcome, for_each_steam_entry, update_steam_db};
pub use verify::{DbKind, VerifyReport, verify};
pub use write::{
    save_external_rules, save_replacements, save_steam_db, to_json_bytes, write_ignore, write_json,
    write_mod_ids_to_fix, write_replacements,
};

/// `dbs/` 下各库的固定文件名（S0002 §1）。
pub fn db_path(dbs_dir: &Path, kind: DbKind) -> PathBuf {
    dbs_dir.join(kind.file_name())
}

pub fn mod_ids_to_fix_path(dbs_dir: &Path) -> PathBuf {
    dbs_dir.join("ModIdsToFix.xml")
}

pub fn replacements_path(dbs_dir: &Path) -> PathBuf {
    dbs_dir.join("UseThisInstead").join("replacements.json.gz")
}

pub fn ignore_path(dbs_dir: &Path) -> PathBuf {
    dbs_dir.join("ignore.json")
}

pub fn aux_db_path(dbs_dir: &Path) -> PathBuf {
    dbs_dir.join("aux.db")
}
