//! Player.log 崩溃归因与最近变更（ADR 0038）。
//!
//! 只读领域模块：以 8 MiB 流式窗口扫描日志错误段，按 packageId、模组 DLL 主干与名称 / 目录名
//! 给当前实例有效模组打分，并给出脱敏后的证据行；同时与最新一份 `ModsConfig.xml` 备份比较
//! 当前内存激活列表的增减。不写文件、不改激活列表、不发起网络请求（I1）。

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Serialize;

use crate::CoreResult;
use crate::backups::list_mods_config_backups;
use crate::logs::{LogLevel, classify_line, scan_window_lines, scrub_paths};
use crate::mods::{ListedMod, ModsConfig};
use crate::parse_save_meta;

/// 从日志末尾最多扫描的字节数（ADR 0038 D2）。
pub const SCAN_WINDOW: u64 = 8 * 1024 * 1024;
const CHUNK_SIZE: usize = 64 * 1024;
const MAX_SEGMENT_LINES: usize = 20;
const MAX_EVIDENCE_PER_CANDIDATE: usize = 3;
const MAX_CANDIDATES: usize = 10;
const MAX_RECENT_CHANGES: usize = 50;
const MAX_EVIDENCE_CHARS: usize = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CrashStatus {
    Ok,
    NoErrors,
    Unattributed,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CrashEvidence {
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CrashCandidate {
    pub id: String,
    pub package_id: String,
    pub name: String,
    pub score: u32,
    pub confidence: Confidence,
    pub evidence: Vec<CrashEvidence>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RecentChanges {
    pub backup_available: bool,
    pub backup_id: Option<String>,
    pub backup_created_at: Option<i64>,
    pub added_count: usize,
    pub removed_count: usize,
    pub added: Vec<RecentAdded>,
    pub removed: Vec<RecentRemoved>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecentAdded {
    pub id: String,
    pub package_id: String,
    pub name: String,
    pub installed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecentRemoved {
    pub package_id: String,
    pub name: String,
}

/// 最新存档与当前激活列表的对照（ADR 0038 P1）。
///
/// 只读：只解析存档文件首部的 `<meta>` 前缀（最多 8 MiB），不读取 `<game>` 正文，不回显路径。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LatestSave {
    /// 是否找到并成功解析到最新 `.rws` 存档。
    pub available: bool,
    /// 存档文件名（纯文件名，不含路径）。
    pub save_id: Option<String>,
    /// 存档修改时间（Unix 秒）。
    pub modified_at: Option<i64>,
    /// 存档中的 modIds 数量（去重后）。
    pub mod_count: usize,
    /// 当前激活有而存档没有（存档后新增启用）的数量与名单。
    pub added_count: usize,
    pub removed_count: usize,
    /// 两边共有模组的相对顺序是否不同。
    pub order_changed: bool,
    pub added: Vec<RecentAdded>,
    pub removed: Vec<RecentRemoved>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CrashReport {
    pub available: bool,
    pub status: CrashStatus,
    pub size: u64,
    pub modified_at: Option<u64>,
    pub truncated: bool,
    pub scanned_bytes: u64,
    pub error_lines: usize,
    pub candidates: Vec<CrashCandidate>,
    pub recent_changes: RecentChanges,
    pub latest_save: LatestSave,
}

impl CrashReport {
    fn unavailable(recent_changes: RecentChanges) -> Self {
        Self {
            available: false,
            status: CrashStatus::Unavailable,
            size: 0,
            modified_at: None,
            truncated: false,
            scanned_bytes: 0,
            error_lines: 0,
            candidates: Vec::new(),
            recent_changes,
            latest_save: LatestSave::default(),
        }
    }
}

/// 生成崩溃排查报告（I1 只读）。日志缺失时返回 `unavailable` 而不是错误。
pub fn build_crash_report(
    log_path: Option<&Path>,
    mods: &[ListedMod],
    active_order: &[PathBuf],
    backups_dir: &Path,
    saves_dir: Option<&Path>,
) -> CoreResult<CrashReport> {
    let recent_changes = compute_recent_changes(mods, active_order, backups_dir);
    let latest_save = compute_latest_save(mods, active_order, saves_dir);
    match scan_log_report(log_path, mods, SCAN_WINDOW, CHUNK_SIZE) {
        Ok(mut report) => {
            report.recent_changes = recent_changes;
            report.latest_save = latest_save;
            Ok(report)
        }
        Err(error) => Err(error),
    }
}

fn scan_log_report(
    log_path: Option<&Path>,
    mods: &[ListedMod],
    window_bytes: u64,
    chunk_size: usize,
) -> CoreResult<CrashReport> {
    let Some(path) = log_path else {
        return Ok(CrashReport::unavailable(RecentChanges::default()));
    };
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Ok(CrashReport::unavailable(RecentChanges::default())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(CrashReport::unavailable(RecentChanges::default()));
        }
        Err(error) => return Err(crate::CoreError::io(path, error)),
    }

    let targets = collect_targets(mods);
    let mut candidates: Vec<CandidateState> = (0..targets.len()).map(CandidateState::new).collect();
    let mut signals: Option<Vec<Signal>> = None;
    let mut error_lines: usize = 0;
    let mut segment_index: usize = 0;
    let mut segment_active = false;
    let mut segment_lines = 0_usize;
    let mut segment_seen: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut segment_candidates: BTreeSet<usize> = BTreeSet::new();
    let mut segment_frames: Vec<CrashEvidence> = Vec::new();

    let finalize_segment = |candidates: &mut [CandidateState],
                            segment_candidates: &BTreeSet<usize>,
                            segment_frames: &[CrashEvidence]| {
        for target in segment_candidates {
            let candidate = &mut candidates[*target];
            for frame in segment_frames {
                push_evidence(&mut candidate.frame_evidence, frame.clone());
            }
        }
    };

    let info = scan_window_lines(path, window_bytes, chunk_size, &mut |line_no, raw| {
        let trimmed = raw.trim_end_matches('\r');
        let level = classify_line(&scrub_paths(trimmed));
        let is_error = matches!(level, LogLevel::Error | LogLevel::Exception);
        if !is_error {
            if segment_active {
                finalize_segment(&mut candidates, &segment_candidates, &segment_frames);
                segment_active = false;
            }
            return;
        }
        error_lines += 1;
        let is_frame = level == LogLevel::Exception && trimmed.trim_start().starts_with("at ");
        if signals.is_none() {
            signals = Some(build_signals(&targets));
        }
        let signal_list = signals.as_deref().unwrap_or(&[]);

        if !is_frame {
            if segment_active {
                finalize_segment(&mut candidates, &segment_candidates, &segment_frames);
            }
            segment_index += 1;
            segment_active = true;
            segment_lines = 0;
            segment_seen.clear();
            segment_candidates.clear();
            segment_frames.clear();
        } else if !segment_active || segment_lines >= MAX_SEGMENT_LINES {
            return;
        }

        segment_lines += 1;
        let evidence = if is_frame {
            Some(evidence_text(trimmed))
        } else {
            None
        };
        match &evidence {
            Some(text) if segment_frames.len() < MAX_SEGMENT_LINES - 1 => {
                segment_frames.push(CrashEvidence {
                    line: line_no,
                    text: text.clone(),
                });
            }
            _ => {}
        }

        let lower = trimmed.to_lowercase();
        let mut line_evidence: Option<String> = None;
        for signal in signal_list {
            if !signal
                .texts
                .iter()
                .any(|needle| contains_signal(&lower, needle))
            {
                continue;
            }
            let candidate = &mut candidates[signal.target];
            if segment_seen.insert((signal.target, signal.key)) {
                candidate.score = candidate.score.saturating_add(signal.weight);
                if signal.strong {
                    candidate.strong_hit = true;
                }
                candidate.signals.insert(signal.key);
                candidate.segments.insert(segment_index);
                let text = line_evidence.get_or_insert_with(|| evidence_text(trimmed));
                push_evidence(
                    &mut candidate.signal_evidence,
                    CrashEvidence {
                        line: line_no,
                        text: text.clone(),
                    },
                );
            }
            segment_candidates.insert(signal.target);
        }

        if segment_lines >= MAX_SEGMENT_LINES {
            finalize_segment(&mut candidates, &segment_candidates, &segment_frames);
            segment_active = false;
        }
    })?;

    if segment_active {
        finalize_segment(&mut candidates, &segment_candidates, &segment_frames);
    }

    let mut out: Vec<CrashCandidate> = candidates
        .into_iter()
        .filter(|candidate| candidate.score > 0)
        .map(|candidate| {
            let target = &targets[candidate.target];
            let mut evidence = candidate.signal_evidence.clone();
            for frame in &candidate.frame_evidence {
                if evidence.len() >= MAX_EVIDENCE_PER_CANDIDATE {
                    break;
                }
                if !evidence.iter().any(|item| item.line == frame.line) {
                    evidence.push(frame.clone());
                }
            }
            evidence.truncate(MAX_EVIDENCE_PER_CANDIDATE);
            evidence.sort_by_key(|item| item.line);
            let confidence = if candidate.strong_hit {
                Confidence::High
            } else if candidate.segments.len() >= 2 || candidate.signals.len() >= 2 {
                Confidence::Medium
            } else {
                Confidence::Low
            };
            CrashCandidate {
                id: target.id.clone(),
                package_id: target.package_id.clone(),
                name: target.name.clone(),
                score: candidate.score,
                confidence,
                evidence,
            }
        })
        .collect();
    out.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| {
                left.package_id
                    .to_lowercase()
                    .cmp(&right.package_id.to_lowercase())
            })
            .then_with(|| left.id.cmp(&right.id))
    });
    out.truncate(MAX_CANDIDATES);

    let status = if error_lines == 0 {
        CrashStatus::NoErrors
    } else if out.is_empty() {
        CrashStatus::Unattributed
    } else {
        CrashStatus::Ok
    };

    Ok(CrashReport {
        available: true,
        status,
        size: info.size,
        modified_at: info.modified_at,
        truncated: info.truncated,
        scanned_bytes: info.scanned_bytes,
        error_lines,
        candidates: out,
        recent_changes: RecentChanges::default(),
        latest_save: LatestSave::default(),
    })
}

struct Target {
    id: String,
    package_id: String,
    package_key: String,
    name: String,
    path: PathBuf,
    dir_name: Option<String>,
}

fn collect_targets(mods: &[ListedMod]) -> Vec<Target> {
    mods.iter()
        .filter(|listed| listed.valid)
        .filter_map(|listed| {
            let about = listed.about.as_ref()?;
            Some(Target {
                id: listed.path_hash.clone(),
                package_id: about.package_id.as_str().to_string(),
                package_key: about.package_id.key().to_string(),
                name: listed.name().to_string(),
                path: listed.path.clone(),
                dir_name: listed
                    .path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(|name| name.to_string()),
            })
        })
        .collect()
}

struct Signal {
    target: usize,
    weight: u32,
    strong: bool,
    key: usize,
    texts: Vec<String>,
}

fn build_signals(targets: &[Target]) -> Vec<Signal> {
    let mut signals = Vec::new();
    let mut next_key = 0_usize;
    for (target_index, target) in targets.iter().enumerate() {
        if let Some(text) = normalize_signal_text(&target.package_key) {
            signals.push(Signal {
                target: target_index,
                weight: 5,
                strong: true,
                key: next_key,
                texts: vec![text],
            });
            next_key += 1;
        }

        let mut name_texts: Vec<String> = Vec::new();
        for raw in [Some(target.name.as_str()), target.dir_name.as_deref()]
            .into_iter()
            .flatten()
        {
            if let Some(text) = normalize_signal_text(raw)
                && !name_texts.contains(&text)
            {
                name_texts.push(text);
            }
        }
        if !name_texts.is_empty() {
            signals.push(Signal {
                target: target_index,
                weight: 2,
                strong: false,
                key: next_key,
                texts: name_texts,
            });
            next_key += 1;
        }

        let mut dll_stems: BTreeSet<String> = BTreeSet::new();
        if let Ok(entries) = std::fs::read_dir(target.path.join("Assemblies")) {
            for entry in entries.filter_map(Result::ok) {
                let path = entry.path();
                let is_dll = path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"));
                if !is_dll
                    || !entry
                        .file_type()
                        .map(|kind| kind.is_file())
                        .unwrap_or(false)
                {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                    continue;
                };
                let stem = stem.to_lowercase();
                if is_excluded_dll_stem(&stem) {
                    continue;
                }
                if let Some(text) = normalize_signal_text(&stem) {
                    dll_stems.insert(text);
                }
            }
        }
        for stem in dll_stems {
            signals.push(Signal {
                target: target_index,
                weight: 4,
                strong: true,
                key: next_key,
                texts: vec![stem],
            });
            next_key += 1;
        }
    }
    signals
}

fn normalize_signal_text(raw: &str) -> Option<String> {
    let text = raw.trim().to_lowercase();
    if text.is_empty() {
        return None;
    }
    let ascii = text.is_ascii();
    if ascii {
        if text.len() < 4 {
            return None;
        }
    } else if text.chars().count() < 2 {
        return None;
    }
    if is_stopword(&text) {
        return None;
    }
    Some(text)
}

fn is_stopword(text: &str) -> bool {
    const STOPWORDS: &[&str] = &[
        "core",
        "mod",
        "mods",
        "framework",
        "harmony",
        "hugslib",
        "rimworld",
        "ludeon",
        "library",
        "api",
        "patch",
        "patches",
        "utility",
        "utils",
        "game",
        "test",
        "assembly",
        "assemblies",
        "steam",
        "workshop",
        "local",
        "data",
        "common",
        "system",
        "mscorlib",
        "netstandard",
        "unityengine",
    ];
    STOPWORDS.contains(&text)
}

fn is_excluded_dll_stem(stem: &str) -> bool {
    stem.starts_with("assembly-csharp")
        || stem.starts_with("unityengine")
        || stem.starts_with("system.")
        || matches!(stem, "mscorlib" | "netstandard" | "system")
}

fn contains_signal(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut search_from = 0_usize;
    while let Some(offset) = haystack[search_from..].find(needle) {
        let start = search_from + offset;
        let end = start + needle.len();
        let before_ok = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_alphanumeric());
        let after_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|ch| !ch.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        search_from = end;
    }
    false
}

