//! 大库流式读写（ADR 0004 P2、S0004 §8）。
//!
//! 50 MB 以上的 `steamDB.json` 不能先整份读成 `Value` 再合并：那样内存里同时存在
//! 「旧库 DOM + 补丁 DOM + 合并结果」，峰值是文件的三倍。这里按条目流式处理：
//!
//! - 输入用 `serde_json::Deserializer::from_reader`，逐条解析 `database` 的条目；
//! - 每条与补丁合并后立刻写进同目录临时文件，写完再 rename（[`crate::fs::atomic_write_with`]）；
//! - 顶层只保留 `version` 与少量未知字段，不随库大小增长。
//!
//! 语义与 [`super::merge::update_json_file`] 一致（合并、修剪、键序、未知字段保留），
//! 由 `db_large.rs` 里的等价性用例逐字节比对。损坏到 `database` 不是对象的库不猜，
//! 直接报错让用户先修——静默覆盖比报错更难查。

use std::collections::HashSet;
use std::fmt;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Cursor, Read, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::Error as _;
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use serde_json::ser::PrettyFormatter;

use super::error::{DbError, DbResult};
use super::merge::{MergeOptions, merge_value};
use super::model::{OrderedMap, SteamDb, SteamDbEntry};

/// 流式更新里表示「已经写入 / 已合并」的统计，供 CLI 与日志使用。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpdateOutcome {
    /// 写回后的条目数。
    pub entries: usize,
    /// 补丁里存在、旧库里也存在的条目数。
    pub updated: usize,
    /// 只存在于补丁里的新增条目数。
    pub added: usize,
}

/// 流式扫描的结果。`verify` 用它替代整库反序列化。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SteamDbScan {
    pub version: i64,
    pub entries: usize,
}

/// 中断标记：visitor 内部出错时用它跳出 serde，真实错误放在 state 里。
const ABORT: &str = "rimsort-stream-abort";
const INDENT: &[u8] = b"    ";
/// 读缓冲：`serde_json` 的 `IoRead` 不做缓冲，不套 `BufReader` 会退化成按字节读文件。
const READ_BUFFER: usize = 64 * 1024;

fn io_error(path: &Path, source: io::Error) -> DbError {
    DbError::Core(crate::error::CoreError::io(path, source))
}

fn map_json_error(path: &Path, err: serde_json::Error) -> DbError {
    if err.is_io() {
        DbError::Core(crate::error::CoreError::io(path, io::Error::other(err)))
    } else {
        DbError::json(path, err.line(), err.column(), err.to_string())
    }
}

/// 打开文件并按需去掉 UTF-8 BOM / 解 gzip，返回可流式读取的 `Read`。
fn open_reader(path: &Path) -> DbResult<Box<dyn Read>> {
    let mut file =
        File::open(path).map_err(|err| DbError::Core(crate::error::CoreError::io(path, err)))?;
    let mut head = [0u8; 3];
    let mut filled = 0;
    while filled < head.len() {
        match file.read(&mut head[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(io_error(path, err)),
        }
    }

    if filled >= 2 && head[..2] == [0x1f, 0x8b] {
        let source = Cursor::new(head[..filled].to_vec()).chain(file);
        let decoder = flate2::read::GzDecoder::new(source);
        return Ok(Box::new(BufReader::with_capacity(READ_BUFFER, decoder)));
    }

    let mut rest = head[..filled].to_vec();
    if rest.starts_with(&[0xef, 0xbb, 0xbf]) {
        rest.drain(..3);
    }
    let source = Cursor::new(rest).chain(file);
    Ok(Box::new(BufReader::with_capacity(READ_BUFFER, source)))
}

fn write_indent<W: Write>(out: &mut W, width: usize) -> io::Result<()> {
    let mut left = width;
    while left > 0 {
        let chunk = left.min(INDENT.len());
        out.write_all(&INDENT[..chunk])?;
        left -= chunk;
    }
    Ok(())
}

/// 带缩进控制的 JSON 输出。只负责拼「结构」，值的序列化交给 `serde_json`。
struct JsonOut<W: Write> {
    out: W,
}

impl<W: Write> JsonOut<W> {
    fn new(out: W) -> Self {
        Self { out }
    }

    fn member_key(&mut self, indent: usize, key: &str, first: bool) -> io::Result<()> {
        self.out.write_all(if first { b"\n" } else { b",\n" })?;
        write_indent(&mut self.out, indent)?;
        serde_json::to_writer(&mut self.out, key).map_err(io::Error::other)?;
        self.out.write_all(b": ")
    }

    fn scalar<T: Serialize + ?Sized>(&mut self, value: &T) -> io::Result<()> {
        serde_json::to_writer(&mut self.out, value).map_err(io::Error::other)
    }

    /// 按当前缩进输出一个完整值：首行紧跟在 `": "` 后，续行整体右移 `indent`。
    fn value(&mut self, value: &Value, indent: usize) -> io::Result<()> {
        let mut indented = IndentWriter {
            out: &mut self.out,
            indent,
        };
        let formatter = PrettyFormatter::with_indent(INDENT);
        let mut serializer = serde_json::Serializer::with_formatter(&mut indented, formatter);
        value.serialize(&mut serializer).map_err(io::Error::other)
    }
}

/// 把 `serde_json` 自己的换行缩进整体右移：每遇到一个 `\n` 就补 `indent` 个空格。
struct IndentWriter<'a, W: Write> {
    out: &'a mut W,
    indent: usize,
}

