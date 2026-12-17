//! 轻量 XML 树。
//!
//! `quick-xml` 事件流 → [`XmlNode`]：保留元素顺序、属性、文本与重复子元素，
//! 未知字段自然留在树里（ADR 0002 D2 / D5）。About.xml、ModsConfig、ModIdsToFix
//! 共用这一层，不各自写一套解析。
//!
//! About.xml 由作者维护，RimSort 不回写；需要写回的 `ModsConfig.xml` 由
//! [`write`] 显式序列化（ADR 0002 D3）。

pub mod write;

use std::path::Path;

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::error::{CoreError, CoreResult};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XmlNode {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub text: String,
    pub children: Vec<XmlNode>,
}

impl XmlNode {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    pub fn child(&self, name: &str) -> Option<&XmlNode> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn children_named(&self, name: &str) -> Vec<&XmlNode> {
        self.children.iter().filter(|c| c.name == name).collect()
    }

    /// 子元素的文本（去首尾空白）；元素不存在或为空时返回 `None`。
    pub fn child_text(&self, name: &str) -> Option<&str> {
        self.child(name)
            .map(|c| c.text.trim())
            .filter(|t| !t.is_empty())
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// `<loadAfter><li>a</li><li>b</li></loadAfter>` 风格的条目。
    ///
    /// 同时兼容两种写法：包一层 `li`，或直接写文本（`<loadAfter>a</loadAfter>`）。
    pub fn list_items(&self) -> Vec<&str> {
        if self.children.is_empty() {
            let text = self.text.trim();
            return if text.is_empty() {
                Vec::new()
            } else {
                vec![text]
            };
        }
        self.children
            .iter()
            .filter(|c| c.name == "li")
            .map(|c| c.text.trim())
            .filter(|t| !t.is_empty())
            .collect()
    }

    /// 取子元素下的 `li` 列表；子元素不存在时返回空。
    pub fn child_list_items(&self, name: &str) -> Vec<&str> {
        self.child(name)
            .map(XmlNode::list_items)
            .unwrap_or_default()
    }
}

/// 解析一份 XML 文档，返回根元素。
///
/// 容错口径（ADR 0002 D9）：接受 UTF-8 BOM 与 CRLF，UTF-16 带 BOM 时先转码；
/// 剔除 XML 不允许的控制字符；语法错误返回带行号的 [`CoreError::Xml`]，不 panic。
pub fn parse(bytes: &[u8], path: &Path) -> CoreResult<XmlNode> {
    let text = decode(bytes);
    let mut reader = Reader::from_str(&text);
    reader.config_mut().trim_text(false);

    let mut stack: Vec<XmlNode> = Vec::new();
    let mut root: Option<XmlNode> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(start)) => stack.push(node_from_start(&start)),
            Ok(Event::Empty(start)) => {
                let node = node_from_start(&start);
                attach(node, &mut stack, &mut root);
            }
            Ok(Event::End(_)) => {
                if let Some(node) = stack.pop() {
                    attach(node, &mut stack, &mut root);
                }
            }
            Ok(Event::Text(text)) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&unescape_str(text.as_ref()));
                }
            }
            // quick-xml 0.4x 把 `&lt;` 这类引用单独报事件，不并进 Text。
            Ok(Event::GeneralRef(reference)) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&resolve_reference(&reference));
                }
            }
            Ok(Event::CData(cdata)) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(cdata.as_ref());
                }
            }
            Ok(Event::Eof) => break,
            // 声明、注释、DOCTYPE、PI 都不进模型。
            Ok(_) => {}
            Err(err) => {
                let offset = reader.error_position();
                return Err(CoreError::xml(
                    path,
                    line_of(&text, offset),
                    err.to_string(),
                ));
            }
        }
    }

    root.ok_or_else(|| CoreError::xml(path, 1, "文档里没有根元素"))
}

fn node_from_start(start: &quick_xml::events::BytesStart<'_>) -> XmlNode {
    let name = start.name().as_ref().to_string();
    let attrs = start
        .attributes()
        .filter_map(Result::ok)
        .map(|attr| {
            let key = attr.key.as_ref().to_string();
            let raw = attr.value.as_ref().to_string();
            (key, unescape_str(&raw))
        })
        .collect();
    XmlNode {
        name,
        attrs,
        text: String::new(),
        children: Vec::new(),
    }
}

