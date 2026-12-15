//! XML 序列化：`XmlNode` → 文本（ADR 0002 D3）。
//!
//! 口径固定为：显式 XML 声明、UTF-8（不带 BOM）、LF、两空格缩进、空元素写成
//! `<tag/>`。这些都是「只改顺序」的写回不该产生 diff 的部分，所以不让调用方配置。
//!
//! 只序列化 `ModsConfig.xml` 这类 RimWorld 自己写的文件；About.xml 由作者维护，
//! RimSort 不回写。

use super::XmlNode;

const INDENT: &str = "  ";

/// 把整棵树序列化成一份文档（含 XML 声明与结尾换行）。
pub fn document(root: &XmlNode) -> String {
    let mut out = String::with_capacity(256);
    out.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    write_element(root, 0, &mut out);
    out
}

fn write_element(node: &XmlNode, depth: usize, out: &mut String) {
    push_indent(depth, out);
    out.push('<');
    out.push_str(&node.name);
    for (key, value) in &node.attrs {
        out.push(' ');
        out.push_str(key);
        out.push_str("=\"");
        escape_into(value, out, true);
        out.push('"');
    }

    let text = node.text.as_str();
    let has_text = !text.trim().is_empty();
    if node.children.is_empty() {
        if !has_text {
            out.push_str("/>\n");
            return;
        }
        out.push('>');
        // 原文照写（不 trim）：未编辑的 `<li> Foo </li>` 必须逐字保留（ADR 0002 D4）。
        write_text(text, out);
        close_tag(&node.name, out);
        return;
    }

    out.push_str(">\n");
    // 混合内容：`XmlNode` 不记录文本与子元素的相对位置，这里把文本放在子元素之前，
    // 宁可顺序略有偏差也不静默丢内容。ModsConfig.xml 不会走到这一支。
    if has_text {
        push_indent(depth + 1, out);
        write_text(text, out);
        out.push('\n');
    }
    for child in &node.children {
        write_element(child, depth + 1, out);
    }
    push_indent(depth, out);
    close_tag(&node.name, out);
}

/// 写文本节点：转义 + 把 CRLF 归一成 LF（ADR 0002 D3），其余空白原样保留。
fn write_text(raw: &str, out: &mut String) {
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' && chars.peek() == Some(&'\n') {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
}

fn close_tag(name: &str, out: &mut String) {
    out.push_str("</");
    out.push_str(name);
    out.push_str(">\n");
}

fn push_indent(depth: usize, out: &mut String) {
    for _ in 0..depth {
        out.push_str(INDENT);
    }
}

fn escape_into(raw: &str, out: &mut String, in_attribute: bool) {
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if in_attribute => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_declaration_indent_and_trailing_newline() {
        let mut root = XmlNode::new("ModsConfigData");
        let mut version = XmlNode::new("version");
        version.text = "1.5.4104 rev435".to_string();
        root.children.push(version);

        assert_eq!(
            document(&root),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
             <ModsConfigData>\n\
             \x20\x20<version>1.5.4104 rev435</version>\n\
             </ModsConfigData>\n"
        );
    }

    #[test]
    fn empty_elements_are_self_closing_and_attrs_are_escaped() {
        let mut node = XmlNode::new("li");
        node.attrs
            .push(("note".to_string(), "a & b \"c\"".to_string()));
        assert_eq!(
            document(&node).lines().nth(1),
            Some("<li note=\"a &amp; b &quot;c&quot;\"/>")
        );
    }

    #[test]
    fn escapes_text_content() {
        let mut node = XmlNode::new("description");
        node.text = "1 < 2 & 3 > 2".to_string();
        assert_eq!(
            document(&node).lines().nth(1),
            Some("<description>1 &lt; 2 &amp; 3 &gt; 2</description>")
        );
    }

    #[test]
    fn keeps_attributes_in_their_original_order() {
        let mut node = XmlNode::new("a");
        node.attrs.push(("z".to_string(), "1".to_string()));
        node.attrs.push(("a".to_string(), "2".to_string()));
        assert_eq!(document(&node).lines().nth(1), Some("<a z=\"1\" a=\"2\"/>"));
    }

    #[test]
    fn preserves_authored_text_verbatim() {
        let mut node = XmlNode::new("li");
        node.text = "  Foo.Bar  ".to_string();
        assert_eq!(document(&node).lines().nth(1), Some("<li>  Foo.Bar  </li>"));
    }

    #[test]
    fn text_line_endings_are_normalized_to_lf() {
        let mut node = XmlNode::new("description");
        node.text = "a\r\nb".to_string();
        let doc = document(&node);
        assert!(doc.contains("<description>a\nb</description>"), "{doc:?}");
        assert!(!doc.contains('\r'), "文本里的 CRLF 也要归一成 LF");
    }
}
