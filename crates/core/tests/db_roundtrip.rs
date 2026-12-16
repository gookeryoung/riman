//! 库文件读写往返：未知字段、`null`、键序、gzip 魔数、XML 与解析错误定位（S0004）。

mod db_support;

use db_support::{TempDir, fixture};
use rimsort_core::db::{
    DbKind, ExternalRules, Replacement, Replacements, SteamDb, load_external_rules, load_ignore,
    load_mod_ids_to_fix, load_replacements, load_steam_db, save_external_rules, save_steam_db,
    write_ignore, write_mod_ids_to_fix, write_replacements,
};
use serde_json::{Value, json};

#[test]
fn steam_db_roundtrip_keeps_unknown_fields_and_nulls() {
    let temp = TempDir::new("steam-roundtrip");
    let path = temp.join("steamDB.json");

    let db = load_steam_db(&fixture("steamdb-sample.json")).expect("读取样本");
    assert_eq!(db.version, 0);
    assert_eq!(db.len(), 3);
    assert!(db.extra.contains_key("futureTop"));

    let entry = db.get("111").expect("条目存在");
    assert_eq!(entry.package_id, "author.mod");
    assert_eq!(entry.game_versions.versions(), vec!["1.4", "1.5"]);
    assert!(entry.blacklist.value);
    assert_eq!(entry.dependencies.len(), 2);
    assert!(entry.extra.contains_key("futureField"));

    let dlc = db.get("294100").expect("DLC 条目");
    assert!(dlc.is_appid_entry());
    assert_eq!(dlc.display_package_id(), "ludeon.rimworld");

    save_steam_db(&path, &db).expect("写回");
    let reloaded = load_steam_db(&path).expect("重读");
    assert_eq!(reloaded, db, "强类型往返应完全一致");

    let raw: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("读文本")).expect("解析输出");
    assert_eq!(raw["futureTop"], json!("kept"));
    assert_eq!(raw["database"]["111"]["futureField"]["flag"], Value::Null);
    assert_eq!(raw["database"]["222"]["authors"], Value::Null);
    assert_eq!(raw["database"]["222"]["gameVersions"], Value::Null);
    assert_eq!(raw["database"]["222"]["unknownNull"], Value::Null);
    assert_eq!(raw["database"]["294100"]["appid"], json!(true));
    assert_eq!(
        raw["database"]["294100"]["packageid"],
        json!("ludeon.rimworld")
    );

    // 键序：顶层 version → database → 未知字段；条目内未知字段在末尾。
    let text = std::fs::read_to_string(&path).expect("读文本");
    let version_at = text.find("\"version\"").expect("version");
    let database_at = text.find("\"database\"").expect("database");
    let future_top_at = text.find("\"futureTop\"").expect("futureTop");
    assert!(version_at < database_at && database_at < future_top_at);
    let future_field_at = text.find("\"futureField\"").expect("futureField");
    let tags_at = text.rfind("\"tags\"").expect("tags");
    assert!(tags_at < future_field_at, "未知字段应追加在已知字段之后");
}

#[test]
fn defaults_are_not_written_back() {
    let temp = TempDir::new("steam-defaults");
    let path = temp.join("steamDB.json");

    let mut db = SteamDb::new();
    let entry = rimsort_core::db::SteamDbEntry {
        package_id: "only.packageid".to_string(),
        ..Default::default()
    };
    db.database.insert("1".to_string(), entry);

    save_steam_db(&path, &db).expect("写");
    let text = std::fs::read_to_string(&path).expect("读");
    assert!(!text.contains("unpublished"), "false 不应落盘：{text}");
    assert!(!text.contains("gameVersions"), "空数组不应落盘：{text}");
    assert!(!text.contains("blacklist"));
    assert!(!text.contains("dependencies"));
    assert!(text.contains("\"packageId\": \"only.packageid\""));
}

