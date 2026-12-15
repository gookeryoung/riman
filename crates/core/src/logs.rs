//! `Player.log` 的本地分析（ADR 0001 P3）：分类、统计、路径脱敏。
//!
//! 规则与前端 `apps/desktop/src/lib/logs.ts` 对齐，但放在领域层：
//! server 只负责读文件与协议，界面不重复判定。这里只读，不改日志。
//! 不引入正则依赖：判定是若干大小写不敏感的子串检查，够用且没有回溯风险。

use std::path::Path;

use serde::Serialize;

use crate::{CoreError, CoreResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Info,
    Warning,
    Error,
    Exception,
    Keybind,
    ModIssue,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogLine {
    /// Player.log 里的行号，从 1 开始。
    pub number: usize,
    /// 已抹掉绝对路径的文本（H12：日志不进界面时带用户目录）。
    pub text: String,
    pub level: LogLevel,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LogStats {
    pub total: usize,
    pub info: usize,
    pub warning: usize,
    pub error: usize,
    pub exception: usize,
    pub keybind: usize,
    pub mod_issue: usize,
    pub other: usize,
}

impl LogStats {
    pub fn record(&mut self, level: LogLevel) {
        self.total += 1;
        match level {
            LogLevel::Info => self.info += 1,
            LogLevel::Warning => self.warning += 1,
            LogLevel::Error => self.error += 1,
            LogLevel::Exception => self.exception += 1,
            LogLevel::Keybind => self.keybind += 1,
            LogLevel::ModIssue => self.mod_issue += 1,
            LogLevel::Other => self.other += 1,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PlayerLogReport {
    pub available: bool,
    pub name: String,
    pub size: u64,
    pub modified_at: Option<u64>,
    pub lines: Vec<LogLine>,
    pub stats: LogStats,
}

impl PlayerLogReport {
    /// 找不到日志时的载荷：界面据此显示「没有日志」而不是报错。
    pub fn missing(path: &Path) -> Self {
        Self {
            available: false,
            name: path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Player.log")
                .to_string(),
            ..Self::default()
        }
    }
}

/// 行分类。顺序与前端一致：exception > error > warning > keybind > mod_issue > info > other。
pub fn classify_line(text: &str) -> LogLevel {
    let lower = text.to_lowercase();
    let trimmed = lower.trim_start();

    if lower.contains("exception") || lower.contains("traceback") || trimmed.starts_with("at ") {
        return LogLevel::Exception;
    }
    if contains_any(&lower, &["error", "failed", "fatal", "critical", "[e]"]) {
        return LogLevel::Error;
    }
    if contains_any(
        &lower,
        &["warning", "warn", "deprecated", "deprecation", "[w]"],
    ) {
        return LogLevel::Warning;
    }
    if lower.contains("key binding conflict") {
        return LogLevel::Keybind;
    }
    let bracketed = lower.contains('[') && lower.contains(']');
    if (bracketed && contains_any(&lower, &["issue", "conflict"]))
        || (lower.contains("mod") && contains_any(&lower, &["conflict", "issue"]))
    {
        return LogLevel::ModIssue;
    }
    if contains_any(
        &lower,
        &[
            "info",
            "initialized",
            "loaded",
            "starting",
            "started",
            "done",
            "success",
            "complete",
        ],
    ) {
        return LogLevel::Info;
    }
    LogLevel::Other
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

/// 把 `C:\...` 与 `/home|Users|tmp|var|opt/...` 的绝对路径换成 `<path>`。
pub fn scrub_paths(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        if at_boundary(&chars, index)
            && (is_windows_drive(&chars, index) || is_unix_prefix(&chars, index))
        {
            out.push_str("<path>");
            index = skip_path(&chars, index);
            continue;
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

fn at_boundary(chars: &[char], index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let previous = chars[index - 1];
    previous.is_whitespace() || matches!(previous, '"' | '\'' | '(' | '[' | '=' | ':')
}

fn is_windows_drive(chars: &[char], index: usize) -> bool {
    index + 2 < chars.len()
        && chars[index].is_ascii_alphabetic()
        && chars[index + 1] == ':'
        && chars[index + 2] == '\\'
}

fn is_unix_prefix(chars: &[char], index: usize) -> bool {
    const PREFIXES: [&str; 5] = ["/Users/", "/home/", "/tmp/", "/var/", "/opt/"];
    PREFIXES.iter().any(|prefix| {
        prefix
            .chars()
            .enumerate()
            .all(|(offset, expected)| chars.get(index + offset) == Some(&expected))
    })
}

fn skip_path(chars: &[char], start: usize) -> usize {
    let mut index = start;
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() || matches!(ch, '"' | '\'') {
            break;
        }
        index += 1;
    }
    index
}

/// 读日志尾部若干行并分类；文件不存在时返回 `available = false`。
///
/// 行号按整个文件计：先数总行数，再取最后 `tail` 行，界面看到的就是真实行号。
pub fn analyze_player_log(path: &Path, tail: usize) -> CoreResult<PlayerLogReport> {
    if !path.is_file() {
        return Ok(PlayerLogReport::missing(path));
    }

    let bytes = std::fs::read(path).map_err(|error| CoreError::io(path, error))?;
    let size = bytes.len() as u64;
    let modified_at = std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_secs());

    let text = String::from_utf8_lossy(&bytes);
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(tail.max(1));

    let mut stats = LogStats::default();
    let mut lines = Vec::with_capacity(all.len() - start);
    for (offset, raw) in all[start..].iter().enumerate() {
        let text = scrub_paths(raw.trim_end_matches('\r'));
        let level = classify_line(&text);
        stats.record(level);
        lines.push(LogLine {
            number: start + offset + 1,
            text,
            level,
        });
    }

    Ok(PlayerLogReport {
        available: true,
        name: path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Player.log")
            .to_string(),
        size,
        modified_at,
        lines,
        stats,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_in_priority_order() {
        assert_eq!(
            classify_line("NullReferenceException: boom"),
            LogLevel::Exception
        );
        assert_eq!(
            classify_line("   at Verse.Root.Update ()"),
            LogLevel::Exception
        );
        assert_eq!(classify_line("[Error] failed to load def"), LogLevel::Error);
        assert_eq!(
            classify_line("[Warning] deprecated field"),
            LogLevel::Warning
        );
        assert_eq!(
            classify_line("Key binding conflict: Ctrl+F"),
            LogLevel::Keybind
        );
        assert_eq!(
            classify_line("[Mod X] issue with patches"),
            LogLevel::ModIssue
        );
        assert_eq!(classify_line("Initialized mod list"), LogLevel::Info);
        assert_eq!(classify_line("plain text"), LogLevel::Other);
    }

    #[test]
    fn scrubs_windows_and_unix_paths() {
        let text = r#"load C:\Users\zhou\AppData\Roaming\file.xml and /home/zhou/mod.xml failed"#;
        let scrubbed = scrub_paths(text);
        assert!(!scrubbed.contains("zhou"), "{scrubbed}");
        assert_eq!(scrubbed.matches("<path>").count(), 2);
        assert!(scrubbed.ends_with(" failed"));
    }

    #[test]
    fn missing_file_reports_unavailable() {
        let report = analyze_player_log(Path::new("C:/definitely/missing/Player.log"), 100)
            .expect("缺文件不该报错");
        assert!(!report.available);
        assert_eq!(report.name, "Player.log");
        assert!(report.lines.is_empty());
        assert_eq!(report.stats.total, 0);
    }

    #[test]
    fn tail_keeps_real_line_numbers_and_stats() {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-log-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("系统时间应晚于 UNIX_EPOCH")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("建目录");
        let path = dir.join("Player.log");
        std::fs::write(
            &path,
            "line one\n[Error] boom\n[Warning] hmm\ndone loading\n",
        )
        .expect("写日志");

        let report = analyze_player_log(&path, 2).expect("分析日志");
        assert!(report.available);
        assert_eq!(report.lines.len(), 2);
        assert_eq!(report.lines[0].number, 3);
        assert_eq!(report.lines[0].level, LogLevel::Warning);
        assert_eq!(report.lines[1].number, 4);
        assert_eq!(report.lines[1].level, LogLevel::Info);
        assert_eq!(report.stats.total, 2);
        assert_eq!(report.stats.warning, 1);
        assert!(report.modified_at.is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