impl<W: Write> Write for IndentWriter<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut rest = buf;
        while let Some(position) = rest.iter().position(|byte| *byte == b'\n') {
            self.out.write_all(&rest[..=position])?;
            write_indent(self.out, self.indent)?;
            rest = &rest[position + 1..];
        }
        if !rest.is_empty() {
            self.out.write_all(rest)?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

impl<W: Write> Write for JsonOut<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.out.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

fn serialize_entries(patch: &SteamDb) -> DbResult<OrderedMap<Value>> {
    let mut map = OrderedMap::with_capacity(patch.database.len());
    for (key, entry) in &patch.database {
        let value = serde_json::to_value(entry).map_err(|err| DbError::Serialize {
            message: err.to_string(),
        })?;
        map.insert(key.clone(), value);
    }
    Ok(map)
}

struct UpdateState<'a, W: Write> {
    out: JsonOut<W>,
    path: PathBuf,
    patch: &'a SteamDb,
    patch_entries: OrderedMap<Value>,
    options: &'a MergeOptions,
    seen: HashSet<String>,
    top_seen: HashSet<String>,
    wrote_version: bool,
    wrote_database: bool,
    top_members: usize,
    db_members: usize,
    entries: usize,
    updated: usize,
    added: usize,
    error: Option<DbError>,
}

impl<'a, W: Write> UpdateState<'a, W> {
    fn new(
        out: W,
        path: &Path,
        patch: &'a SteamDb,
        patch_entries: OrderedMap<Value>,
        options: &'a MergeOptions,
    ) -> Self {
        Self {
            out: JsonOut::new(out),
            path: path.to_path_buf(),
            patch,
            patch_entries,
            options,
            seen: HashSet::new(),
            top_seen: HashSet::new(),
            wrote_version: false,
            wrote_database: false,
            top_members: 0,
            db_members: 0,
            entries: 0,
            updated: 0,
            added: 0,
            error: None,
        }
    }

    fn finish_io(&mut self, result: io::Result<()>) -> Result<(), ()> {
        match result {
            Ok(()) => Ok(()),
            Err(err) => {
                self.error.get_or_insert_with(|| io_error(&self.path, err));
                Err(())
            }
        }
    }

    fn schema_fail(&mut self, message: &str) -> Result<(), ()> {
        self.error
            .get_or_insert_with(|| DbError::schema(&self.path, message));
        Err(())
    }

    fn is_prune_exception(&self, key: &str) -> bool {
        self.options.prune_exceptions.iter().any(|k| k == key)
    }

    fn is_purged(&self, key: &str) -> bool {
        self.options.purge_keys.iter().any(|k| k == key)
    }

    fn begin_root(&mut self) -> Result<(), ()> {
        let result = self.out.write_all(b"{");
        self.finish_io(result)
    }

    fn write_version(&mut self) -> Result<(), ()> {
        let result = (|| {
            self.out.member_key(4, "version", self.top_members == 0)?;
            self.top_members += 1;
            self.out.scalar(&self.patch.version)
        })();
        self.wrote_version = true;
        self.finish_io(result)
    }

