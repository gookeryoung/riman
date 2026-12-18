//! 从 `Player.log` 估算加载耗时并对比相邻启动的新增模组开销（ADR 0042 F9）。
//!
//! 只读日志：流式扫描前 16 MiB，不整份读入内存；没有带时间戳的启动 / 完成界标就跳过，
//! 不按文件时间或最后一行猜测。估算结果只是参考值，不写回日志也不联网。

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const LOAD_SCAN_WINDOW: u64 = 16 * 1024 * 1024;
pub const LOAD_TIME_MAX_MS: i64 = 30 * 60 * 1000;
pub const LOAD_TIME_RETENTION: usize = 200;
pub const MAX_MOD_ESTIMATES: usize = 10;
const MAX_LINE_BYTES: usize = 64 * 1024;
const COMPLETE_MARKERS: [&str; 3] = ["main menu loaded", "loading finished", "startup complete"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    LogUnavailable,
    MissingStart,
    MissingEnd,
    MissingTimestamp,
    TooLong,
    Inverted,
    Truncated,
}

impl SkipReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LogUnavailable => "log_unavailable",
            Self::MissingStart => "missing_start",
            Self::MissingEnd => "missing_end",
            Self::MissingTimestamp => "missing_timestamp",
            Self::TooLong => "too_long",
            Self::Inverted => "inverted",
            Self::Truncated => "truncated",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadTimeSample {
    pub launch_id: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseOutcome {
    Sample(LoadTimeSample),
    Skipped(SkipReason),
}

/// 待写入 `aux.db` 的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadTimeInsert {
    pub launch_id: String,
    pub captured_at: i64,
    pub duration_ms: i64,
    pub mod_count: i64,
    pub mod_ids: Vec<String>,
}

/// `load_time_history` 一行（含自增 id）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadTimeEntry {
    pub id: i64,
    pub captured_at: i64,
    pub duration_ms: i64,
    pub mod_count: i64,
    pub mod_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModCostEstimate {
    pub package_id: String,
    pub sample_count: usize,
    pub median_delta_ms: i64,
}

