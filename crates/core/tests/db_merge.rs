//! 库更新的合并语义（ADR 0004 D5）：保留手工字段、规则整体替换、空对象修剪。

mod db_support;

use db_support::TempDir;
use rimsort_core::db::{MergeOptions, update_json_file};
use serde_json::{Value, json};

#[test]
fn update_keeps_hand_added_fields_and_replaces_rule_lists() {
    let temp = TempDir::new("merge-file");
    let path = temp.join("steamDB.json");
    let existing = json!({
        "version": 1,
        "database": {
            "111": {
                "packageId": "a.mod",
                "name": "Old Name",
                "handWritten": {"note": "keep me"},
                "dependencies": {}
            },
            "222": {
                "packageId": "b.mod",
                "name": "B"
            }
        }
    });
    std::fs::write(&path, serde_json::to_vec_pretty(&existing).expect("序列化")).expect("写旧库");

    let patch = json!({
        "version": 1,
        "database": {
            "111": {
                "packageId": "a.mod",
                "name": "New Name"
            },
            "333": {
                "packageId": "c.mod"
            }
        }
    });

    update_json_file(&path, &patch, &MergeOptions::db_builder()).expect("合并");

    let merged: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("读")).expect("解析");
    assert_eq!(merged["database"]["111"]["name"], json!("New Name"));
    assert_eq!(
        merged["database"]["111"]["handWritten"]["note"],
        json!("keep me")
    );
    assert_eq!(
        merged["database"]["222"]["name"],
        json!("B"),
        "补丁没提到的条目应保留"
    );
    assert_eq!(merged["database"]["333"]["packageId"], json!("c.mod"));
    // 空的 dependencies 被修剪（不在 prune 例外里）。
    assert!(merged["database"]["111"].get("dependencies").is_none());
}

#[test]
fn rule_merge_drops_removed_load_rules() {
    let temp = TempDir::new("merge-rules");
    let path = temp.join("communityRules.json");
    let existing = json!({
        "timestamp": 1,
        "rules": {
            "a.b": {
                "loadAfter": {"x.y": {"name": "X"}, "z.w": {"name": "Z"}},
                "handNote": "keep"
            }
        }
    });
    std::fs::write(&path, serde_json::to_vec_pretty(&existing).expect("序列化")).expect("写");

    let patch = json!({
        "timestamp": 2,
        "rules": {
            "a.b": {
                "loadAfter": {"x.y": {"name": "X2"}}
            }
        }
    });
    update_json_file(&path, &patch, &MergeOptions::db_builder()).expect("合并");

    let merged: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("读")).expect("解析");
    assert_eq!(merged["timestamp"], json!(2));
    assert_eq!(
        merged["rules"]["a.b"]["loadAfter"]["x.y"]["name"],
        json!("X2")
    );
    assert!(
        merged["rules"]["a.b"]["loadAfter"].get("z.w").is_none(),
        "recurse 例外应整体替换，上游删掉的规则不能被旧值复活"
    );
    assert_eq!(merged["rules"]["a.b"]["handNote"], json!("keep"));
}

#[test]
fn update_without_existing_file_writes_patch() {
    let temp = TempDir::new("merge-new");
    let path = temp.join("UseThisInstead").join("replacements.json");

    let patch = json!({"111": {"newName": "N", "newPackageId": "n.m"}});
    update_json_file(&path, &patch, &MergeOptions::db_builder()).expect("新建");

    let written: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("读")).expect("解析");
    assert_eq!(written, patch);
}
