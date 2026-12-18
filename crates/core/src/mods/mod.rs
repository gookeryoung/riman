//! 模组模型、About.xml、ModsConfig 与扫描。
//!
//! About.xml 只读：它由作者维护，riman 不回写。`ModsConfig.xml` 需要写回，
//! 保真口径见 [`mods_config`]（ADR 0002 D4 / H8）。

mod about;
mod delete;
mod import;
mod kind;
mod model;
mod mods_config;
mod package_id;
mod relations;
mod save_list;
mod save_meta;
mod scan;
mod share_list;
mod updates;

pub use about::{AboutOptions, ParsedAbout, parse as parse_about};
pub use delete::{DeleteAction, DeleteError, DeleteOutcome, remove_mod as delete_mod_dir};
pub use import::{
    ImportMode, ModImportItem, ModImportMissingItem, ModImportPlan, ModImportSummary,
    resolve_import, resolve_import_with_mode,
};
pub use kind::is_csharp_mod;
pub use model::{AboutXml, InvalidReason, ListedMod, ModDependency, ModSummary, ModType, Rules};
pub use mods_config::{ModEntry, ModsConfig};
pub use package_id::{MISSING_PACKAGE_ID, PackageId};
pub use relations::{ModRelations, RelationEntry, compute_relations};
pub use save_list::parse_save_mod_ids;
pub use save_meta::{SaveMeta, parse_save_meta};
pub(crate) use scan::find_about;
pub use scan::{ModScanner, ScanOptions, detect_mod_type, find_preview, scan_mod_dir, scan_root};
pub use share_list::{
    SHARE_LIST_HEADER, ShareListEntry, ShareListError, parse_share_list, render_share_list,
};
pub use updates::{
    WorkshopUpdate, WorkshopUpdateInput, WorkshopUpdateState, classify_workshop_updates,
};
