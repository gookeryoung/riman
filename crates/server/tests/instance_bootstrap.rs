//! 启动装配的集成用例：`settings.json` → 扫描 → `ModsConfig.xml` 的激活顺序。

use std::path::{Path, PathBuf};

use rimsort_core::Paths;
use rimsort_integrations::autodetect::DetectedPaths;
use rimsort_server::instance::bootstrap_with;
use serde_json::json;

fn fixture_mods() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../core/tests/fixtures/mods")
        .canonicalize()
        .expect("fixture 模组目录应存在")
}

fn write_settings(root: &Path, local_folder: &Path, config_folder: &Path) {
    let settings = json!({
        "schema_version": 1,
        "current_instance": "Default",
        "instances": {
            "Default": {
                "name": "Default",
                "game_folder": "",
                "local_folder": local_folder.display().to_string(),
                "workshop_folder": "",
                "config_folder": config_folder.display().to_string()
            }
        }
    });
    std::fs::write(
        root.join("settings.json"),
        serde_json::to_vec_pretty(&settings).expect("序列化设置"),
    )
    .expect("写 settings.json");
}

fn write_mods_config(dir: &Path) {
    let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<ModsConfigData>
  <version>1.6.0</version>
  <activeMods>
    <li>Carol.Versioned</li>
    <li>Bob.Workbench</li>
    <li>Gone.Missing</li>
  </activeMods>
  <knownExpansions />
</ModsConfigData>
"#;
    std::fs::write(dir.join("ModsConfig.xml"), xml).expect("写 ModsConfig.xml");
}

#[test]
fn bootstrap_scans_local_folder_and_restores_active_order() {
    let root = std::env::temp_dir().join(format!(
        "rimsort-bootstrap-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("系统时间应晚于 UNIX_EPOCH")
            .as_nanos()
    ));
    let config_dir = root.join("config");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    std::fs::create_dir_all(root.join("instances")).expect("建实例目录");

    let local = fixture_mods();
    write_settings(&root, &local, &config_dir);
    write_mods_config(&config_dir);

    let paths = Paths::from_root(root);
    // 不探测真实机器上的 Steam / RimWorld（H14）。
    let boot = bootstrap_with(&paths, || None);

    assert_eq!(boot.mods.len(), 7, "fixture 有 7 个模组目录");
    assert!(
        boot.warnings.iter().all(|w| !w.contains("扫描")),
        "{:?}",
        boot.warnings
    );

    let active: Vec<String> = boot
        .active
        .iter()
        .map(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_string()
        })
        .collect();
    assert_eq!(
        active,
        vec!["Carol.Versioned", "Bob.Workbench"],
        "顺序按 ModsConfig，缺失的条目跳过"
    );

    let instance = boot.instance.expect("应解析出实例");
    assert_eq!(instance.name, "Default");
    assert_eq!(instance.mods_config, config_dir.join("ModsConfig.xml"));
    assert_eq!(instance.local_folder.as_deref(), Some(local.as_path()));
    assert!(instance.workshop_folder.is_none(), "空路径不该当成目录");
}

#[test]
fn bootstrap_with_empty_instance_returns_empty_list() {
    let root = std::env::temp_dir().join(format!(
        "rimsort-bootstrap-none-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("系统时间应晚于 UNIX_EPOCH")
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).expect("建目录");
    std::fs::write(
        root.join("settings.json"),
        br#"{"schema_version":1,"current_instance":"Default","instances":{}}"#,
    )
    .expect("写 settings.json");

    let paths = Paths::from_root(root);
    let boot = bootstrap_with(&paths, || None);

    // 首次运行：设置迁移会补出默认实例，但目录全空，所以没有模组也没有激活项。
    assert!(boot.mods.is_empty());
    assert!(boot.active.is_empty());
    let instance = boot.instance.expect("默认实例应被补出来");
    assert_eq!(instance.name, "Default");
    assert!(instance.local_folder.is_none());
    assert!(instance.workshop_folder.is_none());
}

#[test]
fn bootstrap_autodetects_empty_fields_persists_and_scans_them() {
    let root = std::env::temp_dir().join(format!(
        "rimsort-bootstrap-detect-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("系统时间应晚于 UNIX_EPOCH")
            .as_nanos()
    ));
    let game_dir = root.join("detected-game");
    let config_dir = root.join("detected-config");
    let workshop_dir = root.join("detected-workshop");
    std::fs::create_dir_all(&game_dir).expect("建游戏目录");
    std::fs::create_dir_all(&config_dir).expect("建配置目录");
    std::fs::create_dir_all(&workshop_dir).expect("建创意工坊目录");
    std::fs::write(
        root.join("settings.json"),
        br#"{"schema_version":1,"current_instance":"Default","instances":{}}"#,
    )
    .expect("写 settings.json");
    write_mods_config(&config_dir);

    let local = fixture_mods();
    let detected = DetectedPaths {
        steam_root: None,
        game_folder: game_dir.clone(),
        config_folder: config_dir.clone(),
        local_folder: local.clone(),
        workshop_folder: workshop_dir.clone(),
    };
    let paths = Paths::from_root(root.clone());
    let boot = bootstrap_with(&paths, || Some(detected.clone()));

    assert_eq!(boot.mods.len(), 7, "探测到的 local_folder 被扫描");
    let active: Vec<String> = boot
        .active
        .iter()
        .map(|path| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(active, vec!["Carol.Versioned", "Bob.Workbench"]);

    // 探测结果写回 settings.json（只填空 + 打开 Steam 集成开关）。
    let saved: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("settings.json")).expect("读回 settings.json"),
    )
    .expect("解析 settings.json");
    let instance = &saved["instances"]["Default"];
    assert_eq!(instance["game_folder"], game_dir.display().to_string());
    assert_eq!(instance["config_folder"], config_dir.display().to_string());
    assert_eq!(instance["local_folder"], local.display().to_string());
    assert_eq!(
        instance["workshop_folder"],
        workshop_dir.display().to_string()
    );
    assert_eq!(instance["steam_client_integration"], true);
    assert_eq!(instance["launch_via_steam_protocol"], true);
    // 写回前有备份（ADR 0008 D4）。
    assert!(root.join("backups").join("settings").is_dir());

    // 字段已配齐：再次启动不应再探测。
    let again = bootstrap_with(&paths, || panic!("路径已配齐时不该再探测"));
    assert_eq!(again.mods.len(), 7);
    std::fs::remove_dir_all(&root).ok();
}
