//! `Player.log` 的本地分析（ADR 0001 P3）：分类、统计、路径脱敏。
//!
//! 规则与前端 `apps/desktop/src/lib/logs.ts` 对齐，但放在领域层：
//! server 只负责读文件与协议，界面不重复判定。这里只读，不改日志。
//! 不引入正则依赖：判定是若干大小写不敏感的子串检查，够用且没有回溯风险。

use std::io::{Read, Seek, SeekFrom};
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

/// 流式读取日志尾部窗口的结果（ADR 0038 D2）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WindowScanInfo {
    pub size: u64,
    pub modified_at: Option<u64>,
    pub truncated: bool,
    pub scanned_bytes: u64,
}

/// 从文件末尾最多 `window_bytes` 字节按 `chunk_size` 分块扫描完整行，回调绝对行号与原文（不含 `\n`）。
///
/// 窗口前字节只用于累计换行数；窗口起始若落在半行中间则丢弃该半行，保证证据行完整且行号
/// 从文件头开始计（I3 / I4）。额外内存为单个行缓冲（不超过窗口）加常量块缓冲。
pub(crate) fn scan_window_lines(
    path: &Path,
    window_bytes: u64,
    chunk_size: usize,
    on_line: &mut dyn FnMut(usize, &str),
) -> CoreResult<WindowScanInfo> {
    let metadata = std::fs::metadata(path).map_err(|error| CoreError::io(path, error))?;
    let size = metadata.len();
    let modified_at = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_secs());
    let truncated = size > window_bytes;
    let start_offset = size.saturating_sub(window_bytes);
    let scanned_bytes = size - start_offset;
    let chunk_size = chunk_size.max(1);
    let mut file = std::fs::File::open(path).map_err(|error| CoreError::io(path, error))?;
    let mut buffer = vec![0_u8; chunk_size];

    let mut lines_before: u64 = 0;
    let mut skip_partial = false;
    if start_offset > 0 {
        file.seek(SeekFrom::Start(0))
            .map_err(|error| CoreError::io(path, error))?;
        let mut remaining = start_offset;
        let mut last_byte = 0_u8;
        while remaining > 0 {
            let want = usize::try_from(remaining.min(chunk_size as u64)).unwrap_or(chunk_size);
            let read = file
                .read(&mut buffer[..want])
                .map_err(|error| CoreError::io(path, error))?;
            if read == 0 {
                break;
            }
            for byte in &buffer[..read] {
                if *byte == b'\n' {
                    lines_before = lines_before.saturating_add(1);
                }
                last_byte = *byte;
            }
            remaining -= read as u64;
        }
        skip_partial = last_byte != b'\n';
    }

    file.seek(SeekFrom::Start(start_offset))
        .map_err(|error| CoreError::io(path, error))?;
    let mut remaining = scanned_bytes;
    let mut in_partial = skip_partial;
    let mut line_no = usize::try_from(lines_before)
        .unwrap_or(usize::MAX)
        .saturating_add(1);
    let mut current_line: Vec<u8> = Vec::new();
    while remaining > 0 {
        let want = usize::try_from(remaining.min(chunk_size as u64)).unwrap_or(chunk_size);
        let read = file
            .read(&mut buffer[..want])
            .map_err(|error| CoreError::io(path, error))?;
        if read == 0 {
            break;
        }
        for byte in &buffer[..read] {
            if in_partial {
                if *byte == b'\n' {
                    in_partial = false;
                    line_no = line_no.saturating_add(1);
                }
                continue;
            }
            if *byte == b'\n' {
                let text = String::from_utf8_lossy(&current_line);
                on_line(line_no, text.as_ref());
                current_line.clear();
                line_no = line_no.saturating_add(1);
            } else {
                current_line.push(*byte);
            }
        }
        remaining -= read as u64;
    }
    if !in_partial && !current_line.is_empty() {
        let text = String::from_utf8_lossy(&current_line);
        on_line(line_no, text.as_ref());
    }

    Ok(WindowScanInfo {
        size,
        modified_at,
        truncated,
        scanned_bytes,
    })
}

