//! `.rws` 存档 `<meta>` 前缀解析（ADR 0039 D5）。
//!
//! 流式读取 `gameVersion` / `modIds` / `modNames`，读到 `</meta>` 即停止，
//! 不构建 XML 树、不读取 `<game>` 正文。调用方按 8 MiB 上限截断输入时，
//! 截断发生在 `<meta>` 结束之前会返回 XML 截断错误，由上层跳过或报 422。

use std::path::Path;

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::error::{CoreError, CoreResult};
use crate::xml;

/// 存档 `<meta>` 里的最小元数据（保持 `modIds` / `modNames` 的原始顺序）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SaveMeta {
    pub game_version: Option<String>,
    pub mod_ids: Vec<String>,
    /// 与 `mod_ids` 按下标对应的原始名称列表（缺失名称可以是空字符串）。
    pub mod_names: Vec<String>,
}

/// 从 `.rws` 存档内容前缀里提取 `<meta>` 元数据。
pub fn parse_save_meta(bytes: &[u8], path: &Path) -> CoreResult<SaveMeta> {
    // 与 `parse_save_mod_ids` 同口径：常见 UTF-8 直接借用缓冲区，UTF-16 / 非法控制字符走解码兜底。
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let utf16 = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    if !utf16 {
        let clean = !body
            .iter()
            .any(|byte| *byte < 0x20 && !matches!(*byte, b'\t' | b'\n' | b'\r'));
        if clean && let Ok(text) = std::str::from_utf8(body) {
            return parse_stream(text, path);
        }
    }
    let text = xml::decode(bytes);
    parse_stream(&text, path)
}