fn evidence_text(raw: &str) -> String {
    let scrubbed = scrub_paths(raw.trim_end_matches('\r'));
    truncate_chars(&scrubbed, MAX_EVIDENCE_CHARS)
}

fn truncate_chars(text: &str, max: usize) -> String {
    for (count, (index, _)) in text.char_indices().enumerate() {
        if count == max {
            let mut result = String::with_capacity(index + '…'.len_utf8());
            result.push_str(&text[..index]);
            result.push('…');
            return result;
        }
    }
    text.to_string()
}

fn push_evidence(target: &mut Vec<CrashEvidence>, item: CrashEvidence) {
    if target.len() >= MAX_EVIDENCE_PER_CANDIDATE {
        return;
    }
    if target.iter().any(|existing| existing.line == item.line) {
        return;
    }
    target.push(item);
}

struct CandidateState {
    target: usize,
    score: u32,
    strong_hit: bool,
    signals: BTreeSet<usize>,
    segments: BTreeSet<usize>,
    signal_evidence: Vec<CrashEvidence>,
    frame_evidence: Vec<CrashEvidence>,
}

impl CandidateState {
    fn new(target: usize) -> Self {
        Self {
            target,
            score: 0,
            strong_hit: false,
            signals: BTreeSet::new(),
            segments: BTreeSet::new(),
            signal_evidence: Vec::new(),
            frame_evidence: Vec::new(),
        }
    }
}

