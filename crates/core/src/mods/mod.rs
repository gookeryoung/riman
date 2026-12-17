//! 模组模型、About.xml、ModsConfig 与扫描。
//!
//! About.xml 只读：它由作者维护，RimSort 不回写。`ModsConfig.xml` 需要写回，
//! 保真口径见 [`mods_config`]（ADR 0002 D4 / H8）。

mod about;
mod delete;
mod import;
mod kind;
mod model;
mod mods_config;
mod package_id;
mod save_list;
mod scan;
mod updates;

pub use about::{AboutOptions, ParsedAbout, parse as parse_about};
pub use delete::{DeleteAction, DeleteError, DeleteOutcome, remove_mod as delete_mod_dir};
pub use import::{ModImportPlan, ModImportSummary, resolve_import};
pub use kind::is_csharp_mod;
pub use model::{AboutXml, InvalidReason, ListedMod, ModDependency, ModSummary, ModType, Rules};
pub use mods_config::{ModEntry, ModsConfig};
pub use package_id::{MISSING_PACKAGE_ID, PackageId};
pub use save_list::parse_save_mod_ids;
pub(crate) use scan::find_about;
pub use scan::{ModScanner, ScanOptions, detect_mod_type, find_preview, scan_mod_dir, scan_root};
pub use updates::{
    WorkshopUpdate, WorkshopUpdateInput, WorkshopUpdateState, classify_workshop_updates,
};
