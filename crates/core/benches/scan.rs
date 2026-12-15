//! 扫描基准：在临时目录生成 2000 个模组，测「冷扫描」耗时。
//!
//! 语料写在系统临时目录里、只读扫描、结束即删；不碰真实用户数据，也不访问 Steam（H14）。
//! 生成语料的时间不计入采样（`measure` 之前完成），测的是纯扫描路径。

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use rimsort_core::ScanOptions;
use rimsort_core::mods::{ModType, scan_root};

/// H3：2000 模组冷扫描 ≤ 2 s。
const MOD_COUNT: usize = 2000;
const BUDGET_MS: f64 = 2000.0;

fn fixture_root() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("rimsort-bench-scan-{}-{stamp}", std::process::id()))
}

fn about_xml(index: usize) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <ModMetaData>\n\
         \x20 <name>Bench Mod {index:04}</name>\n\
         \x20 <author>RimSort Bench</author>\n\
         \x20 <packageId>bench.mod{index:04}</packageId>\n\
         \x20 <supportedVersions><li>1.5</li></supportedVersions>\n\
         \x20 <description>基准语料，无实际用途。</description>\n\
         </ModMetaData>\n"
    )
}

fn build_fixture() -> PathBuf {
    let root = fixture_root();
    for index in 0..MOD_COUNT {
        let about = root.join(format!("BenchMod{index:04}")).join("About");
        fs::create_dir_all(&about).expect("创建基准语料目录");
        fs::write(about.join("About.xml"), about_xml(index)).expect("写入 About.xml");
        if index % 3 == 0 {
            fs::write(
                about.join("PublishedFileId.txt"),
                format!("{}", 3_000_000_000u64 + index as u64),
            )
            .expect("写入 PublishedFileId.txt");
        }
    }
    root
}

fn main() {
    let args = common::parse_args();
    let root = build_fixture();
    let options = ScanOptions::new("1.5");

    let metrics = vec![common::measure(
        "scan.cold.2000",
        Some(BUDGET_MS),
        args.runs,
        || {
            let scanned = scan_root(&root, ModType::Local, &options).expect("扫描基准语料");
            std::hint::black_box(scanned.len());
        },
    )];

    let code = common::finish("scan", &metrics, &args);
    fs::remove_dir_all(&root).ok();
    std::process::exit(code);
}
