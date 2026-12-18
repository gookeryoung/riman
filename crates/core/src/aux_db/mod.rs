//! 辅助库 `aux.db`（ADR 0004 D6 / D7、S0004 §5）。
//!
//! 这是用户本机数据：颜色、标签、备注、ACF 时间。三张表的名字、列名与类型必须与
//! Python 版（SQLAlchemy 建表）逐列一致，才能直接打开旧文件、也能被 Python 版读回。
//!
//! 读取时不假设列类型：SQLAlchemy 的 `DateTime` 在 SQLite 里是**文本**，
//! 布尔可能是 `0/1` 也可能是 `'true'/'false'`。类型假设一旦写死，用户的旧库就会读不出来。
//!
//! 并发按 ADR 0004 D7：进程内单写者（`Mutex<Connection>`）+ WAL，不做连接池。

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};

use crate::db::{DbError, DbResult};

/// `auxiliary_metadata` 的列（顺序即 Python 版的建表顺序，S0004 §5）。
const AUX_COLUMNS: &[&str] = &[
    "path",
    "type",
    "published_file_id",
    "acf_time_touched",
    "acf_time_updated",
    "external_time_created",
    "external_time_updated",
    "user_notes",
    "color_hex",
    "ignore_warnings",
    "outdated",
    "db_time_touched",
];

/// 缺列时补列的定义。`path` 是主键，不可能缺。
const AUX_COLUMN_DEFS: &[(&str, &str)] = &[
    ("type", "VARCHAR NOT NULL DEFAULT 'Unknown'"),
    ("published_file_id", "VARCHAR"),
    ("acf_time_touched", "INTEGER NOT NULL DEFAULT -1"),
    ("acf_time_updated", "INTEGER NOT NULL DEFAULT -1"),
    ("external_time_created", "INTEGER NOT NULL DEFAULT -1"),
    ("external_time_updated", "INTEGER NOT NULL DEFAULT -1"),
    ("user_notes", "VARCHAR NOT NULL DEFAULT ''"),
    ("color_hex", "VARCHAR"),
    ("ignore_warnings", "BOOLEAN NOT NULL DEFAULT 0"),
    ("outdated", "BOOLEAN NOT NULL DEFAULT 0"),
    ("db_time_touched", "DATETIME"),
];

/// 新建行时的默认值；`path` 绑 `?1`，目标列绑 `?2`。
const AUX_DEFAULTS: &[(&str, &str)] = &[
    ("path", "?1"),
    ("type", "'Unknown'"),
    ("published_file_id", "NULL"),
    ("acf_time_touched", "-1"),
    ("acf_time_updated", "-1"),
    ("external_time_created", "-1"),
    ("external_time_updated", "-1"),
    ("user_notes", "''"),
    ("color_hex", "NULL"),
    ("ignore_warnings", "0"),
    ("outdated", "0"),
    ("db_time_touched", "datetime('now')"),
];

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS auxiliary_metadata (
    path VARCHAR NOT NULL,
    type VARCHAR NOT NULL,
    published_file_id VARCHAR,
    acf_time_touched INTEGER NOT NULL,
    acf_time_updated INTEGER NOT NULL,
    external_time_created INTEGER NOT NULL,
    external_time_updated INTEGER NOT NULL,
    user_notes VARCHAR NOT NULL,
    color_hex VARCHAR,
    ignore_warnings BOOLEAN NOT NULL,
    outdated BOOLEAN NOT NULL,
    db_time_touched DATETIME,
    PRIMARY KEY (path)
);
CREATE TABLE IF NOT EXISTS mod_tags (
    id INTEGER NOT NULL,
    tag VARCHAR NOT NULL,
    PRIMARY KEY (id),
    UNIQUE (tag)
);
CREATE TABLE IF NOT EXISTS tags_table (
    left_id INTEGER,
    right_id INTEGER,
    FOREIGN KEY(left_id) REFERENCES auxiliary_metadata (path),
    FOREIGN KEY(right_id) REFERENCES mod_tags (id)
);
CREATE TABLE IF NOT EXISTS github_mods (
    id INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT,
    owner_repo VARCHAR NOT NULL,
    mod_path VARCHAR NOT NULL,
    installed_version VARCHAR NOT NULL,
    installed_asset_name VARCHAR,
    installed_commit_sha VARCHAR,
    auto_update BOOLEAN NOT NULL DEFAULT 0,
    created_at DATETIME,
    updated_at DATETIME,
    UNIQUE (owner_repo, mod_path),
    FOREIGN KEY(mod_path) REFERENCES auxiliary_metadata (path)
);
CREATE TABLE IF NOT EXISTS mod_groups (
    id INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT,
    name VARCHAR NOT NULL UNIQUE,
    color_hex VARCHAR,
    sort_order INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS mod_group_members (
    path VARCHAR NOT NULL PRIMARY KEY,
    group_id INTEGER NOT NULL,
    FOREIGN KEY(path) REFERENCES auxiliary_metadata (path),
    FOREIGN KEY(group_id) REFERENCES mod_groups (id)
);
CREATE TABLE IF NOT EXISTS mod_links (
    link_id INTEGER NOT NULL,
    path VARCHAR NOT NULL PRIMARY KEY,
    FOREIGN KEY(path) REFERENCES auxiliary_metadata (path)
);
CREATE INDEX IF NOT EXISTS idx_mod_group_members_group ON mod_group_members (group_id);
CREATE INDEX IF NOT EXISTS idx_mod_links_link ON mod_links (link_id);
CREATE TABLE IF NOT EXISTS load_time_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    launch_id TEXT NOT NULL UNIQUE,
    captured_at INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    mod_count INTEGER NOT NULL,
    mod_ids_json TEXT NOT NULL
);
"#;

/// `mod_groups` 一行（ADR 0031）：用户自定义分组，单属、有序、可带颜色。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModGroup {
    pub id: i64,
    pub name: String,
    pub color_hex: Option<String>,
    pub sort_order: i64,
}

/// `github_mods` 一行（ADR 0028）：按 GitHub Release 跟踪的模组。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubModEntry {
    pub id: i64,
    pub owner_repo: String,
    pub mod_path: String,
    pub installed_version: String,
    pub installed_asset_name: Option<String>,
    pub installed_commit_sha: Option<String>,
    pub auto_update: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

/// 一行辅助数据。字段与列一一对应；`db_time_touched` 保留原始文本（可能是 SQLAlchemy 的时间格式）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuxEntry {
    pub path: String,
    pub mod_type: String,
    pub published_file_id: Option<String>,
    pub acf_time_touched: i64,
    pub acf_time_updated: i64,
    pub external_time_created: i64,
    pub external_time_updated: i64,
    pub user_notes: String,
    pub color_hex: Option<String>,
    pub ignore_warnings: bool,
    pub outdated: bool,
    pub db_time_touched: Option<String>,
}

impl Default for AuxEntry {
    fn default() -> Self {
        Self {
            path: String::new(),
            mod_type: "Unknown".to_string(),
            published_file_id: None,
            acf_time_touched: -1,
            acf_time_updated: -1,
            external_time_created: -1,
            external_time_updated: -1,
            user_notes: String::new(),
            color_hex: None,
            ignore_warnings: false,
            outdated: false,
            db_time_touched: None,
        }
    }
}

impl AuxEntry {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            ..Self::default()
        }
    }
}

