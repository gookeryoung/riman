//! 用户数据根目录迁移的集成测试（ADR 0014 测试清单）。
//!
//! 全部在临时目录内完成，绝不读写真实 `~/.rimsort-rs` 或 `%LOCALAPPDATA%\RimSort`（H14）。

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rimsort_core::Paths;
use rimsort_core::migration::{
    self, MANIFEST_FILE, MigrationError, MigrationMode, MigrationProgress, MigrationReport,
};
use serde_json::{Value, json};

fn temp_base(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("系统时间应晚于 UNIX_EPOCH")
        .as_nanos();
    let base = std::env::temp_dir().join(format!(
        "rimsort-migration-{tag}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&base).expect("创建测试根目录");
    base
}

struct Fixture {
    base: PathBuf,
    legacy: PathBuf,
    target: PathBuf,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let base = temp_base(tag);
        let legacy = base.join("legacy");
        let target = base.join(".rimsort-rs");
        fs::create_dir_all(&legacy).expect("创建旧根");
        Self {
            base,
            legacy,
            target,
        }
    }

    fn paths(&self) -> Paths {
        Paths::from_root(&self.target).with_legacy_roots(vec![self.legacy.clone()])
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
        let _ = fs::remove_dir_all(self.base.with_file_name(format!(
            "{}.migrating",
            self.target.file_name().unwrap_or_default().to_string_lossy()
        )));
    }
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("创建父目录");
    }
    fs::write(path, bytes).expect("写测试文件");
}

fn display(path: &Path) -> String {
    path.display().to_string()
}

