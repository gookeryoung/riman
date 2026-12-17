//! 设置读写（ADR 0008 P0）：默认创建、未知字段保留、幂等、备份、只读降级、原子写。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rimsort_core::paths::Paths;
use rimsort_core::settings::{LoadStatus, SettingsError, SettingsStore};
use serde_json::{Value, json};

fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rimsort-settings-io-{tag}-{}-{}",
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

fn backup_count(home: &Path) -> usize {
    fs::read_dir(home.join("backups").join("settings"))
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().starts_with("settings-"))
                .count()
        })
        .unwrap_or(0)
}

fn python_style_sample() -> Value {
    json!({
        "current_instance": "Main",
        "current_instance_path": "C:\\Users\\Test\\AppData\\Roaming\\RimSort\\instances\\Main",
        "instances": {
            "Main": {
                "name": "Main",
                "game_folder": "C:\\Program Files (x86)\\Steam\\steamapps\\common\\RimWorld",
                "config_folder": "C:\\Users\\Test\\AppData\\LocalLow\\Ludeon Studios\\RimWorld by Ludeon Studios\\Config",
                "local_folder": "C:\\Games\\RimWorld\\Mods",
                "workshop_folder": "",
                "run_args": "-logfile C:\\Users\\Test\\player.log",
                "steamcmd_auto_clear_depot_cache": true,
                "steamcmd_install_path": "D:\\RimSort\\instances\\Main",
                "steamcmd_ignore": false,
                "steam_client_integration": false,
                "launch_via_steam_protocol": false,
                "instance_folder_override": "",
                "initial_setup": false,
                "future_instance_flag": "keep me"
            }
        },
        "font_size": 14,
        "future_block": {"nested": [1, 2, 3], "text": "中文原样"}
    })
}

#[test]
fn creates_default_settings_when_missing() {
    let home = temp_home("create");
    let store = SettingsStore::new(Paths::from_root(&home));

    let loaded = store.load().expect("首次加载");
    assert_eq!(loaded.status, LoadStatus::Created);
    assert_eq!(loaded.schema_version, 1);
    assert!(loaded.warnings.is_empty());
    assert!(loaded.read_only.is_none());
    assert_eq!(loaded.settings.current_instance, "Default");
    assert!(loaded.settings.active_instance().is_some());

    let document = read_json(&home.join("settings.json"));
    assert_eq!(document["schema_version"], json!(1));
    assert_eq!(document["sorting_algorithm"], json!("Topological"));
    assert_eq!(document["instances"]["Default"]["name"], json!("Default"));

    assert!(home.join("dbs").is_dir());
    assert!(home.join("modlists").is_dir());
    assert!(home.join("backups").join("settings").is_dir());

    fs::remove_dir_all(&home).ok();
}

#[test]
fn keeps_unknown_fields_and_windows_paths() {
    let home = temp_home("unknown");
    let settings = home.join("settings.json");
    write_json(&settings, &python_style_sample());

    let store = SettingsStore::new(Paths::from_root(&home));
    let loaded = store.load().expect("加载 Python 风格配置");
    assert_eq!(
        loaded.status,
        LoadStatus::Migrated { from: 0, to: 1 },
        "缺少 schema_version 时应升级"
    );
    assert!(loaded.backup.is_some(), "迁移前必须备份");

    let instance = loaded.settings.active_instance().expect("当前实例");
    assert_eq!(
        instance.game_folder,
        r"C:\Program Files (x86)\Steam\steamapps\common\RimWorld"
    );
    assert_eq!(instance.run_args, r"-logfile C:\Users\Test\player.log");

    let document = read_json(&settings);
    assert_eq!(document["schema_version"], json!(1));
    assert_eq!(document["future_block"]["nested"], json!([1, 2, 3]));
    assert_eq!(
        document["instances"]["Main"]["future_instance_flag"],
        json!("keep me")
    );
    assert_eq!(
        document["instances"]["Main"]["game_folder"],
        json!(r"C:\Program Files (x86)\Steam\steamapps\common\RimWorld")
    );

    fs::remove_dir_all(&home).ok();
}

#[test]
fn load_is_idempotent() {
    let home = temp_home("idempotent");
    let settings = home.join("settings.json");
    write_json(&settings, &python_style_sample());

    let store = SettingsStore::new(Paths::from_root(&home));
    let first = store.load().expect("第一次加载");
    assert_eq!(first.status, LoadStatus::Migrated { from: 0, to: 1 });
    let first_bytes = fs::read(&settings).expect("读第一次结果");
    let first_backups = backup_count(&home);
    assert!(first_backups >= 1);

    let second = store.load().expect("第二次加载");
    assert_eq!(second.status, LoadStatus::Unchanged);
    assert!(second.backup.is_none(), "语义未变时不应再备份");
    assert_eq!(fs::read(&settings).expect("读第二次结果"), first_bytes);
    assert_eq!(backup_count(&home), first_backups);

    fs::remove_dir_all(&home).ok();
}