    fn begin_database(&mut self) -> Result<(), ()> {
        let result = (|| {
            self.out.member_key(4, "database", self.top_members == 0)?;
            self.top_members += 1;
            self.out.write_all(b"{")
        })();
        self.db_members = 0;
        self.finish_io(result)
    }

    fn write_entry(&mut self, key: &str, value: &Value) -> Result<(), ()> {
        let result = (|| {
            self.out.member_key(8, key, self.db_members == 0)?;
            self.db_members += 1;
            self.out.value(value, 8)
        })();
        self.finish_io(result)
    }

    /// 合并一条已有条目；返回是否真正写入（空对象会被数据库层修剪掉）。
    fn merge_entry(&mut self, key: String, value: Value) -> Result<(), ()> {
        let mut value = value;
        let patched = self.patch_entries.contains_key(&key);
        if patched {
            if let Some(patch_value) = self.patch_entries.get(&key) {
                merge_value(&mut value, patch_value, self.options);
            }
            // 只记补丁键，避免为每条旧条目分配一个 HashSet 项。
            self.seen.insert(key.clone());
        }
        if value.as_object().is_some_and(|map| map.is_empty()) {
            return Ok(());
        }
        self.write_entry(&key, &value)?;
        self.entries += 1;
        if patched {
            self.updated += 1;
        }
        Ok(())
    }

    fn append_patch_only(&mut self) -> Result<(), ()> {
        let pending: Vec<(String, Value)> = self
            .patch_entries
            .iter()
            .filter(|(key, _)| !self.seen.contains(*key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        for (key, value) in pending {
            if value.as_object().is_some_and(|map| map.is_empty()) {
                continue;
            }
            self.write_entry(&key, &value)?;
            self.entries += 1;
            self.added += 1;
        }
        Ok(())
    }

    fn close_database(&mut self) -> Result<(), ()> {
        let result = if self.db_members == 0 {
            self.out.write_all(b"}")
        } else {
            self.out.write_all(b"\n    }")
        };
        self.wrote_database = true;
        self.finish_io(result)
    }

    fn finish_database(&mut self) -> Result<(), ()> {
        self.append_patch_only()?;
        self.close_database()
    }

    fn write_top_extra(&mut self, key: String, value: Value) -> Result<(), ()> {
        let mut value = value;
        if let Some(patch_value) = self.patch.extra.get(&key) {
            merge_value(&mut value, patch_value, self.options);
        }
        self.top_seen.insert(key.clone());
        if self.is_purged(&key) {
            return Ok(());
        }
        if value.as_object().is_some_and(|map| map.is_empty()) && !self.is_prune_exception(&key) {
            return Ok(());
        }
        let result = (|| {
            self.out.member_key(4, &key, self.top_members == 0)?;
            self.top_members += 1;
            self.out.value(&value, 4)
        })();
        self.finish_io(result)
    }

    fn append_top_extras(&mut self) -> Result<(), ()> {
        let pending: Vec<(String, Value)> = self
            .patch
            .extra
            .iter()
            .filter(|(key, _)| !self.top_seen.contains(*key) && !self.is_purged(key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        for (key, value) in pending {
            if value.as_object().is_some_and(|map| map.is_empty()) && !self.is_prune_exception(&key)
            {
                continue;
            }
            let result = (|| {
                self.out.member_key(4, &key, self.top_members == 0)?;
                self.top_members += 1;
                self.out.value(&value, 4)
            })();
            self.finish_io(result)?;
        }
        Ok(())
    }

    fn write_database_from_patch(&mut self) -> Result<(), ()> {
        self.begin_database()?;
        let pending: Vec<(String, Value)> = self
            .patch_entries
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        for (key, value) in pending {
            if value.as_object().is_some_and(|map| map.is_empty()) {
                continue;
            }
            self.write_entry(&key, &value)?;
            self.entries += 1;
            self.added += 1;
            self.seen.insert(key);
        }
        self.close_database()
    }

    fn finish_root(&mut self) -> Result<(), ()> {
        if !self.wrote_version {
            self.write_version()?;
        }
        if !self.wrote_database {
            self.write_database_from_patch()?;
        }
        self.append_top_extras()?;
        let result = if self.top_members == 0 {
            self.out.write_all(b"}\n")
        } else {
            self.out.write_all(b"\n}\n")
        };
        self.finish_io(result)
    }

    fn outcome(&self) -> UpdateOutcome {
        UpdateOutcome {
            entries: self.entries,
            updated: self.updated,
            added: self.added,
        }
    }
}

struct UpdateTopVisitor<'s, 'a, W: Write> {
    state: &'s mut UpdateState<'a, W>,
}

impl<'de, 's, 'a, W: Write> Visitor<'de> for UpdateTopVisitor<'s, 'a, W> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("steamDB 顶层对象")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let state = self.state;
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "version" => {
                    let _: IgnoredAny = map.next_value()?;
                    if state.write_version().is_err() {
                        return Err(A::Error::custom(ABORT));
                    }
                }
                "database" => {
                    map.next_value_seed(UpdateDatabaseSeed { state })?;
                    state.wrote_database = true;
                }
                _ => {
                    let value: Value = map.next_value()?;
                    if state.write_top_extra(key, value).is_err() {
                        return Err(A::Error::custom(ABORT));
                    }
                }
            }
        }
        if state.finish_root().is_err() {
            return Err(A::Error::custom(ABORT));
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        let _ = self.state.schema_fail("steamDB 顶层必须是对象");
        Err(A::Error::custom(ABORT))
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<(), E> {
        let _ = self.state.schema_fail("steamDB 顶层必须是对象");
        Err(E::custom(ABORT))
    }

    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<(), E> {
        let _ = self.state.schema_fail("steamDB 顶层必须是对象");
        Err(E::custom(ABORT))
    }

    fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<(), E> {
        let _ = self.state.schema_fail("steamDB 顶层必须是对象");
        Err(E::custom(ABORT))
    }

    fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<(), E> {
        let _ = self.state.schema_fail("steamDB 顶层必须是对象");
        Err(E::custom(ABORT))
    }

    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<(), E> {
        let _ = self.state.schema_fail("steamDB 顶层必须是对象");
        Err(E::custom(ABORT))
    }

    fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<(), E> {
        let _ = self.state.schema_fail("steamDB 顶层必须是对象");
        Err(E::custom(ABORT))
    }

    fn visit_string<E: serde::de::Error>(self, _: String) -> Result<(), E> {
        let _ = self.state.schema_fail("steamDB 顶层必须是对象");
        Err(E::custom(ABORT))
    }
}

struct UpdateDatabaseSeed<'s, 'a, W: Write> {
    state: &'s mut UpdateState<'a, W>,
}

impl<'de, 's, 'a, W: Write> DeserializeSeed<'de> for UpdateDatabaseSeed<'s, 'a, W> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_map(UpdateDatabaseVisitor { state: self.state })
    }
}

