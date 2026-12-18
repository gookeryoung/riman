//! 模组文件搜索（ADR 0019 P0）：范围由调用方给根目录，领域层负责过滤、匹配与脱敏。
//!
//! 只读、离线；不把真实路径放进结果（`relative_path` 用 `/` 分隔）。正则采用
//! 受限子集，避免为一项交互工具引入新的正则依赖（AGENTS §7）。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use rayon::prelude::*;
use serde::Serialize;

use crate::logs::scrub_paths;

/// 单个待搜索文件的大小上限；超过的计入 `skipped_files`。
pub const MAX_SEARCH_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// 搜索结果预览的最大字符数（先脱敏再截断）。
pub const MAX_PREVIEW_CHARS: usize = 400;
/// `query` 最大字符数。
pub const MAX_QUERY_CHARS: usize = 256;
/// 单次搜索返回的默认 / 最大结果数。
pub const DEFAULT_RESULTS_LIMIT: usize = 200;
pub const MAX_RESULTS_LIMIT: usize = 500;

/// 搜索范围：由 server 根据当前实例与激活列表解析成根目录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchRoot {
    /// 模组 `path_hash` 或 `"configs"`。
    pub root_id: String,
    /// 展示名（模组名或 `configs`）。
    pub root_name: String,
    pub path: PathBuf,
}

/// `POST /api/search/files` 的领域选项（默认值与 Python 对话框一致）。
#[derive(Debug, Clone)]
pub struct SearchOptions {
    pub query: String,
    pub case_sensitive: bool,
    pub use_regex: bool,
    pub xml_only: bool,
    pub skip_translations: bool,
    pub skip_git: bool,
    pub skip_source: bool,
    pub skip_textures: bool,
    pub limit: usize,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            query: String::new(),
            case_sensitive: false,
            use_regex: false,
            xml_only: true,
            skip_translations: true,
            skip_git: true,
            skip_source: true,
            skip_textures: true,
            limit: DEFAULT_RESULTS_LIMIT,
        }
    }
}

/// 一条命中：每个文件最多一条（首个匹配行）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SearchHit {
    pub root_id: String,
    pub root_name: String,
    /// 相对于根目录的路径，`/` 分隔，不含绝对路径。
    pub relative_path: String,
    pub file_name: String,
    /// 从 1 开始。
    pub line_number: usize,
    /// 已脱敏并截断的匹配行。
    pub preview: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileSearchReport {
    pub results: Vec<SearchHit>,
    pub scanned_files: usize,
    pub skipped_files: usize,
    pub truncated: bool,
    pub took_ms: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error("搜索内容不能为空")]
    EmptyQuery,
    #[error("搜索内容不能超过 {MAX_QUERY_CHARS} 个字符")]
    QueryTooLong,
    #[error("正则表达式不合法：{0}")]
    InvalidPattern(String),
}

/// 单批并行处理的文件数。批次之间按 `(root 顺序, 相对路径)` 顺序回放结果，
/// 因此即使达到 `limit` 时同批有文件已读，也只消费排序在前的命中，保证结果与串行一致。
const SEARCH_BATCH_SIZE: usize = 64;

struct SearchJob {
    root_index: usize,
    path: PathBuf,
    relative_path: String,
    file_name: String,
    size: u64,
}

enum JobOutcome {
    NoMatch,
    Skipped,
    Hit(SearchHit),
}

