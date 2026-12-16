//! CLI E2E：`rimsort data` 与启动迁移门禁（ADR 0014）。
//!
//! 通过在子进程环境里覆盖主目录 / 平台旧数据目录来模拟首次启动，不读写本机真实用户数据（H14）。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

struct Sandbox {
    base: PathBuf,
    home: PathBuf,
    local: PathBuf,
    legacy: PathBuf,
    target: PathBuf,
}

impl Sandbox {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("系统时间")
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "rimsort-data-e2e-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let home = base.join("home");
        let local = base.join("local");
        fs::create_dir_all(&home).expect("建 home");
        fs::create_dir_all(&local).expect("建 local");
        let legacy = legacy_dir(&home, &local);
        let target = home.join(".rimsort-rs");
        Self {
            base,
            home,
            local,
            legacy,
            target,
        }
    }

    fn seed_legacy(&self) {
        let settings = json!({
            "schema_version": 1,
            "current_instance": "Default",
            "current_instance_path": self.legacy.join("instances").join("Default").display().to_string(),
            "instances": {
                "Default": {
                    "name": "Default",
                    "steamcmd_install_path": self.legacy.join("instances").join("Default").display().to_string(),
                    "game_folder": self.base.join("game").display().to_string(),
                    "config_folder": self.base.join("config").display().to_string(),
                    "local_folder": self.base.join("local-mods").display().to_string(),
                    "workshop_folder": self.base.join("workshop").display().to_string()
                }
            }
        });
        write(
            &self.legacy.join("settings.json"),
            &serde_json::to_vec_pretty(&settings).expect("序列化"),
        );
        write(
            &self.legacy.join("ui-prefs.json"),
            b"{\"theme\":\"dark\"}\n",
        );
        write(&self.legacy.join("modlists").join("default.json"), b"[]\n");
        write(&self.legacy.join("dbs").join("userRules.json"), b"{}\n");
        write(&self.legacy.join("dbs").join("aux.db"), b"aux");
        write(
            &self
                .legacy
                .join("instances")
                .join("Default")
                .join("ModsConfig.xml"),
            b"<ModsConfigData/>",
        );
        write(&self.legacy.join("cache").join("cache.bin"), b"cache");
        write(&self.legacy.join("Logs").join("old.log"), b"log");
        write(&self.legacy.join("instances.lock"), b"pid=1\n");
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rimsort"));
        command
            .args(args)
            .env_remove("RIMSORT_HOME")
            .env_remove("RIMSORT_DEV")
            .env_remove("RIMSORT_PORT")
            .env_remove("LOCALAPPDATA");
        #[cfg(target_os = "windows")]
        {
            command.env("USERPROFILE", &self.home);
            command.env("LOCALAPPDATA", &self.local);
            command.env_remove("HOMEDRIVE");
            command.env_remove("HOMEPATH");
        }
        #[cfg(not(target_os = "windows"))]
        {
            command.env("HOME", &self.home);
            command.env_remove("XDG_DATA_HOME");
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            command.env("XDG_DATA_HOME", &self.local);
        }
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("运行 rimsort 二进制")
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn write(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("创建父目录");
    }
    fs::write(path, bytes).expect("写测试文件");
}