struct UpdateDatabaseVisitor<'s, 'a, W: Write> {
    state: &'s mut UpdateState<'a, W>,
}

impl<'de, 's, 'a, W: Write> Visitor<'de> for UpdateDatabaseVisitor<'s, 'a, W> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("steamDB 的 database 对象")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let state = self.state;
        if state.begin_database().is_err() {
            return Err(A::Error::custom(ABORT));
        }
        while let Some((key, value)) = map.next_entry::<String, Value>()? {
            if state.merge_entry(key, value).is_err() {
                return Err(A::Error::custom(ABORT));
            }
        }
        if state.finish_database().is_err() {
            return Err(A::Error::custom(ABORT));
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        let _ = self.state.schema_fail("database 必须是对象");
        Err(A::Error::custom(ABORT))
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<(), E> {
        let _ = self.state.schema_fail("database 必须是对象");
        Err(E::custom(ABORT))
    }

    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<(), E> {
        let _ = self.state.schema_fail("database 必须是对象");
        Err(E::custom(ABORT))
    }

    fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<(), E> {
        let _ = self.state.schema_fail("database 必须是对象");
        Err(E::custom(ABORT))
    }

    fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<(), E> {
        let _ = self.state.schema_fail("database 必须是对象");
        Err(E::custom(ABORT))
    }

    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<(), E> {
        let _ = self.state.schema_fail("database 必须是对象");
        Err(E::custom(ABORT))
    }

    fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<(), E> {
        let _ = self.state.schema_fail("database 必须是对象");
        Err(E::custom(ABORT))
    }

    fn visit_string<E: serde::de::Error>(self, _: String) -> Result<(), E> {
        let _ = self.state.schema_fail("database 必须是对象");
        Err(E::custom(ABORT))
    }
}