/// 解析一份 `Player.log`。缺失 / 读取失败都按 `log_unavailable` 降级，不返回路径。
pub fn parse_load_time(path: &Path) -> ParseOutcome {
    let metadata = match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => meta,
        _ => return ParseOutcome::Skipped(SkipReason::LogUnavailable),
    };
    let file_len = metadata.len();
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(_) => return ParseOutcome::Skipped(SkipReason::LogUnavailable),
    };
    let mut hasher = Sha256::new();
    hasher.update(b"riman-load-time-v1");
    match metadata
        .created()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
    {
        Some(elapsed) => {
            hasher.update([1]);
            hasher.update(elapsed.as_nanos().to_le_bytes());
        }
        None => hasher.update([0]),
    }
    let mut reader = BufReader::new(&mut file);
    let mut total = 0_u64;
    let mut line = Vec::new();
    let mut start: Option<Timestamp> = None;
    let mut saw_start_text = false;
    let mut saw_end_text = false;
    let mut window_hit = false;

    loop {
        line.clear();
        let mut saw_any = false;
        loop {
            if total >= LOAD_SCAN_WINDOW {
                window_hit = true;
                break;
            }
            let chunk = match reader.fill_buf() {
                Ok(bytes) => {
                    let remaining = usize::try_from(LOAD_SCAN_WINDOW - total).unwrap_or(usize::MAX);
                    let take = bytes.len().min(remaining);
                    bytes[..take].to_vec()
                }
                Err(_) => return ParseOutcome::Skipped(SkipReason::LogUnavailable),
            };
            if chunk.is_empty() {
                window_hit = total >= LOAD_SCAN_WINDOW;
                break;
            }
            let (slice_len, has_newline) = match chunk.iter().position(|&byte| byte == b'\n') {
                Some(index) => (index + 1, true),
                None => (chunk.len(), false),
            };
            reader.consume(slice_len);
            let slice = &chunk[..slice_len];
            hasher.update(slice);
            total += slice.len() as u64;
            saw_any = true;
            let room = MAX_LINE_BYTES.saturating_sub(line.len());
            let copy_len = slice.len().min(room);
            line.extend_from_slice(&slice[..copy_len]);
            if has_newline {
                break;
            }
            if total >= LOAD_SCAN_WINDOW {
                window_hit = true;
                break;
            }
        }
        if !saw_any && line.is_empty() {
            if window_hit {
                break;
            }
            break;
        }
        let text = String::from_utf8_lossy(&line);
        let trimmed = text.trim_end_matches(['\r', '\n']);
        let timestamp = parse_line_timestamp(&line);
        let start_marker = is_start_marker(trimmed);
        let end_marker = is_end_marker(trimmed);
        if start.is_none() {
            if let Some(ts) = timestamp
                && start_marker
                && !end_marker
            {
                start = Some(ts);
                match ts {
                    Timestamp::Absolute(ms) => {
                        hasher.update(b"abs-start");
                        hasher.update(ms.to_le_bytes());
                    }
                    Timestamp::Relative(_) => hasher.update(b"rel-start"),
                }
                continue;
            }
            if start_marker && timestamp.is_none() {
                saw_start_text = true;
            }
            if end_marker && timestamp.is_none() {
                saw_end_text = true;
            }
        } else if end_marker {
            let Some(ts) = timestamp else {
                saw_end_text = true;
                continue;
            };
            let Some(start_ts) = start else {
                break;
            };
            let diff = match (start_ts, ts) {
                (Timestamp::Absolute(a), Timestamp::Absolute(b)) => {
                    if b <= a {
                        return ParseOutcome::Skipped(SkipReason::Inverted);
                    }
                    b - a
                }
                (Timestamp::Relative(a), Timestamp::Relative(b)) => {
                    let mut delta = b - a;
                    if delta < 0 {
                        delta += 86_400_000;
                        if delta > LOAD_TIME_MAX_MS {
                            // 相对时间无法区分「超长跨午夜」与「同日倒挂」；超过上限时按倒挂跳过。
                            return ParseOutcome::Skipped(SkipReason::Inverted);
                        }
                    }
                    if delta <= 0 {
                        return ParseOutcome::Skipped(SkipReason::Inverted);
                    }
                    delta
                }
                _ => return ParseOutcome::Skipped(SkipReason::MissingTimestamp),
            };
            if diff > LOAD_TIME_MAX_MS {
                return ParseOutcome::Skipped(SkipReason::TooLong);
            }
            let Ok(duration_ms) = u64::try_from(diff) else {
                return ParseOutcome::Skipped(SkipReason::Inverted);
            };
            return ParseOutcome::Sample(LoadTimeSample {
                launch_id: hex_digest(hasher.finalize()),
                duration_ms,
            });
        }
        if window_hit {
            break;
        }
    }

    if start.is_none() {
        if saw_start_text {
            return ParseOutcome::Skipped(SkipReason::MissingTimestamp);
        }
        if window_hit || file_len > LOAD_SCAN_WINDOW {
            return ParseOutcome::Skipped(SkipReason::Truncated);
        }
        return ParseOutcome::Skipped(SkipReason::MissingStart);
    }
    if saw_end_text {
        return ParseOutcome::Skipped(SkipReason::MissingTimestamp);
    }
    if window_hit || file_len > LOAD_SCAN_WINDOW {
        return ParseOutcome::Skipped(SkipReason::Truncated);
    }
    ParseOutcome::Skipped(SkipReason::MissingEnd)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Timestamp {
    Absolute(i64),
    Relative(i64),
}

fn parse_line_timestamp(line: &[u8]) -> Option<Timestamp> {
    let mut index = 0;
    while matches!(line.get(index), Some(b' ' | b'\t')) {
        index += 1;
    }
    let bracketed = if line.get(index) == Some(&b'[') {
        index += 1;
        true
    } else {
        false
    };
    let first = parse_timestamp_at(line, index, bracketed)?;
    let (timestamp, consumed_after) = first;
    let mut next = consumed_after;
    if bracketed {
        if line.get(next) != Some(&b']') {
            return None;
        }
        next += 1;
    }
    match line.get(next) {
        None | Some(b' ' | b'\t' | b'[') => Some(timestamp),
        _ => None,
    }
}

fn parse_timestamp_at(line: &[u8], start: usize, _bracketed: bool) -> Option<(Timestamp, usize)> {
    if let Some(parsed) = parse_absolute_at(line, start) {
        return Some(parsed);
    }
    parse_relative_at(line, start)
}

