//! 设置迁移（ADR 0008 P1）：旧版扁平字段、run_args 旧形态、实例指针修复、版本上限。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rimsort_core::paths::Paths;
use rimsort_core::settings::{LoadStatus, SettingsError, SettingsStore};
use serde_json::{Value, json};

fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rimsort-settings-migrate-{tag}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("系统时间应晚于 UNIX_EPOCH")
            .as_nanos()
    ));
    fs::create_dir_all(&dir).expect("创建临时数据根");
    dir
}

fn write_json(path: &Path, value: &Value) {
    fs::write(path, serde_json::to_vec_pretty(value).expect("序列化")).expect("写设置文件");
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).expect("读设置文件")).expect("解析设置文件")
}

#[test]
fn legacy_flat_fields_become_default_instance() {
    let home = temp_home("legacy");
    let settings = home.join("settings.json");
    write_json(
        &settings,
        &json!({
            "game_folder": r"C:\Games\RimWorld",
            "config_folder": r"C:\Config",
            "local_folder": r"C:\Mods",
            "workshop_folder": r"D:\Workshop",
            "run_args": ["-logfile", r"C:\player.log"],
            "steamcmd_install_path": r"E:\SteamCMD",
            "font_size": 13
        }),
    );

    let store = SettingsStore::new(Paths::from_root(&home));
    let loaded = store.load().expect("迁移旧配置");
    assert_eq!(loaded.status, LoadStatus::Migrated { from: 0, to: 1 });
    assert_eq!(loaded.settings.current_instance, "Default");

    let instance = loaded.settings.active_instance().expect("Default 实例");
    assert_eq!(instance.name, "Default");
    assert_eq!(instance.game_folder, r"C:\Games\RimWorld");
    assert_eq!(instance.config_folder, r"C:\Config");
    assert_eq!(instance.local_folder, r"C:\Mods");
    assert_eq!(instance.workshop_folder, r"D:\Workshop");
    assert_eq!(instance.run_args, r"-logfile C:\player.log");
    assert_eq!(
        instance.steamcmd_install_path,
        home.join("instances").join("Default").display().to_string(),
        "旧版 steamcmd_install_path 是父目录语义，不能直接当作实例目录"
    );

    // 旧字段保留，不删除用户数据（I3）。
    let document = read_json(&settings);
    assert_eq!(document["game_folder"], json!(r"C:\Games\RimWorld"));
    assert_eq!(document["run_args"][0], json!("-logfile"));
    assert_eq!(document["schema_version"], json!(1));

    let warnings = loaded
        .warnings
        .iter()
        .map(|warning| warning.field.as_str())
        .collect::<Vec<_>>();
    assert!(
        warnings.contains(&"instances"),
        "应记录一次结构迁移：{warnings:?}"
    );

    fs::remove_dir_all(&home).ok();
}

#[test]
fn run_args_legacy_shapes_are_normalized() {
    let cases = [
        (json!([]), String::new()),
        (
            json!(["-logfile,/path,-flag"]),
            "-logfile /path -flag".to_owned(),
        ),
        (
            json!(["-logfile", "/path", "-flag"]),
            "-logfile /path -flag".to_owned(),
        ),
        (json!("-logfile /path"), "-logfile /path".to_owned()),
    ];

    for (index, (raw, expected)) in cases.into_iter().enumerate() {
        let home = temp_home(&format!("args-{index}"));
        let settings = home.join("settings.json");
        write_json(
            &settings,
            &json!({
                "schema_version": 1,
                "instances": {
                    "Default": {"name": "Default", "run_args": raw}
                },
                "current_instance": "Default"
            }),
        );

        let store = SettingsStore::new(Paths::from_root(&home));
        let loaded = store.load().expect("加载");
        let instance = loaded.settings.active_instance().expect("实例");
        assert_eq!(instance.run_args, expected, "第 {index} 个形态");

        fs::remove_dir_all(&home).ok();
    }
}