fn attach(node: XmlNode, stack: &mut [XmlNode], root: &mut Option<XmlNode>) {
    match stack.last_mut() {
        Some(parent) => parent.children.push(node),
        None => {
            if root.is_none() {
                *root = Some(node);
            }
        }
    }
}

pub(crate) fn unescape_str(raw: &str) -> String {
    quick_xml::escape::unescape(raw)
        .map(|value| value.into_owned())
        .unwrap_or_else(|_| raw.to_string())
}

/// 解析 `&lt;` / `&#10;` 这类引用。
///
/// 五个内置实体按 XML 规范展开；未知实体原样保留，避免把作者写的 `&foo;` 静默吞掉。
pub(crate) fn resolve_reference(reference: &quick_xml::events::BytesRef<'_>) -> String {
    if let Ok(Some(ch)) = reference.resolve_char_ref() {
        return ch.to_string();
    }
    match reference.as_ref() {
        "lt" => "<".to_string(),
        "gt" => ">".to_string(),
        "amp" => "&".to_string(),
        "quot" => "\"".to_string(),
        "apos" => "'".to_string(),
        other => format!("&{other};"),
    }
}

/// 按 BOM 判定编码；没有 BOM 时按 UTF-8 宽松解码。
pub(crate) fn decode(bytes: &[u8]) -> String {
    let text = if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (pairs, _) = rest.as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        String::from_utf16_lossy(&units)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let (pairs, _) = rest.as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_be_bytes(*pair)).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };

    strip_invalid_chars(&text)
}

/// XML 1.0 不允许的 C0 控制字符会让整份文档解析失败；剥离比失败仁慈。
fn strip_invalid_chars(text: &str) -> String {
    text.chars()
        .filter(|c| {
            let code = *c as u32;
            code == 0x9
                || code == 0xA
                || code == 0xD
                || (0x20..=0xD7FF).contains(&code)
                || code >= 0xE000
        })
        .collect()
}

pub(crate) fn line_of(text: &str, offset: u64) -> u64 {
    let end = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(text.len());
    1 + text[..end].bytes().filter(|b| *b == b'\n').count() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(xml: &str) -> XmlNode {
        parse(xml.as_bytes(), Path::new("About.xml")).expect("解析应成功")
    }

    #[test]
    fn keeps_children_order_and_text() {
        let node = parse_str(
            r#"<ModMetaData><packageId>a.b</packageId><name>名字</name><loadAfter><li>x</li><li>y</li></loadAfter></ModMetaData>"#,
        );
        assert_eq!(node.name, "ModMetaData");
        assert_eq!(node.child_text("packageId"), Some("a.b"));
        assert_eq!(node.child_text("name"), Some("名字"));
        assert_eq!(node.child_list_items("loadAfter"), vec!["x", "y"]);
        let names: Vec<_> = node.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["packageId", "name", "loadAfter"]);
    }

    #[test]
    fn unescapes_entities_and_attributes() {
        let node = parse_str(r#"<a note="x &amp; y">1 &lt; 2</a>"#);
        assert_eq!(node.attr("note"), Some("x & y"));
        assert_eq!(node.text.trim(), "1 < 2");
    }

    #[test]
    fn tolerates_bom_and_crlf() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(b"<a>\r\n  <b>v</b>\r\n</a>\r\n");
        let node = parse(&bytes, Path::new("bom.xml")).expect("带 BOM 应能解析");
        assert_eq!(node.child_text("b"), Some("v"));
    }

    #[test]
    fn decodes_utf16_le_with_bom() {
        let xml = "<a><b>值</b></a>";
        let mut bytes = vec![0xFF, 0xFE];
        for unit in xml.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let node = parse(&bytes, Path::new("utf16.xml")).expect("UTF-16 应能解析");
        assert_eq!(node.child_text("b"), Some("值"));
    }

    #[test]
    fn broken_xml_reports_line() {
        let err = parse(b"<a>\n<b>\n</a>", Path::new("bad.xml")).expect_err("应报错");
        match err {
            CoreError::Xml { line, path, .. } => {
                assert!(line >= 1, "行号应可用：{line}");
                assert_eq!(path, Path::new("bad.xml"));
            }
            other => panic!("错误类型不对：{other:?}"),
        }
    }

    #[test]
    fn empty_document_is_an_error() {
        assert!(parse(b"   ", Path::new("empty.xml")).is_err());
    }
}
