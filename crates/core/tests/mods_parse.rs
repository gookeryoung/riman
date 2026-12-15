//! About.xml 与扫描的集成用例：直接读 `tests/fixtures/mods` 下的语料。
//!
//! 覆盖 ADR 0002 的 fixture 清单：正常模组、缺 About、损坏 XML、BOM、CRLF、
//! 非 ASCII 名称、`modDependencies` 带 `alternativePackageIds`、ByVersion。
//! 不联网、不碰真实游戏目录（H14）。

use std::path::PathBuf;
use std::time::Duration;

use rimsort_core::{
    AboutOptions, InvalidReason, ListedMod, ModScanner, ModType, ScanOptions, scan_mod_dir,
    scan_root,
};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mods")
}

fn scan() -> Vec<ListedMod> {
    scan_root(&fixtures(), ModType::Local, &ScanOptions::default()).expect("扫描 fixture 应成功")
}

fn find<'a>(mods: &'a [ListedMod], dir: &str) -> &'a ListedMod {
    mods.iter()
        .find(|m| m.path.file_name().and_then(|n| n.to_str()) == Some(dir))
        .unwrap_or_else(|| panic!("fixture {dir} 不在扫描结果里"))
}

#[test]
fn scans_every_fixture_directory_in_stable_order() {
    let mods = scan();
    let names: Vec<_> = mods
        .iter()
        .map(|m| m.path.file_name().and_then(|n| n.to_str()).unwrap_or(""))
        .collect();
    assert_eq!(
        names,
        vec![
            "Bob.Workbench",
            "Carol.Versioned",
            "Dave.Broken",
            "Erin.NoPackageId",
            "Frank.Bom",
            "Gina.Steam",
            "Henry.NoAbout",
        ],
        "扫描结果应按目录名排序"
    );
}

#[test]
fn parses_basic_about_and_rules() {
    let mods = scan();
    let workbench = find(&mods, "Bob.Workbench");
    assert!(workbench.valid, "正常模组应有效");
    let about = workbench.about.as_ref().expect("应有 About");
    assert_eq!(about.package_id.as_str(), "Bob.Workbench");
    assert_eq!(about.name, "Workbench Tools");
    assert_eq!(about.authors, vec!["Bob", "Alice", "Carol"]);
    assert_eq!(about.mod_version.as_deref(), Some("1.4.2"));
    assert_eq!(about.supported_versions, vec!["1.4", "1.5"]);

    let load_after: Vec<_> = about
        .rules
        .load_after
        .iter()
        .map(|id| id.as_str())
        .collect();
    assert_eq!(load_after, vec!["Ludeon.RimWorld", "brrainz.harmony"]);
    let incompatible: Vec<_> = about
        .rules
        .incompatible_with
        .iter()
        .map(|id| id.as_str())
        .collect();
    assert_eq!(incompatible, vec!["someone.oldtools"]);

    assert_eq!(about.rules.dependencies.len(), 2);
    assert_eq!(
        about.rules.dependencies[1]
            .alternative_package_ids
            .iter()
            .map(|id| id.as_str())
            .collect::<Vec<_>>(),
        vec!["erdelf.Multiplayer_steam"]
    );
}

#[test]
fn by_version_rules_override_base_values() {
    let opts = ScanOptions {
        about: AboutOptions::new("1.5.4104"),
        ..ScanOptions::default()
    };
    let mods = scan_root(&fixtures(), ModType::Local, &opts).expect("扫描");
    let versioned = find(&mods, "Carol.Versioned");
    let rules = &versioned.about.as_ref().expect("应有 About").rules;

    let load_after: Vec<_> = rules.load_after.iter().map(|id| id.as_str()).collect();
    assert_eq!(load_after, vec!["v15.first", "v15.second", "always.after"]);

    let load_before: Vec<_> = rules.load_before.iter().map(|id| id.as_str()).collect();
    assert_eq!(load_before, vec!["v15.after"]);

    let description = versioned
        .about
        .as_ref()
        .and_then(|about| about.description.clone());
    assert_eq!(description.as_deref(), Some("Version 1.5 description."));
}

#[test]
fn disabling_versioned_overrides_keeps_base_rules() {
    let opts = ScanOptions {
        about: AboutOptions {
            target_version: "1.5".to_string(),
            prefer_versioned: false,
        },
        ..ScanOptions::default()
    };
    let mods = scan_root(&fixtures(), ModType::Local, &opts).expect("扫描");
    let versioned = find(&mods, "Carol.Versioned");
    let rules = &versioned.about.as_ref().expect("应有 About").rules;
    let load_after: Vec<_> = rules.load_after.iter().map(|id| id.as_str()).collect();
    assert_eq!(load_after, vec!["base.only", "always.after"]);
}

#[test]
fn broken_xml_is_kept_invalid_with_reason() {
    let mods = scan();
    let broken = find(&mods, "Dave.Broken");
    assert!(!broken.valid);
    assert!(broken.about.is_none(), "解析失败的模组不带 About");
    match broken.invalid_reason.as_ref().expect("应有原因") {
        InvalidReason::BrokenXml { message } => assert!(!message.is_empty()),
        other => panic!("原因应为 BrokenXml，实际 {other:?}"),
    }
    assert_eq!(
        broken.invalid_reason.as_ref().map(InvalidReason::code),
        Some("broken.xml")
    );
}

#[test]
fn missing_package_id_uses_sentinel_and_is_invalid() {
    let mods = scan();
    let missing = find(&mods, "Erin.NoPackageId");
    assert!(!missing.valid);
    assert_eq!(
        missing.invalid_reason,
        Some(InvalidReason::MissingPackageId)
    );
    let about = missing.about.as_ref().expect("About 仍应保留");
    assert!(about.package_id.is_missing());
    assert_eq!(about.name, "No Identifier");
}