#[test]
fn unknown_current_instance_falls_back_to_an_existing_one() {
    let home = temp_home("current");
    let settings = home.join("settings.json");
    write_json(
        &settings,
        &json!({
            "schema_version": 1,
            "instances": {
                "Alpha": {"name": "Alpha"},
                "Beta": {"name": "Beta"}
            },
            "current_instance": "Missing",
            "current_instance_path": ""
        }),
    );

    let store = SettingsStore::new(Paths::from_root(&home));
    let loaded = store.load().expect("加载");
    assert_eq!(loaded.status, LoadStatus::Normalized);
    assert_eq!(loaded.settings.current_instance, "Alpha");
    assert_eq!(
        loaded.settings.current_instance_path,
        home.join("instances").join("Alpha").display().to_string()
    );

    fs::remove_dir_all(&home).ok();
}

#[test]
fn instance_folder_override_wins_over_default_layout() {
    let home = temp_home("override");
    let settings = home.join("settings.json");
    write_json(
        &settings,
        &json!({
            "schema_version": 1,
            "instances": {
                "Main": {
                    "name": "Main",
                    "instance_folder_override": r"E:\CustomInstance"
                }
            },
            "current_instance": "Main",
            "current_instance_path": ""
        }),
    );

    let store = SettingsStore::new(Paths::from_root(&home));
    let loaded = store.load().expect("加载");
    let instance = loaded.settings.active_instance().expect("实例");
    assert_eq!(
        instance.resolved_folder(&home),
        PathBuf::from(r"E:\CustomInstance")
    );
    assert_eq!(loaded.settings.current_instance_path, r"E:\CustomInstance");

    fs::remove_dir_all(&home).ok();
}

#[test]
fn newer_schema_version_is_refused_without_touching_the_file() {
    let home = temp_home("future");
    let settings = home.join("settings.json");
    let sample = json!({"schema_version": 2, "font_size": 15});
    write_json(&settings, &sample);
    let before = fs::read(&settings).expect("读原始文件");

    let store = SettingsStore::new(Paths::from_root(&home));
    let error = store.load().expect_err("未来版本应拒绝");
    match error {
        SettingsError::UnsupportedSchema {
            found, supported, ..
        } => {
            assert_eq!(found, 2);
            assert_eq!(supported, 1);
        }
        other => panic!("错误类型不符：{other:?}"),
    }
    assert_eq!(fs::read(&settings).expect("读回"), before);

    fs::remove_dir_all(&home).ok();
}

#[test]
fn invalid_schema_version_is_reported() {
    let home = temp_home("bad-version");
    let settings = home.join("settings.json");
    write_json(&settings, &json!({"schema_version": "one"}));

    let store = SettingsStore::new(Paths::from_root(&home));
    let error = store.load().expect_err("字符串版本号应报错");
    assert!(
        matches!(error, SettingsError::InvalidSchema { .. }),
        "错误类型：{error:?}"
    );

    fs::remove_dir_all(&home).ok();
}

#[test]
fn migration_is_stable_across_repeated_loads() {
    let home = temp_home("stable");
    let settings = home.join("settings.json");
    write_json(
        &settings,
        &json!({
            "game_folder": r"C:\Games\RimWorld",
            "run_args": ["-a,-b"],
            "current_instance": "Nope"
        }),
    );

    let store = SettingsStore::new(Paths::from_root(&home));
    let first = store.load().expect("第一次迁移");
    let bytes = fs::read(&settings).expect("读回");
    let second = store.load().expect("第二次加载");

    assert_eq!(first.status, LoadStatus::Migrated { from: 0, to: 1 });
    assert_eq!(second.status, LoadStatus::Unchanged);
    assert!(second.backup.is_none());
    assert_eq!(fs::read(&settings).expect("读回第二次"), bytes);

    fs::remove_dir_all(&home).ok();
}