fn parse_absolute_at(line: &[u8], start: usize) -> Option<(Timestamp, usize)> {
    if line.len() < start + 19 {
        return None;
    }
    let year = parse_digits(line, start, 4)?;
    if line.get(start + 4) != Some(&b'-') {
        return None;
    }
    let month = parse_digits(line, start + 5, 2)?;
    if line.get(start + 7) != Some(&b'-') {
        return None;
    }
    let day = parse_digits(line, start + 8, 2)?;
    let sep = *line.get(start + 10)?;
    if sep != b' ' && sep != b'T' {
        return None;
    }
    let hour = parse_digits(line, start + 11, 2)?;
    if line.get(start + 13) != Some(&b':') {
        return None;
    }
    let minute = parse_digits(line, start + 14, 2)?;
    if line.get(start + 16) != Some(&b':') {
        return None;
    }
    let second = parse_digits(line, start + 17, 2)?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || second > 60
    {
        return None;
    }
    let mut next = start + 19;
    let millis = parse_fraction(line, &mut next);
    let days = days_from_civil(year, month, day);
    let ms = days
        .checked_mul(86_400_000)?
        .checked_add((hour * 3600 + minute * 60 + second) * 1000 + millis)?;
    Some((Timestamp::Absolute(ms), next))
}

fn parse_relative_at(line: &[u8], start: usize) -> Option<(Timestamp, usize)> {
    if line.len() < start + 8 {
        return None;
    }
    let hour = parse_digits(line, start, 2)?;
    if line.get(start + 2) != Some(&b':') {
        return None;
    }
    let minute = parse_digits(line, start + 3, 2)?;
    if line.get(start + 5) != Some(&b':') {
        return None;
    }
    let second = parse_digits(line, start + 6, 2)?;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut next = start + 8;
    let millis = parse_fraction(line, &mut next);
    let ms = hour * 3_600_000 + minute * 60_000 + second * 1000 + millis;
    Some((Timestamp::Relative(ms), next))
}

fn parse_fraction(line: &[u8], next: &mut usize) -> i64 {
    if line.get(*next) != Some(&b'.') {
        return 0;
    }
    let start = *next + 1;
    let mut digits = 0;
    let mut value = 0_i64;
    let mut cursor = start;
    while let Some(byte) = line.get(cursor) {
        if !byte.is_ascii_digit() {
            break;
        }
        if digits < 3 {
            value = value * 10 + i64::from(byte - b'0');
            digits += 1;
        }
        cursor += 1;
    }
    if cursor == start {
        return 0;
    }
    while digits < 3 {
        value *= 10;
        digits += 1;
    }
    *next = cursor;
    value
}

fn parse_digits(line: &[u8], start: usize, len: usize) -> Option<i64> {
    let mut value = 0_i64;
    for offset in 0..len {
        let byte = *line.get(start + offset)?;
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value * 10 + i64::from(byte - b'0');
    }
    Some(value)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn is_start_marker(text: &str) -> bool {
    if text.contains("Initialize engine version:") {
        return true;
    }
    let Some(rimworld) = text.find("RimWorld ") else {
        return false;
    };
    let rest = &text[rimworld + "RimWorld ".len()..];
    let Some(rev_index) = rest.find(" rev") else {
        return false;
    };
    rest[rev_index + " rev".len()..]
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_digit())
}

fn is_end_marker(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    COMPLETE_MARKERS.iter().any(|marker| lower.contains(marker))
}