fn seed_legacy(legacy: &Path) {
    let settings = json!({
        "schema_version": 1,
        "current_instance_path": display(&legacy.join("instances").join("Default")),
        "instances": {
            "Default": {
                "name": "Default",
                "steamcmd_install_path": display(&legacy.join("instances").join("Default")),
                "instance_folder_override": display(&legacy.join("custom-instance")),
                "game_folder": r"C:\Program Files (x86)\Steam\steamapps\common\RimWorld",
                "custom_unknown_field": true
            },
            "Custom": {
                "steamcmd_install_path": r"D:\Games\RimSort-SteamCMD",
                "instance_folder_override": ""
            }
        },
        "external_steam_metadata_source": "Configured file path",
        "external_steam_metadata_file_path": display(&legacy.join("dbs").join("custom-steam.json")),
        "external_community_rules_metadata_source": "Configured URL",
        "external_community_rules_metadata_file_path": display(&legacy.join("communityRules.json")),
        "external_user_rules_metadata_source": "Configured file path",
        "external_user_rules_metadata_file_path": r"E:\SharedRules\userRules.json",
        "keep_unknown_top": 42
    });
    write_file(
        &legacy.join("settings.json"),
        serde_json::to_string_pretty(&settings)
            .expect("序列化 settings")
            .as_bytes(),
    );
    write_file(&legacy.join("ui-prefs.json"), b"{\"theme\":\"dark\"}\n");
    write_file(
        &legacy.join("modlists").join("default.json"),
        b"{\"mods\":[]}\n",
    );
    write_file(
        &legacy.join("modlists").join("another.json"),
        b"{\"mods\":[1]}\n",
    );
    write_file(&legacy.join("themes").join("dark.css"), b"body{}\n");
    write_file(&legacy.join("dbs").join("steamDB.json"), b"{\"app\":1}\n");
    write_file(
        &legacy.join("dbs").join("custom-steam.json"),
        b"{\"custom\":true}\n",
    );
    write_file(
        &legacy.join("dbs").join("userRules.json"),
        b"{\"rules\":[]}\n",
    );
    write_file(&legacy.join("dbs").join("ignore.json"), b"{}\n");
    write_file(&legacy.join("dbs").join("aux.db"), b"sqlite-bytes");
    write_file(
        &legacy
            .join("backups")
            .join("settings")
            .join("settings-1.json"),
        b"{}\n",
    );
    write_file(
        &legacy.join("backups").join("saves").join("save1.zip"),
        b"save",
    );
    write_file(
        &legacy
            .join("instances")
            .join("Default")
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join("294100")
            .join("123")
            .join("About.xml"),
        b"<ModMetaData/>",
    );
    write_file(
        &legacy
            .join("instances")
            .join("Default")
            .join("instances.json"),
        b"{\"instances\":[]}\n",
    );
    // 以下都应被排除/跳过。
    write_file(
        &legacy.join("cache").join("steam").join("cache.json"),
        b"{}",
    );
    write_file(&legacy.join("logs").join("2026-12-16.log"), b"log");
    write_file(&legacy.join("Logs").join("2026-12-16.log"), b"log");
    write_file(&legacy.join("browser").join("profile.bin"), b"bin");
    write_file(&legacy.join("instances.lock"), b"pid=1\n");
    write_file(&legacy.join("settings.json.tmp"), b"tmp");
    write_file(&legacy.join("dbs").join("stale.tmp"), b"tmp");
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).expect("读目录") {
            let entry = entry.expect("目录项");
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).expect("元数据");
            if meta.is_dir() {
                walk(root, &path, out);
            } else if meta.is_file() {
                let rel = path.strip_prefix(root).expect("相对路径").to_path_buf();
                out.insert(rel, fs::read(&path).expect("读文件"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn read_settings(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).expect("读 settings")).expect("解析 settings")
}

#[test]
fn full_migration_copies_expected_tree_and_rewrites_only_legacy_paths() {
    let fixture = Fixture::new("full");
    seed_legacy(&fixture.legacy);
    let before = snapshot(&fixture.legacy);
    let events = Arc::new(Mutex::new(Vec::<MigrationProgress>::new()));
    let sink = Arc::clone(&events);
    let report = migration::migrate(
        &fixture.paths(),
        &fixture.legacy,
        MigrationMode::Full,
        false,
        Some(&move |progress| sink.lock().expect("锁").push(progress)),
    )
    .expect("迁移应成功");

    assert_eq!(report.schema_version, 1);
    assert_eq!(report.mode, MigrationMode::Full);
    assert_eq!(
        report.files, 14,
        "排除 cache/logs/browser/lock/tmp 后应复制 14 个文件"
    );
    assert!(report.bytes > 0);
    assert!(report.warnings.is_empty());

    let rewritten_fields: Vec<&str> = report
        .rewritten
        .iter()
        .map(|item| item.field.as_str())
        .collect();
    assert_eq!(
        rewritten_fields,
        vec![
            "current_instance_path",
            "instances.Default.steamcmd_install_path",
            "instances.Default.instance_folder_override",
            "external_steam_metadata_file_path"
        ]
    );

    assert!(fixture.target.join("settings.json").is_file());
    assert!(fixture.target.join("ui-prefs.json").is_file());
    assert!(
        fixture
            .target
            .join("modlists")
            .join("default.json")
            .is_file()
    );
    assert!(fixture.target.join("themes").join("dark.css").is_file());
    assert!(fixture.target.join("dbs").join("aux.db").is_file());
    assert!(
        fixture
            .target
            .join("instances")
            .join("Default")
            .join("instances.json")
            .is_file()
    );
    assert!(fixture.target.join("logs").is_dir(), "应补齐 logs 目录");
    assert!(
        !fixture
            .target
            .join("cache")
            .join("steam")
            .join("cache.json")
            .exists()
    );
    assert!(
        !fixture.target.join("logs").join("2026-12-16.log").exists(),
        "大小写不同的 Logs/ 同样排除"
    );
    assert!(!fixture.target.join("browser").exists());
    assert!(!fixture.target.join("instances.lock").exists());
    assert!(!fixture.target.join("settings.json.tmp").exists());
    assert!(!fixture.target.join("dbs").join("stale.tmp").exists());

    let settings = read_settings(&fixture.target.join("settings.json"));
    let target_instance = display(&fixture.target.join("instances").join("Default"));
    assert_eq!(settings["current_instance_path"], json!(target_instance));
    assert_eq!(
        settings["instances"]["Default"]["steamcmd_install_path"],
        json!(target_instance)
    );
    assert_eq!(
        settings["instances"]["Default"]["instance_folder_override"],
        json!(display(&fixture.target.join("custom-instance")))
    );
    assert_eq!(
        settings["instances"]["Default"]["game_folder"],
        json!(r"C:\Program Files (x86)\Steam\steamapps\common\RimWorld"),
        "游戏目录不在旧根下，不改写"
    );
    assert_eq!(
        settings["instances"]["Custom"]["steamcmd_install_path"],
        json!(r"D:\Games\RimSort-SteamCMD"),
        "旧根外的路径原样保留"
    );
    assert_eq!(
        settings["external_steam_metadata_file_path"],
        json!(display(
            &fixture.target.join("dbs").join("custom-steam.json")
        ))
    );
    assert_eq!(
        settings["external_community_rules_metadata_file_path"],
        json!(display(&fixture.legacy.join("communityRules.json"))),
        "非 Configured file path 的字段不改写"
    );
    assert_eq!(
        settings["external_user_rules_metadata_file_path"],
        json!(r"E:\SharedRules\userRules.json")
    );
    assert_eq!(
        settings["instances"]["Default"]["custom_unknown_field"],
        json!(true)
    );
    assert_eq!(settings["keep_unknown_top"], json!(42));

    let manifest = migration::read_manifest(&fixture.target).expect("应能读到清单");
    assert_eq!(manifest, report);
    let manifest_text = fs::read_to_string(fixture.target.join(MANIFEST_FILE)).expect("读清单");
    let manifest_json: Value = serde_json::from_str(&manifest_text).expect("清单为 JSON");
    assert_eq!(manifest_json["mode"], json!("full"));
    assert_eq!(
        manifest_json["source_root"],
        json!(display(&fixture.legacy))
    );
    assert_eq!(
        manifest_json["target_root"],
        json!(display(&fixture.target))
    );

    assert_eq!(snapshot(&fixture.legacy), before, "旧根必须逐字节保持不变");

    let phases: Vec<&str> = events
        .lock()
        .expect("锁")
        .iter()
        .map(|event| event.phase)
        .collect();
    for expected in [
        "scanning",
        "copying",
        "rewriting",
        "verifying",
        "committing",
    ] {
        assert!(
            phases.contains(&expected),
            "缺少阶段 {expected}：{phases:?}"
        );
    }
    let last = events.lock().expect("锁").last().cloned().expect("有进度");
    assert_eq!(last.phase, "committing");
    assert_eq!(last.copied_bytes, last.total_bytes);
    assert_eq!(last.files_done, last.files_total);
}

#[test]
fn config_migration_skips_instances_and_other_backups() {
    let fixture = Fixture::new("config");
    seed_legacy(&fixture.legacy);
    let before = snapshot(&fixture.legacy);
    let report = migration::migrate(
        &fixture.paths(),
        &fixture.legacy,
        MigrationMode::Config,
        false,
        None,
    )
    .expect("配置模式迁移应成功");

    assert_eq!(report.files, 11);
    assert!(fixture.target.join("settings.json").is_file());
    assert!(
        fixture
            .target
            .join("modlists")
            .join("default.json")
            .is_file()
    );
    assert!(fixture.target.join("themes").join("dark.css").is_file());
    assert!(fixture.target.join("dbs").join("aux.db").is_file());
    assert!(
        fixture
            .target
            .join("backups")
            .join("settings")
            .join("settings-1.json")
            .is_file()
    );
    assert!(!fixture.target.join("backups").join("saves").exists());
    assert!(
        !fixture
            .target
            .join("instances")
            .join("Default")
            .join("instances.json")
            .exists()
    );

    let settings = read_settings(&fixture.target.join("settings.json"));
    assert_eq!(
        settings["instances"]["Default"]["steamcmd_install_path"],
        json!(display(&fixture.target.join("instances").join("Default"))),
        "config 模式也必须把工作空间路径改到新根，避免向旧根写入"
    );
    assert_eq!(snapshot(&fixture.legacy), before);
}

#[test]
fn migration_refuses_initialized_or_non_empty_target() {
    let fixture = Fixture::new("refuse");
    seed_legacy(&fixture.legacy);
    let before = snapshot(&fixture.legacy);

    write_file(&fixture.target.join("settings.json"), b"{\"keep\":true}\n");
    let error = migration::migrate(
        &fixture.paths(),
        &fixture.legacy,
        MigrationMode::Full,
        false,
        None,
    )
    .expect_err("已初始化的目标应拒绝");
    assert!(
        matches!(error, MigrationError::AlreadyInitialized { .. }),
        "{error}"
    );
    assert_eq!(
        fs::read_to_string(fixture.target.join("settings.json")).expect("目标设置"),
        "{\"keep\":true}\n"
    );
    assert!(!fixture.target.join(MANIFEST_FILE).exists());
    assert_eq!(snapshot(&fixture.legacy), before);

    // 非空但未初始化的目录同样拒绝。
    let fixture2 = Fixture::new("non-empty");
    seed_legacy(&fixture2.legacy);
    write_file(&fixture2.target.join("stray.txt"), b"x");
    let error = migration::migrate(
        &fixture2.paths(),
        &fixture2.legacy,
        MigrationMode::Full,
        false,
        None,
    )
    .expect_err("非空目标应拒绝");
    assert!(
        matches!(error, MigrationError::TargetNotEmpty { .. }),
        "{error}"
    );
    assert!(fixture2.target.join("stray.txt").is_file());
    assert!(!fixture2.target.join("settings.json").exists());
    assert!(!fixture2.paths().migration_staging_dir().exists());
}

#[test]
fn migration_into_existing_empty_target_succeeds() {
    let fixture = Fixture::new("empty-target");
    seed_legacy(&fixture.legacy);
    fs::create_dir_all(&fixture.target).expect("预建空目标目录");
    let report = migration::migrate(
        &fixture.paths(),
        &fixture.legacy,
        MigrationMode::Full,
        false,
        None,
    )
    .expect("空目标目录应可迁移");
    assert_eq!(report.files, 14);
    assert!(fixture.target.join("settings.json").is_file());
    assert!(!fixture.paths().migration_staging_dir().exists());
}

#[test]
fn invalid_legacy_settings_aborts_and_leaves_no_target_or_staging() {
    let fixture = Fixture::new("invalid");
    write_file(&fixture.legacy.join("settings.json"), b"{ not json");
    write_file(&fixture.legacy.join("ui-prefs.json"), b"{}\n");
    let error = migration::migrate(
        &fixture.paths(),
        &fixture.legacy,
        MigrationMode::Full,
        false,
        None,
    )
    .expect_err("损坏的 settings.json 应中止迁移");
    assert!(
        matches!(error, MigrationError::InvalidSettings { .. }),
        "{error}"
    );
    assert!(!fixture.target.exists(), "失败不得留下目标根");
    assert!(
        !fixture.paths().migration_staging_dir().exists(),
        "失败应清理暂存"
    );
    assert_eq!(
        fs::read_to_string(fixture.legacy.join("settings.json")).expect("旧设置仍在"),
        "{ not json"
    );
}

#[test]
fn dry_run_plans_without_writing() {
    let fixture = Fixture::new("dry-run");
    seed_legacy(&fixture.legacy);
    let before = snapshot(&fixture.legacy);
    let report = migration::migrate(
        &fixture.paths(),
        &fixture.legacy,
        MigrationMode::Full,
        true,
        None,
    )
    .expect("dry-run 应成功");
    assert_eq!(report.files, 14);
    assert_eq!(report.rewritten.len(), 4);
    assert_eq!(report.mode, MigrationMode::Full);
    assert!(!fixture.target.exists());
    assert!(!fixture.paths().migration_staging_dir().exists());
    assert!(
        !fixture.paths().migration_lock_file().exists(),
        "dry-run 不应创建迁移锁"
    );
    assert_eq!(snapshot(&fixture.legacy), before);
}

#[test]
fn migration_is_idempotent_after_success() {
    let fixture = Fixture::new("idempotent");
    seed_legacy(&fixture.legacy);
    migration::migrate(
        &fixture.paths(),
        &fixture.legacy,
        MigrationMode::Full,
        false,
        None,
    )
    .expect("首次迁移成功");
    let manifest_before = fs::read(fixture.target.join(MANIFEST_FILE)).expect("读清单");
    let error = migration::migrate(
        &fixture.paths(),
        &fixture.legacy,
        MigrationMode::Full,
        false,
        None,
    )
    .expect_err("二次迁移应拒绝");
    assert!(
        matches!(error, MigrationError::AlreadyInitialized { .. }),
        "{error}"
    );
    assert_eq!(
        fs::read(fixture.target.join(MANIFEST_FILE)).expect("读清单"),
        manifest_before,
        "二次调用不得覆盖已有清单"
    );
}

#[test]
fn inspect_picks_newest_legacy_and_requires_migration_only_when_uninitialized() {
    let fixture = Fixture::new("inspect");
    let old = fixture.base.join("legacy-old");
    let new = fixture.base.join("legacy-new");
    write_file(&old.join("settings.json"), b"{}\n");
    write_file(&new.join("settings.json"), b"{}\n");
    write_file(&new.join("modlists").join("a.json"), b"[]");
    let old_time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
    let new_time = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000);
    File::options()
        .write(true)
        .open(old.join("settings.json"))
        .expect("打开旧设置")
        .set_modified(old_time)
        .expect("设置 mtime");
    File::options()
        .write(true)
        .open(new.join("settings.json"))
        .expect("打开新设置")
        .set_modified(new_time)
        .expect("设置 mtime");

    let paths = Paths::from_root(&fixture.target).with_legacy_roots(vec![old.clone(), new.clone()]);
    let status = migration::inspect(&paths);
    assert!(!status.initialized);
    assert!(status.required);
    assert_eq!(status.pending_legacy.as_ref(), Some(&new));
    assert_eq!(status.legacy_roots, vec![new.clone(), old.clone()]);
    let stats = status.legacy_stats.expect("应给出旧根规模");
    assert_eq!(stats.files, 2);
    assert_eq!(stats.bytes, 5);

    write_file(&fixture.target.join("settings.json"), b"{}\n");
    let status = migration::inspect(&paths);
    assert!(status.initialized);
    assert!(!status.required);
    assert_eq!(status.pending_legacy, None);
    assert_eq!(status.legacy_stats, None);
    assert_eq!(status.legacy_roots, vec![new, old]);
}