/// 流式更新 `steamDB.json`：读旧库 → 按条目合并补丁 → 原子替换。
///
/// 文件不存在时直接写入补丁，等价于全量新建。
pub fn update_steam_db(
    path: &Path,
    patch: &SteamDb,
    options: &MergeOptions,
) -> DbResult<UpdateOutcome> {
    if !path.exists() {
        super::write::save_steam_db(path, patch)?;
        return Ok(UpdateOutcome {
            entries: patch.len(),
            updated: 0,
            added: patch.len(),
        });
    }

    let mut patch_entries = Some(serialize_entries(patch)?);
    let mut reader = open_reader(path)?;
    let mut outcome = UpdateOutcome::default();
    let mut failure: Option<DbError> = None;

    let written = crate::fs::atomic_write_with(path, |file| {
        let entries = patch_entries.take().expect("补丁条目只取一次");
        let mut state = UpdateState::new(
            BufWriter::with_capacity(READ_BUFFER, file),
            path,
            patch,
            entries,
            options,
        );
        if state.begin_root().is_err() {
            failure = state.error.take();
            return Err(io::Error::other("stream aborted"));
        }
        let mut deserializer = serde_json::Deserializer::from_reader(&mut reader);
        match deserializer.deserialize_map(UpdateTopVisitor { state: &mut state }) {
            Ok(()) => {
                if let Err(err) = state.out.flush() {
                    failure = Some(io_error(path, err));
                    return Err(io::Error::other("stream aborted"));
                }
                outcome = state.outcome();
                Ok(())
            }
            Err(err) => {
                failure = Some(
                    state
                        .error
                        .take()
                        .unwrap_or_else(|| map_json_error(path, err)),
                );
                Err(io::Error::other("stream aborted"))
            }
        }
    });

    if let Some(err) = failure {
        return Err(err);
    }
    written.map_err(DbError::Core)?;
    Ok(outcome)
}

struct ScanState<F> {
    on_entry: F,
    version: i64,
    entries: usize,
    error: Option<DbError>,
}

/// 流式遍历 `steamDB.json` 的条目（只读）。`verify` 用它在 50 MB 库上做体检。
pub fn for_each_steam_entry<F>(path: &Path, on_entry: F) -> DbResult<SteamDbScan>
where
    F: FnMut(&str, SteamDbEntry) -> DbResult<()>,
{
    let mut reader = open_reader(path)?;
    let mut state = ScanState {
        on_entry,
        version: 0,
        entries: 0,
        error: None,
    };
    let mut deserializer = serde_json::Deserializer::from_reader(&mut reader);
    let parsed = deserializer.deserialize_map(ScanTopVisitor { state: &mut state });
    if let Some(err) = state.error.take() {
        return Err(err);
    }
    parsed.map_err(|err| map_json_error(path, err))?;
    Ok(SteamDbScan {
        version: state.version,
        entries: state.entries,
    })
}

struct ScanTopVisitor<'s, F> {
    state: &'s mut ScanState<F>,
}

impl<'de, 's, F> Visitor<'de> for ScanTopVisitor<'s, F>
where
    F: FnMut(&str, SteamDbEntry) -> DbResult<()>,
{
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("steamDB 顶层对象")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let state = self.state;
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "version" => state.version = map.next_value::<i64>()?,
                "database" => map.next_value_seed(ScanDatabaseSeed { state })?,
                _ => {
                    let _: IgnoredAny = map.next_value()?;
                }
            }
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        self.state
            .error
            .get_or_insert_with(|| DbError::schema("steamDB.json", "steamDB 顶层必须是对象"));
        Err(A::Error::custom(ABORT))
    }
}

struct ScanDatabaseSeed<'s, F> {
    state: &'s mut ScanState<F>,
}

impl<'de, 's, F> DeserializeSeed<'de> for ScanDatabaseSeed<'s, F>
where
    F: FnMut(&str, SteamDbEntry) -> DbResult<()>,
{
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_map(ScanDatabaseVisitor { state: self.state })
    }
}

struct ScanDatabaseVisitor<'s, F> {
    state: &'s mut ScanState<F>,
}