#[test]
fn community_rules_keep_string_and_array_shapes() {
    let temp = TempDir::new("rules-roundtrip");
    let path = temp.join("communityRules.json");

    let rules: ExternalRules =
        load_external_rules(&fixture("community-rules-sample.json")).expect("读取样本");
    assert_eq!(rules.timestamp, 1_715_795_801);
    assert_eq!(rules.len(), 2);

    let first = rules.rules.get("test.test1").expect("规则");
    let before = first.load_before.get("b.b").expect("b.b");
    assert_eq!(
        before.name.to_vec(),
        vec!["BB".to_string(), "B alias".to_string()]
    );
    let second = rules.rules.get("test.test2").expect("规则");
    assert!(second.load_bottom.value);
    assert!(second.extra.contains_key("unknownRuleField"));

    save_external_rules(&path, &rules).expect("写回");
    let reloaded = load_external_rules(&path).expect("重读");
    assert_eq!(reloaded, rules);

    let raw: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("读")).expect("解析");
    assert_eq!(
        raw["rules"]["test.test1"]["loadBefore"]["b.b"]["name"],
        json!(["BB", "B alias"])
    );
    assert_eq!(
        raw["rules"]["test.test1"]["loadBefore"]["b.b"]["comment"],
        Value::Null
    );
    assert_eq!(raw["rules"]["test.test2"]["unknownRuleField"], json!(7));
    assert_eq!(raw["futureTop"]["keep"], json!(true));

    // 空 loadAfter / 默认 loadTop 不落盘；未知字段排在已知字段之后。
    let text = std::fs::read_to_string(&path).expect("读");
    assert!(!text.contains("loadTop"), "默认 loadTop 不应写回");
    let load_after_at = text.find("\"loadAfter\"").expect("loadAfter");
    let unknown_at = text.find("\"unknownRuleField\"").expect("unknown");
    assert!(load_after_at < unknown_at);
}

#[test]
fn rules_roundtrip_keeps_incompatible_with_and_comments() {
    let temp = TempDir::new("rules-incompatible");
    let path = temp.join("userRules.json");
    std::fs::write(
        &path,
        r#"{
            "timestamp": 10,
            "rules": {
                "author.mod": {
                    "incompatibleWith": {
                        "other.mod": {"name": ["Other", "Alt"], "comment": ["why", "more"], "custom": 1}
                    },
                    "loadTop": {"value": true, "comment": ["first", "second"]},
                    "futureField": {"keep": true}
                }
            }
        }"#,
    )
    .expect("写规则");

    let rules = load_external_rules(&path).expect("读取");
    let rule = rules.rules.get("author.mod").expect("规则");
    let target = rule
        .incompatible_with
        .get("other.mod")
        .expect("incompatibleWith");
    assert_eq!(
        target.comment.to_vec(),
        vec!["why".to_string(), "more".to_string()]
    );
    assert_eq!(
        rule.load_top.comment.to_vec(),
        vec!["first".to_string(), "second".to_string()]
    );
    assert_eq!(rule.extra["futureField"], json!({"keep": true}));

    save_external_rules(&path, &rules).expect("写回");
    let reloaded = load_external_rules(&path).expect("重读");
    assert_eq!(reloaded, rules);
    let raw: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("读")).expect("解析");
    assert_eq!(
        raw["rules"]["author.mod"]["incompatibleWith"]["other.mod"]["custom"],
        json!(1)
    );
    assert_eq!(
        raw["rules"]["author.mod"]["incompatibleWith"]["other.mod"]["comment"],
        json!(["why", "more"])
    );
}

#[test]
fn replacements_are_read_by_magic_not_extension() {
    let temp = TempDir::new("replacements");
    let path = temp.join("replacements.json");

    let mut replacements = Replacements::new();
    replacements.insert(
        "111".to_string(),
        Replacement {
            new_name: "New Mod".to_string(),
            new_author: "Author".to_string(),
            new_package_id: "new.mod".to_string(),
            new_workshop_id: "222".to_string(),
            new_versions: vec!["1.5".to_string()],
            extra: Default::default(),
        },
    );
    write_replacements(&path, &replacements, true).expect("写 gzip");

    let bytes = std::fs::read(&path).expect("读字节");
    assert!(rimsort_core::db::io::looks_gzip(&bytes), "应按 gzip 写入");

    let loaded = load_replacements(&path).expect("按魔数解压");
    assert_eq!(loaded, replacements);
    assert_eq!(loaded["111"].new_package_id, "new.mod");
}

