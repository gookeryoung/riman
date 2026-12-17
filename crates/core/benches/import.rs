//! 导入匹配基准：2000 个已扫模组 + 2000 个外部列表 packageId，测 `resolve_import`。
//!
//! 外部列表模拟从 ModsConfig / 存档导入：倒序、混有大小写、`_steam` 后缀、重复项与未安装项，
//! 覆盖匹配、来源优先级与摘要分类路径。

mod common;

use std::path::PathBuf;

use rimsort_core::mods::{AboutXml, ListedMod, ModType, PackageId, Rules, resolve_import};

const MOD_COUNT: usize = 2000;
const BUDGET_MS: f64 = 30.0;

fn synthetic_mods() -> Vec<ListedMod> {
    let mut mods = Vec::with_capacity(MOD_COUNT);
    for index in 0..MOD_COUNT {
        let mod_type = if index.is_multiple_of(3) {
            ModType::SteamWorkshop
        } else {
            ModType::Local
        };
        mods.push(ListedMod {
            path: PathBuf::from(format!("/bench/Mod{index:04}")),
            path_hash: format!("hash{index:04}"),
            mod_type,
            published_file_id: (mod_type == ModType::SteamWorkshop)
                .then(|| format!("{}", 3_000_000_000u64 + index as u64)),
            about: Some(AboutXml {
                package_id: PackageId::new(format!("bench.mod{index:04}")),
                name: format!("Bench Mod {index:04}"),
                authors: vec!["RimSort Bench".to_string()],
                mod_version: Some("1.0".to_string()),
                supported_versions: vec!["1.5".to_string()],
                url: None,
                description: None,
                mod_icon_path: None,
                rules: Rules::default(),
            }),
            valid: true,
            invalid_reason: None,
        });
    }
    mods
}

fn synthetic_ids() -> Vec<String> {
    let mut ids = Vec::with_capacity(MOD_COUNT + 2);
    for index in (0..MOD_COUNT).rev() {
        let raw = if index % 97 == 0 {
            format!("BENCH.MOD{index:04}")
        } else if index % 31 == 0 {
            format!("bench.mod{index:04}_steam")
        } else {
            format!("bench.mod{index:04}")
        };
        ids.push(raw);
    }
    ids.push("missing.bench.mod".to_string());
    ids.push("bench.mod0010".to_string());
    ids
}

fn main() {
    let args = common::parse_args();
    let mods = synthetic_mods();
    let ids = synthetic_ids();

    let plan = resolve_import(&mods, &ids);
    assert_eq!(plan.summary.active.len(), MOD_COUNT);
    assert_eq!(plan.summary.missing.len(), 1);

    let metrics = vec![common::measure(
        "import.resolve.2000",
        Some(BUDGET_MS),
        args.runs,
        || {
            let plan = resolve_import(&mods, &ids);
            std::hint::black_box((
                plan.summary.active.len(),
                plan.summary.inactive.len(),
                plan.summary.missing.len(),
            ));
        },
    )];

    std::process::exit(common::finish("import", &metrics, &args));
}
