//! 日志分析基准：约 8 MiB 合成 Player.log，测 `analyze_player_log` 的整文件分类与脱敏。
//!
//! 日志写到系统临时目录、结束即删；包含 Windows / Unix 路径、异常栈与普通信息行，
//! 覆盖 `scrub_paths` 与 `classify_line` 的典型文本形态。

mod common;

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use rimsort_core::analyze_player_log;

const LOG_LINES: usize = 60_000;
const BUDGET_MS: f64 = 60.0;

fn temp_file() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "rimsort-bench-log-{}-{stamp}.log",
        std::process::id()
    ))
}

fn synthetic_log() -> String {
    let mut log = String::with_capacity(8 * 1024 * 1024);
    for index in 0..LOG_LINES {
        match index % 4 {
            0 => writeln!(
                log,
                "[Info] loaded def from C:\\Users\\bench\\AppData\\Local\\RimWorld\\Mods\\BenchMod{:04}\\Defs\\ThingDef.xml",
                index % 2000
            ),
            1 => writeln!(
                log,
                "[Warning] deprecated field in /home/bench/.config/RimWorld/Mods/BenchMod{:04}/About/About.xml",
                index % 2000
            ),
            2 => writeln!(
                log,
                "[Error] failed to load def BenchMod{:04} at C:\\Program Files (x86)\\Steam\\steamapps\\workshop\\content\\294100\\30000{:05}",
                index % 2000,
                index % 100_000
            ),
            _ => writeln!(
                log,
                "   at Verse.Root.Update () [0x00000] in <filename unknown>:0 // row {index}"
            ),
        }
        .expect("写入合成日志");
    }
    log
}

fn main() {
    let args = common::parse_args();
    let path = temp_file();
    let log = synthetic_log();
    fs::write(&path, &log).expect("写入合成 Player.log");

    let report = analyze_player_log(&path, LOG_LINES + 1).expect("分析合成日志");
    assert!(report.available);
    assert_eq!(report.lines.len(), LOG_LINES);

    let metrics = vec![common::measure(
        "logs.analyze.8mib",
        Some(BUDGET_MS),
        args.runs,
        || {
            let report = analyze_player_log(&path, LOG_LINES + 1).expect("分析合成日志");
            std::hint::black_box((report.lines.len(), report.stats.total));
        },
    )];

    let code = common::finish("logs", &metrics, &args);
    fs::remove_file(&path).ok();
    std::process::exit(code);
}
