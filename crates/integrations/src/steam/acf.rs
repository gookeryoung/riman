//! ACF / VDF 解析与写回（ADR 0005 D5）。
//!
//! 只覆盖 `appworkshop_294100.acf` 需要的那部分语法：嵌套键值、引号字符串、
//! `//` 注释、`\\` / `\"` / `\n` / `\t` 转义，以及无引号的裸 token。
//! 不追求通用 VDF 的全部方言——那会引入 crate 与一套我们无法验证的边界行为。
//!
//! 读取侧只关心 `AppWorkshop.WorkshopItemsInstalled.<pfid>.timeupdated`
//! 等少数字段；其余结构原样保留在 [`VdfMap`] 里，写回时按原键序输出。
//! 输出格式对齐 Python 版 `steamfiles.acf.dumps`（`"KEY"\t\t"VALUE"`、tab 缩进）；
//! 唯一差异是值里的 `\\`、`"`、换行与制表符会先转义，避免写出坏文件。

use std::fs;
use std::path::Path;

use crate::{Error, Result};

/// VDF 值：字符串或嵌套表。
#[derive(Debug, Clone, PartialEq)]
pub enum VdfValue {
    /// 引号或裸 token 组成的值。
    String(String),
    /// `{ ... }` 嵌套表。
    Map(VdfMap),
}

impl VdfValue {
    /// 当值是字符串时取出引用。
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            Self::Map(_) => None,
        }
    }

    /// 当值是嵌套表时取出引用。
    pub fn as_map(&self) -> Option<&VdfMap> {
        match self {
            Self::String(_) => None,
            Self::Map(map) => Some(map),
        }
    }

    /// 当值是嵌套表时取出可变引用。
    pub fn as_map_mut(&mut self) -> Option<&mut VdfMap> {
        match self {
            Self::String(_) => None,
            Self::Map(map) => Some(map),
        }
    }
}

/// 键值表；保留文件里的原始键序。
///
/// 覆盖已有键时保持原位置（与 Python dict 一致），新键追加到末尾；
/// 解析时重复键折叠为一条（后值覆盖前值）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VdfMap {
    entries: Vec<(String, VdfValue)>,
}

impl VdfMap {
    /// 底层键值表，按文件中的出现顺序。
    pub fn entries(&self) -> &[(String, VdfValue)] {
        &self.entries
    }

    /// 精确大小写查找。
    pub fn get(&self, key: &str) -> Option<&VdfValue> {
        self.entries
            .iter()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, value)| value)
    }

    /// 精确大小写可变查找。
    pub fn get_mut(&mut self, key: &str) -> Option<&mut VdfValue> {
        self.entries
            .iter_mut()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, value)| value)
    }

    /// 不区分大小写查找；ACF 各版本对 `WorkshopItemsInstalled` 的大小写并不一致。
    pub fn get_ci(&self, key: &str) -> Option<&VdfValue> {
        self.entries
            .iter()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
            .map(|(_, value)| value)
    }

    /// 不区分大小写可变查找。
    pub fn get_ci_mut(&mut self, key: &str) -> Option<&mut VdfValue> {
        self.entries
            .iter_mut()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(key))
            .map(|(_, value)| value)
    }

    /// 写入键值：已有键原位替换，新键追加到末尾；返回被替换的旧值。
    pub fn insert(&mut self, key: String, value: VdfValue) -> Option<VdfValue> {
        match self
            .entries
            .iter_mut()
            .find(|(candidate, _)| *candidate == key)
        {
            Some((_, slot)) => Some(std::mem::replace(slot, value)),
            None => {
                self.entries.push((key, value));
                None
            }
        }
    }

    /// 删除精确匹配的键，返回旧值。
    pub fn remove(&mut self, key: &str) -> Option<VdfValue> {
        let position = self
            .entries
            .iter()
            .position(|(candidate, _)| candidate == key)?;
        Some(self.entries.remove(position).1)
    }

    /// 按谓词就地保留条目（保持原顺序）。
    pub fn retain<F>(&mut self, mut keep: F)
    where
        F: FnMut(&str, &VdfValue) -> bool,
    {
        self.entries.retain(|(key, value)| keep(key, value));
    }

    /// 条目数。
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 是否为空表。
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// 解析后的 ACF 文档。
#[derive(Debug, Clone, PartialEq)]
pub struct AcfWorkshop {
    root: VdfMap,
}