/// 尾部查询的分块大小（64 KiB）：内存只保留块缓冲、当前行与结果尾部，不整文件读入。
const TAIL_CHUNK: usize = 256 * 1024;

/// 读日志尾部若干行并分类；文件不存在时返回 `available = false`。
///
/// 行号按整个文件计：先从文件末尾分块反查最后 `tail` 行的起点，再流式计数前缀换行得到
/// 起始绝对行号，最后只读取并解析尾部分块；内存与文件大小无关（P1 性能项，输出口径不变）。
pub fn analyze_player_log(path: &Path, tail: usize) -> CoreResult<PlayerLogReport> {
    analyze_player_log_with_chunk(path, tail, TAIL_CHUNK)
}

fn analyze_player_log_with_chunk(
    path: &Path,
    tail: usize,
    chunk_size: usize,
) -> CoreResult<PlayerLogReport> {
    let metadata = match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => meta,
        Ok(_) => return Ok(PlayerLogReport::missing(path)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(PlayerLogReport::missing(path));
        }
        Err(error) => return Err(CoreError::io(path, error)),
    };
    let size = metadata.len();
    let modified_at = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_secs());
    let chunk_size = chunk_size.max(1);
    let keep = tail.max(1);
    let mut file = std::fs::File::open(path).map_err(|error| CoreError::io(path, error))?;
    let mut buffer = vec![0_u8; chunk_size];

    let start = find_tail_start(&mut file, size, keep, &mut buffer, chunk_size)
        .map_err(|error| CoreError::io(path, error))?;
    let lines_before = if start == 0 {
        0
    } else {
        count_newlines(&mut file, start, &mut buffer, chunk_size)
            .map_err(|error| CoreError::io(path, error))?
    };

    file.seek(SeekFrom::Start(start))
        .map_err(|error| CoreError::io(path, error))?;
    let mut remaining = size - start;
    let mut line_no = usize::try_from(lines_before)
        .unwrap_or(usize::MAX)
        .saturating_add(1);
    let mut current_line: Vec<u8> = Vec::new();
    let mut lines: Vec<LogLine> = Vec::new();
    let mut stats = LogStats::default();
    let mut push_line = |raw: &mut Vec<u8>, line_no: usize| {
        let text = String::from_utf8_lossy(raw);
        let text = scrub_paths(text.trim_end_matches('\r'));
        let level = classify_line(&text);
        stats.record(level);
        lines.push(LogLine {
            number: line_no,
            text,
            level,
        });
        raw.clear();
    };

    while remaining > 0 {
        let want = usize::try_from(remaining.min(chunk_size as u64)).unwrap_or(chunk_size);
        let read = file
            .read(&mut buffer[..want])
            .map_err(|error| CoreError::io(path, error))?;
        if read == 0 {
            break;
        }
        for byte in &buffer[..read] {
            if *byte == b'\n' {
                push_line(&mut current_line, line_no);
                line_no = line_no.saturating_add(1);
            } else {
                current_line.push(*byte);
            }
        }
        remaining -= read as u64;
    }
    if !current_line.is_empty() {
        push_line(&mut current_line, line_no);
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

/// 从文件末尾分块反查最后 `keep` 行的起始字节偏移（`str::lines()` 口径，末尾单个换行不另起空行）。
fn find_tail_start(
    file: &mut std::fs::File,
    size: u64,
    keep: usize,
    buffer: &mut [u8],
    chunk_size: usize,
) -> std::io::Result<u64> {
    if size == 0 {
        return Ok(0);
    }
    let mut last = [0_u8; 1];
    file.seek(SeekFrom::Start(size - 1))?;
    file.read_exact(&mut last)?;
    let effective_end = if last[0] == b'\n' { size - 1 } else { size };
    let wanted = keep as u64;
    let mut newlines = 0_u64;
    let mut end = effective_end;
    while end > 0 {
        let len = usize::try_from(end.min(chunk_size as u64)).unwrap_or(chunk_size);
        let start = end - len as u64;
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut buffer[..len])?;
        for index in (0..len).rev() {
            if buffer[index] == b'\n' {
                newlines += 1;
                if newlines == wanted {
                    return Ok(start + index as u64 + 1);
                }
            }
        }
        end = start;
    }
    Ok(0)
}

