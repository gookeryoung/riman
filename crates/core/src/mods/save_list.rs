//! `.rws` 存档里的模组列表（`savegame/meta/modIds/li`）。
//!
//! 只读解析，不写回存档（ADR 0012 P1）。

use std::path::Path;

use crate::error::{CoreError, CoreResult};
use crate::xml;

/// 从 `.rws` 存档内容里提取模组列表（保持存档内顺序）。
pub fn parse_save_mod_ids(bytes: &[u8], path: &Path) -> CoreResult<Vec<String>> {
    let root = xml::parse(bytes, path)?;
    if root.name != "savegame" {
        return Err(CoreError::MissingField {
            path: path.to_path_buf(),
            field: "savegame",
        });
    }
    let meta = root.child("meta").ok_or_else(|| CoreError::MissingField {
        path: path.to_path_buf(),
        field: "savegame/meta",
    })?;
    let mod_ids = meta
        .child("modIds")
        .ok_or_else(|| CoreError::MissingField {
            path: path.to_path_buf(),
            field: "savegame/meta/modIds",
        })?;
    Ok(mod_ids
        .list_items()
        .into_iter()
        .map(str::to_owned)
        .collect())
}