fn legacy_dir(_home: &Path, _local: &Path) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        _local.join("RimSort")
    }
    #[cfg(target_os = "macos")]
    {
        _home
            .join("Library")
            .join("Application Support")
            .join("RimSort")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        _local.join("RimSort")
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn display(path: &Path) -> String {
    path.display().to_string()
}

#[test]
fn data_status_and_version_report_root_source_and_legacy() {
    let sandbox = Sandbox::new("status");
    sandbox.seed_legacy();

    let output = sandbox.run(&["data", "status"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let text = stdout(&output);
    assert!(
        text.contains(&format!("data {}", display(&sandbox.target))),
        "{text}"
    );
    assert!(text.contains("source default"), "{text}");
    assert!(text.contains("initialized false"), "{text}");
    assert!(text.contains("migration_required true"), "{text}");
    assert!(
        text.contains(&format!("pending_legacy {}", display(&sandbox.legacy))),
        "{text}"
    );
    assert!(text.contains("legacy_roots 1"), "{text}");
    assert!(
        text.contains(&format!("legacy {}", display(&sandbox.legacy))),
        "{text}"
    );
    // settings.json + ui-prefs.json + modlists/default.json + dbs/userRules.json + dbs/aux.db
    // + instances/Default/ModsConfig.xml = 6 个可复制文件（cache/Logs/instances.lock 排除）。
    assert!(text.contains("legacy_stats files=6"), "{text}");
    assert!(text.contains("manifest none"), "{text}");

    let version = sandbox.run(&["version"]);
    assert!(version.status.success(), "stderr: {}", stderr(&version));
    let version_text = stdout(&version);
    assert!(
        version_text.contains(&format!("data {}", display(&sandbox.target))),
        "{version_text}"
    );
    assert!(version_text.contains("source default"), "{version_text}");
    assert!(!sandbox.target.exists(), "status / version 不应创建目标根");
}

#[test]
fn non_migration_commands_exit_4_when_migration_required() {
    let sandbox = Sandbox::new("gate");
    sandbox.seed_legacy();

    let output = sandbox.run(&["db", "verify", "all"]);
    assert_eq!(output.status.code(), Some(4), "stderr: {}", stderr(&output));
    let err = stderr(&output);
    assert!(err.contains(&display(&sandbox.legacy)), "{err}");
    assert!(err.contains("rimsort data migrate --from"), "{err}");
    assert!(!sandbox.target.exists());

    let mods = sandbox.base.join("mods");
    fs::create_dir_all(&mods).expect("建模组目录");
    let output = sandbox.run(&["sort", "--mods", mods.to_str().expect("路径")]);
    assert_eq!(output.status.code(), Some(4), "stderr: {}", stderr(&output));

    // 显式 --data-dir 不走默认根探测，因此不被门禁拦住。
    let explicit = sandbox.base.join("explicit-data");
    fs::create_dir_all(&explicit).expect("建显式数据根");
    let output = sandbox.run(&[
        "db",
        "verify",
        "all",
        "--data-dir",
        explicit.to_str().expect("路径"),
    ]);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
}

#[test]
fn data_migrate_dry_run_plans_without_writing() {
    let sandbox = Sandbox::new("dry-run");
    sandbox.seed_legacy();
    let before = fs::read(sandbox.legacy.join("settings.json")).expect("读旧设置");

    let output = sandbox.run(&["data", "migrate", "--dry-run"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("dry_run true"), "{text}");
    assert!(text.contains("mode full"), "{text}");
    assert!(text.contains("files 6"), "{text}");
    assert!(text.contains("rewrite current_instance_path:"), "{text}");
    assert!(text.contains("note 未写入任何文件"), "{text}");
    assert!(!sandbox.target.exists(), "dry-run 不得创建目标根");
    assert!(
        !sandbox.home.join(".rimsort-rs.migrating").exists(),
        "dry-run 不得留下暂存"
    );
    assert_eq!(
        fs::read(sandbox.legacy.join("settings.json")).expect("读旧设置"),
        before
    );
}

#[test]
fn data_migrate_requires_yes_in_non_interactive_mode() {
    let sandbox = Sandbox::new("confirm");
    sandbox.seed_legacy();
    let output = sandbox.run(&["data", "migrate"]);
    assert!(!output.status.success(), "无 --yes 应拒绝");
    assert!(stderr(&output).contains("--yes"), "{}", stderr(&output));
    assert!(!sandbox.target.exists());
}

#[test]
fn data_migrate_success_then_commands_use_new_root() {
    let sandbox = Sandbox::new("migrate");
    sandbox.seed_legacy();
    let before: Vec<u8> = fs::read(sandbox.legacy.join("settings.json")).expect("读旧设置");

    let output = sandbox.run(&[
        "data",
        "migrate",
        "--from",
        sandbox.legacy.to_str().expect("路径"),
        "--yes",
    ]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("migrated true"), "{text}");
    assert!(text.contains("mode full"), "{text}");
    assert!(text.contains("files 6"), "{text}");

    assert!(sandbox.target.join("settings.json").is_file());
    assert!(sandbox.target.join("migration.json").is_file());
    assert!(!sandbox.target.join("cache").join("cache.bin").exists());
    assert!(!sandbox.target.join("logs").join("old.log").exists());
    assert!(!sandbox.target.join("instances.lock").exists());
    assert_eq!(
        fs::read(sandbox.legacy.join("settings.json")).expect("旧设置仍在"),
        before,
        "旧根不得被修改"
    );

    let saved: Value = serde_json::from_str(
        &fs::read_to_string(sandbox.target.join("settings.json")).expect("读新设置"),
    )
    .expect("解析新设置");
    assert_eq!(
        saved["current_instance_path"],
        json!(display(&sandbox.target.join("instances").join("Default")))
    );
    assert_eq!(
        saved["instances"]["Default"]["steamcmd_install_path"],
        json!(display(&sandbox.target.join("instances").join("Default")))
    );
    assert_eq!(
        saved["instances"]["Default"]["game_folder"],
        json!(display(&sandbox.base.join("game")))
    );

    let version = sandbox.run(&["version"]);
    assert!(version.status.success(), "stderr: {}", stderr(&version));
    assert!(
        stdout(&version).contains(&format!("data {}", display(&sandbox.target))),
        "{}",
        stdout(&version)
    );

    let exported = sandbox.base.join("exported-settings.json");
    let export = sandbox.run(&["settings", "export", exported.to_str().expect("路径")]);
    assert!(
        export.status.success(),
        "迁移后 settings export 应使用新根：{}",
        stderr(&export)
    );
    assert!(exported.is_file());

    let status = sandbox.run(&["data", "status"]);
    assert!(status.status.success(), "stderr: {}", stderr(&status));
    let status_text = stdout(&status);
    assert!(status_text.contains("initialized true"), "{status_text}");
    assert!(
        status_text.contains("migration_required false"),
        "{status_text}"
    );
    assert!(status_text.contains("pending_legacy none"), "{status_text}");
    assert!(status_text.contains("manifest "), "{status_text}");

    let again = sandbox.run(&["data", "migrate", "--yes"]);
    assert!(!again.status.success(), "重复迁移应拒绝");
    assert!(
        stderr(&again).contains("未找到可迁移的旧数据目录") || stderr(&again).contains("已初始化"),
        "{}",
        stderr(&again)
    );
}

#[test]
fn data_migrate_config_mode_uses_default_legacy_candidate() {
    let sandbox = Sandbox::new("config-mode");
    sandbox.seed_legacy();
    let output = sandbox.run(&["data", "migrate", "--mode", "config", "--yes"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("mode config"), "{text}");
    assert!(text.contains("files 5"), "config 不含实例文件：{text}");
    assert!(
        !sandbox
            .target
            .join("instances")
            .join("Default")
            .join("ModsConfig.xml")
            .exists()
    );
    assert!(sandbox.target.join("dbs").join("aux.db").is_file());
    assert!(sandbox.legacy.join("instances").join("Default").is_dir());
}

#[test]
fn explicit_rimsort_home_skips_legacy_detection() {
    let sandbox = Sandbox::new("explicit");
    sandbox.seed_legacy();
    let explicit = sandbox.base.join("custom-root");
    let output = sandbox
        .command(&["data", "status"])
        .env("RIMSORT_HOME", &explicit)
        .output()
        .expect("运行 rimsort");
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("source env"), "{text}");
    assert!(text.contains("migration_required false"), "{text}");
    assert!(text.contains("pending_legacy none"), "{text}");
    assert!(!explicit.exists(), "status 不应创建显式数据根");
}
