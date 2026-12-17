//! `.rws` 存档里的模组列表（`savegame/meta/modIds/li`）。
//!
//! 只读解析，不写回存档（ADR 0012 P1）。存档主体 `game` 可能有数百 MB，
//! 这里按 quick-xml 事件流扫描、只在 `meta/modIds` 内收集条目，不构建整棵 XML 树，
//! 读完 `modIds` 即返回。

use std::path::Path;

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::error::{CoreError, CoreResult};
use crate::xml;

/// 从 `.rws` 存档内容里提取模组列表（保持存档内顺序）。
pub fn parse_save_mod_ids(bytes: &[u8], path: &Path) -> CoreResult<Vec<String>> {
    // 常见情况（UTF-8、可带 BOM、不含 XML 非法控制字符）直接借用原缓冲区解析；
    // UTF-16 / 含控制字符 / 非法 UTF-8 才走与 About.xml 一致的解码兜底。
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

fn parse_stream(text: &str, path: &Path) -> CoreResult<Vec<String>> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);

    let mut depth: usize = 0;
    let mut root_seen = false;
    let mut meta_seen = false;
    let mut mod_ids_seen = false;
    let mut in_mod_ids = false;
    let mut mod_ids_depth: usize = 0;
    let mut mod_ids_has_children = false;
    let mut mod_ids_text = String::new();
    let mut items: Vec<String> = Vec::new();
    let mut capturing_li = false;
    let mut li_depth: usize = 0;
    let mut li_text = String::new();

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
                } else if depth == 1 {
                    if !meta_seen && raw == "meta" {
                        meta_seen = true;
                    }
                } else if meta_seen && !mod_ids_seen && depth == 2 && raw == "modIds" {
                    mod_ids_seen = true;
                    in_mod_ids = true;
                    mod_ids_depth = next_depth;
                    mod_ids_has_children = false;
                    mod_ids_text.clear();
                } else if in_mod_ids && depth == mod_ids_depth {
                    mod_ids_has_children = true;
                    if raw == "li" {
                        capturing_li = true;
                        li_depth = next_depth;
                        li_text.clear();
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
                } else if depth == 1 {
                    if !meta_seen && raw == "meta" {
                        return Err(missing(path, "savegame/meta/modIds"));
                    }
                } else if meta_seen && !mod_ids_seen && depth == 2 && raw == "modIds" {
                    return Ok(Vec::new());
                } else if in_mod_ids && depth == mod_ids_depth {
                    mod_ids_has_children = true;
                }
            }
            Event::End(_) => {
                if depth == 0 {
                    continue;
                }
                if in_mod_ids && depth == mod_ids_depth {
                    return Ok(finish_mod_ids(mod_ids_has_children, mod_ids_text, items));
                }
                if capturing_li && depth == li_depth {
                    let value = li_text.trim();
                    if !value.is_empty() {
                        items.push(value.to_string());
                    }
                    li_text.clear();
                    capturing_li = false;
                }
                if meta_seen && !mod_ids_seen && depth == 2 {
                    return Err(missing(path, "savegame/meta/modIds"));
                }
                if depth == 1 {
                    return Err(missing(path, "savegame/meta"));
                }
                depth -= 1;
            }
            Event::Text(node) => {
                if capturing_li && depth == li_depth {
                    li_text.push_str(&xml::unescape_str(node.as_ref()));
                } else if in_mod_ids && depth == mod_ids_depth {
                    mod_ids_text.push_str(&xml::unescape_str(node.as_ref()));
                }
            }
            Event::CData(node) => {
                if capturing_li && depth == li_depth {
                    li_text.push_str(node.as_ref());
                } else if in_mod_ids && depth == mod_ids_depth {
                    mod_ids_text.push_str(node.as_ref());
                }
            }
            Event::GeneralRef(reference) => {
                if capturing_li && depth == li_depth {
                    li_text.push_str(&xml::resolve_reference(&reference));
                } else if in_mod_ids && depth == mod_ids_depth {
                    mod_ids_text.push_str(&xml::resolve_reference(&reference));
                }
            }
            Event::Eof => break,
            // 声明、注释、DOCTYPE、PI 都不进模型。
            _ => {}
        }
    }

    if !root_seen {
        return Err(CoreError::xml(path, 1, "文档里没有根元素"));
    }
    if in_mod_ids {
        return Err(CoreError::xml(
            path,
            xml::line_of(text, text.len() as u64),
            "存档在 modIds 结束前提前中断",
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

/// 与 `XmlNode::list_items` 同口径：有子元素时只收 `li` 条目，否则整段文本算一项。
fn finish_mod_ids(has_children: bool, text: String, items: Vec<String>) -> Vec<String> {
    if has_children {
        items
    } else {
        let value = text.trim();
        if value.is_empty() {
            Vec::new()
        } else {
            vec![value.to_string()]
        }
    }
}
