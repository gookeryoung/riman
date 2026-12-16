use std::path::Path;

use rimsort_core::parse_save_mod_ids;

#[test]
fn parses_mod_ids_from_save_fixture() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/save-sample.rws");
    let bytes = std::fs::read(&path).expect("读 fixture");
    let ids = parse_save_mod_ids(&bytes, Path::new("save.rws")).expect("应能解析 .rws");
    assert_eq!(
        ids,
        vec![
            "ludeon.rimworld".to_string(),
            "brrainz.harmony".to_string(),
            "erdelf.humanoidalienraces".to_string()
        ]
    );
}

#[test]
fn accepts_utf8_bom_and_empty_list() {
    let text = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?><savegame><meta><modIds/></meta></savegame>";
    let ids = parse_save_mod_ids(text.as_bytes(), Path::new("empty.rws")).expect("应能解析");
    assert!(ids.is_empty());
}

#[test]
fn rejects_non_save_or_missing_meta() {
    let wrong_root = b"<ModsConfigData><activeMods><li>a</li></activeMods></ModsConfigData>";
    let error = parse_save_mod_ids(wrong_root, Path::new("mods.xml")).expect_err("根元素不对");
    assert_eq!(error.kind(), "parse_error");

    let no_mods = b"<savegame><meta><gameVersion>1.5</gameVersion></meta></savegame>";
    let error = parse_save_mod_ids(no_mods, Path::new("bad.rws")).expect_err("缺 modIds");
    assert_eq!(error.kind(), "parse_error");

    let malformed = b"<savegame><meta>";
    assert!(parse_save_mod_ids(malformed, Path::new("bad.rws")).is_err());
}
