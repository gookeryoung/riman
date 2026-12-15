//! 库文件读取（ADR 0004 D1 / D8、S0004）。
//!
//! 读取只做三件事：按魔数判断 gzip、去掉 UTF-8 BOM、把解析失败定位到行 / 列 / 偏移。
//! 不在这里做「缺字段补默认值」——那是 [`crate::db::model`] 的 `#[serde(default)]` 的职责。

use std::fs;
use std::io::Read;
use std::path::Path;

use flate2::read::GzDecoder;
use quick_xml::Reader;
use quick_xml::events::Event;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::error::{DbError, DbResult};
use super::model::{ExternalRules, IgnoreList, Replacements, SteamDb};

const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];
const UTF8_BOM: [u8; 3] = [0xef, 0xbb, 0xbf];

/// 读原始字节。错误带上路径，便于用户定位是哪份库。
pub fn read_bytes(path: &Path) -> DbResult<Vec<u8>> {
    fs::read(path).map_err(|source| DbError::Core(crate::error::CoreError::io(path, source)))
}

/// 是否是 gzip 流（按魔数，不看扩展名：社区包偶尔把 `.gz` 去掉或保留）。
pub fn looks_gzip(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0..2] == GZIP_MAGIC
}

/// 需要时解压，并去掉 UTF-8 BOM。
pub fn decode(path: &Path, bytes: &[u8]) -> DbResult<Vec<u8>> {
    let mut data = if looks_gzip(bytes) {
        let mut decoder = GzDecoder::new(bytes);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|err| DbError::gzip(path, err.to_string()))?;
        out
    } else {
        bytes.to_vec()
    };

    if data.starts_with(&UTF8_BOM) {
        data.drain(..UTF8_BOM.len());
    }
    Ok(data)
}

/// 解析 JSON，失败时给出 1 基的行列号。
pub fn parse_json<T: DeserializeOwned>(path: &Path, bytes: &[u8]) -> DbResult<T> {
    serde_json::from_slice(bytes)
        .map_err(|err| DbError::json(path, err.line(), err.column(), err.to_string()))
}

/// 读任意 JSON（保留键序与未知字段）。
pub fn read_json_value(path: &Path) -> DbResult<Value> {
    let bytes = read_bytes(path)?;
    let bytes = decode(path, &bytes)?;
    parse_json(path, &bytes)
}

pub fn load_steam_db(path: &Path) -> DbResult<SteamDb> {
    let bytes = read_bytes(path)?;
    let bytes = decode(path, &bytes)?;
    parse_json(path, &bytes)
}

pub fn load_external_rules(path: &Path) -> DbResult<ExternalRules> {
    let bytes = read_bytes(path)?;
    let bytes = decode(path, &bytes)?;
    parse_json(path, &bytes)
}

pub fn load_replacements(path: &Path) -> DbResult<Replacements> {
    let bytes = read_bytes(path)?;
    let bytes = decode(path, &bytes)?;
    parse_json(path, &bytes)
}

/// 读 `ModIdsToFix.xml`：取 `<modIds>` 下全部 `<li>` 文本，去空白、转小写。
pub fn load_mod_ids_to_fix(path: &Path) -> DbResult<Vec<String>> {
    let bytes = read_bytes(path)?;
    let bytes = decode(path, &bytes)?;
    parse_mod_ids(path, &bytes)
}

pub fn parse_mod_ids(path: &Path, bytes: &[u8]) -> DbResult<Vec<String>> {
    let mut reader = Reader::from_reader(bytes);
    let mut buf = Vec::new();
    let mut ids = Vec::new();
    let mut in_li = false;
    let mut text = String::new();

    loop {
        let offset = reader.buffer_position();
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(start)) if start.name().as_ref() == "li" => {
                in_li = true;
                text.clear();
            }
            Ok(Event::Text(chunk)) if in_li => {
                text.push_str(&chunk.xml10_content());
            }
            Ok(Event::CData(chunk)) if in_li => {
                text.push_str(&chunk);
            }
            Ok(Event::End(end)) if end.name().as_ref() == "li" => {
                let id = text.trim().to_lowercase();
                if !id.is_empty() {
                    ids.push(id);
                }
                in_li = false;
                text.clear();
            }
            // 自闭合 `<li/>` 不产生文本，直接忽略。
            Ok(Event::Empty(empty)) if empty.name().as_ref() == "li" => {}
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(err) => return Err(DbError::xml(path, offset, err.to_string())),
        }
        buf.clear();
    }

    Ok(ids)
}

/// 读 `ignore.json`：兼容裸数组与 `{ignored_mods: [...]}` 两种写法；
/// 文件不存在视为空列表（S0004 §6）。
pub fn load_ignore(path: &Path) -> DbResult<Vec<String>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(DbError::Core(crate::error::CoreError::io(path, err))),
    };
    let bytes = decode(path, &bytes)?;
    let parsed: IgnoreList = parse_json(path, &bytes)?;
    Ok(parsed.into_mods())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gzip_is_detected_by_magic_only() {
        assert!(looks_gzip(&[0x1f, 0x8b, 0x08]));
        assert!(!looks_gzip(b"{\"a\":1}"));
        assert!(!looks_gzip(&[0x1f]));
    }

    #[test]
    fn parses_mod_ids_and_normalizes_case() {
        let xml = br#"<modIds><li> Author.Mod </li><li>other.mod</li><li/></modIds>"#;
        let ids = parse_mod_ids(Path::new("ModIdsToFix.xml"), xml).expect("解析");
        assert_eq!(ids, vec!["author.mod".to_string(), "other.mod".to_string()]);
    }

    #[test]
    fn broken_xml_reports_offset() {
        let xml = b"<modIds><li>a</modIds>";
        let err = parse_mod_ids(Path::new("ModIdsToFix.xml"), xml).expect_err("应报错");
        assert_eq!(err.kind(), "parse_error");
        assert!(format!("{err}").contains("modIds"));
    }
}