/// 分块统计 `[0, end)` 内的换行数，用于得到绝对行号。
fn count_newlines(
    file: &mut std::fs::File,
    end: u64,
    buffer: &mut [u8],
    chunk_size: usize,
) -> std::io::Result<u64> {
    file.seek(SeekFrom::Start(0))?;
    let mut remaining = end;
    let mut count = 0_u64;
    while remaining > 0 {
        let want = usize::try_from(remaining.min(chunk_size as u64)).unwrap_or(chunk_size);
        let read = file.read(&mut buffer[..want])?;
        if read == 0 {
            break;
        }
        count += buffer[..read].iter().filter(|byte| **byte == b'\n').count() as u64;
        remaining -= read as u64;
    }
    Ok(count)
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
            "riman-log-{}-{}",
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

    #[test]
    fn chunked_tail_matches_naive_lines_for_all_tail_sizes() {
        let dir = std::env::temp_dir().join(format!(
            "riman-log-chunk-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("系统时间应晚于 UNIX_EPOCH")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("建目录");
        let path = dir.join("Player.log");
        let content = "第一行\r\n\n[Error] 路径 C:\\Users\\zhou\\mod.xml\nline4\r\nline5\n\nlast [Warning] tail";
        std::fs::write(&path, content).expect("写日志");
        let all: Vec<&str> = content.lines().collect();
        for tail in 1..=all.len() + 2 {
            let report = analyze_player_log_with_chunk(&path, tail, 3).expect("分块尾部查询");
            let start = all.len().saturating_sub(tail.max(1));
            let expected = &all[start..];
            assert_eq!(report.lines.len(), expected.len(), "tail={tail}");
            for (offset, raw) in expected.iter().enumerate() {
                let text = scrub_paths(raw.trim_end_matches('\r'));
                assert_eq!(report.lines[offset].number, start + offset + 1);
                assert_eq!(report.lines[offset].level, classify_line(&text));
                assert_eq!(report.lines[offset].text, text);
            }
        }
        std::fs::write(&path, "").expect("空日志");
        let empty = analyze_player_log_with_chunk(&path, 5, 2).expect("空日志分析");
        assert!(empty.available && empty.lines.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_scan_keeps_absolute_line_numbers_and_drops_partial_first_line() {
        let dir = std::env::temp_dir().join(format!(
            "riman-window-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("系统时间应晚于 UNIX_EPOCH")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("建目录");
        let path = dir.join("Player.log");
        let content = "line1\nline2\nline3\nline4\n";
        std::fs::write(&path, content).expect("写日志");

        let mut lines = Vec::new();
        let info = scan_window_lines(&path, 15, 3, &mut |number, text| {
            lines.push((number, text.to_string()));
        })
        .expect("窗口扫描");
        assert!(info.truncated);
        assert_eq!(info.scanned_bytes, 15);
        assert_eq!(
            lines,
            vec![(3, "line3".to_string()), (4, "line4".to_string())],
            "窗口起点在 line2 中间时丢弃半行，行号保持绝对"
        );

        let mut all = Vec::new();
        let info_all = scan_window_lines(&path, 1024, 2, &mut |number, text| {
            all.push((number, text.to_string()));
        })
        .expect("整文件扫描");
        assert!(!info_all.truncated);
        assert_eq!(info_all.scanned_bytes, content.len() as u64);
        assert_eq!(all.len(), 4);
        assert_eq!(all[0], (1, "line1".to_string()));
        assert_eq!(all[3], (4, "line4".to_string()));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