/// 在给定根目录内搜索 `options.query`。
///
/// - 不跟随符号链接；跳过 `Languages` / `.git` / `Source` / `Textures` 目录；
/// - 单文件超过 [`MAX_SEARCH_FILE_BYTES`] 或前 8 KiB 含 NUL 时跳过；
/// - 文件按批并行读取，每个文件只检查到首个匹配行；结果按 `(root 顺序, 相对路径)`
///   排序稳定返回，累计达到 `limit` 立即停止并置 `truncated`。
pub fn search_files(
    roots: &[SearchRoot],
    options: &SearchOptions,
) -> Result<FileSearchReport, SearchError> {
    let started = Instant::now();
    let query = options.query.trim();
    if query.is_empty() {
        return Err(SearchError::EmptyQuery);
    }
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(SearchError::QueryTooLong);
    }
    let matcher = Matcher::new(query, options.case_sensitive, options.use_regex)?;
    let limit = options.limit.clamp(1, MAX_RESULTS_LIMIT);

    let jobs = collect_jobs(roots, options);
    let stop = AtomicBool::new(false);
    let mut results = Vec::new();
    let mut scanned_files = 0usize;
    let mut skipped_files = 0usize;
    let mut truncated = false;

    for batch in jobs.chunks(SEARCH_BATCH_SIZE) {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let outcomes: Vec<JobOutcome> = batch
            .par_iter()
            .map(|job| {
                if stop.load(Ordering::Acquire) {
                    return JobOutcome::NoMatch;
                }
                search_job(job, roots, &matcher)
            })
            .collect();
        // 顺序回放本批结果：达到 limit 后本批更靠后的文件与后续批次都不再计入统计。
        for outcome in outcomes {
            scanned_files += 1;
            match outcome {
                JobOutcome::NoMatch => {}
                JobOutcome::Skipped => skipped_files += 1,
                JobOutcome::Hit(hit) => {
                    results.push(hit);
                    if results.len() >= limit {
                        truncated = true;
                        stop.store(true, Ordering::Release);
                        break;
                    }
                }
            }
        }
    }

    Ok(FileSearchReport {
        results,
        scanned_files,
        skipped_files,
        truncated,
        took_ms: started.elapsed().as_millis() as u64,
    })
}

fn collect_jobs(roots: &[SearchRoot], options: &SearchOptions) -> Vec<SearchJob> {
    // 根之间互不依赖：并行遍历各根目录（每个根内部保持单线程 DFS，避免符号链接 / 跳过规则分叉）。
    let mut jobs: Vec<SearchJob> = roots
        .par_iter()
        .enumerate()
        .flat_map_iter(|(root_index, root)| {
            collect_root_jobs(root_index, root, options).into_iter()
        })
        .collect();
    jobs.sort_by(|left, right| {
        left.root_index
            .cmp(&right.root_index)
            .then_with(|| left.relative_path.cmp(&right.relative_path))
    });
    jobs
}

fn collect_root_jobs(
    root_index: usize,
    root: &SearchRoot,
    options: &SearchOptions,
) -> Vec<SearchJob> {
    let mut jobs = Vec::new();
    if !root.path.is_dir() {
        return jobs;
    }
    let mut stack = vec![root.path.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let Ok(metadata) = fs::symlink_metadata(&path) else {
                continue;
            };
            if metadata.file_type().is_symlink() {
                continue;
            }
            if metadata.is_dir() {
                if let Some(name) = path.file_name().and_then(|name| name.to_str())
                    && is_skipped_directory(name, options)
                {
                    continue;
                }
                stack.push(path);
                continue;
            }
            if !metadata.is_file() {
                continue;
            }
            if options.xml_only
                && !path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
            {
                continue;
            }
            let file_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_string();
            jobs.push(SearchJob {
                root_index,
                relative_path: relative_path(&root.path, &path),
                path,
                file_name,
                size: metadata.len(),
            });
        }
    }
    jobs
}

fn search_job(job: &SearchJob, roots: &[SearchRoot], matcher: &Matcher) -> JobOutcome {
    if job.size > MAX_SEARCH_FILE_BYTES {
        return JobOutcome::Skipped;
    }
    let Ok(bytes) = fs::read(&job.path) else {
        return JobOutcome::Skipped;
    };
    if bytes.iter().take(8192).any(|byte| *byte == 0) {
        return JobOutcome::Skipped;
    }
    let text = String::from_utf8_lossy(&bytes);
    for (index, line) in text.lines().enumerate() {
        if matcher.is_match(line) {
            let root = &roots[job.root_index];
            return JobOutcome::Hit(SearchHit {
                root_id: root.root_id.clone(),
                root_name: root.root_name.clone(),
                relative_path: job.relative_path.clone(),
                file_name: job.file_name.clone(),
                line_number: index + 1,
                preview: build_preview(line),
            });
        }
    }
    JobOutcome::NoMatch
}

fn is_skipped_directory(name: &str, options: &SearchOptions) -> bool {
    (options.skip_translations && name.eq_ignore_ascii_case("Languages"))
        || (options.skip_git && name.eq_ignore_ascii_case(".git"))
        || (options.skip_source && name.eq_ignore_ascii_case("Source"))
        || (options.skip_textures && name.eq_ignore_ascii_case("Textures"))
}