#[test]
fn initialize_fresh_creates_default_settings_and_dirs() {
    let fixture = Fixture::new("initialize");
    let paths = fixture.paths();
    migration::initialize_fresh(&paths).expect("全新初始化应成功");
    assert!(paths.settings_file().is_file());
    for dir in [
        paths.dbs_dir(),
        paths.instances_dir(),
        paths.modlists_dir(),
        paths.settings_backups_dir(),
        paths.cache_dir(),
        paths.logs_dir(),
    ] {
        assert!(dir.is_dir(), "缺少目录 {}", dir.display());
    }
    let settings = read_settings(&paths.settings_file());
    assert!(settings.is_object());
    assert!(!fixture.target.join(MANIFEST_FILE).exists());
    assert!(
        !fixture.legacy.join("settings.json").exists(),
        "全新初始化不应碰旧根"
    );

    let error = migration::initialize_fresh(&paths).expect_err("已初始化应拒绝");
    assert!(
        matches!(error, MigrationError::AlreadyInitialized { .. }),
        "{error}"
    );
}

#[test]
fn migration_lock_blocks_concurrent_migration() {
    use std::io::Write as _;
    let fixture = Fixture::new("locked");
    seed_legacy(&fixture.legacy);
    let paths = fixture.paths();
    let lock_path = paths.migration_lock_file();
    let mut lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .expect("打开迁移锁");
    lock.try_lock().expect("先占住迁移锁");
    let _ = writeln!(lock, "pid=test");

    let error = migration::migrate(&paths, &fixture.legacy, MigrationMode::Full, false, None)
        .expect_err("已有迁移锁时应拒绝");
    assert!(matches!(error, MigrationError::Locked { .. }), "{error}");
    assert!(!fixture.target.exists());
    drop(lock);

    // 锁释放后可以继续。
    migration::migrate(&paths, &fixture.legacy, MigrationMode::Full, false, None)
        .expect("锁释放后应可迁移");
    assert!(fixture.target.join("settings.json").is_file());
}

