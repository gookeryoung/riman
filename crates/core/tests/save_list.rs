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

#[test]
fn skips_large_game_payload_and_nested_mod_ids() {
    let mut save = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><savegame><game>");
    for index in 0..20_000 {
        save.push_str("<pawn><id>");
        save.push_str(&index.to_string());
        save.push_str("</id><modIds><li>fake.mod</li></modIds><label>text</label></pawn>");
    }
    save.push_str(
        "</game><meta><gameVersion>1.5</gameVersion><other><li>ignored.mod</li></other>\
         <modIds><li>ludeon.rimworld</li><li>a&amp;b</li><li>  </li></modIds>\
         <modSteamIds><li>1</li></modSteamIds></meta></savegame>",
    );
    let ids = parse_save_mod_ids(save.as_bytes(), Path::new("large.rws")).expect("应能解析");
    assert_eq!(ids, vec!["ludeon.rimworld".to_string(), "a&b".to_string()]);
}

#[test]
fn supports_direct_text_and_utf16_save() {
    let direct = b"<savegame><meta><modIds>only.mod</modIds></meta></savegame>";
    assert_eq!(
        parse_save_mod_ids(direct, Path::new("direct.rws")).expect("直接文本也应能解析"),
        vec!["only.mod".to_string()]
    );

    let xml = "<savegame><meta><modIds><li>first.mod</li><li>second&amp;mod</li></modIds></meta></savegame>";
    let mut bytes = vec![0xFF, 0xFE];
    for unit in xml.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let ids = parse_save_mod_ids(&bytes, Path::new("utf16.rws")).expect("UTF-16 应能解析");
    assert_eq!(ids, vec!["first.mod".to_string(), "second&mod".to_string()]);
}

#[test]
fn tolerates_invalid_control_chars_via_decode_fallback() {
    let bytes = b"<savegame><meta><modIds><li>a\x01.mod</li></modIds></meta></savegame>";
    let ids = parse_save_mod_ids(bytes, Path::new("ctrl.rws")).expect("应容忍控制字符");
    assert_eq!(ids, vec!["a.mod".to_string()]);
}
