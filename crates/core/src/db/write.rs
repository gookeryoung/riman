//! 库文件写入（ADR 0004 D3 / D4、S0004 §7）。
//!
//! 统一口径：JSON 四空格缩进、UTF-8、末尾换行、保持键序；XML 两空格缩进、无 BOM；
//! 所有落盘都走 [`crate::fs::atomic_write`]——先写同目录临时文件，再 rename 覆盖，
//! 失败时旧文件保持完整（H9、ADR 0004 I1）。

use std::io::Write as _;
use std::path::Path;

use flate2::Compression;
use flate2::write::GzEncoder;
use serde::Serialize;
use serde_json::Value;

use super::error::{DbError, DbResult};
use super::model::{ExternalRules, Replacements, SteamDb};

/// 与 Python 版 `json.dump(..., indent=4)` 对齐：四空格 + 末尾换行。
pub fn to_json_bytes<T: Serialize + ?Sized>(value: &T) -> DbResult<Vec<u8>> {
    let mut buffer = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut serializer = serde_json::Serializer::with_formatter(&mut buffer, formatter);
    value
        .serialize(&mut serializer)
        .map_err(|err| DbError::Serialize {
            message: err.to_string(),
        })?;
    buffer.push(b'\n');
    Ok(buffer)
}

pub fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> DbResult<()> {
    let bytes = to_json_bytes(value)?;
    crate::fs::atomic_write(path, &bytes)?;
    Ok(())
}

pub fn save_steam_db(path: &Path, db: &SteamDb) -> DbResult<()> {
    write_json(path, db)
}

pub fn save_external_rules(path: &Path, rules: &ExternalRules) -> DbResult<()> {
    write_json(path, rules)
}

pub fn save_replacements(path: &Path, replacements: &Replacements) -> DbResult<()> {
    write_json(path, replacements)
}

/// 写 gzip 压缩的替换库；`gzip=false` 时写明文，供社区包自行改名（S0004 §4）。
pub fn write_replacements(path: &Path, replacements: &Replacements, gzip: bool) -> DbResult<()> {
    let json = to_json_bytes(replacements)?;
    let bytes = if gzip {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(&json)
            .map_err(|err| DbError::gzip(path, err.to_string()))?;
        encoder
            .finish()
            .map_err(|err| DbError::gzip(path, err.to_string()))?
    } else {
        json
    };
    crate::fs::atomic_write(path, &bytes)?;
    Ok(())
}

/// `ModIdsToFix.xml`：保持单层结构，两空格缩进，UTF-8 无 BOM。
pub fn write_mod_ids_to_fix(path: &Path, ids: &[String]) -> DbResult<()> {
    crate::fs::atomic_write(path, &to_mod_ids_xml(ids))?;
    Ok(())
}

pub fn to_mod_ids_xml(ids: &[String]) -> Vec<u8> {
    let mut out = String::from("<modIds>\n");
    for id in ids {
        out.push_str("  <li>");
        escape_xml(id, &mut out);
        out.push_str("</li>\n");
    }
    out.push_str("</modIds>\n");
    out.into_bytes()
}

/// `ignore.json`：`{"ignored_mods": [...]}`，按键名排序后原子写（S0004 §6）。
pub fn write_ignore(path: &Path, mods: &[String]) -> DbResult<()> {
    let mut sorted: Vec<String> = mods.to_vec();
    sorted.sort();
    sorted.dedup();
    let file = super::model::IgnoreFile {
        ignored_mods: sorted,
        extra: Default::default(),
    };
    write_json(path, &file)
}

pub fn write_json_value(path: &Path, value: &Value) -> DbResult<()> {
    write_json(path, value)
}

fn escape_xml(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_uses_four_spaces_and_trailing_newline() {
        let value = serde_json::json!({"b": 1, "a": {"c": []}});
        let text = String::from_utf8(to_json_bytes(&value).expect("序列化")).expect("utf8");
        assert_eq!(
            text,
            "{\n    \"b\": 1,\n    \"a\": {\n        \"c\": []\n    }\n}\n"
        );
    }

    #[test]
    fn mod_ids_xml_is_two_space_indented_and_escaped() {
        let xml = String::from_utf8(to_mod_ids_xml(&["a.b".to_string(), "x&y".to_string()]))
            .expect("utf8");
        assert_eq!(
            xml,
            "<modIds>\n  <li>a.b</li>\n  <li>x&amp;y</li>\n</modIds>\n"
        );
    }

    #[test]
    fn ignore_list_is_sorted_and_deduped() {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-write-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("时间")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("建目录");
        let path = dir.join("ignore.json");
        write_ignore(
            &path,
            &[
                "b.mod".to_string(),
                "a.mod".to_string(),
                "b.mod".to_string(),
            ],
        )
        .expect("写");
        let text = std::fs::read_to_string(&path).expect("读");
        assert_eq!(
            text,
            "{\n    \"ignored_mods\": [\n        \"a.mod\",\n        \"b.mod\"\n    ]\n}\n"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