fn missing(path: &Path, field: &'static str) -> CoreError {
    CoreError::MissingField {
        path: path.to_path_buf(),
        field,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldKind {
    GameVersion,
    ModIds,
    ModNames,
}

#[derive(Debug)]
struct FieldState {
    kind: FieldKind,
    depth: usize,
    has_children: bool,
    text: String,
    items: Vec<String>,
    li_depth: Option<usize>,
    li_text: String,
}

impl FieldState {
    fn new(kind: FieldKind, depth: usize) -> Self {
        Self {
            kind,
            depth,
            has_children: false,
            text: String::new(),
            items: Vec::new(),
            li_depth: None,
            li_text: String::new(),
        }
    }
}

fn finish_list(has_children: bool, text: String, items: Vec<String>) -> Vec<String> {
    if has_children {
        return items;
    }
    let value = text.trim();
    if value.is_empty() {
        Vec::new()
    } else {
        vec![value.to_string()]
    }
}

fn parse_stream(text: &str, path: &Path) -> CoreResult<SaveMeta> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);

    let mut depth: usize = 0;
    let mut root_seen = false;
    let mut meta_seen = false;
    let mut in_meta = false;
    let mut meta_depth: usize = 0;
    let mut has_mod_ids = false;
    let mut game_version: Option<String> = None;
    let mut mod_ids: Vec<String> = Vec::new();
    let mut mod_names: Vec<String> = Vec::new();
    let mut active: Option<FieldState> = None;

    loop {
        let event = match reader.read_event() {
            Ok(event) => event,
            Err(error) => {
                let offset = reader.error_position();
                return Err(CoreError::xml(
                    path,
                    xml::line_of(text, offset),
                    error.to_string(),
                ));
            }
        };
        match event {
            Event::Start(start) => {
                let name = start.name();
                let raw = name.as_ref();
                let next_depth = depth + 1;
                if depth == 0 {
                    if raw != "savegame" {
                        return Err(missing(path, "savegame"));
                    }
                    root_seen = true;
                } else if depth == 1 && !meta_seen && raw == "meta" {
                    meta_seen = true;
                    in_meta = true;
                    meta_depth = next_depth;
                } else if in_meta && depth == 2 && active.is_none() {
                    if raw == "gameVersion" {
                        active = Some(FieldState::new(FieldKind::GameVersion, next_depth));
                    } else if raw == "modIds" {
                        has_mod_ids = true;
                        active = Some(FieldState::new(FieldKind::ModIds, next_depth));
                    } else if raw == "modNames" {
                        active = Some(FieldState::new(FieldKind::ModNames, next_depth));
                    }
                } else if let Some(field) = active.as_mut()
                    && field.kind != FieldKind::GameVersion
                    && depth == field.depth
                {
                    field.has_children = true;
                    if raw == "li" {
                        field.li_depth = Some(next_depth);
                        field.li_text.clear();
                    }
                }
                depth = next_depth;
            }
            Event::Empty(start) => {
                let name = start.name();
                let raw = name.as_ref();
                if depth == 0 {
                    if raw != "savegame" {
                        return Err(missing(path, "savegame"));
                    }
                    return Err(missing(path, "savegame/meta"));
                } else if depth == 1 && !meta_seen && raw == "meta" {
                    return Err(missing(path, "savegame/meta/modIds"));
                } else if in_meta && depth == 2 && active.is_none() {
                    if raw == "modIds" {
                        has_mod_ids = true;
                    }
                } else if let Some(field) = active.as_mut()
                    && field.kind != FieldKind::GameVersion
                    && depth == field.depth
                {
                    field.has_children = true;
                }
            }
            Event::End(_) => {
                if depth == 0 {
                    continue;
                }
                if let Some(field) = active.as_mut() {
                    if field.kind != FieldKind::GameVersion && field.li_depth == Some(depth) {
                        let value = field.li_text.trim().to_string();
                        match field.kind {
                            FieldKind::ModIds => {
                                if !value.is_empty() {
                                    field.items.push(value);
                                }
                            }
                            FieldKind::ModNames => field.items.push(value),
                            FieldKind::GameVersion => {}
                        }
                        field.li_text.clear();
                        field.li_depth = None;
                        depth -= 1;
                        continue;
                    }
                    if depth == field.depth {
                        let field = active.take().expect("active field exists");
                        match field.kind {
                            FieldKind::GameVersion => {
                                let value = field.text.trim();
                                game_version = if value.is_empty() {
                                    None
                                } else {
                                    Some(value.to_string())
                                };
                            }
                            FieldKind::ModIds => {
                                mod_ids = finish_list(field.has_children, field.text, field.items);
                            }
                            FieldKind::ModNames => {
                                mod_names =
                                    finish_list(field.has_children, field.text, field.items);
                            }
                        }
                    }
                }
                if in_meta && depth == meta_depth {
                    if !has_mod_ids {
                        return Err(missing(path, "savegame/meta/modIds"));
                    }
                    return Ok(SaveMeta {
                        game_version,
                        mod_ids,
                        mod_names,
                    });
                }
                if depth == 1 {
                    return Err(missing(path, "savegame/meta"));
                }
                depth -= 1;
            }
            Event::Text(node) => {
                let Some(field) = active.as_mut() else {
                    continue;
                };
                if field.kind == FieldKind::GameVersion && depth == field.depth {
                    field.text.push_str(&xml::unescape_str(node.as_ref()));
                } else if field.kind != FieldKind::GameVersion {
                    if field.li_depth == Some(depth) {
                        field.li_text.push_str(&xml::unescape_str(node.as_ref()));
                    } else if depth == field.depth {
                        field.text.push_str(&xml::unescape_str(node.as_ref()));
                    }
                }
            }
            Event::CData(node) => {
                let Some(field) = active.as_mut() else {
                    continue;
                };
                if field.kind == FieldKind::GameVersion && depth == field.depth {
                    field.text.push_str(node.as_ref());
                } else if field.kind != FieldKind::GameVersion {
                    if field.li_depth == Some(depth) {
                        field.li_text.push_str(node.as_ref());
                    } else if depth == field.depth {
                        field.text.push_str(node.as_ref());
                    }
                }
            }
            Event::GeneralRef(reference) => {
                let Some(field) = active.as_mut() else {
                    continue;
                };
                if field.kind == FieldKind::GameVersion && depth == field.depth {
                    field.text.push_str(&xml::resolve_reference(&reference));
                } else if field.kind != FieldKind::GameVersion {
                    if field.li_depth == Some(depth) {
                        field.li_text.push_str(&xml::resolve_reference(&reference));
                    } else if depth == field.depth {
                        field.text.push_str(&xml::resolve_reference(&reference));
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    if !root_seen {
        return Err(CoreError::xml(path, 1, "文档里没有根元素"));
    }
    if in_meta {
        return Err(CoreError::xml(
            path,
            xml::line_of(text, text.len() as u64),
            "存档在 meta 结束前提前中断",
        ));
    }
    Err(missing(
        path,
        if meta_seen {
            "savegame/meta/modIds"
        } else {
            "savegame/meta"
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_meta_fields_and_stops_before_game_payload() {
        let text = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\
            <savegame><meta><gameVersion>1.5.4243</gameVersion>\
            <other><modIds><li>ignored.mod</li></modIds></other>\
            <modIds><li>ludeon.rimworld</li><li>a&amp;b</li><li>  </li></modIds>\
            <modNames><li>Core</li><li>A &amp; B</li></modNames></meta>\
            <game><broken";
        let meta =
            parse_save_meta(text.as_bytes(), Path::new("colony.rws")).expect("只读到 meta 即停");
        assert_eq!(meta.game_version.as_deref(), Some("1.5.4243"));
        assert_eq!(meta.mod_ids, vec!["ludeon.rimworld", "a&b"]);
        assert_eq!(meta.mod_names, vec!["Core", "A & B"]);
    }

    #[test]
    fn supports_empty_lists_direct_text_and_missing_names() {
        let meta = parse_save_meta(
            b"<savegame><meta><modIds/></meta><game /></savegame>",
            Path::new("empty.rws"),
        )
        .expect("空列表合法");
        assert_eq!(meta, SaveMeta::default());

        let meta = parse_save_meta(
            b"<savegame><meta><gameVersion>  </gameVersion><modIds>only.mod</modIds></meta></savegame>",
            Path::new("direct.rws"),
        )
        .expect("直接文本也兼容");
        assert_eq!(meta.game_version, None);
        assert_eq!(meta.mod_ids, vec!["only.mod"]);
        assert!(meta.mod_names.is_empty());
    }

    #[test]
    fn decodes_utf16_and_tolerates_control_chars() {
        let xml = "<savegame><meta><gameVersion>1.6</gameVersion><modIds><li>first.mod</li><li>second&amp;mod</li></modIds><modNames><li>First</li><li>Second</li></modNames></meta></savegame>";
        let mut bytes = vec![0xFF, 0xFE];
        for unit in xml.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let meta = parse_save_meta(&bytes, Path::new("utf16.rws")).expect("UTF-16 应能解析");
        assert_eq!(meta.game_version.as_deref(), Some("1.6"));
        assert_eq!(meta.mod_ids, vec!["first.mod", "second&mod"]);
        assert_eq!(meta.mod_names, vec!["First", "Second"]);

        let control = b"<savegame><meta><modIds><li>a\x01.mod</li></modIds></meta></savegame>";
        let meta = parse_save_meta(control, Path::new("ctrl.rws")).expect("应容忍控制字符");
        assert_eq!(meta.mod_ids, vec!["a.mod"]);
    }

    #[test]
    fn rejects_truncated_or_missing_meta_fields() {
        let truncated = b"<savegame><meta><gameVersion>1.5</gameVersion><modIds><li>a.mod</li>";
        let error = parse_save_meta(truncated, Path::new("cut.rws")).expect_err("截断应报错");
        assert_eq!(error.kind(), "parse_error");

        let no_ids = b"<savegame><meta><gameVersion>1.5</gameVersion></meta></savegame>";
        let error = parse_save_meta(no_ids, Path::new("bad.rws")).expect_err("缺 modIds 应报错");
        assert_eq!(error.kind(), "parse_error");

        let wrong_root =
            b"<ModsConfigData><meta><modIds><li>a</li></modIds></meta></ModsConfigData>";
        let error = parse_save_meta(wrong_root, Path::new("mods.xml")).expect_err("根不对应报错");
        assert_eq!(error.kind(), "parse_error");
    }
}