#[test]
fn missing_about_is_invalid_not_dropped() {
    let mods = scan();
    let no_about = find(&mods, "Henry.NoAbout");
    assert!(!no_about.valid);
    assert_eq!(no_about.invalid_reason, Some(InvalidReason::MissingAbout));
    assert_eq!(no_about.name(), "Henry.NoAbout", "名称回落到目录名");
}

#[test]
fn bom_and_crlf_are_tolerated() {
    let mods = scan();
    let bom = find(&mods, "Frank.Bom");
    assert!(bom.valid, "带 BOM 的 About.xml 应能解析");
    assert_eq!(bom.about.as_ref().expect("About").name, "BOM 与 CRLF");
}

#[test]
fn non_ascii_fields_and_published_file_id_are_read() {
    let mods = scan();
    let gina = find(&mods, "Gina.Steam");
    assert_eq!(gina.about.as_ref().expect("About").name, "工坊模组·一二三");
    assert_eq!(gina.published_file_id.as_deref(), Some("2941001234"));
}

#[test]
fn scan_single_dir_matches_batch_result() {
    let dir = fixtures().join("Bob.Workbench");
    let single = scan_mod_dir(&dir, ModType::SteamWorkshop, &ScanOptions::default());
    let batch = find(&scan(), "Bob.Workbench").clone();
    assert_eq!(single.path_hash, batch.path_hash);
    assert_eq!(single.mod_type, ModType::SteamWorkshop);
    assert_eq!(
        single.about.map(|about| about.package_id),
        batch.about.map(|about| about.package_id)
    );
}

#[test]
fn scanning_is_read_only() {
    let about = fixtures()
        .join("Bob.Workbench")
        .join("About")
        .join("About.xml");
    let before = std::fs::metadata(&about)
        .and_then(|m| m.modified())
        .expect("读 mtime");
    let first = scan();
    let second = scan();
    let after = std::fs::metadata(&about)
        .and_then(|m| m.modified())
        .expect("读 mtime");
    assert_eq!(before, after, "扫描不得改写 About.xml（ADR 0002 I4）");
    assert_eq!(first.len(), second.len());
}

#[test]
fn local_root_refines_mod_type() {
    let opts = ScanOptions::default();

    let bob = scan_mod_dir(&fixtures().join("Bob.Workbench"), ModType::Local, &opts);
    assert_eq!(bob.mod_type, ModType::Local);

    let gina = scan_mod_dir(&fixtures().join("Gina.Steam"), ModType::Local, &opts);
    assert_eq!(
        gina.mod_type,
        ModType::SteamCmd,
        "有 PublishedFileId.txt 的本地目录应识别为 SteamCMD"
    );

    let workshop = scan_mod_dir(
        &fixtures().join("Gina.Steam"),
        ModType::SteamWorkshop,
        &opts,
    );
    assert_eq!(
        workshop.mod_type,
        ModType::SteamWorkshop,
        "显式给定的来源不该被改写"
    );
}

#[test]
fn scanner_caches_results_and_reparses_when_options_change() {
    let mut scanner = ModScanner::new();
    let strict = ScanOptions {
        about: AboutOptions::new("1.5.4104"),
        ..ScanOptions::default()
    };

    let first = scanner
        .scan_root(&fixtures(), ModType::Local, &strict)
        .expect("首次扫描");
    assert_eq!(scanner.cached_mods(), first.len());

    let again = scanner
        .scan_root(&fixtures(), ModType::Local, &strict)
        .expect("再次扫描");
    assert_eq!(scanner.cached_mods(), first.len(), "命中缓存不应新增条目");
    assert_eq!(again.len(), first.len());

    let lax = ScanOptions {
        about: AboutOptions {
            target_version: "1.5".to_string(),
            prefer_versioned: false,
        },
        ..ScanOptions::default()
    };
    let relaxed = scanner
        .scan_root(&fixtures(), ModType::Local, &lax)
        .expect("换参数扫描");
    let carol = relaxed
        .iter()
        .find(|m| m.path.ends_with("Carol.Versioned"))
        .expect("Carol 应在结果里");
    let load_after = carol
        .about
        .as_ref()
        .expect("有 About")
        .rules
        .load_after
        .iter()
        .map(|id| id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        load_after,
        vec!["base.only", "always.after"],
        "换参数后必须重新解析，不能吃旧缓存"
    );
}

#[test]
fn scanner_invalidates_cache_when_a_mod_directory_changes() {
    let root = std::env::temp_dir().join(format!(
        "rimsort-scan-cache-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("系统时间应晚于 UNIX_EPOCH")
            .as_nanos()
    ));
    let mod_dir = root.join("Cached.Mod");
    std::fs::create_dir_all(mod_dir.join("About")).expect("建目录");
    std::fs::copy(
        fixtures().join("Bob.Workbench/About/About.xml"),
        mod_dir.join("About/About.xml"),
    )
    .expect("复制 About.xml");

    let opts = ScanOptions::default();
    let mut scanner = ModScanner::new();
    let first = scanner
        .scan_root(&root, ModType::Local, &opts)
        .expect("首次扫描");
    assert_eq!(first[0].mod_type, ModType::Local);

    // 目录 mtime 是缓存键的一部分：加一个子目录后必须重新判定来源。
    std::thread::sleep(Duration::from_millis(20));
    std::fs::create_dir_all(mod_dir.join(".git")).expect("造 .git");

    let second = scanner
        .scan_root(&root, ModType::Local, &opts)
        .expect("再次扫描");
    assert_eq!(second[0].mod_type, ModType::Git, "目录变了就不该复用旧结果");

    std::fs::remove_dir_all(&root).ok();
}