#[test]
fn replacements_accept_python_rules_wrapper() {
    let temp = TempDir::new("replacements-wrapper");
    let path = temp.join("replacements.json.gz");
    std::fs::write(
        &path,
        r#"{"version":"1","rules":[
            {"oldWorkshopId":"111","oldName":"Old","newWorkshopId":"222","newName":"New Mod","newPackageId":"new.mod"},
            {"newName":"ignored without old id"}
        ]}"#,
    )
    .expect("写上游格式");

    let loaded = load_replacements(&path).expect("读上游 rules 数组");
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded["111"].new_name, "New Mod");
    assert_eq!(loaded["111"].new_workshop_id, "222");
    assert_eq!(loaded["111"].extra["oldWorkshopId"], json!("111"));
}

#[test]
fn mod_ids_xml_roundtrip_normalizes_case() {
    let temp = TempDir::new("modids");
    let path = temp.join("ModIdsToFix.xml");

    write_mod_ids_to_fix(&path, &["Author.Mod".to_string(), "other.mod".to_string()]).expect("写");
    let bytes = std::fs::read(&path).expect("读字节");
    assert!(!bytes.starts_with(&[0xef, 0xbb, 0xbf]), "不应有 BOM");
    let text = String::from_utf8(bytes).expect("utf8");
    assert!(text.starts_with("<modIds>\n  <li>"));
    assert!(text.ends_with("</modIds>\n"));

    let ids = load_mod_ids_to_fix(&path).expect("读");
    assert_eq!(ids, vec!["author.mod".to_string(), "other.mod".to_string()]);
}

#[test]
fn ignore_file_accepts_both_historical_shapes() {
    let temp = TempDir::new("ignore");
    let wrapped = temp.join("ignore.json");
    std::fs::write(&wrapped, r#"{"ignored_mods": ["b.mod", "a.mod"]}"#).expect("写");
    assert_eq!(
        load_ignore(&wrapped).expect("读对象写法"),
        vec!["b.mod".to_string(), "a.mod".to_string()]
    );

    let bare = temp.join("bare.json");
    std::fs::write(&bare, r#"["x.mod"]"#).expect("写");
    assert_eq!(
        load_ignore(&bare).expect("读数组写法"),
        vec!["x.mod".to_string()]
    );

    assert!(
        load_ignore(&temp.join("missing.json"))
            .expect("缺文件")
            .is_empty()
    );

    let written = temp.join("written.json");
    write_ignore(&written, &["b.mod".to_string(), "a.mod".to_string()]).expect("写");
    assert_eq!(
        std::fs::read_to_string(&written).expect("读"),
        "{\n    \"ignored_mods\": [\n        \"a.mod\",\n        \"b.mod\"\n    ]\n}\n"
    );
}

#[test]
fn parse_errors_point_at_line_and_column() {
    let temp = TempDir::new("broken");
    let path = temp.join("steamDB.json");
    std::fs::write(&path, "{\n    \"version\": 0,\n    \"database\": [\n}").expect("写坏文件");

    let err = load_steam_db(&path).expect_err("应报错");
    assert_eq!(err.kind(), "parse_error");
    match err {
        rimsort_core::db::DbError::Json { line, column, .. } => {
            assert!(line >= 3, "行号应指向出错位置，实际 {line}");
            assert!(column >= 1);
        }
        other => panic!("应是带位置的 JSON 错误，实际：{other}"),
    }
}

#[test]
fn utf8_bom_is_tolerated() {
    let temp = TempDir::new("bom");
    let path = temp.join("steamDB.json");
    let mut bytes = vec![0xef, 0xbb, 0xbf];
    bytes.extend_from_slice(br#"{"version": 1, "database": {}}"#);
    std::fs::write(&path, bytes).expect("写");

    let db = load_steam_db(&path).expect("带 BOM 也应可读");
    assert_eq!(db.version, 1);
}

#[test]
fn verify_reports_sample_problems_without_writing() {
    let temp = TempDir::new("verify-sample");
    let path = temp.join("steamDB.json");
    std::fs::copy(fixture("steamdb-sample.json"), &path).expect("复制");
    let before = std::fs::read(&path).expect("读");

    let report = rimsort_core::db::verify(DbKind::Steam, &path).expect("体检");
    assert_eq!(report.entries, 3);
    assert!(report.unknown_fields.contains(&"futureField".to_string()));
    let after = std::fs::read(&path).expect("读");
    assert_eq!(before, after, "体检不得改文件");
}
