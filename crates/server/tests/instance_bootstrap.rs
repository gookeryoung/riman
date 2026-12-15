//! 启动装配的集成用例：`settings.json` → 扫描 → `ModsConfig.xml` 的激活顺序。

use std::path::{Path, PathBuf};

use rimsort_core::Paths;
use rimsort_server::instance::bootstrap;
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
    let boot = bootstrap(&paths);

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
    let boot = bootstrap(&paths);

    // 首次运行：设置迁移会补出默认实例，但目录全空，所以没有模组也没有激活项。
    assert!(boot.mods.is_empty());
    assert!(boot.active.is_empty());
    let instance = boot.instance.expect("默认实例应被补出来");
    assert_eq!(instance.name, "Default");
    assert!(instance.local_folder.is_none());
    assert!(instance.workshop_folder.is_none());
}