#[test]
fn save_preserves_unknown_fields_and_format() {
    let home = temp_home("save");
    let settings = home.join("settings.json");
    write_json(&settings, &python_style_sample());

    let store = SettingsStore::new(Paths::from_root(&home));
    let mut loaded = store.load().expect("加载");
    loaded.settings.font_size = 16;
    store.save(&loaded.settings).expect("保存");

    let document = read_json(&settings);
    assert_eq!(document["font_size"], json!(16));
    assert_eq!(document["future_block"]["text"], json!("中文原样"));
    assert_eq!(
        document["instances"]["Main"]["future_instance_flag"],
        json!("keep me")
    );

    let text = fs::read_to_string(&settings).expect("读文本");
    assert!(text.starts_with("{\n    \""), "四空格缩进：{text:?}");
    assert!(text.ends_with("}\n"), "末尾换行：{text:?}");

    fs::remove_dir_all(&home).ok();
}

#[test]
fn corrupt_json_is_reported_and_left_untouched() {
    let home = temp_home("corrupt");
    let settings = home.join("settings.json");
    fs::write(&settings, b"{ this is not json").expect("写坏文件");

    let store = SettingsStore::new(Paths::from_root(&home));
    let error = store.load().expect_err("坏 JSON 应报错");
    assert!(
        matches!(error, SettingsError::Json { .. }),
        "错误类型：{error:?}"
    );
    assert_eq!(
        fs::read(&settings).expect("读回"),
        b"{ this is not json",
        "损坏的文件不能被改写"
    );

    fs::remove_dir_all(&home).ok();
}

#[test]
fn backup_failure_degrades_to_read_only() {
    let home = temp_home("readonly");
    let settings = home.join("settings.json");
    let sample = python_style_sample();
    write_json(&settings, &sample);

    // 让 backups/settings 变成普通文件：备份必然失败，但设置本身仍可读。
    fs::create_dir_all(home.join("backups")).expect("建 backups");
    fs::write(home.join("backups").join("settings"), b"not a directory").expect("占位文件");
    let before = fs::read(&settings).expect("读原始文件");

    let store = SettingsStore::new(Paths::from_root(&home));
    let loaded = store.load().expect("迁移失败不应让加载失败");
    assert!(loaded.is_read_only(), "备份失败应降级为只读");
    assert_eq!(
        fs::read(&settings).expect("读回"),
        before,
        "只读模式不得写回"
    );
    assert_eq!(loaded.settings.font_size, 14, "内存里的设置仍可用");
    assert!(loaded.settings.active_instance().is_some());

    fs::remove_dir_all(&home).ok();
}

#[test]
fn writing_leaves_no_temp_files() {
    let home = temp_home("tmp");
    let store = SettingsStore::new(Paths::from_root(&home));
    store.load().expect("创建默认设置");

    let leftovers: Vec<String> = fs::read_dir(&home)
        .expect("列目录")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "残留临时文件：{leftovers:?}");

    fs::remove_dir_all(&home).ok();
}

#[test]
fn backup_retention_is_capped() {
    let home = temp_home("retention");
    let settings = home.join("settings.json");
    let store = SettingsStore::new(Paths::from_root(&home)).with_backup_limit(3);

    write_json(&settings, &json!({"schema_version": 1, "font_size": 10}));

    // 每次改一个值再加载：schema 已是最新，但补齐字段会触发一次备份。
    for size in 11..=16 {
        write_json(&settings, &json!({"schema_version": 1, "font_size": size}));
        store.load().expect("加载并归一化");
    }

    assert!(
        backup_count(&home) <= 3,
        "备份超过上限：{}",
        backup_count(&home)
    );

    fs::remove_dir_all(&home).ok();
}

#[test]
fn load_read_only_never_writes_settings_or_backups() {
    let home = temp_home("load-readonly");
    let store = SettingsStore::new(Paths::from_root(&home));
    let settings_file = home.join("settings.json");

    // 缺失时返回默认设置，但不创建 settings.json 或目录。
    let defaults = store.load_read_only().expect("只读加载默认设置");
    assert_eq!(defaults.current_instance, "Default");
    assert!(!settings_file.exists(), "只读加载不应创建 settings.json");

    // 已有文件即使需要归一化，也只读不写、不做备份。
    let raw = r#"{"schema_version":1,"current_instance":"Main","instances":{"Main":{"name":"Main","config_folder":"C:/cfg"}}}"#;
    fs::write(&settings_file, raw).expect("写原始设置");
    let loaded = store.load_read_only().expect("只读加载已有设置");
    assert_eq!(loaded.current_instance, "Main");
    assert_eq!(
        loaded
            .active_instance()
            .map(|instance| instance.config_folder.as_str()),
        Some("C:/cfg")
    );
    assert_eq!(
        fs::read_to_string(&settings_file).expect("重读设置"),
        raw,
        "只读加载不应改写原文件"
    );
    assert!(!home.join("backups").exists(), "只读加载不应创建备份目录");

    fs::remove_dir_all(&home).ok();
}
