//! 大库性能与流式口径（ADR 0004 P2、S0004 §8）。
//!
//! 预算来自 ADR 0004 测试清单：50 MB `steamDB.json` 的读取 + 合并 < 3 s。
//! 这里跑的是 debug 构建，比 release 慢，仍按同一预算断言——放不住就说明实现有问题，
//! 不该靠「release 才达标」蒙混（H15）。

mod db_support;

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use db_support::TempDir;
use rimsort_core::db::{DbKind, MergeOptions, SteamDb, SteamDbEntry, update_steam_db, verify};

/// 生成约 50 MB 库所需的条目数（单条约 650 字节）。
const ENTRY_COUNT: usize = 80_000;
const BUDGET: Duration = Duration::from_secs(3);
const DESCRIPTION_LEN: usize = 320;

fn write_large_steam_db(path: &Path, entries: usize) -> u64 {
    let file = File::create(path).expect("建库文件");
    let mut out = BufWriter::new(file);
    let description = "x".repeat(DESCRIPTION_LEN);
    out.write_all(b"{\n    \"version\": 0,\n    \"database\": {\n")
        .expect("写头");

    for index in 0..entries {
        let id = 1_000_000 + index;
        let comma = if index + 1 == entries { "" } else { "," };
        write!(
            out,
            concat!(
                "        \"{id}\": {{\n",
                "            \"packageId\": \"author.mod{id}\",\n",
                "            \"name\": \"Mod {id}\",\n",
                "            \"url\": \"https://steamcommunity.com/sharedfiles/filedetails/?id={id}\",\n",
                "            \"authors\": [\"author\"],\n",
                "            \"gameVersions\": [\"1.5\"],\n",
                "            \"dependencies\": {{\"ludeon.rimworld\": []}},\n",
                "            \"description\": \"{description}\"\n",
                "        }}{comma}\n"
            ),
            id = id,
            description = description,
            comma = comma
        )
        .expect("写条目");
    }

    out.write_all(b"    }\n}\n").expect("写尾");
    out.flush().expect("落盘");
    std::fs::metadata(path).expect("元数据").len()
}

fn entry(package_id: String, name: &str) -> SteamDbEntry {
    SteamDbEntry {
        package_id,
        name: name.to_string(),
        ..SteamDbEntry::default()
    }
}

#[test]
fn fifty_megabyte_library_updates_and_verifies_within_budget() {
    let dir = TempDir::new("large");
    let path = dir.join("steamDB.json");
    let size = write_large_steam_db(&path, ENTRY_COUNT);
    assert!(
        size >= 50 * 1024 * 1024,
        "生成的库只有 {size} 字节，达不到 50 MB 预算前提"
    );

    // 补丁：250 条已存在（改名），250 条新增。
    let mut patch = SteamDb::new();
    patch.version = 7;
    for index in 0..250 {
        let id = 1_000_000 + index;
        patch
            .database
            .insert(id.to_string(), entry(format!("author.mod{id}"), "Updated"));
    }
    for index in 0..250 {
        let id = 9_000_000 + index;
        patch.database.insert(
            id.to_string(),
            entry(format!("author.new{id}"), "Brand new"),
        );
    }

    let started = Instant::now();
    let outcome = update_steam_db(&path, &patch, &MergeOptions::db_builder()).expect("流式更新");
    let elapsed = started.elapsed();

    assert_eq!(outcome.updated, 250);
    assert_eq!(outcome.added, 250);
    assert_eq!(outcome.entries, ENTRY_COUNT + 250);
    assert!(
        elapsed < BUDGET,
        "50 MB 读取 + 合并耗时 {elapsed:?}，超出预算 {BUDGET:?}"
    );

    let started = Instant::now();
    let report = verify(DbKind::Steam, &path).expect("体检");
    let verify_elapsed = started.elapsed();

    assert_eq!(report.entries, ENTRY_COUNT + 250);
    assert!(report.duplicate_keys.is_empty());
    assert!(report.empty_package_id == 0);
    assert!(report.invalid_url == 0);
    assert!(!report.has_issues());
    assert!(
        verify_elapsed < BUDGET,
        "50 MB 体检耗时 {verify_elapsed:?}，超出预算 {BUDGET:?}"
    );

    // 只在 `--nocapture` 或失败时可见，留作回归时的对照数据。
    eprintln!("50 MB 库（{size} 字节）：流式更新 {elapsed:?}，流式体检 {verify_elapsed:?}");
}