/// 打开着的 `aux.db`。Drop 时关闭连接。
#[derive(Debug)]
pub struct AuxStore {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl AuxStore {
    /// 读写打开；不存在时按 Python 版的表结构新建。
    pub fn open(path: impl AsRef<Path>) -> DbResult<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .map_err(|source| DbError::Core(crate::error::CoreError::io(parent, source)))?;
        }
        let conn = Connection::open(&path).map_err(|err| DbError::sqlite(&path, &err))?;
        Self::configure(&conn, &path, true)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path,
        })
    }

    /// 只读打开：迁移前的体检、与 Python 版互读校验都走这个入口，不建表也不改文件。
    pub fn open_read_only(path: impl AsRef<Path>) -> DbResult<Self> {
        let path = path.as_ref().to_path_buf();
        let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|err| DbError::sqlite(&path, &err))?;
        Self::configure(&conn, &path, false)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path,
        })
    }

    fn configure(conn: &Connection, path: &Path, writable: bool) -> DbResult<()> {
        conn.busy_timeout(Duration::from_secs(5))
            .map_err(|err| DbError::sqlite(path, &err))?;
        // WAL：读不阻塞写、写不阻塞读。只读打开时跳过（会写 -wal 文件）。
        if writable {
            // 旧文件可能是别的 journal 模式；切不过来不算致命，继续用现有模式。
            let _ = conn.execute_batch("PRAGMA journal_mode=WAL;");
            conn.execute_batch("PRAGMA foreign_keys=ON;")
                .map_err(|err| DbError::sqlite(path, &err))?;
            conn.execute_batch(SCHEMA)
                .map_err(|err| DbError::sqlite(path, &err))?;
            ensure_columns(
                conn,
                path,
                "auxiliary_metadata",
                AUX_COLUMNS,
                AUX_COLUMN_DEFS,
            )?;
        } else {
            conn.execute_batch("PRAGMA foreign_keys=ON;")
                .map_err(|err| DbError::sqlite(path, &err))?;
        }
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn conn(&self) -> DbResult<MutexGuard<'_, Connection>> {
        self.conn.lock().map_err(|_| DbError::Schema {
            path: self.path.clone(),
            message: "SQLite 连接锁已中毒（持锁线程 panic）".to_string(),
        })
    }

    pub fn get(&self, mod_path: &str) -> DbResult<Option<AuxEntry>> {
        let conn = self.conn()?;
        let sql = format!(
            "SELECT {} FROM auxiliary_metadata WHERE path = ?1",
            AUX_COLUMNS.join(", ")
        );
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let mut rows = stmt
            .query(params![mod_path])
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        match rows
            .next()
            .map_err(|err| DbError::sqlite(&self.path, &err))?
        {
            Some(row) => Ok(Some(
                read_entry(row).map_err(|err| DbError::sqlite(&self.path, &err))?,
            )),
            None => Ok(None),
        }
    }

    /// 取一行；没有就按默认值建一行再返回。
    pub fn get_or_create(&self, mod_path: &str) -> DbResult<AuxEntry> {
        self.ensure_row(mod_path)?;
        self.get(mod_path)?
            .ok_or_else(|| DbError::schema(&self.path, "刚插入的行读不回来"))
    }

    /// 删除模组的 aux 记录、标签关联与不再被引用的标签（对齐 Python 版
    /// `metadata_db_controller.delete`）。返回是否确实删除了 `auxiliary_metadata` 行。
    pub fn delete(&self, mod_path: &str) -> DbResult<bool> {
        let conn = self.conn()?;
        conn.execute(
            "DELETE FROM tags_table WHERE left_id = ?1",
            params![mod_path],
        )
        .map_err(|err| DbError::sqlite(&self.path, &err))?;
        // 先删依赖 auxiliary_metadata 的 GitHub 跟踪行，避免外键约束阻断主行删除（ADR 0028）。
        conn.execute(
            "DELETE FROM github_mods WHERE mod_path = ?1",
            params![mod_path],
        )
        .map_err(|err| DbError::sqlite(&self.path, &err))?;
        // 分组归属与联动成员同样挂在 auxiliary_metadata 外键下（ADR 0031）。
        conn.execute(
            "DELETE FROM mod_group_members WHERE path = ?1",
            params![mod_path],
        )
        .map_err(|err| DbError::sqlite(&self.path, &err))?;
        conn.execute("DELETE FROM mod_links WHERE path = ?1", params![mod_path])
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let removed = conn
            .execute(
                "DELETE FROM auxiliary_metadata WHERE path = ?1",
                params![mod_path],
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        conn.execute(
            "DELETE FROM mod_tags WHERE id NOT IN (SELECT right_id FROM tags_table)",
            [],
        )
        .map_err(|err| DbError::sqlite(&self.path, &err))?;
        cleanup_singleton_links(&conn, &self.path)?;
        Ok(removed > 0)
    }

    // ---- 分组（ADR 0031）----

    /// 全部分组，按 `sort_order, id` 排序。
    pub fn groups(&self) -> DbResult<Vec<ModGroup>> {
        let conn = self.conn()?;
        read_groups(&conn, &self.path)
    }

    /// 新建分组；`sort_order` 取当前最大值 + 1。名称 / 颜色合法性由调用方校验。
    pub fn create_group(&self, name: &str, color_hex: Option<&str>) -> DbResult<ModGroup> {
        let conn = self.conn()?;
        let next_order: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM mod_groups",
                [],
                |row| row.get(0),
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        conn.execute(
            "INSERT INTO mod_groups (name, color_hex, sort_order) VALUES (?1, ?2, ?3)",
            params![name, color_hex, next_order],
        )
        .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let id = conn.last_insert_rowid();
        Ok(ModGroup {
            id,
            name: name.to_string(),
            color_hex: color_hex.map(str::to_string),
            sort_order: next_order,
        })
    }

    /// 改名称 / 颜色；`color_hex` 外层 `None` = 不改，`Some(None)` = 清空。分组不存在返回 `None`。
    pub fn update_group(
        &self,
        id: i64,
        name: Option<&str>,
        color_hex: Option<Option<&str>>,
    ) -> DbResult<Option<ModGroup>> {
        let conn = self.conn()?;
        if let Some(name) = name {
            conn.execute(
                "UPDATE mod_groups SET name = ?2 WHERE id = ?1",
                params![id, name],
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        }
        if let Some(color) = color_hex {
            conn.execute(
                "UPDATE mod_groups SET color_hex = ?2 WHERE id = ?1",
                params![id, color],
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        }
        let mut stmt = conn
            .prepare("SELECT id, name, color_hex, sort_order FROM mod_groups WHERE id = ?1")
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let mut rows = stmt
            .query(params![id])
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        match rows
            .next()
            .map_err(|err| DbError::sqlite(&self.path, &err))?
        {
            Some(row) => Ok(Some(
                read_group(row).map_err(|err| DbError::sqlite(&self.path, &err))?,
            )),
            None => Ok(None),
        }
    }

    /// 删除分组及其成员归属（成员变未分组）；分组不存在返回 `false`。
    pub fn delete_group(&self, id: i64) -> DbResult<bool> {
        let mut conn = self.conn()?;
        let tx = conn
            .transaction()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        tx.execute(
            "DELETE FROM mod_group_members WHERE group_id = ?1",
            params![id],
        )
        .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let removed = tx
            .execute("DELETE FROM mod_groups WHERE id = ?1", params![id])
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        tx.commit()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(removed > 0)
    }

    /// 按 `ids` 顺序重排 `sort_order = 0..n-1`；未在 `ids` 里的现存组按原相对顺序追加在后。
    pub fn reorder_groups(&self, ids: &[i64]) -> DbResult<Vec<ModGroup>> {
        let mut conn = self.conn()?;
        let existing = read_groups(&conn, &self.path)?;
        let mut final_ids: Vec<i64> = Vec::with_capacity(existing.len());
        for id in ids {
            if existing.iter().any(|group| group.id == *id) && !final_ids.contains(id) {
                final_ids.push(*id);
            }
        }
        for group in &existing {
            if !final_ids.contains(&group.id) {
                final_ids.push(group.id);
            }
        }
        let tx = conn
            .transaction()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        for (index, id) in final_ids.iter().enumerate() {
            tx.execute(
                "UPDATE mod_groups SET sort_order = ?2 WHERE id = ?1",
                params![id, i64::try_from(index).unwrap_or(i64::MAX)],
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        }
        tx.commit()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        read_groups(&conn, &self.path)
    }

    /// 批量设组：`group_id = Some(id)` 逐路径写入（已有归属则改）；`None` 删除归属（幂等）。
    /// 返回处理的不同路径数。分组不存在或路径为空时返回领域错误。
    pub fn set_mod_group(&self, mod_paths: &[String], group_id: Option<i64>) -> DbResult<usize> {
        let mut paths: Vec<&str> = Vec::with_capacity(mod_paths.len());
        for path in mod_paths {
            let path = path.as_str();
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        if paths.is_empty() {
            return Ok(0);
        }
        for path in &paths {
            self.ensure_row(path)?;
        }
        let mut conn = self.conn()?;
        if let Some(group_id) = group_id {
            let exists: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM mod_groups WHERE id = ?1)",
                    params![group_id],
                    |row| row.get(0),
                )
                .map_err(|err| DbError::sqlite(&self.path, &err))?;
            if !exists {
                return Err(DbError::schema(
                    &self.path,
                    format!("没有 id = {group_id} 的分组"),
                ));
            }
        }
        let tx = conn
            .transaction()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        for path in &paths {
            match group_id {
                Some(group_id) => {
                    tx.execute(
                        "INSERT INTO mod_group_members (path, group_id) VALUES (?1, ?2)
                         ON CONFLICT(path) DO UPDATE SET group_id = excluded.group_id",
                        params![path, group_id],
                    )
                    .map_err(|err| DbError::sqlite(&self.path, &err))?;
                }
                None => {
                    tx.execute(
                        "DELETE FROM mod_group_members WHERE path = ?1",
                        params![path],
                    )
                    .map_err(|err| DbError::sqlite(&self.path, &err))?;
                }
            }
        }
        tx.commit()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(paths.len())
    }

    /// 全部分组归属：`(path, group_id)`。
    pub fn group_memberships(&self) -> DbResult<Vec<(String, i64)>> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare("SELECT path, group_id FROM mod_group_members ORDER BY path")
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|err| DbError::sqlite(&self.path, &err))?);
        }
        Ok(out)
    }

    // ---- 联动（ADR 0031）----

    /// 全部联动成员：`(path, link_id)`，按 `link_id, path`。
    pub fn mod_links(&self) -> DbResult<Vec<(String, i64)>> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare("SELECT path, link_id FROM mod_links ORDER BY link_id, path")
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|err| DbError::sqlite(&self.path, &err))?);
        }
        Ok(out)
    }

    /// 把一组路径合并成同一个联动集：已有联动成员并入同一集合（取最小的既有 `link_id`），
    /// 否则新建。去重后少于 2 个路径返回领域错误。返回该 `link_id`。
    pub fn link_mods(&self, mod_paths: &[String]) -> DbResult<i64> {
        let mut paths: Vec<&str> = Vec::with_capacity(mod_paths.len());
        for path in mod_paths {
            let path = path.as_str();
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        if paths.len() < 2 {
            return Err(DbError::schema(&self.path, "联动集至少需要 2 个模组"));
        }
        for path in &paths {
            self.ensure_row(path)?;
        }
        let mut conn = self.conn()?;
        let tx = conn
            .transaction()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let mut existing: Vec<i64> = Vec::new();
        for path in &paths {
            let mut stmt = tx
                .prepare("SELECT link_id FROM mod_links WHERE path = ?1")
                .map_err(|err| DbError::sqlite(&self.path, &err))?;
            let mut rows = stmt
                .query(params![path])
                .map_err(|err| DbError::sqlite(&self.path, &err))?;
            if let Some(row) = rows
                .next()
                .map_err(|err| DbError::sqlite(&self.path, &err))?
            {
                let id: i64 = row
                    .get(0)
                    .map_err(|err| DbError::sqlite(&self.path, &err))?;
                if !existing.contains(&id) {
                    existing.push(id);
                }
            }
        }
        let link_id = match existing.iter().min() {
            Some(id) => *id,
            None => tx
                .query_row(
                    "SELECT COALESCE(MAX(link_id), 0) + 1 FROM mod_links",
                    [],
                    |row| row.get(0),
                )
                .map_err(|err| DbError::sqlite(&self.path, &err))?,
        };
        for path in &paths {
            tx.execute(
                "INSERT INTO mod_links (link_id, path) VALUES (?1, ?2)
                 ON CONFLICT(path) DO UPDATE SET link_id = excluded.link_id",
                params![link_id, path],
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        }
        cleanup_singleton_links(&tx, &self.path)?;
        tx.commit()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(link_id)
    }

    /// 解除所选路径的联动；返回删除的成员行数。不足 2 个成员的集合自动清除。
    pub fn unlink_mods(&self, mod_paths: &[String]) -> DbResult<usize> {
        let mut conn = self.conn()?;
        let tx = conn
            .transaction()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let mut removed = 0usize;
        for path in mod_paths {
            removed += tx
                .execute("DELETE FROM mod_links WHERE path = ?1", params![path])
                .map_err(|err| DbError::sqlite(&self.path, &err))?;
        }
        cleanup_singleton_links(&tx, &self.path)?;
        tx.commit()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(removed)
    }

    // ---- GitHub Release 模组跟踪（ADR 0028）----

    /// 列出全部 GitHub Release 跟踪行，按仓库与 id 排序。
    pub fn github_mods(&self) -> DbResult<Vec<GitHubModEntry>> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, owner_repo, mod_path, installed_version, installed_asset_name,
                        installed_commit_sha, auto_update, created_at, updated_at
                 FROM github_mods ORDER BY owner_repo, id",
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let mut rows = stmt
            .query([])
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let mut out = Vec::new();
        while let Some(row) = rows
            .next()
            .map_err(|err| DbError::sqlite(&self.path, &err))?
        {
            out.push(read_github_mod(row).map_err(|err| DbError::sqlite(&self.path, &err))?);
        }
        Ok(out)
    }

    /// 按模组路径查跟踪行；一个模组只应有一条。
    pub fn github_mod_by_path(&self, mod_path: &str) -> DbResult<Option<GitHubModEntry>> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, owner_repo, mod_path, installed_version, installed_asset_name,
                        installed_commit_sha, auto_update, created_at, updated_at
                 FROM github_mods WHERE mod_path = ?1 ORDER BY id LIMIT 1",
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let mut rows = stmt
            .query(params![mod_path])
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        match rows
            .next()
            .map_err(|err| DbError::sqlite(&self.path, &err))?
        {
            Some(row) => Ok(Some(
                read_github_mod(row).map_err(|err| DbError::sqlite(&self.path, &err))?,
            )),
            None => Ok(None),
        }
    }

    /// 写入或更新一条跟踪记录；先确保 `auxiliary_metadata` 行存在（外键兼容旧库）。
    pub fn upsert_github_mod(
        &self,
        owner_repo: &str,
        mod_path: &str,
        installed_version: &str,
        installed_asset_name: Option<&str>,
        installed_commit_sha: Option<&str>,
    ) -> DbResult<()> {
        self.ensure_row(mod_path)?;
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO github_mods (
                owner_repo, mod_path, installed_version, installed_asset_name,
                installed_commit_sha, auto_update, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, 0, datetime('now'), datetime('now'))
             ON CONFLICT(owner_repo, mod_path) DO UPDATE SET
                installed_version = excluded.installed_version,
                installed_asset_name = excluded.installed_asset_name,
                installed_commit_sha = excluded.installed_commit_sha,
                updated_at = datetime('now')",
            params![
                owner_repo,
                mod_path,
                installed_version,
                installed_asset_name,
                installed_commit_sha
            ],
        )
        .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(())
    }

    /// 更新 `auto_update` 开关；没有该跟踪行时返回 `false`。
    pub fn set_github_mod_auto_update(&self, mod_path: &str, auto_update: bool) -> DbResult<bool> {
        let conn = self.conn()?;
        let changed = conn
            .execute(
                "UPDATE github_mods SET auto_update = ?2, updated_at = datetime('now')
                 WHERE mod_path = ?1",
                params![mod_path, i64::from(auto_update)],
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(changed > 0)
    }

    /// 删除某模组的跟踪行；返回删除行数。
    pub fn delete_github_mod_by_path(&self, mod_path: &str) -> DbResult<usize> {
        let conn = self.conn()?;
        conn.execute(
            "DELETE FROM github_mods WHERE mod_path = ?1",
            params![mod_path],
        )
        .map_err(|err| DbError::sqlite(&self.path, &err))
    }

    pub fn upsert(&self, entry: &AuxEntry) -> DbResult<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO auxiliary_metadata (
                path, type, published_file_id, acf_time_touched, acf_time_updated,
                external_time_created, external_time_updated, user_notes, color_hex,
                ignore_warnings, outdated, db_time_touched
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, datetime('now'))
             ON CONFLICT(path) DO UPDATE SET
                type = excluded.type,
                published_file_id = excluded.published_file_id,
                acf_time_touched = excluded.acf_time_touched,
                acf_time_updated = excluded.acf_time_updated,
                external_time_created = excluded.external_time_created,
                external_time_updated = excluded.external_time_updated,
                user_notes = excluded.user_notes,
                color_hex = excluded.color_hex,
                ignore_warnings = excluded.ignore_warnings,
                outdated = excluded.outdated,
                db_time_touched = datetime('now')",
            params![
                entry.path,
                entry.mod_type,
                entry.published_file_id,
                entry.acf_time_touched,
                entry.acf_time_updated,
                entry.external_time_created,
                entry.external_time_updated,
                entry.user_notes,
                entry.color_hex,
                entry.ignore_warnings as i64,
                entry.outdated as i64,
            ],
        )
        .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(())
    }

    /// `color_hex = None` 表示恢复主题默认色（与 Python 版的 `NULL` 语义一致）。
    pub fn set_color(&self, mod_path: &str, color_hex: Option<&str>) -> DbResult<()> {
        self.upsert_field(mod_path, "color_hex", color_hex.map(|v| v.to_string()))
    }

    pub fn set_notes(&self, mod_path: &str, notes: &str) -> DbResult<()> {
        self.upsert_field(mod_path, "user_notes", Some(notes.to_string()))
    }

    pub fn set_ignore_warnings(&self, mod_path: &str, ignore: bool) -> DbResult<()> {
        self.upsert_int_field(mod_path, "ignore_warnings", i64::from(ignore))
    }

    pub fn set_outdated(&self, mod_path: &str, outdated: bool) -> DbResult<()> {
        self.upsert_int_field(mod_path, "outdated", i64::from(outdated))
    }

    pub fn set_acf_times(&self, mod_path: &str, touched: i64, updated: i64) -> DbResult<()> {
        self.ensure_row(mod_path)?;
        let conn = self.conn()?;
        conn.execute(
            "UPDATE auxiliary_metadata
                SET acf_time_touched = ?2, acf_time_updated = ?3, db_time_touched = datetime('now')
              WHERE path = ?1",
            params![mod_path, touched, updated],
        )
        .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(())
    }

    pub fn set_external_times(&self, mod_path: &str, created: i64, updated: i64) -> DbResult<()> {
        self.ensure_row(mod_path)?;
        let conn = self.conn()?;
        conn.execute(
            "UPDATE auxiliary_metadata
                SET external_time_created = ?2, external_time_updated = ?3,
                    db_time_touched = datetime('now')
              WHERE path = ?1",
            params![mod_path, created, updated],
        )
        .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(())
    }

    pub fn tags(&self, mod_path: &str) -> DbResult<Vec<String>> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT t.tag FROM mod_tags t
                   JOIN tags_table tt ON tt.right_id = t.id
                  WHERE tt.left_id = ?1
                  ORDER BY t.tag",
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let rows = stmt
            .query_map(params![mod_path], |row| row.get::<_, String>(0))
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        collect_rows(rows, &self.path)
    }

    pub fn all_tags(&self) -> DbResult<Vec<String>> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare("SELECT tag FROM mod_tags ORDER BY tag")
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        collect_rows(rows, &self.path)
    }

    /// 追加标签：先规范化（去空白、小写、去重），已存在的不重复插入。
    pub fn add_tags(&self, mod_path: &str, tags: &[String]) -> DbResult<()> {
        let normalized = normalize_tags(tags);
        if normalized.is_empty() {
            return Ok(());
        }
        self.ensure_row(mod_path)?;
        let mut conn = self.conn()?;
        let tx = conn
            .transaction()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        for tag in &normalized {
            tx.execute(
                "INSERT OR IGNORE INTO mod_tags (tag) VALUES (?1)",
                params![tag],
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
            let tag_id: i64 = tx
                .query_row(
                    "SELECT id FROM mod_tags WHERE tag = ?1",
                    params![tag],
                    |row| row.get(0),
                )
                .map_err(|err| DbError::sqlite(&self.path, &err))?;
            tx.execute(
                "INSERT INTO tags_table (left_id, right_id)
                 SELECT ?1, ?2
                  WHERE NOT EXISTS (
                        SELECT 1 FROM tags_table WHERE left_id = ?1 AND right_id = ?2
                  )",
                params![mod_path, tag_id],
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        }
        tx.commit()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(())
    }

    pub fn replace_tags(&self, mod_path: &str, tags: &[String]) -> DbResult<()> {
        self.ensure_row(mod_path)?;
        {
            let conn = self.conn()?;
            conn.execute(
                "DELETE FROM tags_table WHERE left_id = ?1",
                params![mod_path],
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        }
        self.add_tags(mod_path, tags)
    }

    pub fn remove_tags(&self, mod_path: &str) -> DbResult<()> {
        let conn = self.conn()?;
        conn.execute(
            "DELETE FROM tags_table WHERE left_id = ?1",
            params![mod_path],
        )
        .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(())
    }

    /// 清理没有任何模组引用的标签。返回删除的条数。
    pub fn cleanup_unused_tags(&self) -> DbResult<usize> {
        let conn = self.conn()?;
        conn.execute(
            "DELETE FROM mod_tags WHERE id NOT IN (SELECT right_id FROM tags_table)",
            [],
        )
        .map_err(|err| DbError::sqlite(&self.path, &err))
    }

    /// 全量标签引用：`(tag, mod_path)`，按 `tag, path`。供标签管理与计数（ADR 0032 D7）。
    pub fn tag_refs(&self) -> DbResult<Vec<(String, String)>> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT t.tag, tt.left_id FROM mod_tags t
                   JOIN tags_table tt ON tt.right_id = t.id
                  ORDER BY t.tag, tt.left_id",
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|err| DbError::sqlite(&self.path, &err))?);
        }
        Ok(out)
    }

    /// 重命名标签（`to` 按 `normalize_tags` 去空白转小写）；目标已存在时合并引用并去重。
    /// 返回原先挂在 `from` 下的引用数；`from` 不存在、规范化后为空或与 `to` 相同都返回 0。
    pub fn rename_tag(&self, from: &str, to: &str) -> DbResult<usize> {
        let from = normalize_tags(&[from.to_string()]);
        let to = normalize_tags(&[to.to_string()]);
        let (Some(from), Some(to)) = (from.first(), to.first()) else {
            return Ok(0);
        };
        if from == to {
            return Ok(0);
        }
        let mut conn = self.conn()?;
        let tx = conn
            .transaction()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let from_id: Option<i64> = tx
            .query_row(
                "SELECT id FROM mod_tags WHERE tag = ?1",
                params![from],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let Some(from_id) = from_id else {
            return Ok(0);
        };
        let affected: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM tags_table WHERE right_id = ?1",
                params![from_id],
                |row| row.get(0),
            )
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let to_id: Option<i64> = tx
            .query_row(
                "SELECT id FROM mod_tags WHERE tag = ?1",
                params![to],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        match to_id {
            Some(to_id) => {
                tx.execute(
                    "INSERT INTO tags_table (left_id, right_id)
                     SELECT tt.left_id, ?2 FROM tags_table tt
                      WHERE tt.right_id = ?1
                        AND NOT EXISTS (
                              SELECT 1 FROM tags_table other
                               WHERE other.left_id = tt.left_id AND other.right_id = ?2
                        )",
                    params![from_id, to_id],
                )
                .map_err(|err| DbError::sqlite(&self.path, &err))?;
                tx.execute(
                    "DELETE FROM tags_table WHERE right_id = ?1",
                    params![from_id],
                )
                .map_err(|err| DbError::sqlite(&self.path, &err))?;
                tx.execute("DELETE FROM mod_tags WHERE id = ?1", params![from_id])
                    .map_err(|err| DbError::sqlite(&self.path, &err))?;
            }
            None => {
                tx.execute(
                    "UPDATE mod_tags SET tag = ?2 WHERE id = ?1",
                    params![from_id, to],
                )
                .map_err(|err| DbError::sqlite(&self.path, &err))?;
            }
        }
        tx.commit()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(usize::try_from(affected).unwrap_or(0))
    }

    /// 删除标签及其全部模组引用；返回删除的引用数。
    pub fn delete_tag(&self, tag: &str) -> DbResult<usize> {
        let normalized = normalize_tags(&[tag.to_string()]);
        let Some(tag) = normalized.first() else {
            return Ok(0);
        };
        let mut conn = self.conn()?;
        let tx = conn
            .transaction()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let id: Option<i64> = tx
            .query_row(
                "SELECT id FROM mod_tags WHERE tag = ?1",
                params![tag],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        let Some(id) = id else {
            return Ok(0);
        };
        let affected = tx
            .execute("DELETE FROM tags_table WHERE right_id = ?1", params![id])
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        tx.execute("DELETE FROM mod_tags WHERE id = ?1", params![id])
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        tx.commit()
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(affected)
    }

    /// 写入一条加载耗时记录；`launch_id` 已存在时返回 `false`（幂等）。
    ///
    /// 同一事务内保留最近 [`LOAD_TIME_RETENTION`] 条，提交即原子（ADR 0042 D8 / H9）。
    pub fn insert_load_time(&self, entry: &crate::load_time::LoadTimeInsert) -> DbResult<bool> {
        let mod_ids_json =
            serde_json::to_string(&entry.mod_ids).map_err(|error| DbError::Serialize {
                message: error.to_string(),
            })?;
        let mut conn = self.conn()?;
        let tx = conn
            .transaction()
            .map_err(|error| DbError::sqlite(&self.path, &error))?;
        let inserted = tx
            .execute(
                "INSERT OR IGNORE INTO load_time_history \
                 (launch_id, captured_at, duration_ms, mod_count, mod_ids_json) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    entry.launch_id,
                    entry.captured_at,
                    entry.duration_ms,
                    entry.mod_count,
                    mod_ids_json,
                ],
            )
            .map_err(|error| DbError::sqlite(&self.path, &error))?
            > 0;
        if inserted {
            tx.execute(
                "DELETE FROM load_time_history \
                 WHERE id < (SELECT COALESCE(MAX(id), 0) - ?1 FROM load_time_history)",
                params![crate::load_time::LOAD_TIME_RETENTION as i64 - 1],
            )
            .map_err(|error| DbError::sqlite(&self.path, &error))?;
        }
        tx.commit()
            .map_err(|error| DbError::sqlite(&self.path, &error))?;
        Ok(inserted)
    }

    /// 最近 `limit` 条加载耗时记录（按 `id` 升序返回）；只读库缺表时回落空列表。
    pub fn load_time_history(
        &self,
        limit: usize,
    ) -> DbResult<Vec<crate::load_time::LoadTimeEntry>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let conn = self.conn()?;
        if !aux_table_exists(&conn, &self.path, "load_time_history")? {
            return Ok(Vec::new());
        }
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut stmt = conn
            .prepare(
                "SELECT id, captured_at, duration_ms, mod_count, mod_ids_json \
                 FROM load_time_history ORDER BY id DESC LIMIT ?1",
            )
            .map_err(|error| DbError::sqlite(&self.path, &error))?;
        let rows = stmt
            .query_map(params![limit], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })
            .map_err(|error| DbError::sqlite(&self.path, &error))?;
        let mut entries = Vec::new();
        for row in rows {
            let (id, captured_at, duration_ms, mod_count, mod_ids_json) =
                row.map_err(|error| DbError::sqlite(&self.path, &error))?;
            let Ok(mod_ids) = serde_json::from_str::<Vec<String>>(&mod_ids_json) else {
                tracing::warn!(id, "加载耗时记录的 mod_ids_json 无法解析，已跳过");
                continue;
            };
            entries.push(crate::load_time::LoadTimeEntry {
                id,
                captured_at,
                duration_ms,
                mod_count,
                mod_ids,
            });
        }
        entries.reverse();
        Ok(entries)
    }

    fn ensure_row(&self, mod_path: &str) -> DbResult<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT OR IGNORE INTO auxiliary_metadata (
                path, type, acf_time_touched, acf_time_updated,
                external_time_created, external_time_updated, user_notes,
                ignore_warnings, outdated, db_time_touched
             ) VALUES (?1, 'Unknown', -1, -1, -1, -1, '', 0, 0, datetime('now'))",
            params![mod_path],
        )
        .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(())
    }

    /// 只改一列；列名写死在本文件的常量里，不接受外部拼接。
    fn upsert_field(&self, mod_path: &str, column: &str, value: Option<String>) -> DbResult<()> {
        self.upsert_value(
            mod_path,
            column,
            value
                .map(rusqlite::types::Value::Text)
                .unwrap_or(rusqlite::types::Value::Null),
        )
    }

    /// 布尔列按 0/1 写，与 SQLAlchemy 的 `Boolean` 落盘形式一致。
    fn upsert_int_field(&self, mod_path: &str, column: &str, value: i64) -> DbResult<()> {
        self.upsert_value(mod_path, column, rusqlite::types::Value::Integer(value))
    }

    /// 只改一列：新行按 Python 版默认值建，已有行只更新目标列。
    fn upsert_value(
        &self,
        mod_path: &str,
        column: &str,
        value: rusqlite::types::Value,
    ) -> DbResult<()> {
        debug_assert!(AUX_COLUMNS.contains(&column));
        // 目标列从默认值列表里剔除，否则同名列在 INSERT 里出现两次，
        // SQLite 会把值绑到第一个同名占位符上，写入看似成功却不生效。
        let mut columns = Vec::new();
        let mut values = Vec::new();
        for (name, default) in AUX_DEFAULTS {
            if *name == column {
                continue;
            }
            columns.push(*name);
            values.push(*default);
        }
        columns.push(column);
        values.push("?2");

        let sql = format!(
            "INSERT INTO auxiliary_metadata ({}) VALUES ({})
             ON CONFLICT(path) DO UPDATE SET {column} = excluded.{column},
                db_time_touched = datetime('now')",
            columns.join(", "),
            values.join(", ")
        );
        let conn = self.conn()?;
        conn.execute(&sql, params![mod_path, value])
            .map_err(|err| DbError::sqlite(&self.path, &err))?;
        Ok(())
    }
}

