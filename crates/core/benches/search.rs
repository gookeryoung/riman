//! 文件搜索基准：2000 个合成模组（每个 `About/About.xml`），默认选项搜索。
//!
//! 每 20 个模组有 1 个命中（共 100 条，低于默认 limit 200），所以会完整遍历并读取 2000 个文件；
//! 结果按 `(root 顺序, 相对路径)` 稳定排序。

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use riman_core::search::{SearchOptions, SearchRoot, search_files};

const MOD_COUNT: usize = 2000;

fn fixture() -> (PathBuf, Vec<SearchRoot>) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("系统时间应晚于 UNIX_EPOCH")
        .as_nanos();
    let base =
        std::env::temp_dir().join(format!("riman-bench-search-{}-{nanos}", std::process::id()));
    let mut roots = Vec::with_capacity(MOD_COUNT);
    for index in 0..MOD_COUNT {
        let path = base.join(format!("Mod{index:04}"));
        let about = path.join("About");
        fs::create_dir_all(&about).expect("创建基准模组目录");
        let body = format!(
            "<About>\n  <name>Bench Search Mod {index:04}</name>\n  <author>riman Bench</author>\n  <packageId>bench.search.mod{index:04}</packageId>\n{}\n</About>\n",
            if index.is_multiple_of(20) {
                "  <description>BenchNeedle marker for file search benchmark</description>"
            } else {
                "  <description>Unrelated synthetic mod description</description>"
            }
        );
        fs::write(about.join("About.xml"), body).expect("写基准 About.xml");
        roots.push(SearchRoot {
            root_id: format!("hash{index:04}"),
            root_name: format!("Bench Search Mod {index:04}"),
            path,
        });
    }
    (base, roots)
}

fn main() {
    let args = common::parse_args();
    let (base, roots) = fixture();
    let options = SearchOptions {
        query: "BenchNeedle".to_string(),
        ..SearchOptions::default()
    };
    let report = search_files(&roots, &options).expect("基准搜索应成功");
    assert_eq!(report.results.len(), 100);
    assert_eq!(report.scanned_files, MOD_COUNT);
    assert!(!report.truncated);

    let metrics = vec![common::measure(
        "search.files.2000",
        Some(300.0),
        args.runs,
        || {
            let report = search_files(&roots, &options).expect("基准搜索应成功");
            std::hint::black_box((
                report.results.len(),
                report.scanned_files,
                report.skipped_files,
                report.truncated,
                report.took_ms,
            ));
        },
    )];

    fs::remove_dir_all(&base).ok();
    std::process::exit(common::finish("search", &metrics, &args));
}
