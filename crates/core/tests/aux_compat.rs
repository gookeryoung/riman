//! 与 Python 版 `aux.db` 互读（ADR 0004 P0 验收、S0004 §5）。
//!
//! 这里用 SQLAlchemy 的实际建表语句造一份「旧库」，再用 Rust 侧打开：
//! 列类型、文本时间、文本布尔三项都按真实落盘形态验证，不按理想类型假设。

mod db_support;

use db_support::TempDir;
use rimsort_core::aux_db::AuxStore;
use rusqlite::Connection;

const SQLALCHEMY_SCHEMA: &str = r#"
CREATE TABLE auxiliary_metadata (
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
CREATE TABLE mod_tags (
    id INTEGER NOT NULL,
    tag VARCHAR NOT NULL,
    PRIMARY KEY (id),
    UNIQUE (tag)
);
CREATE TABLE tags_table (
    left_id INTEGER,
    right_id INTEGER,
    FOREIGN KEY(left_id) REFERENCES auxiliary_metadata (path),
    FOREIGN KEY(right_id) REFERENCES mod_tags (id)
);
INSERT INTO auxiliary_metadata VALUES
    ('/mods/a', 'SteamWorkshop', '111', 10, 20, 30, 40, '备注', '#ff0000', 1, 0,
     '2024-05-15 20:36:41.000000'),
    ('/mods/b', 'Local', NULL, -1, -1, -1, -1, '', NULL, 'true', 'false', NULL);
INSERT INTO mod_tags (id, tag) VALUES (1, 'ui');
INSERT INTO tags_table (left_id, right_id) VALUES ('/mods/a', 1);
"#;

fn create_legacy_db(path: &std::path::Path) {
    let conn = Connection::open(path).expect("建库");
    conn.execute_batch(SQLALCHEMY_SCHEMA).expect("建表");
}

#[test]
fn opens_python_created_aux_db_and_reads_all_columns() {
    let temp = TempDir::new("aux-compat");
    let db_path = temp.join("aux.db");
    create_legacy_db(&db_path);

    let store = AuxStore::open(&db_path).expect("打开旧库");
    let entry = store.get("/mods/a").expect("读").expect("应有");
    assert_eq!(entry.mod_type, "SteamWorkshop");
    assert_eq!(entry.published_file_id.as_deref(), Some("111"));
    assert_eq!(entry.acf_time_touched, 10);
    assert_eq!(entry.acf_time_updated, 20);
    assert_eq!(entry.external_time_created, 30);
    assert_eq!(entry.external_time_updated, 40);
    assert_eq!(entry.user_notes, "备注");
    assert_eq!(entry.color_hex.as_deref(), Some("#ff0000"));
    assert!(entry.ignore_warnings);
    assert!(!entry.outdated);
    assert_eq!(
        entry.db_time_touched.as_deref(),
        Some("2024-05-15 20:36:41.000000")
    );
    assert_eq!(store.tags("/mods/a").expect("标签"), vec!["ui".to_string()]);

    // SQLAlchemy 的 Boolean 可能是文本 'true'/'false'。
    let text_bool = store.get("/mods/b").expect("读").expect("应有");
    assert!(text_bool.ignore_warnings);
    assert!(!text_bool.outdated);

    drop(store);

    // 列必须一列不多、一列不少，顺序也保持 Python 版的建表顺序。
    let conn = Connection::open(&db_path).expect("复查");
    let columns: Vec<String> = conn
        .prepare("PRAGMA table_info(auxiliary_metadata)")
        .expect("准备")
        .query_map([], |row| row.get::<_, String>(1))
        .expect("查询")
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        columns,
        vec![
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
        ]
    );
}

#[test]
fn writes_back_values_python_can_read() {
    let temp = TempDir::new("aux-writeback");
    let db_path = temp.join("aux.db");
    create_legacy_db(&db_path);

    let store = AuxStore::open(&db_path).expect("打开");
    store.set_color("/mods/a", Some("#00ff00")).expect("改颜色");
    store.set_notes("/mods/a", "新备注").expect("改备注");
    store.set_ignore_warnings("/mods/a", false).expect("改忽略");
    store.set_outdated("/mods/a", true).expect("改过期");
    store
        .add_tags("/mods/a", &[" Core ".to_string(), "ui".to_string()])
        .expect("加标签");
    drop(store);

    let conn = Connection::open(&db_path).expect("复查");
    let row: (String, String, i64, i64) = conn
        .query_row(
            "SELECT color_hex, user_notes, ignore_warnings, outdated
               FROM auxiliary_metadata WHERE path = '/mods/a'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("读回");
    assert_eq!(row.0, "#00ff00");
    assert_eq!(row.1, "新备注");
    assert_eq!(row.2, 0, "布尔必须写 0/1，不能写文本");
    assert_eq!(row.3, 1);

    let tags: Vec<String> = conn
        .prepare(
            "SELECT t.tag FROM mod_tags t JOIN tags_table tt ON tt.right_id = t.id
              WHERE tt.left_id = '/mods/a' ORDER BY t.tag",
        )
        .expect("准备")
        .query_map([], |row| row.get(0))
        .expect("查询")
        .map(Result::unwrap)
        .collect();
    assert_eq!(tags, vec!["core".to_string(), "ui".to_string()]);
}