fn compute_recent_changes(
    mods: &[ListedMod],
    active_order: &[PathBuf],
    backups_dir: &Path,
) -> RecentChanges {
    let latest = match list_mods_config_backups(backups_dir, 1) {
        Ok(items) => items.into_iter().next(),
        Err(_) => None,
    };
    let Some(latest) = latest else {
        return RecentChanges::default();
    };
    let config = match ModsConfig::from_file(&backups_dir.join(&latest.id)) {
        Ok(config) => config,
        Err(_) => return RecentChanges::default(),
    };

    let mut backup_ids: BTreeMap<String, String> = BTreeMap::new();
    for entry in config.active_mods() {
        let key = entry.package_id().key().to_string();
        if !key.is_empty() {
            backup_ids
                .entry(key)
                .or_insert_with(|| entry.package_id().as_str().to_string());
        }
    }

    let mut by_path: BTreeMap<&Path, &ListedMod> = BTreeMap::new();
    let mut installed_by_package: BTreeMap<String, &ListedMod> = BTreeMap::new();
    for listed in mods {
        by_path.entry(listed.path.as_path()).or_insert(listed);
        if !listed.valid {
            continue;
        }
        if let Some(about) = listed.about.as_ref() {
            installed_by_package
                .entry(about.package_id.key().to_string())
                .or_insert(listed);
        }
    }
    let mut current: BTreeMap<String, &ListedMod> = BTreeMap::new();
    for path in active_order {
        if let Some(listed) = by_path.get(path.as_path())
            && listed.valid
            && let Some(about) = listed.about.as_ref()
        {
            current
                .entry(about.package_id.key().to_string())
                .or_insert(listed);
        }
    }

    let added_all: Vec<RecentAdded> = current
        .iter()
        .filter(|(key, _)| !backup_ids.contains_key(*key))
        .map(|(_, listed)| {
            let about = listed.about.as_ref();
            RecentAdded {
                id: listed.path_hash.clone(),
                package_id: about
                    .map(|about| about.package_id.as_str().to_string())
                    .unwrap_or_default(),
                name: listed.name().to_string(),
                installed: true,
            }
        })
        .collect();
    let removed_all: Vec<RecentRemoved> = backup_ids
        .iter()
        .filter(|(key, _)| !current.contains_key(*key))
        .map(|(key, package_id)| RecentRemoved {
            package_id: package_id.clone(),
            name: installed_by_package
                .get(key)
                .map(|listed| listed.name().to_string())
                .unwrap_or_else(|| package_id.clone()),
        })
        .collect();

    let added_count = added_all.len();
    let removed_count = removed_all.len();
    RecentChanges {
        backup_available: true,
        backup_id: Some(latest.id),
        backup_created_at: Some(latest.created_at),
        added_count,
        removed_count,
        added: added_all.into_iter().take(MAX_RECENT_CHANGES).collect(),
        removed: removed_all.into_iter().take(MAX_RECENT_CHANGES).collect(),
    }
}

