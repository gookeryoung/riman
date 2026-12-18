//! 纯文本分享清单（`# riman-share-list v1`）：渲染、解析与转义（ADR 0039 D3）。
//!
//! 每行一条激活模组记录：`- <name> | <packageId> | <workshop>`；第三列为
//! Workshop 链接（`https://steamcommunity.com/sharedfiles/filedetails/?id=<pfid>`）
//! 或 `-`。不引入压缩包 / 新依赖，离线可读、可复制、可往返。

use std::collections::HashSet;

use thiserror::Error;

/// 分享清单首行标识。
pub const SHARE_LIST_HEADER: &str = "# riman-share-list v1";

/// 分享清单里的单条模组引用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareListEntry {
    pub package_id: String,
    /// 行内名称；空名称或旧格式未提供时为 `None`。
    pub name: Option<String>,
    /// 纯数字 Workshop 编号；无或非法时为 `None`。
    pub published_file_id: Option<String>,
}

/// 分享清单解析失败。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ShareListError {
    #[error("分享清单为空或没有有效的 packageId")]
    Empty,
}

/// 渲染分享清单：保持输入顺序，跳过空 packageId，名称按约定转义。
pub fn render_share_list(entries: &[ShareListEntry]) -> String {
    let mut lines = Vec::new();
    for entry in entries {
        let package_id = entry.package_id.trim();
        if package_id.is_empty() {
            continue;
        }
        let name = entry
            .name
            .as_deref()
            .map(escape_name)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| escape_name(package_id));
        let workshop = entry
            .published_file_id
            .as_deref()
            .and_then(normalize_numeric_id)
            .map(|pfid| format!("https://steamcommunity.com/sharedfiles/filedetails/?id={pfid}"))
            .unwrap_or_else(|| "-".to_string());
        lines.push(format!("- {name} | {package_id} | {workshop}"));
    }
    if lines.is_empty() {
        format!("{SHARE_LIST_HEADER}\n")
    } else {
        format!("{SHARE_LIST_HEADER}\n{}\n", lines.join("\n"))
    }
}

/// 解析分享清单：跳过 BOM / CRLF / 空行 / 注释与无效行，按 packageId 去重保序。
pub fn parse_share_list(content: &str) -> Result<Vec<ShareListEntry>, ShareListError> {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(rest) = line.strip_prefix('-') else {
            continue;
        };
        let columns = split_columns(rest);
        if columns.len() != 3 {
            continue;
        }
        let name = columns[0].trim();
        let package_id = columns[1].trim();
        if package_id.is_empty() || package_id.chars().any(char::is_whitespace) {
            continue;
        }
        let key = package_id.to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        let published_file_id = parse_workshop_reference(&columns[2]);
        entries.push(ShareListEntry {
            package_id: package_id.to_string(),
            name: (!name.is_empty()).then(|| name.to_string()),
            published_file_id,
        });
    }
    if entries.is_empty() {
        return Err(ShareListError::Empty);
    }
    Ok(entries)
}

fn escape_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '|' => out.push_str("\\|"),
            '\n' | '\r' => out.push(' '),
            _ => out.push(ch),
        }
    }
    out
}

/// 按未转义的 `|` 切列；反斜杠转义下一字符（`\\` / `\|`），其余原样保留。
fn split_columns(input: &str) -> Vec<String> {
    let mut columns = Vec::new();
    let mut current = String::new();
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next() {
                Some(next) => current.push(next),
                None => current.push('\\'),
            },
            '|' => {
                columns.push(current);
                current = String::new();
            }
            _ => current.push(ch),
        }
    }
    columns.push(current);
    columns
}

fn normalize_numeric_id(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() || !value.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    Some(value.to_string())
}

/// 解析第三列：`-` / 空 / 非法值 → `None`；纯数字或工坊链接 → 数字 id。
fn parse_workshop_reference(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() || value == "-" {
        return None;
    }
    if let Some(pfid) = normalize_numeric_id(value) {
        return Some(pfid);
    }
    let lower = value.to_ascii_lowercase();
    if !lower.contains("steamcommunity.com") || !lower.contains("/sharedfiles/filedetails") {
        return None;
    }
    let (_, query) = value.split_once('?')?;
    for pair in query.split('&') {
        let Some((key, raw_value)) = pair.split_once('=') else {
            continue;
        };
        if key.eq_ignore_ascii_case("id") {
            return normalize_numeric_id(raw_value);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_header_and_entries_in_order() {
        let content = render_share_list(&[
            ShareListEntry {
                package_id: "brrainz.harmony".to_string(),
                name: Some("Harmony".to_string()),
                published_file_id: Some("2009463077".to_string()),
            },
            ShareListEntry {
                package_id: "local.mod".to_string(),
                name: Some("Local Mod".to_string()),
                published_file_id: None,
            },
        ]);
        assert_eq!(
            content,
            "# riman-share-list v1\n- Harmony | brrainz.harmony | https://steamcommunity.com/sharedfiles/filedetails/?id=2009463077\n- Local Mod | local.mod | -\n"
        );
    }

    #[test]
    fn round_trips_names_with_pipes_backslashes_newlines_and_unicode() {
        let entries = vec![
            ShareListEntry {
                package_id: "a.mod".to_string(),
                name: Some("Pipe | Slash \\ 换行\n二".to_string()),
                published_file_id: Some("123".to_string()),
            },
            ShareListEntry {
                package_id: "b.mod".to_string(),
                name: Some("没有工坊".to_string()),
                published_file_id: None,
            },
        ];
        let rendered = render_share_list(&entries);
        let parsed = parse_share_list(&rendered).expect("解析成功");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].package_id, "a.mod");
        assert_eq!(parsed[0].name.as_deref(), Some("Pipe | Slash \\ 换行 二"));
        assert_eq!(parsed[0].published_file_id.as_deref(), Some("123"));
        assert_eq!(parsed[1].published_file_id, None);
    }

    #[test]
    fn parses_bom_crlf_comments_and_both_workshop_forms() {
        let content = "\u{feff}# riman-share-list v1\r\n\r\n# comment\r\n- First | A.Mod | https://steamcommunity.com/sharedfiles/filedetails/?id=2009463077\r\n- Second | b.mod | 42\r\n- Third | a.mod | -\r\n- Broken line without pipes\r\n- Bad id | bad id | 99\r\n- No header url | c.mod | https://example.com/?id=5\r\n";
        let parsed = parse_share_list(content).expect("解析成功");
        assert_eq!(
            parsed
                .iter()
                .map(|entry| entry.package_id.as_str())
                .collect::<Vec<_>>(),
            vec!["A.Mod", "b.mod", "c.mod"]
        );
        assert_eq!(parsed[0].published_file_id.as_deref(), Some("2009463077"));
        assert_eq!(parsed[1].published_file_id.as_deref(), Some("42"));
        assert_eq!(parsed[2].published_file_id, None);
    }

    #[test]
    fn rejects_empty_or_invalid_lists() {
        assert_eq!(parse_share_list(""), Err(ShareListError::Empty));
        assert_eq!(
            parse_share_list("# riman-share-list v1\n\n- Missing package | | -\n"),
            Err(ShareListError::Empty)
        );
        assert_eq!(
            parse_share_list(&render_share_list(&[])),
            Err(ShareListError::Empty)
        );
    }

    #[test]
    fn renders_empty_list_as_header_only() {
        assert_eq!(render_share_list(&[]), "# riman-share-list v1\n");
    }
}
