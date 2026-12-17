//! 数据库基准：10000 条合成 `steamDB.json`，测启动时 `load_steam_db` 的读取 + JSON 解析。
//!
//! 语料写到系统临时目录、结束即删；编码成与产品一致的 4 空格缩进 JSON（非 gzip 主路径）。
//! 不联网、不碰真实用户库（H14）。

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use rimsort_core::db::{
    GameVersions, SteamDb, SteamDbEntry, TextOrList, load_steam_db, save_steam_db,
};

const ENTRY_COUNT: usize = 10_000;
const BUDGET_MS: f64 = 50.0;

fn temp_file() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "rimsort-bench-db-{}-{stamp}.json",
        std::process::id()
    ))
}

fn synthetic_db() -> SteamDb {
    let mut db = SteamDb {
        version: 2,
        ..SteamDb::default()
    };
    for index in 0..ENTRY_COUNT {
        let pfid = format!("{}", 3_000_000_000u64 + index as u64);
        db.database.insert(
            pfid.clone(),
            SteamDbEntry {
                url: format!("https://steamcommunity.com/sharedfiles/filedetails/?id={pfid}"),
                package_id: format!("bench.db.mod{index:05}"),
                game_versions: GameVersions::List(vec![
                    Some("1.4".to_string()),
                    Some("1.5".to_string()),
                ]),
                steam_name: format!("Bench Database Mod {index:05}"),
                name: format!("Bench Database Mod {index:05}"),
                authors: TextOrList::List(vec!["RimSort Bench".to_string()]),
                ..SteamDbEntry::default()
            },
        );
    }
    db
}

fn main() {
    let args = common::parse_args();
    let path = temp_file();
    save_steam_db(&path, &synthetic_db()).expect("写入合成 steamDB");

    let loaded = load_steam_db(&path).expect("读取合成 steamDB");
    assert_eq!(loaded.len(), ENTRY_COUNT);

    let metrics = vec![common::measure(
        "db.load.steam.10000",
        Some(BUDGET_MS),
        args.runs,
        || {
            let loaded = load_steam_db(&path).expect("读取合成 steamDB");
            std::hint::black_box(loaded.len());
        },
    )];

    let code = common::finish("db", &metrics, &args);
    fs::remove_file(&path).ok();
    std::process::exit(code);
}