fn aux_table_exists(conn: &Connection, path: &Path, table: &str) -> DbResult<bool> {
    let exists = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![table],
            |_| Ok(()),
        )
        .optional()
        .map_err(|error| DbError::sqlite(path, &error))?;
    Ok(exists.is_some())
}

fn collect_rows(
    rows: rusqlite::MappedRows<'_, impl FnMut(&Row<'_>) -> rusqlite::Result<String>>,
    path: &Path,
) -> DbResult<Vec<String>> {
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|err| DbError::sqlite(path, &err))?);
    }
    Ok(out)
}

fn read_entry(row: &Row<'_>) -> rusqlite::Result<AuxEntry> {
    Ok(AuxEntry {
        path: read_string(row, 0)?.unwrap_or_default(),
        mod_type: read_string(row, 1)?.unwrap_or_else(|| "Unknown".to_string()),
        published_file_id: read_string(row, 2)?,
        acf_time_touched: read_time(row, 3)?,
        acf_time_updated: read_time(row, 4)?,
        external_time_created: read_time(row, 5)?,
        external_time_updated: read_time(row, 6)?,
        user_notes: read_string(row, 7)?.unwrap_or_default(),
        color_hex: read_string(row, 8)?,
        ignore_warnings: read_bool(row, 9)?,
        outdated: read_bool(row, 10)?,
        db_time_touched: read_string(row, 11)?,
    })
}

