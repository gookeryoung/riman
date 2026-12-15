//! 扫描预算（H3 / ADR 0002 D8）：2000 个模组目录冷扫描 ≤ 2 s。
//!
//! 基准口径是 release；debug 下要慢一个量级，所以断言留了与预算一致的 2 s，
//! 但生成的是真实文件（每个目录一份小 About.xml），不用 mock 时钟。
//! 目录建在系统临时目录，跑完删除（H14）。

use std::path::{Path, PathBuf};
use std::time::Instant;

use rimsort_core::{ModType, ScanOptions, scan_root};

const MOD_COUNT: usize = 2000;

struct TempTree(PathBuf);

impl TempTree {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-scan-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("系统时间应晚于 UNIX_EPOCH")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn write_fixture(root: &Path, index: usize) {
    let dir = root.join(format!("author.mod{index:04}"));
    let about_dir = dir.join("About");
    std::fs::create_dir_all(&about_dir).expect("建 About 目录");

    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <ModMetaData>\n\
           <packageId>author.mod{index:04}</packageId>\n\
           <name>Mod {index}</name>\n\
           <authors><li>Author</li></authors>\n\
           <supportedVersions><li>1.5</li></supportedVersions>\n\
           <description>fixture {index}</description>\n\
           <loadAfter><li>author.mod{:04}</li></loadAfter>\n\
         </ModMetaData>\n",
        index.saturating_sub(1)
    );
    std::fs::write(about_dir.join("About.xml"), xml).expect("写 About.xml");
    std::fs::write(about_dir.join("PublishedFileId.txt"), format!("{index}")).expect("写 id");
}

#[test]
fn scans_two_thousand_mods_within_budget() {
    let tree = TempTree::new("perf");
    for index in 0..MOD_COUNT {
        write_fixture(tree.path(), index);
    }

    let opts = ScanOptions::new("1.5");
    let started = Instant::now();
    let mods = scan_root(tree.path(), ModType::Local, &opts).expect("扫描 2000 个目录");
    let elapsed = started.elapsed();

    assert_eq!(mods.len(), MOD_COUNT);
    assert!(mods.iter().all(|m| m.valid), "所有 fixture 都应有效");
    assert!(
        elapsed.as_secs_f64() <= 2.0,
        "2000 个模组扫描用了 {elapsed:?}，超过 H3 的 2 s 预算"
    );

    // 给基准记录留一行可复制的结果。
    println!(
        "scan_perf: {MOD_COUNT} mods in {:.3}s (profile={})",
        elapsed.as_secs_f64(),
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
}