fn hex_digest(digest: impl AsRef<[u8]>) -> String {
    let mut out = String::with_capacity(64);
    for byte in digest.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn is_official_package_id(package_id: &str) -> bool {
    package_id
        .trim()
        .to_ascii_lowercase()
        .starts_with("ludeon.rimworld")
}

/// 相邻记录只在「恰好新增一个非官方模组且没有移除」时归因；同模组取中位数，取前 10。
pub fn estimate_mod_costs(entries: &[LoadTimeEntry]) -> Vec<ModCostEstimate> {
    // key（小写）→ (首次出现的原始写法, 样本)
    let mut samples: BTreeMap<String, (String, Vec<i64>)> = BTreeMap::new();
    for pair in entries.windows(2) {
        let prev = normalize_mod_ids(&pair[0].mod_ids);
        let current = normalize_mod_ids(&pair[1].mod_ids);
        let added: Vec<(&String, &String)> = current
            .iter()
            .filter(|(key, _)| !prev.contains_key(*key))
            .collect();
        let removed_count = prev
            .keys()
            .filter(|key| !current.contains_key(*key))
            .count();
        if added.len() == 1 && removed_count == 0 {
            let (key, display) = added[0];
            if !is_official_package_id(key) {
                let bucket = samples
                    .entry(key.clone())
                    .or_insert_with(|| (display.clone(), Vec::new()));
                bucket.1.push(pair[1].duration_ms - pair[0].duration_ms);
            }
        }
    }
    let mut out: Vec<ModCostEstimate> = samples
        .into_values()
        .map(|(package_id, values)| ModCostEstimate {
            package_id,
            sample_count: values.len(),
            median_delta_ms: median_ms(values),
        })
        .collect();
    out.sort_by(|left, right| {
        right
            .median_delta_ms
            .cmp(&left.median_delta_ms)
            .then_with(|| left.package_id.cmp(&right.package_id))
    });
    out.truncate(MAX_MOD_ESTIMATES);
    out
}

fn normalize_mod_ids(mod_ids: &[String]) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for id in mod_ids {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            continue;
        }
        map.entry(trimmed.to_ascii_lowercase())
            .or_insert_with(|| trimmed.to_string());
    }
    map
}