fn read_github_mod(row: &Row<'_>) -> rusqlite::Result<GitHubModEntry> {
    Ok(GitHubModEntry {
        id: row.get(0)?,
        owner_repo: read_string(row, 1)?.unwrap_or_default(),
        mod_path: read_string(row, 2)?.unwrap_or_default(),
        installed_version: read_string(row, 3)?.unwrap_or_default(),
        installed_asset_name: read_string(row, 4)?,
        installed_commit_sha: read_string(row, 5)?,
        auto_update: read_bool(row, 6)?,
        created_at: read_string(row, 7)?,
        updated_at: read_string(row, 8)?,
    })
}

fn read_group(row: &Row<'_>) -> rusqlite::Result<ModGroup> {
    Ok(ModGroup {
        id: row.get(0)?,
        name: read_string(row, 1)?.unwrap_or_default(),
        color_hex: read_string(row, 2)?,
        sort_order: row.get(3)?,
    })
}

fn read_groups(conn: &Connection, path: &Path) -> DbResult<Vec<ModGroup>> {
    let mut stmt = conn
        .prepare("SELECT id, name, color_hex, sort_order FROM mod_groups ORDER BY sort_order, id")
        .map_err(|err| DbError::sqlite(path, &err))?;
    let rows = stmt
        .query_map([], read_group)
        .map_err(|err| DbError::sqlite(path, &err))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|err| DbError::sqlite(path, &err))?);
    }
    Ok(out)
}

