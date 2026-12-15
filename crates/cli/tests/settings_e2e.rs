//! `rimsort settings export|import` 的端到端行为（ADR 0008 D9）：导出文件可导入、
//! 导入前有备份、未知字段不丢。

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
            "rimsort-cli-settings-{tag}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("建目录");
        Self { path }
    }

    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rimsort"))
        .args(args)
        .output()
        .expect("运行 rimsort")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn read_json(path: &Path) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(path).expect("读文件")).expect("解析 JSON")
}

fn write_json(path: &Path, value: &serde_json::Value) {
    std::fs::write(path, serde_json::to_vec_pretty(value).expect("序列化")).expect("写文件");
}

#[test]
fn export_writes_a_complete_document() {
    let temp = TempDir::new("export");
    let target = temp.join("exported.json");
    let data_dir = temp.join("data");

    let output = run(&[
        "settings",
        "export",
        target.to_str().expect("路径"),
        "--data-dir",
        data_dir.to_str().expect("路径"),
    ]);
    assert!(output.status.success(), "导出失败：{}", stdout(&output));
    assert!(stdout(&output).contains("exported"));

    let document = read_json(&target);
    assert_eq!(document["schema_version"], serde_json::json!(1));
    assert_eq!(
        document["sorting_algorithm"],
        serde_json::json!("Topological")
    );
    assert_eq!(
        document["instances"]["Default"]["name"],
        serde_json::json!("Default")
    );
}

#[test]
fn import_replaces_settings_after_backup() {
    let temp = TempDir::new("import");
    let data_dir = temp.join("data");
    std::fs::create_dir_all(&data_dir).expect("建数据目录");
    write_json(
        &data_dir.join("settings.json"),
        &serde_json::json!({"schema_version": 1, "font_size": 10}),
    );

    let source = temp.join("incoming.json");
    write_json(
        &source,
        &serde_json::json!({
            "font_size": 18,
            "future_block": {"a": 1},
            "instances": {"Main": {"name": "Main"}},
            "current_instance": "Main"
        }),
    );

    let output = run(&[
        "settings",
        "import",
        source.to_str().expect("路径"),
        "--data-dir",
        data_dir.to_str().expect("路径"),
    ]);
    assert!(output.status.success(), "导入失败：{}", stdout(&output));
    let text = stdout(&output);
    assert!(text.contains("imported"), "输出：{text}");
    assert!(text.contains("backup"), "应打印备份路径：{text}");

    let document = read_json(&data_dir.join("settings.json"));
    assert_eq!(document["font_size"], serde_json::json!(18));
    assert_eq!(document["future_block"]["a"], serde_json::json!(1));
    assert_eq!(document["current_instance"], serde_json::json!("Main"));
    assert_eq!(document["schema_version"], serde_json::json!(1));

    let backups: Vec<String> = std::fs::read_dir(data_dir.join("backups").join("settings"))
        .expect("读备份目录")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        backups.iter().any(|name| name.starts_with("settings-")),
        "缺少备份：{backups:?}"
    );
}

#[test]
fn import_rejects_broken_json_without_touching_the_file() {
    let temp = TempDir::new("broken");
    let data_dir = temp.join("data");
    std::fs::create_dir_all(&data_dir).expect("建数据目录");
    let settings = data_dir.join("settings.json");
    std::fs::write(&settings, b"{\"schema_version\": 1, \"font_size\": 10}").expect("写设置");
    let before = std::fs::read(&settings).expect("读设置");

    let source = temp.join("broken.json");
    std::fs::write(&source, b"{ not json").expect("写坏文件");

    let output = run(&[
        "settings",
        "import",
        source.to_str().expect("路径"),
        "--data-dir",
        data_dir.to_str().expect("路径"),
    ]);
    assert!(!output.status.success(), "坏文件应失败");
    assert_eq!(std::fs::read(&settings).expect("读回"), before);
}