/// 最新存档前缀最多读取的字节数（与存档视图 / 模组对比同口径）。
const MAX_SAVE_META_BYTES: u64 = 8 * 1024 * 1024;

/// 找到 `saves_dir` 中修改时间最新的 `.rws`；同时间按文件名升序取第一个，保证确定性。
fn latest_rws(saves_dir: &Path) -> Option<(String, PathBuf, Option<i64>)> {
    let entries = std::fs::read_dir(saves_dir).ok()?;
    let mut best: Option<(SystemTime, String, PathBuf)> = None;
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("rws"))
        {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let better = match &best {
            None => true,
            Some((best_time, best_name, _)) => {
                modified > *best_time || (modified == *best_time && name < *best_name)
            }
        };
        if better {
            best = Some((modified, name, path));
        }
    }
    best.map(|(modified, save_id, path)| {
        let modified_at = modified
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .map(|duration| duration.as_secs() as i64);
        (save_id, path, modified_at)
    })
}

/// 读取最新 `.rws` 的 `<meta>` 前缀并与当前激活列表比较（ADR 0038 P1）。
///
/// 找不到目录 / 存档，或解析失败时返回 `available = false` 的默认值，不报错。
fn compute_latest_save(
    mods: &[ListedMod],
    active_order: &[PathBuf],
    saves_dir: Option<&Path>,
) -> LatestSave {
    let Some(saves_dir) = saves_dir else {
        return LatestSave::default();
    };
    let Some((save_id, path, modified_at)) = latest_rws(saves_dir) else {
        return LatestSave::default();
    };
    let Ok(file) = std::fs::File::open(&path) else {
        return LatestSave::default();
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_SAVE_META_BYTES)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return LatestSave::default();
    }
    let Ok(meta) = parse_save_meta(&bytes, &path) else {
        return LatestSave::default();
    };

    let mut save_seq: Vec<(String, String)> = Vec::new();
    let mut save_set: BTreeSet<String> = BTreeSet::new();
    for raw in &meta.mod_ids {
        let trimmed = raw.trim();
        let key = trimmed.to_lowercase();
        if key.is_empty() || !save_set.insert(key.clone()) {
            continue;
        }
        save_seq.push((key, trimmed.to_string()));
    }

    let mut by_path: BTreeMap<&Path, &ListedMod> = BTreeMap::new();
    for listed in mods {
        by_path.entry(listed.path.as_path()).or_insert(listed);
    }
    let mut installed_by_package: BTreeMap<String, &ListedMod> = BTreeMap::new();
    for listed in mods.iter().filter(|listed| listed.valid) {
        if let Some(about) = listed.about.as_ref() {
            installed_by_package
                .entry(about.package_id.key().to_string())
                .or_insert(listed);
        }
    }
    for listed in mods {
        if let Some(about) = listed.about.as_ref() {
            installed_by_package
                .entry(about.package_id.key().to_string())
                .or_insert(listed);
        }
    }
    let mut current_seq: Vec<(String, &ListedMod)> = Vec::new();
    let mut current_keys: BTreeSet<String> = BTreeSet::new();
    for path in active_order {
        let Some(listed) = by_path.get(path.as_path()) else {
            continue;
        };
        if !listed.valid {
            continue;
        }
        let Some(about) = listed.about.as_ref() else {
            continue;
        };
        let key = about.package_id.key().to_string();
        if key.is_empty() || !current_keys.insert(key.clone()) {
            continue;
        }
        current_seq.push((key, *listed));
    }

    let added_all: Vec<RecentAdded> = current_seq
        .iter()
        .filter(|(key, _)| !save_set.contains(key))
        .map(|(_, listed)| RecentAdded {
            id: listed.path_hash.clone(),
            package_id: listed
                .about
                .as_ref()
                .map(|about| about.package_id.as_str().to_string())
                .unwrap_or_default(),
            name: listed.name().to_string(),
            installed: true,
        })
        .collect();
    let removed_all: Vec<RecentRemoved> = save_seq
        .iter()
        .filter(|(key, _)| !current_keys.contains(key))
        .map(|(key, raw)| match installed_by_package.get(key) {
            Some(listed) => RecentRemoved {
                package_id: listed
                    .about
                    .as_ref()
                    .map(|about| about.package_id.as_str().to_string())
                    .unwrap_or_else(|| raw.clone()),
                name: listed.name().to_string(),
            },
            None => RecentRemoved {
                package_id: raw.clone(),
                name: raw.clone(),
            },
        })
        .collect();

    let save_common: Vec<&str> = save_seq
        .iter()
        .map(|(key, _)| key.as_str())
        .filter(|key| current_keys.contains(*key))
        .collect();
    let current_common: Vec<&str> = current_seq
        .iter()
        .map(|(key, _)| key.as_str())
        .filter(|key| save_set.contains(*key))
        .collect();
    let order_changed = save_common != current_common;

    LatestSave {
        available: true,
        save_id: Some(save_id),
        modified_at,
        mod_count: save_seq.len(),
        added_count: added_all.len(),
        removed_count: removed_all.len(),
        order_changed,
        added: added_all.into_iter().take(MAX_RECENT_CHANGES).collect(),
        removed: removed_all.into_iter().take(MAX_RECENT_CHANGES).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::{AboutXml, ModType, PackageId, Rules};

    fn listed(path: &Path, package_id: &str, name: &str) -> ListedMod {
        ListedMod {
            path: path.to_path_buf(),
            path_hash: path
                .to_string_lossy()
                .replace([':', '/', '\\'], "-")
                .trim_start_matches('-')
                .to_string(),
            mod_type: ModType::Local,
            published_file_id: None,
            about: Some(AboutXml {
                package_id: PackageId::new(package_id),
                name: name.to_string(),
                authors: Vec::new(),
                mod_version: None,
                supported_versions: Vec::new(),
                url: None,
                description: None,
                mod_icon_path: None,
                rules: Rules::default(),
            }),
            valid: true,
            invalid_reason: None,
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "riman-crash-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("系统时间应晚于 UNIX_EPOCH")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        dir
    }

    #[test]
    fn attributes_package_dll_and_name_signals_with_confidence() {
        let dir = temp_dir("signals");
        let mods_dir = dir.join("mods");
        let mod_path = mods_dir.join("Some Mod");
        std::fs::create_dir_all(mod_path.join("Assemblies")).expect("建 Assemblies");
        std::fs::write(mod_path.join("Assemblies").join("SomeLib.dll"), b"dll").expect("写 dll");
        let mods = vec![listed(&mod_path, "author.some", "Some Mod")];

        let log = dir.join("Player.log");
        let content = [
            "plain startup line",
            "NullReferenceException: at SomeLib call C:\\Users\\zhou\\mod.dll",
            "  at SomeMod.Patch() [0x00000] in <filename unknown>:0",
            "  at Verse.Root.Update ()",
            "something unrelated",
            "[Error] second failure [Some Mod] issue",
        ]
        .join("\n");
        std::fs::write(&log, content).expect("写日志");

        let report = scan_log_report(Some(&log), &mods, SCAN_WINDOW, CHUNK_SIZE).expect("归因");
        assert!(report.available);
        assert_eq!(report.status, CrashStatus::Ok);
        assert_eq!(report.error_lines, 4, "error / exception 行全部计数");
        assert!(!report.truncated);
        assert_eq!(report.candidates.len(), 1);
        let candidate = &report.candidates[0];
        assert_eq!(candidate.package_id, "author.some");
        assert_eq!(candidate.confidence, Confidence::High);
        // 第一段命中 dll（4）；第二段命中名称（2），packageId 未在原文出现。
        assert_eq!(candidate.score, 6, "{candidate:?}");
        assert!(candidate.evidence.len() <= 3);
        assert!(
            candidate
                .evidence
                .iter()
                .all(|item| !item.text.contains("zhou") && !item.text.contains("C:\\")),
            "证据行必须脱敏：{candidate:?}"
        );
        let text = serde_json::to_string(&report).expect("序列化");
        assert!(
            !text.contains("Users\\\\zhou") && !text.contains("/tmp/"),
            "{text}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stopwords_boundaries_and_two_segment_confidence() {
        let dir = temp_dir("stopwords");
        let mods_dir = dir.join("mods");
        let core_path = mods_dir.join("Core");
        let nebula_path = mods_dir.join("Nebula");
        std::fs::create_dir_all(&core_path).expect("建 Core");
        std::fs::create_dir_all(&nebula_path).expect("建 Nebula");
        let mods = vec![
            listed(&core_path, "author.core", "Core"),
            listed(&nebula_path, "author.neb", "Nebula"),
        ];
        let log = dir.join("Player.log");

        std::fs::write(
            &log,
            "[Error] Core initialized and Nebular thing broke\nplain\n",
        )
        .expect("写日志");
        let report = scan_log_report(Some(&log), &mods, SCAN_WINDOW, CHUNK_SIZE).expect("归因");
        assert_eq!(report.status, CrashStatus::Unattributed);
        assert!(report.candidates.is_empty(), "停用词与边界不应误报");

        std::fs::write(
            &log,
            "[Error] Nebula failed once\nplain\n[Error] Nebula failed twice\nplain\n",
        )
        .expect("写日志");
        let report = scan_log_report(Some(&log), &mods, SCAN_WINDOW, CHUNK_SIZE).expect("归因");
        assert_eq!(report.candidates.len(), 1);
        assert_eq!(report.candidates[0].confidence, Confidence::Medium);
        assert_eq!(report.candidates[0].score, 4, "两个分段各命中一次名称");

        std::fs::write(&log, "[Error] plain failure\n").expect("写日志");
        let report = scan_log_report(Some(&log), &mods, SCAN_WINDOW, CHUNK_SIZE).expect("归因");
        assert_eq!(report.status, CrashStatus::Unattributed);

        std::fs::write(&log, "all good\nInitialized\n").expect("写日志");
        let report = scan_log_report(Some(&log), &mods, SCAN_WINDOW, CHUNK_SIZE).expect("归因");
        assert_eq!(report.status, CrashStatus::NoErrors);
        assert_eq!(report.error_lines, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn evidence_is_truncated_and_frames_are_prioritized_then_sorted() {
        let dir = temp_dir("evidence");
        let mod_path = dir.join("mods").join("LongMod");
        std::fs::create_dir_all(&mod_path).expect("建模组目录");
        let mods = vec![listed(&mod_path, "author.long", "LongMod")];
        let long_line = format!("[Error] author.long {}", "x".repeat(600));
        let log = dir.join("Player.log");
        let content = [
            "[Error] author.long something broke",
            "  at A.Frame1 ()",
            "  at B.Frame2 ()",
            "  at C.Frame3 ()",
            &long_line,
        ]
        .join("\n");
        std::fs::write(&log, content).expect("写日志");

        let report = scan_log_report(Some(&log), &mods, SCAN_WINDOW, CHUNK_SIZE).expect("归因");
        let candidate = &report.candidates[0];
        assert_eq!(candidate.confidence, Confidence::High);
        assert_eq!(candidate.evidence.len(), 3);
        let lines: Vec<usize> = candidate.evidence.iter().map(|item| item.line).collect();
        assert!(lines.windows(2).all(|pair| pair[0] < pair[1]), "{lines:?}");
        assert!(candidate.evidence.iter().any(|item| item.line == 5));
        let long = candidate
            .evidence
            .iter()
            .find(|item| item.line == 5)
            .expect("信号行优先");
        assert_eq!(long.text.chars().count(), MAX_EVIDENCE_CHARS + 1);
        assert!(long.text.ends_with('…'));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unavailable_log_returns_unavailable_without_error() {
        let dir = temp_dir("missing");
        let report = scan_log_report(Some(&dir.join("Player.log")), &[], SCAN_WINDOW, CHUNK_SIZE)
            .expect("缺日志不是错误");
        assert!(!report.available);
        assert_eq!(report.status, CrashStatus::Unavailable);
        assert!(report.candidates.is_empty());
        assert!(report.recent_changes.added.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_truncation_reports_flag_and_true_line_numbers() {
        let dir = temp_dir("window");
        let mod_path = dir.join("mods").join("Alpha");
        std::fs::create_dir_all(&mod_path).expect("建模组目录");
        let mods = vec![listed(&mod_path, "author.alpha", "Alpha")];
        let log = dir.join("Player.log");
        let mut content = String::new();
        for index in 1..=100 {
            content.push_str(&format!("line {index}\n"));
        }
        content.push_str("[Error] Alpha failed\n");
        std::fs::write(&log, content).expect("写日志");

        // 窗口只够覆盖末尾一段：错误行绝对行号应为 101，且 truncated = true。
        let report = scan_log_report(Some(&log), &mods, 64, 16).expect("归因");
        assert!(report.truncated);
        assert!(report.scanned_bytes <= 64);
        assert_eq!(report.status, CrashStatus::Ok);
        assert_eq!(report.candidates[0].evidence[0].line, 101);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recent_changes_uses_latest_backup_and_caps_lists() {
        let dir = temp_dir("recent");
        let backups = dir.join("backups");
        std::fs::create_dir_all(&backups).expect("建备份目录");
        let mods_dir = dir.join("mods");
        let new_path = mods_dir.join("New Mod");
        let same_path = mods_dir.join("Same");
        std::fs::create_dir_all(&new_path).expect("建模组目录");
        std::fs::create_dir_all(&same_path).expect("建模组目录");
        let mut mods = vec![
            listed(&new_path, "author.new", "New Mod"),
            listed(&same_path, "author.same", "Same"),
        ];
        let active_order = vec![new_path.clone(), same_path.clone()];
        let mut removed_xml = String::new();
        for index in 0..60 {
            removed_xml.push_str(&format!("<li>author.old{index:02}</li>"));
        }
        std::fs::write(
            backups.join("ModsConfig-100.xml"),
            "<ModsConfigData><version>1.5</version><activeMods><li>author.stale</li></activeMods><knownExpansions/></ModsConfigData>",
        )
        .expect("写旧备份");
        std::fs::write(
            backups.join("ModsConfig-200.xml"),
            format!(
                "<ModsConfigData><version>1.5</version><activeMods><li>author.same</li>{removed_xml}</activeMods><knownExpansions/></ModsConfigData>"
            ),
        )
        .expect("写新备份");

        let changes = compute_recent_changes(&mods, &active_order, &backups);
        assert!(changes.backup_available);
        assert_eq!(changes.backup_id.as_deref(), Some("ModsConfig-200.xml"));
        assert_eq!(changes.backup_created_at, Some(200));
        assert_eq!(changes.added_count, 1);
        assert_eq!(changes.added.len(), 1);
        assert_eq!(changes.added[0].package_id, "author.new");
        assert!(changes.added[0].installed);
        assert_eq!(changes.removed_count, 60);
        assert_eq!(changes.removed.len(), 50);
        assert_eq!(changes.removed[0].package_id, "author.old00");
        assert_eq!(changes.removed[0].name, "author.old00");

        // removed 中已安装但未激活的模组给出名称。
        let inactive_path = mods_dir.join("Old");
        std::fs::create_dir_all(&inactive_path).expect("建模组目录");
        mods.push(listed(&inactive_path, "author.old03", "Old Mod"));
        let changes = compute_recent_changes(&mods, &active_order, &backups);
        let old3 = changes
            .removed
            .iter()
            .find(|item| item.package_id == "author.old03")
            .expect("移除项");
        assert_eq!(old3.name, "Old Mod");

        let empty = compute_recent_changes(&mods, &active_order, &dir.join("no-backups"));
        assert!(!empty.backup_available);
        assert!(empty.backup_id.is_none());
        assert!(empty.added.is_empty() && empty.removed.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn write_save(path: &Path, mod_ids: &[&str]) {
        let items: String = mod_ids.iter().map(|id| format!("<li>{id}</li>")).collect();
        let xml = format!(
            "<savegame><meta><gameVersion>1.5</gameVersion><modIds>{items}</modIds></meta><game/></savegame>"
        );
        std::fs::write(path, xml).expect("写存档");
    }

    #[test]
    fn latest_save_compares_active_mods_and_order() {
        let dir = temp_dir("latest-save");
        let mods_dir = dir.join("mods");
        let a_path = mods_dir.join("A");
        let b_path = mods_dir.join("B");
        let c_path = mods_dir.join("C");
        for path in [&a_path, &b_path, &c_path] {
            std::fs::create_dir_all(path).expect("建模组目录");
        }
        let mods = vec![
            listed(&a_path, "author.a", "A"),
            listed(&b_path, "author.b", "B"),
            listed(&c_path, "author.c", "C"),
        ];
        let active_order = vec![a_path.clone(), b_path.clone(), c_path.clone()];
        let saves = dir.join("saves");
        std::fs::create_dir_all(&saves).expect("建存档目录");
        // 旧存档：与当前一致；最新存档：少了 A，多了未知模组，且 B/C 顺序不同。
        let old = saves.join("old.rws");
        let latest = saves.join("latest.rws");
        write_save(&old, &["author.a", "author.b", "author.c"]);
        write_save(&latest, &["author.c", "author.b", "author.gone"]);
        let old_time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
        let latest_time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(2_000);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .expect("打开旧存档")
            .set_modified(old_time)
            .expect("设旧存档时间");
        std::fs::File::options()
            .write(true)
            .open(&latest)
            .expect("打开最新存档")
            .set_modified(latest_time)
            .expect("设最新存档时间");

        let save = compute_latest_save(&mods, &active_order, Some(&saves));
        assert!(save.available);
        assert_eq!(save.save_id.as_deref(), Some("latest.rws"));
        assert_eq!(save.modified_at, Some(2_000));
        assert_eq!(save.mod_count, 3);
        assert!(save.order_changed, "共有的 B/C 顺序不同");
        assert_eq!(save.added_count, 1);
        assert_eq!(save.added[0].package_id, "author.a");
        assert_eq!(save.added[0].name, "A");
        assert_eq!(save.removed_count, 1);
        assert_eq!(save.removed[0].package_id, "author.gone");
        assert_eq!(save.removed[0].name, "author.gone");

        // 顺序一致时不报 order_changed。
        let ordered =
            compute_latest_save(&mods[1..], &[c_path.clone(), b_path.clone()], Some(&saves));
        assert!(ordered.available);
        assert!(!ordered.order_changed);
        assert_eq!(ordered.added_count, 0);

        // 目录缺失 / 无存档 / 最新存档损坏 → available = false，不报错。
        let missing = compute_latest_save(&mods, &active_order, Some(&dir.join("no-saves")));
        assert!(!missing.available);
        assert!(missing.save_id.is_none());
        assert_eq!(missing, LatestSave::default());
        std::fs::write(&latest, "not xml").expect("写坏存档");
        let broken = compute_latest_save(&mods, &active_order, Some(&saves));
        assert!(!broken.available);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn output_is_deterministic_for_same_input() {
        let dir = temp_dir("deterministic");
        let mods_dir = dir.join("mods");
        let mods = ["Alpha", "Beta", "Gamma"].map(|name| {
            let path = mods_dir.join(name);
            std::fs::create_dir_all(&path).expect("建模组目录");
            listed(&path, &format!("author.{}", name.to_lowercase()), name)
        });
        let log = dir.join("Player.log");
        std::fs::write(
            &log,
            "[Error] Alpha and Beta failed\n[Error] Gamma and Alpha failed\n",
        )
        .expect("写日志");
        let first = scan_log_report(Some(&log), &mods, SCAN_WINDOW, CHUNK_SIZE).expect("归因");
        let second = scan_log_report(Some(&log), &mods, SCAN_WINDOW, CHUNK_SIZE).expect("归因");
        assert_eq!(first, second);
        let pids: Vec<_> = first
            .candidates
            .iter()
            .map(|item| item.package_id.as_str())
            .collect();
        assert_eq!(pids, vec!["author.alpha", "author.beta", "author.gamma"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