#[cfg(unix)]
#[test]
fn symlink_is_skipped_with_warning() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new("symlink");
    seed_legacy(&fixture.legacy);
    let outside = fixture.base.join("outside.txt");
    write_file(&outside, b"outside");
    symlink(&outside, fixture.legacy.join("linked.txt")).expect("建符号链接");
    symlink(
        fixture.base.join("outside-dir"),
        fixture.legacy.join("linked-dir"),
    )
    .expect("建目录符号链接");

    let report = migration::migrate(
        &fixture.paths(),
        &fixture.legacy,
        MigrationMode::Full,
        false,
        None,
    )
    .expect("迁移应成功");
    assert_eq!(report.files, 14, "符号链接不计入文件");
    assert_eq!(report.warnings.len(), 2);
    assert!(
        report
            .warnings
            .iter()
            .all(|warning| warning.contains("符号链接"))
    );
    assert!(!fixture.target.join("linked.txt").exists());
    assert!(!fixture.target.join("linked-dir").exists());
}

#[test]
fn migration_report_round_trips_through_manifest() {
    let fixture = Fixture::new("manifest");
    seed_legacy(&fixture.legacy);
    let report: MigrationReport = migration::migrate(
        &fixture.paths(),
        &fixture.legacy,
        MigrationMode::Full,
        false,
        None,
    )
    .expect("迁移成功");
    let read_back = migration::read_manifest(&fixture.target).expect("回读清单");
    assert_eq!(read_back, report);
    assert!(read_back.migrated_at.ends_with('Z'));
    assert!(read_back.migrated_at.contains('T'));
}
