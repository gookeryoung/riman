//! CLI E2E：只验证「参数解析 + 输出约定」，不启动长驻进程（`serve` 的链路由 server E2E 覆盖）。

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    // 隔离数据目录：绝不读写真实用户数据（H14）。
    Command::new(env!("CARGO_BIN_EXE_rimsort"))
        .args(args)
        .env("RIMSORT_HOME", std::env::temp_dir().join("rimsort-cli-e2e"))
        .output()
        .expect("运行 rimsort 二进制")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn version_prints_version_and_data_home() {
    let output = run(&["version"]);
    assert!(output.status.success(), "退出码应成功：{:?}", output.status);
    let text = stdout(&output);
    assert!(
        text.contains(env!("CARGO_PKG_VERSION")),
        "缺少版本号：{text}"
    );
    assert!(text.contains("rimsort-cli-e2e"), "缺少数据目录：{text}");
}

#[test]
fn serve_help_documents_port_mods_and_browser_flags() {
    let output = run(&["serve", "--help"]);
    assert!(output.status.success());
    let text = stdout(&output);
    for flag in [
        "--port",
        "--mods",
        "--instance",
        "--open",
        "--static-dir",
        "--steamcmd",
        "--todds",
    ] {
        assert!(text.contains(flag), "缺少 {flag}：{text}");
    }
}

#[test]
fn serve_rejects_missing_static_dir_before_starting() {
    let output = run(&["serve", "--open", "--static-dir", "definitely-missing-dir"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("静态资源目录缺少 index.html"),
        "应给出静态目录错误：{stderr}"
    );
}

#[test]
fn serve_rejects_unknown_instance_before_starting() {
    let home =
        std::env::temp_dir().join(format!("rimsort-cli-e2e-instance-{}", std::process::id()));
    let output = Command::new(env!("CARGO_BIN_EXE_rimsort"))
        .args(["serve", "--instance", "NoSuchInstance"])
        .env("RIMSORT_HOME", &home)
        .output()
        .expect("运行 rimsort 二进制");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("NoSuchInstance"),
        "错误应带实例名：{stderr}"
    );
    std::fs::remove_dir_all(&home).ok();
}

#[test]
fn unknown_subcommand_fails_with_usage() {
    let output = run(&["definitely-not-a-command"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("unexpected argument") || stderr.contains("unrecognized subcommand"),
        "应提示用法错误：{stderr}"
    );
}