impl AcfWorkshop {
    /// 从文本解析。
    pub fn parse(input: &str) -> Result<Self> {
        let mut parser = Parser::new(input);
        let root = parser.parse_document()?;
        Ok(Self { root })
    }

    /// 从文件读取并按 UTF-8 解析；文件不存在返回 [`Error::Io`]。
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let text = fs::read_to_string(path).map_err(|error| Error::io(path, error))?;
        Self::parse(&text)
    }

    /// 顶层表。
    pub fn root(&self) -> &VdfMap {
        &self.root
    }

    /// `AppWorkshop` 子表。
    pub fn app_workshop(&self) -> Option<&VdfMap> {
        self.root.get_ci("AppWorkshop").and_then(VdfValue::as_map)
    }

    /// 顶层表（可变）。
    pub fn root_mut(&mut self) -> &mut VdfMap {
        &mut self.root
    }

    /// `AppWorkshop` 子表（可变）。
    pub fn app_workshop_mut(&mut self) -> Option<&mut VdfMap> {
        self.root
            .get_ci_mut("AppWorkshop")
            .and_then(VdfValue::as_map_mut)
    }

    /// 序列化为 ACF 文本：tab 缩进、`"KEY"\t\t"VALUE"`、段头另起一行，末尾带换行。
    pub fn to_acf_string(&self) -> String {
        let mut lines = Vec::new();
        render_map(&self.root, 0, &mut lines);
        let mut text = lines.join("\n");
        text.push('\n');
        text
    }

    /// 原子写回文件（同目录临时文件 + rename，H9）；失败时旧文件保持原样。
    pub fn write_to_file(&self, path: impl AsRef<Path>) -> Result<()> {
        write_document(path.as_ref(), self)
    }

    /// ACF 里记录的 appid。
    pub fn app_id(&self) -> Option<u64> {
        self.app_workshop()?
            .get_ci("appid")
            .and_then(VdfValue::as_str)
            .and_then(|value| value.trim().parse().ok())
    }

    /// `WorkshopItemsInstalled` 下的全部条目，按 pfid 数值升序。
    pub fn workshop_items(&self) -> Vec<WorkshopItem> {
        let Some(section) = self
            .app_workshop()
            .and_then(|map| map.get_ci("WorkshopItemsInstalled"))
            .and_then(VdfValue::as_map)
        else {
            return Vec::new();
        };

        let mut items: Vec<WorkshopItem> = section
            .entries()
            .iter()
            .filter_map(|(pfid, value)| {
                let map = value.as_map()?;
                Some(WorkshopItem {
                    published_file_id: pfid.clone(),
                    time_updated: parse_timestamp(map.get_ci("timeupdated")),
                    manifest_id: map
                        .get_ci("manifestid")
                        .and_then(VdfValue::as_str)
                        .map(str::to_string),
                    size: map
                        .get_ci("size")
                        .and_then(VdfValue::as_str)
                        .and_then(|value| value.trim().parse().ok()),
                })
            })
            .collect();
        items.sort_by_key(|item| item.published_file_id.parse::<u64>().unwrap_or(u64::MAX));
        items
    }
}

/// 一个 Workshop 条目的 ACF 记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkshopItem {
    /// Workshop id。
    pub published_file_id: String,
    /// 上次更新时间；缺失或非法为 `None`（Python `parse_timeupdated` 同义）。
    pub time_updated: Option<i64>,
    /// 清单 id。
    pub manifest_id: Option<String>,
    /// 内容大小（字节）。
    pub size: Option<u64>,
}