fn relative_path(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn build_preview(line: &str) -> String {
    let scrubbed = scrub_paths(line.trim());
    if scrubbed.chars().count() <= MAX_PREVIEW_CHARS {
        return scrubbed;
    }
    let mut truncated: String = scrubbed
        .chars()
        .take(MAX_PREVIEW_CHARS.saturating_sub(1))
        .collect();
    truncated.push('…');
    truncated
}

// ---- 匹配器：字面量 / 受限正则子集 ----

enum Matcher {
    Literal {
        needle: String,
        case_sensitive: bool,
    },
    Pattern(Regex),
}

impl Matcher {
    fn new(query: &str, case_sensitive: bool, use_regex: bool) -> Result<Self, SearchError> {
        if use_regex {
            Ok(Self::Pattern(Regex::compile(query, case_sensitive)?))
        } else if case_sensitive {
            Ok(Self::Literal {
                needle: query.to_string(),
                case_sensitive,
            })
        } else {
            Ok(Self::Literal {
                needle: query.to_lowercase(),
                case_sensitive,
            })
        }
    }

    fn is_match(&self, line: &str) -> bool {
        match self {
            Self::Literal {
                needle,
                case_sensitive,
            } => {
                if *case_sensitive {
                    line.contains(needle)
                } else {
                    line.to_lowercase().contains(needle)
                }
            }
            Self::Pattern(pattern) => pattern.is_match(line),
        }
    }
}

fn fold_char(character: char) -> char {
    character.to_lowercase().next().unwrap_or(character)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Builtin {
    Digit,
    Word,
    Space,
    NotDigit,
    NotWord,
    NotSpace,
}

impl Builtin {
    fn matches(self, character: char) -> bool {
        match self {
            Self::Digit => character.is_ascii_digit(),
            Self::Word => character.is_alphanumeric() || character == '_',
            Self::Space => character.is_whitespace(),
            Self::NotDigit => !character.is_ascii_digit(),
            Self::NotWord => !(character.is_alphanumeric() || character == '_'),
            Self::NotSpace => !character.is_whitespace(),
        }
    }
}

#[derive(Debug, Clone)]
struct CharSet {
    negated: bool,
    ranges: Vec<(char, char)>,
    builtins: Vec<Builtin>,
}

impl CharSet {
    fn literal(character: char) -> Self {
        Self {
            negated: false,
            ranges: vec![(character, character)],
            builtins: Vec::new(),
        }
    }

    fn matches(&self, character: char) -> bool {
        let hit = self
            .ranges
            .iter()
            .any(|(start, end)| *start <= character && character <= *end)
            || self
                .builtins
                .iter()
                .any(|builtin| builtin.matches(character));
        if self.negated { !hit } else { hit }
    }
}

#[derive(Debug, Clone)]
enum Expr {
    Empty,
    Literal(char),
    Any,
    Class(CharSet),
    Start,
    End,
    Seq(Vec<Expr>),
    Alt(Vec<Expr>),
    Repeat {
        expr: Box<Expr>,
        min: usize,
        max: Option<usize>,
    },
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    fold: bool,
}

impl Parser {
    fn new(input: &str, fold: bool) -> Self {
        Self {
            chars: input
                .chars()
                .map(|character| {
                    if fold {
                        fold_char(character)
                    } else {
                        character
                    }
                })
                .collect(),
            pos: 0,
            fold,
        }
    }

    fn parse(mut self) -> Result<Expr, SearchError> {
        let expr = self.parse_alt()?;
        if self.peek().is_some() {
            return Err(SearchError::InvalidPattern("存在多余的 ')'".to_string()));
        }
        Ok(expr)
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let character = self.peek()?;
        self.pos += 1;
        Some(character)
    }

    fn eat(&mut self, expected: char) -> bool {
        if self.peek() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn fold(&self, character: char) -> char {
        if self.fold {
            fold_char(character)
        } else {
            character
        }
    }

    fn parse_alt(&mut self) -> Result<Expr, SearchError> {
        let mut branches = vec![self.parse_seq()?];
        while self.eat('|') {
            branches.push(self.parse_seq()?);
        }
        if branches.len() == 1 {
            Ok(branches.pop().expect("至少一个分支"))
        } else {
            Ok(Expr::Alt(branches))
        }
    }

    fn parse_seq(&mut self) -> Result<Expr, SearchError> {
        let mut items = Vec::new();
        while let Some(character) = self.peek() {
            if character == ')' || character == '|' {
                break;
            }
            items.push(self.parse_repeat()?);
        }
        if items.is_empty() {
            Ok(Expr::Empty)
        } else if items.len() == 1 {
            Ok(items.pop().expect("单个元素"))
        } else {
            Ok(Expr::Seq(items))
        }
    }

    fn parse_repeat(&mut self) -> Result<Expr, SearchError> {
        let mut expr = self.parse_atom()?;
        loop {
            let (min, max) = match self.peek() {
                Some('*') => (0, None),
                Some('+') => (1, None),
                Some('?') => (0, Some(1)),
                _ => break,
            };
            self.bump();
            // 非贪婪后缀在“是否匹配”语义下与贪婪等价，直接忽略。
            self.eat('?');
            expr = Expr::Repeat {
                expr: Box::new(expr),
                min,
                max,
            };
        }
        Ok(expr)
    }

    fn parse_atom(&mut self) -> Result<Expr, SearchError> {
        let Some(character) = self.bump() else {
            return Err(SearchError::InvalidPattern("缺少匹配目标".to_string()));
        };
        match character {
            '(' => {
                let inner = self.parse_alt()?;
                if !self.eat(')') {
                    return Err(SearchError::InvalidPattern("缺少 ')'".to_string()));
                }
                Ok(inner)
            }
            '[' => self.parse_class(),
            '.' => Ok(Expr::Any),
            '^' => Ok(Expr::Start),
            '$' => Ok(Expr::End),
            '\\' => self.parse_escape(),
            '*' | '+' | '?' => Err(SearchError::InvalidPattern(format!(
                "量词 '{character}' 前缺少匹配目标"
            ))),
            ')' | '|' => Err(SearchError::InvalidPattern(format!("意外的 '{character}'"))),
            other => Ok(Expr::Literal(self.fold(other))),
        }
    }

    fn parse_escape(&mut self) -> Result<Expr, SearchError> {
        let Some(escaped) = self.bump() else {
            return Err(SearchError::InvalidPattern("转义符后缺少字符".to_string()));
        };
        Ok(match escaped {
            'd' => Expr::Class(CharSet {
                negated: false,
                ranges: Vec::new(),
                builtins: vec![Builtin::Digit],
            }),
            'w' => Expr::Class(CharSet {
                negated: false,
                ranges: Vec::new(),
                builtins: vec![Builtin::Word],
            }),
            's' => Expr::Class(CharSet {
                negated: false,
                ranges: Vec::new(),
                builtins: vec![Builtin::Space],
            }),
            'D' => Expr::Class(CharSet {
                negated: false,
                ranges: Vec::new(),
                builtins: vec![Builtin::NotDigit],
            }),
            'W' => Expr::Class(CharSet {
                negated: false,
                ranges: Vec::new(),
                builtins: vec![Builtin::NotWord],
            }),
            'S' => Expr::Class(CharSet {
                negated: false,
                ranges: Vec::new(),
                builtins: vec![Builtin::NotSpace],
            }),
            'n' => Expr::Literal('\n'),
            't' => Expr::Literal('\t'),
            'r' => Expr::Literal('\r'),
            other => Expr::Literal(self.fold(other)),
        })
    }

    fn parse_class(&mut self) -> Result<Expr, SearchError> {
        let negated = self.eat('^');
        let mut ranges = Vec::new();
        let mut builtins = Vec::new();
        let mut saw_any = false;
        loop {
            if self.peek().is_none() {
                return Err(SearchError::InvalidPattern("字符类缺少 ']'".to_string()));
            }
            if self.peek() == Some(']') {
                if !saw_any {
                    return Err(SearchError::InvalidPattern("字符类为空".to_string()));
                }
                self.bump();
                break;
            }
            let Some(element) = self.parse_class_element()? else {
                continue;
            };
            saw_any = true;
            match element {
                ClassElement::Builtin(builtin) => builtins.push(builtin),
                ClassElement::Char(start) => {
                    let is_range =
                        self.peek() == Some('-') && self.peek_at(1).is_some_and(|next| next != ']');
                    if is_range {
                        self.bump();
                        match self.parse_class_element()? {
                            Some(ClassElement::Char(end)) => ranges.push((start, end)),
                            Some(ClassElement::Builtin(builtin)) => {
                                ranges.push((start, start));
                                ranges.push(('-', '-'));
                                builtins.push(builtin);
                            }
                            None => {
                                ranges.push((start, start));
                                ranges.push(('-', '-'));
                            }
                        }
                    } else {
                        ranges.push((start, start));
                    }
                }
            }
        }
        Ok(Expr::Class(CharSet {
            negated,
            ranges,
            builtins,
        }))
    }

    fn parse_class_element(&mut self) -> Result<Option<ClassElement>, SearchError> {
        let Some(character) = self.bump() else {
            return Err(SearchError::InvalidPattern("字符类缺少 ']'".to_string()));
        };
        if character == '\\' {
            let Some(escaped) = self.bump() else {
                return Err(SearchError::InvalidPattern("转义符后缺少字符".to_string()));
            };
            return Ok(match escaped {
                'd' => Some(ClassElement::Builtin(Builtin::Digit)),
                'w' => Some(ClassElement::Builtin(Builtin::Word)),
                's' => Some(ClassElement::Builtin(Builtin::Space)),
                'D' => Some(ClassElement::Builtin(Builtin::NotDigit)),
                'W' => Some(ClassElement::Builtin(Builtin::NotWord)),
                'S' => Some(ClassElement::Builtin(Builtin::NotSpace)),
                'n' => Some(ClassElement::Char('\n')),
                't' => Some(ClassElement::Char('\t')),
                'r' => Some(ClassElement::Char('\r')),
                other => Some(ClassElement::Char(self.fold(other))),
            });
        }
        // 字符类里的 `-` 作为独立字符时按字面量处理；范围判定在调用方完成。
        Ok(Some(ClassElement::Char(self.fold(character))))
    }
}

#[derive(Debug, Clone, Copy)]
enum ClassElement {
    Char(char),
    Builtin(Builtin),
}

#[derive(Debug, Clone)]
enum Inst {
    Char(CharSet, usize),
    Any(usize),
    Jmp(usize),
    Split(usize, usize),
    AssertStart(usize),
    AssertEnd(usize),
    Match,
}

#[derive(Debug, Clone, Copy)]
struct Out {
    index: usize,
    slot: u8,
}

struct Frag {
    start: usize,
    outs: Vec<Out>,
}

struct Regex {
    insts: Vec<Inst>,
    start: usize,
    case_sensitive: bool,
}

impl Regex {
    fn compile(pattern: &str, case_sensitive: bool) -> Result<Self, SearchError> {
        let expr = Parser::new(pattern, !case_sensitive).parse()?;
        let mut compiler = Compiler { insts: Vec::new() };
        let frag = compiler.compile(&expr);
        let match_index = compiler.insts.len();
        compiler.insts.push(Inst::Match);
        compiler.patch(&frag.outs, match_index);
        Ok(Self {
            insts: compiler.insts,
            start: frag.start,
            case_sensitive,
        })
    }

    fn is_match(&self, line: &str) -> bool {
        let chars: Vec<char> = if self.case_sensitive {
            line.chars().collect()
        } else {
            line.chars().map(fold_char).collect()
        };
        let len = chars.len();
        let mut current: Vec<usize> = Vec::new();
        let mut seen = vec![false; self.insts.len()];
        for position in 0..=len {
            seen.fill(false);
            for &index in &current {
                seen[index] = true;
            }
            self.epsilon_closure(&mut current, &mut seen, self.start, position, len);
            if current
                .iter()
                .any(|&index| matches!(self.insts[index], Inst::Match))
            {
                return true;
            }
            let Some(&character) = chars.get(position) else {
                break;
            };
            let mut next = Vec::new();
            let mut next_seen = vec![false; self.insts.len()];
            for &index in &current {
                match &self.insts[index] {
                    Inst::Char(set, target) if set.matches(character) => {
                        self.epsilon_closure(&mut next, &mut next_seen, *target, position + 1, len);
                    }
                    Inst::Any(target) => {
                        self.epsilon_closure(&mut next, &mut next_seen, *target, position + 1, len);
                    }
                    _ => {}
                }
            }
            current = next;
        }
        false
    }

    fn epsilon_closure(
        &self,
        out: &mut Vec<usize>,
        seen: &mut [bool],
        start: usize,
        position: usize,
        len: usize,
    ) {
        let mut stack = vec![start];
        while let Some(index) = stack.pop() {
            if seen[index] {
                continue;
            }
            seen[index] = true;
            match &self.insts[index] {
                Inst::Jmp(target) => stack.push(*target),
                Inst::Split(left, right) => {
                    stack.push(*left);
                    stack.push(*right);
                }
                Inst::AssertStart(target) => {
                    if position == 0 {
                        stack.push(*target);
                    }
                }
                Inst::AssertEnd(target) => {
                    if position == len {
                        stack.push(*target);
                    }
                }
                Inst::Char(_, _) | Inst::Any(_) | Inst::Match => out.push(index),
            }
        }
    }
}

struct Compiler {
    insts: Vec<Inst>,
}

impl Compiler {
    fn push(&mut self, inst: Inst) -> usize {
        let index = self.insts.len();
        self.insts.push(inst);
        index
    }

    fn patch(&mut self, outs: &[Out], target: usize) {
        for out in outs {
            match &mut self.insts[out.index] {
                Inst::Char(_, next)
                | Inst::Any(next)
                | Inst::Jmp(next)
                | Inst::AssertStart(next)
                | Inst::AssertEnd(next) => *next = target,
                Inst::Split(first, second) => {
                    if out.slot == 0 {
                        *first = target;
                    } else {
                        *second = target;
                    }
                }
                Inst::Match => {}
            }
        }
    }

    fn compile(&mut self, expr: &Expr) -> Frag {
        match expr {
            Expr::Empty => {
                let index = self.push(Inst::Jmp(usize::MAX));
                Frag {
                    start: index,
                    outs: vec![Out { index, slot: 0 }],
                }
            }
            Expr::Literal(character) => {
                let index = self.push(Inst::Char(CharSet::literal(*character), usize::MAX));
                Frag {
                    start: index,
                    outs: vec![Out { index, slot: 0 }],
                }
            }
            Expr::Any => {
                let index = self.push(Inst::Any(usize::MAX));
                Frag {
                    start: index,
                    outs: vec![Out { index, slot: 0 }],
                }
            }
            Expr::Class(set) => {
                let index = self.push(Inst::Char(set.clone(), usize::MAX));
                Frag {
                    start: index,
                    outs: vec![Out { index, slot: 0 }],
                }
            }
            Expr::Start => {
                let index = self.push(Inst::AssertStart(usize::MAX));
                Frag {
                    start: index,
                    outs: vec![Out { index, slot: 0 }],
                }
            }
            Expr::End => {
                let index = self.push(Inst::AssertEnd(usize::MAX));
                Frag {
                    start: index,
                    outs: vec![Out { index, slot: 0 }],
                }
            }
            Expr::Seq(items) => {
                let mut iter = items.iter();
                let Some(first) = iter.next() else {
                    return self.compile(&Expr::Empty);
                };
                let mut frag = self.compile(first);
                for item in iter {
                    let next = self.compile(item);
                    self.patch(&frag.outs, next.start);
                    frag = Frag {
                        start: frag.start,
                        outs: next.outs,
                    };
                }
                frag
            }
            Expr::Alt(branches) => {
                let mut iter = branches.iter();
                let Some(first) = iter.next() else {
                    return self.compile(&Expr::Empty);
                };
                let mut frag = self.compile(first);
                for branch in iter {
                    let next = self.compile(branch);
                    let split = self.push(Inst::Split(frag.start, next.start));
                    let mut outs = frag.outs;
                    outs.extend(next.outs);
                    frag = Frag { start: split, outs };
                }
                frag
            }
            Expr::Repeat { expr, min, max } => match (min, max) {
                (0, None) => {
                    let inner = self.compile(expr);
                    let split = self.push(Inst::Split(inner.start, usize::MAX));
                    self.patch(&inner.outs, split);
                    Frag {
                        start: split,
                        outs: vec![Out {
                            index: split,
                            slot: 1,
                        }],
                    }
                }
                (1, None) => {
                    let inner = self.compile(expr);
                    let split = self.push(Inst::Split(inner.start, usize::MAX));
                    self.patch(&inner.outs, split);
                    Frag {
                        start: inner.start,
                        outs: vec![Out {
                            index: split,
                            slot: 1,
                        }],
                    }
                }
                (0, Some(1)) => {
                    let inner = self.compile(expr);
                    let split = self.push(Inst::Split(inner.start, usize::MAX));
                    let mut outs = inner.outs;
                    outs.push(Out {
                        index: split,
                        slot: 1,
                    });
                    Frag { start: split, outs }
                }
                _ => {
                    // 目前只接受 `*` / `+` / `?`；其它组合回落到目标本身，避免 panic。
                    self.compile(expr)
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("系统时间应晚于 UNIX_EPOCH")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("riman-search-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    fn write(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("创建父目录");
        }
        fs::write(path, content).expect("写测试文件");
    }

    #[test]
    fn literal_search_respects_case_scope_and_skips_directories() {
        let root = temp_dir("literal");
        write(
            &root.join("About/About.xml"),
            "<About><name>Vanilla Tools</name></About>",
        );
        write(
            &root.join("Languages/English/Keyed/Keys.xml"),
            "<Key>Vanilla Tools</Key>",
        );
        write(&root.join("Source/Code.cs"), "vanilla tools");
        write(&root.join("Textures/readme.xml"), "vanilla tools");

        let options = SearchOptions {
            query: "vanilla tools".to_string(),
            ..SearchOptions::default()
        };
        let report = search_files(
            &[SearchRoot {
                root_id: "mod-a".to_string(),
                root_name: "Tools".to_string(),
                path: root.clone(),
            }],
            &options,
        )
        .expect("搜索应成功");
        assert_eq!(report.results.len(), 1);
        let hit = &report.results[0];
        assert_eq!(hit.root_id, "mod-a");
        assert_eq!(hit.relative_path, "About/About.xml");
        assert_eq!(hit.file_name, "About.xml");
        assert_eq!(hit.line_number, 1);
        assert!(hit.preview.contains("Vanilla Tools"));
        assert!(!report.truncated);

        // 大小写敏感后大小写不一致不应命中。
        let sensitive = SearchOptions {
            query: "VANILLA TOOLS".to_string(),
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let report = search_files(
            &[SearchRoot {
                root_id: "mod-a".to_string(),
                root_name: "Tools".to_string(),
                path: root.clone(),
            }],
            &sensitive,
        )
        .expect("搜索应成功");
        assert!(report.results.is_empty());

        // 关闭跳过目录后可以搜到 Languages。
        let keep_all = SearchOptions {
            query: "Vanilla Tools".to_string(),
            skip_translations: false,
            ..SearchOptions::default()
        };
        let report = search_files(
            &[SearchRoot {
                root_id: "mod-a".to_string(),
                root_name: "Tools".to_string(),
                path: root.clone(),
            }],
            &keep_all,
        )
        .expect("搜索应成功");
        assert_eq!(report.results.len(), 2);

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn search_skips_binary_large_files_and_applies_limit() {
        let root = temp_dir("skip");
        fs::write(root.join("a_binary.xml"), b"needle\0binary").expect("写二进制");
        fs::write(
            root.join("b_large.xml"),
            format!("needle{}", "x".repeat(MAX_SEARCH_FILE_BYTES as usize)),
        )
        .expect("写大文件");
        write(&root.join("c1.xml"), "needle one");
        write(&root.join("c2.xml"), "needle two");
        write(&root.join("c3.xml"), "needle three");

        let options = SearchOptions {
            query: "needle".to_string(),
            limit: 2,
            ..SearchOptions::default()
        };
        let report = search_files(
            &[SearchRoot {
                root_id: "mod-b".to_string(),
                root_name: "B".to_string(),
                path: root.clone(),
            }],
            &options,
        )
        .expect("搜索应成功");
        assert_eq!(report.results.len(), 2);
        assert!(report.truncated);
        assert!(report.skipped_files >= 1);

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn regex_subset_supports_classes_quantifiers_groups_and_anchors() {
        let matcher = Matcher::new(r"<[^>]+>", true, true).expect("标签正则");
        assert!(matcher.is_match("<name>RimWorld</name>"));
        assert!(!matcher.is_match("plain text"));

        let version = Regex::compile(r"\d+\.\d+", true).expect("版本正则");
        assert!(version.is_match("version 1.5"));
        assert!(!version.is_match("version one"));

        let anchored =
            Regex::compile(r"^<packageId>([A-Za-z0-9_.]+)</packageId>$", true).expect("锚点正则");
        assert!(anchored.is_match("<packageId>author.mod</packageId>"));
        assert!(!anchored.is_match("x <packageId>author.mod</packageId>"));

        let alt = Regex::compile(r"foo|bar", true).expect("选择正则");
        assert!(alt.is_match("xxbarxx"));
        assert!(!alt.is_match("baz"));

        let folded = Matcher::new(r"vanilla", false, true).expect("不区分大小写正则");
        assert!(folded.is_match("VANILLA tools"));
    }

    #[test]
    fn invalid_regex_or_empty_query_is_rejected() {
        assert!(matches!(
            search_files(&[], &SearchOptions::default()),
            Err(SearchError::EmptyQuery)
        ));
        let invalid = SearchOptions {
            query: "(".to_string(),
            use_regex: true,
            ..SearchOptions::default()
        };
        assert!(matches!(
            search_files(&[], &invalid),
            Err(SearchError::InvalidPattern(_))
        ));
        let bad_class = SearchOptions {
            query: "[abc".to_string(),
            use_regex: true,
            ..SearchOptions::default()
        };
        assert!(matches!(
            search_files(&[], &bad_class),
            Err(SearchError::InvalidPattern(_))
        ));
    }

    #[test]
    fn preview_is_scrubbed_and_truncated_after_scrubbing() {
        let line = format!(
            "loading C:\\Users\\zhou\\AppData\\LocalLow\\RimWorld\\Player.log {}",
            "x".repeat(MAX_PREVIEW_CHARS * 2)
        );
        let preview = build_preview(&line);
        assert!(!preview.contains("zhou"), "预览不应泄露用户路径：{preview}");
        assert!(preview.contains("<path>"));
        assert!(preview.chars().count() <= MAX_PREVIEW_CHARS);
        assert!(preview.ends_with('…'));
    }

    #[test]
    fn parallel_search_sorts_by_root_order_then_relative_path_and_stops_at_limit() {
        let first = temp_dir("order-first");
        let second = temp_dir("order-second");
        write(&second.join("z.xml"), "needle second-z");
        write(&first.join("b.xml"), "needle first-b");
        write(&first.join("a.xml"), "needle first-a");
        write(&first.join("Dir/d.xml"), "needle first-d");
        write(&first.join("Dir/c.xml"), "needle first-c");
        write(&second.join("a.xml"), "needle second-a");

        let roots = vec![
            SearchRoot {
                root_id: "root-first".to_string(),
                root_name: "First".to_string(),
                path: first.clone(),
            },
            SearchRoot {
                root_id: "root-second".to_string(),
                root_name: "Second".to_string(),
                path: second.clone(),
            },
        ];
        let options = SearchOptions {
            query: "needle".to_string(),
            ..SearchOptions::default()
        };
        let report = search_files(&roots, &options).expect("搜索应成功");
        let order: Vec<(&str, &str)> = report
            .results
            .iter()
            .map(|hit| (hit.root_id.as_str(), hit.relative_path.as_str()))
            .collect();
        assert_eq!(
            order,
            vec![
                ("root-first", "Dir/c.xml"),
                ("root-first", "Dir/d.xml"),
                ("root-first", "a.xml"),
                ("root-first", "b.xml"),
                ("root-second", "a.xml"),
                ("root-second", "z.xml"),
            ]
        );
        assert!(!report.truncated);
        assert_eq!(report.scanned_files, 6);

        // limit 命中后截断：只保留排序最前的 2 条，且未消费的文件不计入扫描统计。
        let limited = SearchOptions {
            limit: 2,
            ..options
        };
        let report = search_files(&roots, &limited).expect("搜索应成功");
        assert_eq!(report.results.len(), 2);
        assert_eq!(report.results[0].relative_path, "Dir/c.xml");
        assert_eq!(report.results[1].relative_path, "Dir/d.xml");
        assert!(report.truncated);
        assert_eq!(report.scanned_files, 2);

        fs::remove_dir_all(&first).ok();
        fs::remove_dir_all(&second).ok();
    }

    #[test]
    fn relative_path_uses_forward_slashes() {
        let root = Path::new("C:/mods/Test");
        let file = root.join("About").join("About.xml");
        assert_eq!(relative_path(root, &file), "About/About.xml");
    }
}