impl<'de, 's, F> Visitor<'de> for ScanDatabaseVisitor<'s, F>
where
    F: FnMut(&str, SteamDbEntry) -> DbResult<()>,
{
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("steamDB 的 database 对象")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let state = self.state;
        while let Some((key, entry)) = map.next_entry::<String, SteamDbEntry>()? {
            state.entries += 1;
            if let Err(err) = (state.on_entry)(&key, entry) {
                state.error = Some(err);
                return Err(A::Error::custom(ABORT));
            }
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Err(A::Error::custom("database 必须是对象"))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-stream-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("时间")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("建目录");
        dir
    }

    fn write_json(path: &Path, text: &str) {
        let mut file = File::create(path).expect("建文件");
        file.write_all(text.as_bytes()).expect("写");
    }

    fn patch(json: Value) -> SteamDb {
        serde_json::from_value(json).expect("补丁")
    }

    #[test]
    fn update_is_byte_identical_to_bulk_merge() {
        let dir = temp_dir("parity");
        let original = dir.join("stream.json");
        let bulk = dir.join("bulk.json");
        let text = r#"{
    "version": 1,
    "database": {
        "111": {
            "packageId": "a.b",
            "name": "old",
            "hand": "kept",
            "tags": []
        },
        "222": {
            "packageId": "c.d",
            "empty": {}
        }
    },
    "extraTop": {
        "x": 1
    }
}"#;
        write_json(&original, text);
        write_json(&bulk, text);

        let patch = patch(json!({
            "version": 2,
            "database": {
                "111": {"name": "new", "url": "https://example.com"},
                "333": {"packageId": "e.f", "name": "added"}
            },
            "extraTop": {"y": 2}
        }));

        let outcome =
            update_steam_db(&original, &patch, &MergeOptions::db_builder()).expect("流式");
        assert_eq!(outcome.updated, 1);
        assert_eq!(outcome.added, 1);
        assert_eq!(outcome.entries, 3);

        let patch_value = serde_json::to_value(&patch).expect("补丁值");
        super::super::merge::update_json_file(&bulk, &patch_value, &MergeOptions::db_builder())
            .expect("批量");

        let streamed = std::fs::read(&original).expect("读流式");
        let expected = std::fs::read(&bulk).expect("读批量");
        assert_eq!(
            String::from_utf8_lossy(&streamed),
            String::from_utf8_lossy(&expected)
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_file_is_written_from_patch() {
        let dir = temp_dir("missing");
        let path = dir.join("steamDB.json");
        let patch = patch(json!({"version": 3, "database": {"1": {"packageId": "a.b"}}}));
        let outcome = update_steam_db(&path, &patch, &MergeOptions::db_builder()).expect("写");
        assert_eq!(outcome.added, 1);
        let text = std::fs::read_to_string(&path).expect("读");
        assert!(text.contains("\"packageId\": \"a.b\""));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn non_object_database_reports_schema_error() {
        let dir = temp_dir("schema");
        let path = dir.join("steamDB.json");
        write_json(&path, r#"{"version": 1, "database": []}"#);
        let patch = patch(json!({"version": 2, "database": {"1": {"packageId": "a.b"}}}));
        let err = update_steam_db(&path, &patch, &MergeOptions::db_builder()).expect_err("应报错");
        assert_eq!(err.kind(), "parse_error");
        // 旧文件不能被半写内容破坏
        assert_eq!(
            std::fs::read_to_string(&path).expect("读"),
            r#"{"version": 1, "database": []}"#
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn scan_yields_entries_and_version() {
        let dir = temp_dir("scan");
        let path = dir.join("steamDB.json");
        write_json(
            &path,
            r#"{"version": 7, "database": {"1": {"packageId": "a.b"}, "2": {"appid": true}}}"#,
        );
        let mut keys = Vec::new();
        let scan = for_each_steam_entry(&path, |key, entry| {
            keys.push((key.to_string(), entry.display_package_id().to_string()));
            Ok(())
        })
        .expect("扫描");
        assert_eq!(scan.version, 7);
        assert_eq!(scan.entries, 2);
        assert_eq!(
            keys,
            vec![
                ("1".to_string(), "a.b".to_string()),
                ("2".to_string(), String::new())
            ]
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