fn parse_timestamp(value: Option<&VdfValue>) -> Option<i64> {
    value
        .and_then(VdfValue::as_str)
        .map(str::trim)
        .and_then(|raw| raw.parse::<i64>().ok())
        .filter(|timestamp| *timestamp >= 0)
}

fn render_map(map: &VdfMap, level: usize, lines: &mut Vec<String>) {
    let indent = "\t".repeat(level);
    for (key, value) in map.entries() {
        match value {
            VdfValue::String(text) => lines.push(format!(
                "{indent}\"{}\"\t\t\"{}\"",
                escape_component(key),
                escape_component(text)
            )),
            VdfValue::Map(child) => {
                lines.push(format!("{indent}\"{}\"", escape_component(key)));
                lines.push(format!("{indent}{{"));
                render_map(child, level + 1, lines);
                lines.push(format!("{indent}}}"));
            }
        }
    }
}

fn escape_component(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len());
    for character in raw.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// 原子写回 ACF 文档；把 core 的 IO 错误还原成集成层的 [`Error::Io`]。
pub(crate) fn write_document(path: &Path, document: &AcfWorkshop) -> Result<()> {
    let text = document.to_acf_string();
    rimsort_core::fs::atomic_write(path, text.as_bytes()).map_err(|error| {
        let source = match error {
            rimsort_core::CoreError::Io { source, .. } => source,
            other => std::io::Error::other(other.to_string()),
        };
        Error::io(path, source)
    })
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    column: usize,
}

impl Parser {
    fn new(input: &str) -> Self {
        let input = input.strip_prefix('\u{feff}').unwrap_or(input);
        Self {
            chars: input.chars().collect(),
            pos: 0,
            line: 1,
            column: 1,
        }
    }

    fn parse_document(&mut self) -> Result<VdfMap> {
        let mut map = VdfMap::default();
        loop {
            self.skip_trivia();
            if self.peek().is_none() {
                break;
            }
            if self.peek() == Some('}') {
                return Err(self.error("多余的 '}'"));
            }
            let key = self.parse_key()?;
            self.skip_trivia();
            let value = self.parse_value()?;
            map.insert(key, value);
        }
        if map.is_empty() {
            return Err(self.error("文件为空"));
        }
        Ok(map)
    }

    fn parse_map_body(&mut self) -> Result<VdfMap> {
        let mut map = VdfMap::default();
        loop {
            self.skip_trivia();
            match self.peek() {
                Some('}') => {
                    self.bump();
                    return Ok(map);
                }
                None => return Err(self.error("缺少 '}'")),
                _ => {}
            }
            let key = self.parse_key()?;
            self.skip_trivia();
            let value = self.parse_value()?;
            map.insert(key, value);
        }
    }

    fn parse_key(&mut self) -> Result<String> {
        match self.peek() {
            Some('"') => self.parse_quoted(),
            Some('}') | Some('{') => Err(self.error("此处应为键名")),
            Some(_) => self.parse_bare(),
            None => Err(self.error("意外的文件结束")),
        }
    }

    fn parse_value(&mut self) -> Result<VdfValue> {
        match self.peek() {
            Some('"') => Ok(VdfValue::String(self.parse_quoted()?)),
            Some('{') => {
                self.bump();
                Ok(VdfValue::Map(self.parse_map_body()?))
            }
            Some('}') | None => Err(self.error("此处应为值")),
            Some(_) => Ok(VdfValue::String(self.parse_bare()?)),
        }
    }

