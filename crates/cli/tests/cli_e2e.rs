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
fn serve_help_documents_port_and_mods() {
    let output = run(&["serve", "--help"]);
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("--port"), "缺少 --port：{text}");
    assert!(text.contains("--mods"), "缺少 --mods：{text}");
    assert!(text.contains("--steamcmd"), "缺少 --steamcmd：{text}");
    assert!(text.contains("--todds"), "缺少 --todds：{text}");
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
