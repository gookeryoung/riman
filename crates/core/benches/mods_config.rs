//! ModsConfig 基准：2000 个活动模组，测 `ModsConfig.xml` 的解析与渲染。
//!
//! 读写 ModsConfig 是启动与每次保存排序结果都会走的路径；语料合成、不碰用户目录。

mod common;

use std::fmt::Write as _;
use std::path::Path;

use rimsort_core::mods::ModsConfig;

const MOD_COUNT: usize = 2000;
const PARSE_BUDGET_MS: f64 = 5.0;
const RENDER_BUDGET_MS: f64 = 2.0;
const REPEATS: usize = 50;

fn synthetic_config() -> String {
    let mut xml = String::with_capacity(96 * 1024);
    xml.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ModsConfigData>\n");
    xml.push_str("  <version>1.5.4104 rev1265</version>\n  <activeMods>\n");
    for index in 0..MOD_COUNT {
        writeln!(xml, "    <li>bench.mod{index:04}</li>").expect("写入 activeMods");
    }
    xml.push_str("  </activeMods>\n  <knownExpansions>\n");
    xml.push_str("    <li>ludeon.rimworld</li>\n");
    xml.push_str("    <li>ludeon.rimworld.royalty</li>\n");
    xml.push_str("  </knownExpansions>\n</ModsConfigData>\n");
    xml
}

fn main() {
    let args = common::parse_args();
    let xml = synthetic_config();
    let path = Path::new("ModsConfig.xml");

    let parsed = ModsConfig::parse(xml.as_bytes(), path).expect("合成 ModsConfig 应能解析");
    assert_eq!(parsed.active_mods().len(), MOD_COUNT);

    let metrics = vec![
        common::measure_batched(
            "modsconfig.parse.2000",
            Some(PARSE_BUDGET_MS),
            args.runs,
            REPEATS,
            || {
                let config = ModsConfig::parse(xml.as_bytes(), path).expect("解析 ModsConfig");
                std::hint::black_box(config.active_mods().len());
            },
        ),
        common::measure_batched(
            "modsconfig.render.2000",
            Some(RENDER_BUDGET_MS),
            args.runs,
            REPEATS,
            || {
                let rendered = parsed.render();
                std::hint::black_box(rendered.len());
            },
        ),
    ];

    std::process::exit(common::finish("mods_config", &metrics, &args));
}