/// 联动集成员数恒 ≥ 2（ADR 0031 I2）：删除只剩 1 个成员的集合。
fn cleanup_singleton_links(conn: &Connection, path: &Path) -> DbResult<()> {
    conn.execute(
        "DELETE FROM mod_links WHERE link_id IN (
            SELECT link_id FROM mod_links GROUP BY link_id HAVING COUNT(*) < 2
        )",
        [],
    )
    .map_err(|err| DbError::sqlite(path, &err))?;
    Ok(())
}

fn read_string(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<String>> {
    Ok(match row.get_ref(index)? {
        ValueRef::Null => None,
        ValueRef::Text(text) => Some(String::from_utf8_lossy(text).into_owned()),
        ValueRef::Integer(number) => Some(number.to_string()),
        ValueRef::Real(number) => Some(number.to_string()),
        ValueRef::Blob(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
    })
}

/// 布尔列：SQLAlchemy 存 `0/1`，手工改过的库可能是 `true/false` 文本。
fn read_bool(row: &Row<'_>, index: usize) -> rusqlite::Result<bool> {
    Ok(match row.get_ref(index)? {
        ValueRef::Null => false,
        ValueRef::Integer(number) => number != 0,
        ValueRef::Real(number) => number != 0.0,
        ValueRef::Text(text) => {
            let text = String::from_utf8_lossy(text);
            matches!(
                text.trim().to_ascii_lowercase().as_str(),
                "true" | "1" | "yes"
            )
        }
        ValueRef::Blob(_) => false,
    })
}

/// 时间列：整数秒，或 SQLAlchemy 写入的 ISO 文本；读不出来按 `-1`，不报错（S0004 §5）。
fn read_time(row: &Row<'_>, index: usize) -> rusqlite::Result<i64> {
    Ok(match row.get_ref(index)? {
        ValueRef::Null => -1,
        ValueRef::Integer(number) => number,
        ValueRef::Real(number) => number as i64,
        ValueRef::Text(text) => parse_time(&String::from_utf8_lossy(text)).unwrap_or(-1),
        ValueRef::Blob(_) => -1,
    })
}

fn parse_time(text: &str) -> Option<i64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Ok(number) = text.parse::<i64>() {
        return Some(number);
    }
    parse_datetime(text)
}

/// 解析 `YYYY-MM-DD[ T]HH:MM:SS[.ffffff][Z]` 为 Unix 秒；小数与偏移忽略。
fn parse_datetime(text: &str) -> Option<i64> {
    let text = text.trim_end_matches('Z');
    let (date, time) = text.split_once([' ', 'T'])?;
    let mut date_parts = date.split('-');
    let year: i64 = date_parts.next()?.parse().ok()?;
    let month: u32 = date_parts.next()?.parse().ok()?;
    let day: u32 = date_parts.next()?.parse().ok()?;
    if date_parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    let mut time_parts = time.split(':');
    let hour: i64 = time_parts.next()?.parse().ok()?;
    let minute: i64 = time_parts.next()?.parse().ok()?;
    let seconds_text = time_parts.next()?;
    let seconds_text = seconds_text.split(['.', '+']).next()?;
    let second: i64 = seconds_text.parse().ok()?;
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) || !(0..=60).contains(&second) {
        return None;
    }

    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// Howard Hinnant 的 civil-from-days 逆运算；不引入日期库。
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = (i64::from(month) + 9) % 12;
    let day_of_year = (153 * month_prime + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut normalized: Vec<String> = tags
        .iter()
        .map(|tag| tag.trim().to_lowercase())
        .filter(|tag| !tag.is_empty())
        .collect();
    normalized.sort();
    normalized.dedup();
    normalized
}

/// 缺列补齐：只 `ALTER TABLE ADD COLUMN`，不重建表（ADR 0004「兼容与迁移」）。
fn ensure_columns(
    conn: &Connection,
    path: &Path,
    table: &str,
    expected: &[&str],
    definitions: &[(&str, &str)],
) -> DbResult<()> {
    let existing = table_columns(conn, path, table)?;
    for (column, definition) in definitions {
        if existing.iter().any(|name| name.as_str() == *column) {
            continue;
        }
        let sql = format!("ALTER TABLE {table} ADD COLUMN {column} {definition}");
        conn.execute_batch(&sql)
            .map_err(|err| DbError::sqlite(path, &err))?;
        tracing::info!(table, column = *column, "aux.db 缺列，已补齐");
    }
    debug_assert!(
        expected
            .iter()
            .all(|name| *name == "path" || definitions.iter().any(|(c, _)| c == name))
    );
    Ok(())
}

fn table_columns(conn: &Connection, path: &Path, table: &str) -> DbResult<Vec<String>> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|err| DbError::sqlite(path, &err))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|err| DbError::sqlite(path, &err))?;
    collect_rows(rows, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "riman-aux-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("时间")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("建目录");
        dir
    }

    #[test]
    fn recognizes_sqlalchemy_text_datetime_and_text_boolean() {
        assert_eq!(parse_time("1715795801"), Some(1_715_795_801));
        assert_eq!(parse_time("2024-05-15 20:36:41"), Some(1_715_805_401));
        assert_eq!(
            parse_time("2024-05-15T20:36:41.123456"),
            Some(1_715_805_401)
        );
        assert_eq!(parse_time("not a date"), None);
    }

    #[test]
    fn creates_schema_and_roundtrips_fields() {
        let dir = temp_dir("roundtrip");
        let store = AuxStore::open(dir.join("aux.db")).expect("打开");

        let mut entry = AuxEntry::new("/mods/a");
        entry.color_hex = Some("#ff0000".to_string());
        entry.user_notes = "备注".to_string();
        entry.acf_time_touched = 42;
        store.upsert(&entry).expect("写");

        let read = store.get("/mods/a").expect("读").expect("应有");
        assert_eq!(read.color_hex.as_deref(), Some("#ff0000"));
        assert_eq!(read.user_notes, "备注");
        assert_eq!(read.acf_time_touched, 42);
        assert!(read.db_time_touched.is_some());

        store.set_color("/mods/a", None).expect("清除颜色");
        assert!(
            store
                .get("/mods/a")
                .expect("读")
                .expect("应有")
                .color_hex
                .is_none()
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn tags_are_normalized_and_cleaned_up() {
        let dir = temp_dir("tags");
        let store = AuxStore::open(dir.join("aux.db")).expect("打开");

        store
            .add_tags(
                "/mods/a",
                &[" RimPy ".to_string(), "rimpy".to_string(), "UI".to_string()],
            )
            .expect("加标签");
        assert_eq!(store.tags("/mods/a").expect("读"), vec!["rimpy", "ui"]);

        store
            .replace_tags("/mods/a", &["core".to_string()])
            .expect("替换");
        assert_eq!(store.tags("/mods/a").expect("读"), vec!["core"]);
        assert_eq!(store.all_tags().expect("全部"), vec!["core", "rimpy", "ui"]);

        let removed = store.cleanup_unused_tags().expect("清理");
        assert_eq!(removed, 2);
        assert_eq!(store.all_tags().expect("全部"), vec!["core"]);

        store.remove_tags("/mods/a").expect("移除");
        assert!(store.tags("/mods/a").expect("读").is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_columns_are_added_without_rebuilding() {
        let dir = temp_dir("alter");
        let db_path = dir.join("aux.db");
        {
            let conn = Connection::open(&db_path).expect("建库");
            // 旧版表：缺 color_hex / user_notes / db_time_touched，布尔是文本。
            conn.execute_batch(
                "CREATE TABLE auxiliary_metadata (
                    path VARCHAR NOT NULL PRIMARY KEY,
                    type VARCHAR NOT NULL,
                    published_file_id VARCHAR,
                    acf_time_touched INTEGER NOT NULL,
                    acf_time_updated INTEGER NOT NULL,
                    external_time_created INTEGER NOT NULL,
                    external_time_updated INTEGER NOT NULL,
                    ignore_warnings BOOLEAN NOT NULL,
                    outdated BOOLEAN NOT NULL
                );
                INSERT INTO auxiliary_metadata VALUES
                    ('/mods/old', 'Local', NULL, 1, 2, 3, 4, 'true', 'false');",
            )
            .expect("旧表");
        }

        let store = AuxStore::open(&db_path).expect("打开");
        let entry = store.get("/mods/old").expect("读").expect("应有");
        assert_eq!(entry.mod_type, "Local");
        assert!(entry.ignore_warnings, "文本 true 应识别为 true");
        assert!(!entry.outdated);
        assert_eq!(entry.user_notes, "");
        assert!(entry.color_hex.is_none());

        store
            .set_color("/mods/old", Some("#00ff00"))
            .expect("补列后能写");
        assert_eq!(
            store
                .get("/mods/old")
                .expect("读")
                .expect("应有")
                .color_hex
                .as_deref(),
            Some("#00ff00")
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn github_mods_roundtrip_and_delete() {
        let dir = temp_dir("github-mods");
        let store = AuxStore::open(dir.join("aux.db")).expect("打开");

        assert!(store.github_mods().expect("列表").is_empty());
        store
            .upsert_github_mod(
                "Owner/Repo",
                "/mods/Repo",
                "v1.0.0",
                Some("Repo-1.0.0.zip"),
                None,
            )
            .expect("插入");
        store
            .upsert_github_mod("Owner/Repo", "/mods/Repo", "v1.1.0", None, Some("abc123"))
            .expect("更新");
        let rows = store.github_mods().expect("列表");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].installed_version, "v1.1.0");
        assert_eq!(rows[0].installed_asset_name, None);
        assert_eq!(rows[0].installed_commit_sha.as_deref(), Some("abc123"));
        assert!(!rows[0].auto_update);
        assert!(rows[0].created_at.is_some());
        assert!(rows[0].updated_at.is_some());
        assert!(
            store.get("/mods/Repo").expect("读 aux").is_some(),
            "写入跟踪行时应建立 auxiliary_metadata 行"
        );

        assert!(
            store
                .set_github_mod_auto_update("/mods/Repo", true)
                .expect("改")
        );
        assert!(
            store
                .github_mod_by_path("/mods/Repo")
                .expect("读")
                .expect("应有")
                .auto_update
        );
        assert!(
            !store
                .set_github_mod_auto_update("/mods/missing", true)
                .expect("改")
        );

        assert_eq!(
            store.delete_github_mod_by_path("/mods/Repo").expect("删"),
            1
        );
        assert!(store.github_mods().expect("列表").is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn read_only_open_does_not_modify_file() {
        let dir = temp_dir("readonly");
        let db_path = dir.join("aux.db");
        let store = AuxStore::open(&db_path).expect("建库");
        drop(store);
        let before = std::fs::metadata(&db_path).expect("元数据").len();

        let store = AuxStore::open_read_only(&db_path).expect("只读打开");
        assert!(store.get("/missing").expect("读").is_none());
        drop(store);

        let after = std::fs::metadata(&db_path).expect("元数据").len();
        assert_eq!(before, after);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn groups_crud_reorder_and_membership() {
        let dir = temp_dir("groups");
        let store = AuxStore::open(dir.join("aux.db")).expect("打开");

        assert!(store.groups().expect("列表").is_empty());
        let a = store.create_group("UI", Some("#4c9aff")).expect("建 A");
        let b = store.create_group("QoL", None).expect("建 B");
        assert_eq!((a.sort_order, b.sort_order), (0, 1));
        assert_eq!(a.color_hex.as_deref(), Some("#4c9aff"));
        assert!(b.color_hex.is_none());

        // 重名由 UNIQUE 约束拒绝（server 先校验转 400）。
        assert!(store.create_group("UI", None).is_err());

        let renamed = store
            .update_group(a.id, Some("界面"), Some(None))
            .expect("改名改色")
            .expect("应存在");
        assert_eq!(renamed.name, "界面");
        assert!(renamed.color_hex.is_none());
        assert!(
            store
                .update_group(999, Some("x"), None)
                .expect("改不存在")
                .is_none()
        );

        let reordered = store.reorder_groups(&[b.id]).expect("重排");
        assert_eq!(
            reordered.iter().map(|g| g.id).collect::<Vec<_>>(),
            vec![b.id, a.id]
        );
        // 未知 id 忽略；未列出的现存组追加在后。
        let reordered = store.reorder_groups(&[999, a.id]).expect("重排 2");
        assert_eq!(reordered[0].id, a.id);
        assert_eq!(reordered[1].id, b.id);

        // 批量设组 / 改属 / 清空。
        let paths = vec!["/mods/x".to_string(), "/mods/y".to_string()];
        assert_eq!(store.set_mod_group(&paths, Some(a.id)).expect("设组"), 2);
        assert_eq!(
            store.group_memberships().expect("归属"),
            vec![("/mods/x".to_string(), a.id), ("/mods/y".to_string(), a.id)]
        );
        let only_x = vec!["/mods/x".to_string()];
        assert_eq!(store.set_mod_group(&only_x, Some(b.id)).expect("改组"), 1);
        let groups = store.groups().expect("分组");
        assert_eq!(groups.len(), 2);
        // 重复路径去重；空列表返回 0。
        assert_eq!(
            store
                .set_mod_group(&["/mods/x".to_string(), "/mods/x".to_string()], Some(a.id))
                .expect("重复"),
            1
        );
        assert_eq!(store.set_mod_group(&[], Some(a.id)).expect("空列表"), 0);
        assert!(store.set_mod_group(&only_x, Some(999)).is_err());

        // 删除分组：成员归属解除，其他组不受影响。
        assert!(store.delete_group(a.id).expect("删组"));
        assert!(!store.delete_group(a.id).expect("再删"));
        let memberships = store.group_memberships().expect("归属");
        assert!(memberships.is_empty());

        // 删除模组同步删除归属。
        store.set_mod_group(&paths, Some(b.id)).expect("重新设组");
        assert!(store.delete("/mods/x").expect("删模组"));
        assert_eq!(
            store.group_memberships().expect("归属"),
            vec![("/mods/y".to_string(), b.id)]
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn links_merge_unlink_and_singleton_cleanup() {
        let dir = temp_dir("links");
        let store = AuxStore::open(dir.join("aux.db")).expect("打开");
        let paths = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();

        assert!(store.mod_links().expect("列表").is_empty());
        assert!(store.link_mods(&paths(&["/mods/a"])).is_err());

        let id1 = store
            .link_mods(&paths(&["/mods/a", "/mods/b"]))
            .expect("建联动");
        assert_eq!(
            store.mod_links().expect("列表"),
            vec![("/mods/a".to_string(), id1), ("/mods/b".to_string(), id1)]
        );

        // 新的集合：已有成员 b 把 c 并入既有集合 id1（取最小既有 link_id）。
        let merged = store
            .link_mods(&paths(&["/mods/b", "/mods/c"]))
            .expect("合并");
        assert_eq!(merged, id1);
        assert_eq!(store.mod_links().expect("列表").len(), 3);

        // 解除 a、b：剩余 c 单独一个 -> 整集清除。
        assert_eq!(
            store
                .unlink_mods(&paths(&["/mods/a", "/mods/b"]))
                .expect("解除"),
            2
        );
        assert!(store.mod_links().expect("列表").is_empty());

        // 删除模组后也会清理只剩 1 个成员的集合。
        let id2 = store
            .link_mods(&paths(&["/mods/a", "/mods/b"]))
            .expect("再建");
        assert!(id2 > 0);
        assert!(store.delete("/mods/a").expect("删模组"));
        assert!(store.mod_links().expect("列表").is_empty());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn tags_rename_merge_and_delete() {
        let dir = temp_dir("tag-admin");
        let store = AuxStore::open(dir.join("aux.db")).expect("打开");
        store
            .add_tags("/mods/a", &["UI".to_string(), "qol".to_string()])
            .expect("加标签");
        store
            .add_tags("/mods/b", &["ui".to_string()])
            .expect("加标签");
        assert_eq!(
            store.tag_refs().expect("引用"),
            vec![
                ("qol".to_string(), "/mods/a".to_string()),
                ("ui".to_string(), "/mods/a".to_string()),
                ("ui".to_string(), "/mods/b".to_string()),
            ]
        );

        // 改名到新名称：to 去空白转小写。
        assert_eq!(store.rename_tag("UI", "  界面 ").expect("改名"), 2);
        assert_eq!(
            store.tags("/mods/a").expect("标签"),
            vec!["qol".to_string(), "界面".to_string()]
        );
        // 与 to 相同 / 不存在 / 空名称：不生效。
        assert_eq!(store.rename_tag("界面", "界面").expect("同名"), 0);
        assert_eq!(store.rename_tag("missing", "x").expect("不存在"), 0);
        assert_eq!(store.rename_tag("界面", "  ").expect("空名称"), 0);

        // 合并到已存在标签：去重引用，原标签删除。
        store
            .add_tags("/mods/a", &["界面".to_string(), "视觉".to_string()])
            .expect("加标签");
        store
            .add_tags("/mods/c", &["视觉".to_string()])
            .expect("加标签");
        assert_eq!(store.rename_tag("界面", "视觉").expect("合并"), 2);
        assert_eq!(
            store.tags("/mods/a").expect("标签"),
            vec!["qol".to_string(), "视觉".to_string()]
        );
        assert_eq!(
            store.tags("/mods/b").expect("标签"),
            vec!["视觉".to_string()]
        );
        assert_eq!(
            store.tags("/mods/c").expect("标签"),
            vec!["视觉".to_string()]
        );
        assert!(
            store
                .all_tags()
                .expect("全部")
                .iter()
                .all(|tag| tag != "界面")
        );

        // 删除标签：引用一并清除，其他标签不受影响。
        assert_eq!(store.delete_tag("视觉").expect("删标签"), 3);
        assert_eq!(store.delete_tag("视觉").expect("再删"), 0);
        assert!(store.tags("/mods/a").expect("标签") == vec!["qol".to_string()]);
        assert!(store.tags("/mods/b").expect("标签").is_empty());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_time_history_is_idempotent_ordered_and_capped() {
        let dir = temp_dir("load-time-history");
        let store = AuxStore::open(dir.join("aux.db")).expect("打开");
        let entry = crate::load_time::LoadTimeInsert {
            launch_id: "a".repeat(64),
            captured_at: 1_700_000_000,
            duration_ms: 12_000,
            mod_count: 2,
            mod_ids: vec!["a".to_string(), "b".to_string()],
        };
        assert!(store.insert_load_time(&entry).expect("写入"));
        assert!(!store.insert_load_time(&entry).expect("重复写入"));
        let rows = store.load_time_history(50).expect("读取");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].duration_ms, 12_000);
        assert_eq!(rows[0].mod_ids, vec!["a".to_string(), "b".to_string()]);

        for index in 0..205_i64 {
            let insert = crate::load_time::LoadTimeInsert {
                launch_id: format!("{index:064x}"),
                captured_at: 1_700_000_100 + index,
                duration_ms: 10_000 + index,
                mod_count: 1,
                mod_ids: vec!["x".to_string()],
            };
            store.insert_load_time(&insert).expect("批量写入");
        }
        let all = store
            .load_time_history(crate::load_time::LOAD_TIME_RETENTION)
            .expect("全部读取");
        assert_eq!(all.len(), crate::load_time::LOAD_TIME_RETENTION);
        assert!(all.windows(2).all(|pair| pair[0].id < pair[1].id));
        let recent = store.load_time_history(3).expect("最近三条");
        assert_eq!(recent.len(), 3);
        assert!(recent[2].captured_at >= recent[0].captured_at);
        assert_eq!(all[0].captured_at, 1_700_000_105);
        assert!(all.iter().all(|row| row.captured_at != entry.captured_at));

        // 只读打开且旧库没有该表：返回空历史，不创建表、不报错。
        let legacy_path = dir.join("legacy.db");
        rusqlite::Connection::open(&legacy_path)
            .expect("建旧库")
            .execute_batch("CREATE TABLE auxiliary_metadata (mod_path TEXT PRIMARY KEY);")
            .expect("旧表");
        let readonly = AuxStore::open_read_only(&legacy_path).expect("只读打开");
        assert!(readonly.load_time_history(50).expect("旧库读取").is_empty());

        // 坏 mod_ids_json 行忽略，其余行正常返回。
        let corrupt_path = dir.join("corrupt.db");
        {
            let store = AuxStore::open(&corrupt_path).expect("打开");
            store
                .insert_load_time(&crate::load_time::LoadTimeInsert {
                    launch_id: "c".repeat(64),
                    captured_at: 100,
                    duration_ms: 5_000,
                    mod_count: 1,
                    mod_ids: vec!["ok".to_string()],
                })
                .expect("好行");
        }
        rusqlite::Connection::open(&corrupt_path)
            .expect("打开原库")
            .execute(
                "INSERT INTO load_time_history \
                 (launch_id, captured_at, duration_ms, mod_count, mod_ids_json) \
                 VALUES (?1, 101, 6000, 1, '{broken')",
                params!["d".repeat(64)],
            )
            .expect("坏行");
        let ro = AuxStore::open_read_only(&corrupt_path).expect("只读打开");
        let rows = ro.load_time_history(10).expect("读取容忍坏行");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].mod_ids, vec!["ok".to_string()]);

        std::fs::remove_dir_all(&dir).ok();
    }
}