fn median_ms(mut values: Vec<i64>) -> i64 {
    values.sort_unstable();
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        let sum = values[mid - 1] + values[mid];
        if sum >= 0 {
            (sum + 1) / 2
        } else {
            (sum - 1) / 2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::path::PathBuf;

    fn temp_log(tag: &str, content: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "riman-load-time-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("time")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("Player.log");
        std::fs::write(&path, content).expect("write");
        path
    }

    fn parse(content: &str) -> ParseOutcome {
        let path = temp_log("case", content);
        let outcome = parse_load_time(&path);
        let _ = std::fs::remove_dir_all(path.parent().expect("parent"));
        outcome
    }

    fn entry(id: i64, duration_ms: i64, mods: &[&str]) -> LoadTimeEntry {
        LoadTimeEntry {
            id,
            captured_at: id,
            duration_ms,
            mod_count: mods.len() as i64,
            mod_ids: mods.iter().map(|item| (*item).to_string()).collect(),
        }
    }

    #[test]
    fn parses_absolute_millis_and_relative_midnight() {
        let outcome = parse(
            "[2026-01-01 23:59:58.500] Initialize engine version: 2022.3\n\
             [2026-01-02 00:00:01.250] Main menu loaded\n",
        );
        match outcome {
            ParseOutcome::Sample(sample) => assert_eq!(sample.duration_ms, 2750),
            other => panic!("expected sample: {other:?}"),
        }
        let relative = parse(
            "[23:59:59] Initialize engine version: 2022.3\n\
             [00:00:02.500] startup complete\n",
        );
        match relative {
            ParseOutcome::Sample(sample) => assert_eq!(sample.duration_ms, 3500),
            other => panic!("expected sample: {other:?}"),
        }
    }

    #[test]
    fn supports_rimworld_version_start_marker_and_three_end_markers() {
        for marker in ["Main menu loaded", "loading FINISHED", "Startup complete"] {
            let content = format!("12:00:00 RimWorld 1.5.4104 rev435\n12:00:01.500 {marker}\n");
            match parse(&content) {
                ParseOutcome::Sample(sample) => assert_eq!(sample.duration_ms, 1500),
                other => panic!("expected sample for {marker}: {other:?}"),
            }
        }
    }

    #[test]
    fn skips_missing_and_invalid_logs_with_stable_reasons() {
        let missing = parse_load_time(Path::new("C:/definitely/missing/Player.log"));
        assert_eq!(missing, ParseOutcome::Skipped(SkipReason::LogUnavailable));
        assert_eq!(
            parse("Initialize engine version: 2022.3\n12:00:01 Main menu loaded\n"),
            ParseOutcome::Skipped(SkipReason::MissingTimestamp)
        );
        assert_eq!(
            parse("12:00:00 something else\n12:00:01 Main menu loaded\n"),
            ParseOutcome::Skipped(SkipReason::MissingStart)
        );
        assert_eq!(
            parse("12:00:00 Initialize engine version: 2022.3\n12:00:01 nothing\n"),
            ParseOutcome::Skipped(SkipReason::MissingEnd)
        );
        assert_eq!(
            parse("12:00:02 Initialize engine version: 2022.3\n12:00:01 Main menu loaded\n"),
            ParseOutcome::Skipped(SkipReason::Inverted)
        );
        assert_eq!(
            parse("12:00:00 Initialize engine version: 2022.3\n12:31:00 Main menu loaded\n"),
            ParseOutcome::Skipped(SkipReason::TooLong)
        );
        assert_eq!(
            parse("12:00:00 Initialize engine version: 2022.3\n12:00:00 Main menu loaded\n"),
            ParseOutcome::Skipped(SkipReason::Inverted)
        );
        assert_eq!(
            parse(
                "2026-01-02 12:00:00 Initialize engine version: 2022.3\n12:00:01 Main menu loaded\n"
            ),
            ParseOutcome::Skipped(SkipReason::MissingTimestamp)
        );
    }

    #[test]
    fn long_line_does_not_panic_and_window_caps_scan() {
        let huge = format!(
            "12:00:00 Initialize engine version: 2022.3\n{}\n12:00:01 Main menu loaded\n",
            "x".repeat(MAX_LINE_BYTES + 10)
        );
        match parse(&huge) {
            ParseOutcome::Sample(sample) => assert_eq!(sample.duration_ms, 1000),
            other => panic!("expected sample after long line: {other:?}"),
        }
        let path = temp_log("window", "12:00:00 Initialize engine version: 2022.3\n");
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("append");
        let filler = vec![b'\n'; (LOAD_SCAN_WINDOW as usize) + 16];
        file.write_all(&filler).expect("write window");
        assert_eq!(
            parse_load_time(&path),
            ParseOutcome::Skipped(SkipReason::Truncated)
        );
        let _ = std::fs::remove_dir_all(path.parent().expect("parent"));
    }

    #[test]
    fn launch_id_is_deterministic_and_ignores_trailing_lines() {
        let prefix = "12:00:00 Initialize engine version: 2022.3\n12:00:02 Main menu loaded\n";
        let path = temp_log("launch", prefix);
        let first = match parse_load_time(&path) {
            ParseOutcome::Sample(sample) => sample,
            other => panic!("expected sample: {other:?}"),
        };
        let second = match parse_load_time(&path) {
            ParseOutcome::Sample(sample) => sample,
            other => panic!("expected sample: {other:?}"),
        };
        assert_eq!(first.launch_id.len(), 64);
        assert_eq!(first.launch_id, second.launch_id);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .and_then(|mut file| file.write_all(b"12:10:00 later gameplay line\n"))
            .expect("append");
        let third = match parse_load_time(&path) {
            ParseOutcome::Sample(sample) => sample,
            other => panic!("expected sample: {other:?}"),
        };
        assert_eq!(first.launch_id, third.launch_id);
        let _ = std::fs::remove_dir_all(path.parent().expect("parent"));
    }

    #[test]
    fn estimates_only_clean_single_additions_and_uses_median() {
        let entries = vec![
            entry(1, 10_000, &["a", "b"]),
            entry(2, 12_000, &["a", "b", "c"]), // c +2000
            entry(3, 15_000, &["a", "b"]),
            entry(4, 18_000, &["a", "b", "c"]),      // c +3000
            entry(5, 20_000, &["a", "b", "c", "d"]), // d +2000
            entry(6, 30_000, &["a", "b", "c", "d", "e", "f"]), // 多增不归因
            entry(7, 30_000, &["a", "b", "c", "d", "f"]), // 移除 e 不归因
            entry(
                8,
                31_000,
                &["a", "b", "c", "d", "f", "ludeon.rimworld.royalty"],
            ), // 官方不归因
        ];
        let estimates = estimate_mod_costs(&entries);
        assert_eq!(
            estimates,
            vec![
                ModCostEstimate {
                    package_id: "c".to_string(),
                    sample_count: 2,
                    median_delta_ms: 2500,
                },
                ModCostEstimate {
                    package_id: "d".to_string(),
                    sample_count: 1,
                    median_delta_ms: 2000,
                },
            ]
        );
    }

    #[test]
    fn median_handles_even_and_negative_values() {
        assert_eq!(median_ms(vec![5, 8]), 7);
        assert_eq!(median_ms(vec![-5, -8]), -7);
        assert_eq!(median_ms(vec![-3, 4]), 1);
        assert_eq!(median_ms(vec![7]), 7);
    }
}
