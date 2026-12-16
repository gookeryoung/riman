//! `rimsort db verify` 的端到端行为（S0004 §8）：输出与退出码。
//!
//! 单独一份文件，避免与 `cli_e2e.rs`（serve / version）互相耦合：退出码 1 与 2
//! 是这条命令的核心契约，值得独立断言。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("时间")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "rimsort-cli-db-{tag}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(path.join("dbs")).expect("建目录");
        Self { path }
    }

    fn dbs(&self) -> PathBuf {
        self.path.join("dbs")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn verify(data_dir: &Path, target: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rimsort"))
        .arg("db")
        .arg("verify")
        .arg(target)
        .arg("--data-dir")
        .arg(data_dir)
        .output()
        .expect("运行 rimsort")
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("应有退出码")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn clean_library_exits_zero_and_prints_metrics() {
    let temp = TempDir::new("clean");
    std::fs::write(
        temp.dbs().join("steamDB.json"),
        r#"{
            "version": 0,
            "database": {
                "111": {"packageId": "a.b", "url": "https://example.com/a"}
            }
        }"#,
    )
    .expect("写库");

    let output = verify(&temp.path, "steam");
    assert_eq!(code(&output), 0, "{}", stdout(&output));
    let text = stdout(&output);
    assert!(text.contains("steamDB.json"));
    assert!(text.contains("entries          1"), "{text}");
    assert!(text.contains("status           ok"), "{text}");
}

#[test]
fn problems_exit_one_and_are_listed() {
    let temp = TempDir::new("issues");
    std::fs::write(
        temp.dbs().join("steamDB.json"),
        r#"{
            "version": 0,
            "database": {
                "A": {"packageId": "same.id", "url": "example.com"},
                "a": {"packageId": "", "url": "https://ok.example.com"},
                "222": {"packageId": "other.id", "future": true}
            }
        }"#,
    )
    .expect("写库");

    let output = verify(&temp.path, "steam");
    assert_eq!(code(&output), 1, "{}", stdout(&output));
    let text = stdout(&output);
    assert!(text.contains("duplicate_keys   a"), "{text}");
    assert!(text.contains("empty_package_id 1"), "{text}");
    assert!(text.contains("invalid_url      1"), "{text}");
    assert!(text.contains("unknown_fields   future"), "{text}");
    assert!(text.contains("status           issues"), "{text}");
}

#[test]
fn broken_file_exits_two_with_location() {
    let temp = TempDir::new("broken");
    std::fs::write(
        temp.dbs().join("steamDB.json"),
        "{\n  \"version\": 0,\n  \"database\": [\n}",
    )
    .expect("写坏库");

    let output = verify(&temp.path, "steam");
    assert_eq!(code(&output), 2);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("steamDB.json"), "{stderr}");
    assert!(stderr.contains(":3:"), "应带行号：{stderr}");
}

#[test]
fn missing_file_exits_two() {
    let temp = TempDir::new("missing");
    let output = verify(&temp.path, "community");
    assert_eq!(code(&output), 2);
    assert!(String::from_utf8_lossy(&output.stderr).contains("communityRules.json"));
}

#[test]
fn all_skips_missing_libraries_and_checks_the_rest() {
    let temp = TempDir::new("all");
    std::fs::write(
        temp.dbs().join("steamDB.json"),
        r#"{"version": 0, "database": {"1": {"packageId": "a.b", "url": "https://x"}}}"#,
    )
    .expect("写 steam 库");
    std::fs::write(
        temp.dbs().join("userRules.json"),
        r#"{"timestamp": 0, "rules": {}}"#,
    )
    .expect("写用户规则");

    let output = verify(&temp.path, "all");
    assert_eq!(code(&output), 0, "{}", stdout(&output));
    let text = stdout(&output);
    assert!(
        text.contains("communityRules.json 跳过（文件不存在）"),
        "{text}"
    );
    assert!(text.contains("userRules.json"));
    assert!(text.contains("entries          0"), "{text}");
}

#[test]
fn auxiliary_libraries_verify_and_all_checks_six() {
    let temp = TempDir::new("aux");
    std::fs::write(
        temp.dbs().join("ModIdsToFix.xml"),
        "<modIds><li>Author.Mod</li><li>author.mod</li><li></li></modIds>",
    )
    .expect("写免版本警告");
    std::fs::create_dir_all(temp.dbs().join("UseThisInstead")).expect("建替换库目录");
    std::fs::write(
        temp.dbs()
            .join("UseThisInstead")
            .join("replacements.json.gz"),
        r#"{"version":"1","rules":[{"oldWorkshopId":"111","newPackageId":""}]}"#,
    )
    .expect("写替换库");
    std::fs::create_dir_all(temp.dbs().join("rimworld-versions")).expect("建版本库目录");
    std::fs::write(
        temp.dbs()
            .join("rimworld-versions")
            .join("rimworld_versions.json"),
        r#"{"1.5":["a.b"],"1.6":["a.b","c.d"]}"#,
    )
    .expect("写版本库");

    let noversion = verify(&temp.path, "no-version-warning");
    assert_eq!(code(&noversion), 1, "{}", stdout(&noversion));
    assert!(
        stdout(&noversion).contains("ModIdsToFix.xml"),
        "{}",
        stdout(&noversion)
    );

    let replace = verify(&temp.path, "use-this-instead");
    assert_eq!(code(&replace), 1, "{}", stdout(&replace));
    assert!(stdout(&replace).contains("empty_package_id 1"));

    let versions = verify(&temp.path, "rimworld-versions");
    assert_eq!(code(&versions), 0, "{}", stdout(&versions));
    assert!(stdout(&versions).contains("entries          2"));

    let all = verify(&temp.path, "all");
    assert_eq!(code(&all), 1, "{}", stdout(&all));
    let text = stdout(&all);
    for name in [
        "steamDB.json",
        "communityRules.json",
        "userRules.json",
        "UseThisInstead/replacements.json.gz",
        "rimworld-versions/rimworld_versions.json",
        "ModIdsToFix.xml",
    ] {
        assert!(text.contains(name), "all 应覆盖 {name}：{text}");
    }
    assert!(
        !text.contains("UseThisInstead/replacements.json.gz 跳过"),
        "{text}"
    );
}

#[test]
fn unknown_target_is_rejected_by_clap() {
    let temp = TempDir::new("bad-target");
    let output = verify(&temp.path, "nope");
    assert_ne!(code(&output), 0);
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid value"));
}
