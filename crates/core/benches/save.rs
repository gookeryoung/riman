//! 存档解析基准：64 MiB 合成 `.rws`，测 `modIds` 流式提取。
//!
//! 语料是确定性合成的：`<game>` 里塞满带同名 `<modIds>` 噪声的 `<pawn>` 节点，
//! 真正要读的 `savegame/meta/modIds` 放在文件末尾。解析器必须跳过 game 主体、
//! 不能把噪声节点误收进结果，也不能构建整棵 XML 树（ADR 0012 P1）。

mod common;

use std::fmt::Write as _;
use std::path::Path;

use rimsort_core::mods::parse_save_mod_ids;

/// 约 64 MiB 的存档主体，800 个模组条目放在末尾。
const TARGET_BYTES: usize = 64 * 1024 * 1024;
const MOD_COUNT: usize = 800;
const BUDGET_MS: f64 = 200.0;

fn synthetic_save() -> String {
    let mut save = String::with_capacity(TARGET_BYTES + 4096);
    save.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?><savegame><game>");

    let mut block = String::with_capacity(20_000);
    for index in 0..128 {
        write!(
            block,
            "<pawn><id>{index}</id><modIds><li>fake.game.mod</li></modIds>\
             <label>bench noise row {index} with enough text to resemble a real save component payload</label></pawn>"
        )
        .expect("写入合成 pawn 块");
    }
    while save.len() + block.len() + 4096 < TARGET_BYTES {
        save.push_str(&block);
    }

    save.push_str("</game><meta><gameVersion>1.5</gameVersion><modIds>");
    for index in 0..MOD_COUNT {
        write!(save, "<li>bench.mod{index:04}</li>").expect("写入模组 id");
    }
    save.push_str("</modIds><modSteamIds><li>3000000000</li></modSteamIds></meta></savegame>");
    save
}

fn main() {
    let args = common::parse_args();
    let save = synthetic_save();
    let path = Path::new("bench-64mib.rws");

    let parsed = parse_save_mod_ids(save.as_bytes(), path).expect("合成存档应能解析");
    assert_eq!(parsed.len(), MOD_COUNT);

    let metrics = vec![common::measure(
        "save.parse.64mib",
        Some(BUDGET_MS),
        args.runs,
        || {
            let ids = parse_save_mod_ids(save.as_bytes(), path).expect("解析基准存档");
            std::hint::black_box(ids.len());
        },
    )];

    std::process::exit(common::finish("save", &metrics, &args));
}