    fn parse_quoted(&mut self) -> Result<String> {
        self.bump(); // 开头的引号
        let mut value = String::new();
        loop {
            match self.bump() {
                Some('"') => return Ok(value),
                Some('\\') => {
                    let escaped = self.bump().ok_or_else(|| self.error("转义符后意外结束"))?;
                    value.push(match escaped {
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        '\\' => '\\',
                        '"' => '"',
                        other => other,
                    });
                }
                Some(character) => value.push(character),
                None => return Err(self.error("字符串缺少结束引号")),
            }
        }
    }

    fn parse_bare(&mut self) -> Result<String> {
        let mut value = String::new();
        while let Some(character) = self.peek() {
            if character.is_whitespace() || character == '{' || character == '}' || character == '"'
            {
                break;
            }
            value.push(character);
            self.bump();
        }
        if value.is_empty() {
            Err(self.error("空 token"))
        } else {
            Ok(value)
        }
    }

    fn skip_trivia(&mut self) {
        loop {
            match self.peek() {
                Some(character) if character.is_whitespace() => {
                    self.bump();
                }
                Some('/') if self.peek_next() == Some('/') => {
                    while let Some(character) = self.peek() {
                        self.bump();
                        if character == '\n' {
                            break;
                        }
                    }
                }
                _ => return,
            }
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_next(&self) -> Option<char> {
        self.chars.get(self.pos + 1).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let character = self.chars.get(self.pos).copied()?;
        self.pos += 1;
        if character == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(character)
    }

    fn error(&self, message: &str) -> Error {
        Error::Acf {
            line: self.line,
            column: self.column,
            message: message.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACF: &str = r#"
"AppWorkshop"
{
	"appid"		"294100"
	"WorkshopItemsInstalled"
	{
		"2002"
		{
			"manifestid"		"888"
			"size"		"4096"
			"timeupdated"		"1700000002"
		}
		"1001"
		{
			"manifestid"		"999"
			"timeupdated"		"1700000001"
		}
	}
}
"#;

    #[test]
    fn parses_workshop_items_in_numeric_order() {
        let acf = AcfWorkshop::parse(ACF).expect("应能解析");
        assert_eq!(acf.app_id(), Some(294_100));
        let items = acf.workshop_items();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].published_file_id, "1001");
        assert_eq!(items[0].time_updated, Some(1_700_000_001));
        assert_eq!(items[0].manifest_id.as_deref(), Some("999"));
        assert_eq!(items[1].published_file_id, "2002");
        assert_eq!(items[1].size, Some(4096));
    }

    #[test]
    fn section_lookup_is_case_insensitive() {
        let text = r#"
"AppWorkshop" {
  "APPID" "294100"
  "workshopitemsinstalled" { "42" { "TIMEUPDATED" "123" } }
}
"#;
        let acf = AcfWorkshop::parse(text).expect("应能解析");
        assert_eq!(acf.app_id(), Some(294_100));
        assert_eq!(acf.workshop_items()[0].time_updated, Some(123));
    }

    #[test]
    fn invalid_timestamp_is_none() {
        let text =
            r#""AppWorkshop" { "WorkshopItemsInstalled" { "42" { "timeupdated" "soon" } } }"#;
        let acf = AcfWorkshop::parse(text).expect("应能解析");
        assert_eq!(acf.workshop_items()[0].time_updated, None);
    }

    #[test]
    fn handles_escapes_comments_and_bom() {
        let text = "\u{feff}// 头部注释\n\"path\" \"C:\\\\Games\\\\RimWorld\"\n\"quote\" \"say \\\"hi\\\"\"\n";
        let acf = AcfWorkshop::parse(text).expect("应能解析");
        assert_eq!(
            acf.root().get("path").and_then(VdfValue::as_str),
            Some("C:\\Games\\RimWorld")
        );
        assert_eq!(
            acf.root().get("quote").and_then(VdfValue::as_str),
            Some("say \"hi\"")
        );
    }

    #[test]
    fn empty_or_unterminated_input_is_an_error() {
        let empty = AcfWorkshop::parse("  // only a comment\n").expect_err("空文件应报错");
        assert!(matches!(empty, Error::Acf { .. }));

        let unterminated = AcfWorkshop::parse("\"key\" \"value\n").expect_err("缺引号应报错");
        match unterminated {
            Error::Acf { line, message, .. } => {
                assert!(line >= 1, "错误应带有效行号");
                assert!(message.contains("结束引号"));
            }
            other => panic!("应为 ACF 错误，实际 {other:?}"),
        }
    }

    #[test]
    fn missing_file_is_io_error() {
        let error = AcfWorkshop::from_file("definitely-not-here.acf").expect_err("应报错");
        assert!(matches!(error, Error::Io { .. }));
    }

    #[test]
    fn renders_steamfiles_compatible_text_and_preserves_order() {
        let acf = AcfWorkshop::parse(ACF).expect("应能解析");
        let expected = "\"AppWorkshop\"\n{\n\t\"appid\"\t\t\"294100\"\n\t\"WorkshopItemsInstalled\"\n\t{\n\t\t\"2002\"\n\t\t{\n\t\t\t\"manifestid\"\t\t\"888\"\n\t\t\t\"size\"\t\t\"4096\"\n\t\t\t\"timeupdated\"\t\t\"1700000002\"\n\t\t}\n\t\t\"1001\"\n\t\t{\n\t\t\t\"manifestid\"\t\t\"999\"\n\t\t\t\"timeupdated\"\t\t\"1700000001\"\n\t\t}\n\t}\n}\n";
        assert_eq!(acf.to_acf_string(), expected);

        // 原始键序保留（2002 在 1001 之前），不是字典序；再解析与原文档相等。
        let reparsed = AcfWorkshop::parse(&acf.to_acf_string()).expect("应能重新解析");
        assert_eq!(reparsed, acf);
    }

    #[test]
    fn writer_escapes_special_characters_and_roundtrips() {
        let text = "\"path\" \"C:\\\\Games\\\\RimWorld\"\n\"quote\" \"say \\\"hi\\\"\"\n\"multi\" \"line1\\nline2\\t!\"\n";
        let acf = AcfWorkshop::parse(text).expect("应能解析");
        let rendered = acf.to_acf_string();
        assert!(rendered.contains("\"path\"\t\t\"C:\\\\Games\\\\RimWorld\""));
        assert!(rendered.contains("\"quote\"\t\t\"say \\\"hi\\\"\""));
        assert!(rendered.contains("\"multi\"\t\t\"line1\\nline2\\t!\""));
        assert_eq!(AcfWorkshop::parse(&rendered).expect("转义后应可解析"), acf);
    }

    #[test]
    fn mutations_keep_order_and_replace_in_place() {
        let mut acf = AcfWorkshop::parse(ACF).expect("应能解析");
        let root = acf.root_mut();
        root.insert("alpha".to_string(), VdfValue::String("1".to_string()));
        root.insert("AppWorkshop".to_string(), VdfValue::Map(VdfMap::default()));
        let keys: Vec<&str> = root.entries().iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, vec!["AppWorkshop", "alpha"]);
        assert_eq!(root.remove("missing"), None);
        assert_eq!(
            root.remove("alpha"),
            Some(VdfValue::String("1".to_string()))
        );
    }

    #[test]
    fn write_to_file_roundtrips_atomically() {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-acf-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("系统时间应晚于 UNIX_EPOCH")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        let path = dir.join("appworkshop_294100.acf");
        let acf = AcfWorkshop::parse(ACF).expect("应能解析");

        acf.write_to_file(&path).expect("写回应成功");
        let written = AcfWorkshop::from_file(&path).expect("应能读回");
        assert_eq!(written, acf);
        assert_eq!(
            std::fs::read_to_string(&path).expect("读文本"),
            acf.to_acf_string()
        );

        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .expect("列目录")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "残留临时文件：{leftovers:?}");

        std::fs::remove_dir_all(&dir).ok();
    }
}
