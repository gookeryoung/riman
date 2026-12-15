//! `rimsort sort` 的 E2E：验证输出约定、`--config` 过滤与环的退出码（S0003 §6）。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn workspace(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rimsort-sort-e2e-{name}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("创建临时目录");
    root
}

/// 写一个最小的 About.xml；`load_after` 非空时写入 `<loadAfter>`。
fn write_mod(root: &Path, dir: &str, package_id: &str, name: &str, load_after: &[&str]) {
    let about = root.join(dir).join("About");
    fs::create_dir_all(&about).expect("创建 About 目录");
    let mut rules = String::new();
    if !load_after.is_empty() {
        rules.push_str("<loadAfter>\n");
        for id in load_after {
            rules.push_str(&format!("    <li>{id}</li>\n"));
        }
        rules.push_str("  </loadAfter>\n");
    }
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <ModMetaData>\n\
         \x20 <packageId>{package_id}</packageId>\n\
         \x20 <name>{name}</name>\n\
         \x20 {rules}\
         </ModMetaData>\n"
    );
    fs::write(about.join("About.xml"), xml).expect("写 About.xml");
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rimsort"))
        .args(args)
        .env("RIMSORT_HOME", std::env::temp_dir().join("rimsort-cli-e2e"))
        .output()
        .expect("运行 rimsort 二进制")
}

fn stdout_lines(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

#[test]
fn topological_puts_dependency_first_despite_name_order() {
    let root = workspace("topo");
    // 名称顺序与依赖顺序相反：Alpha 依赖 Zeta，排序必须让 Zeta 先加载。
    write_mod(&root, "alpha", "test.alpha", "Alpha", &["test.zeta"]);
    write_mod(&root, "zeta", "test.zeta", "Zeta", &[]);

    let output = run(&["sort", "--mods", root.to_str().unwrap(), "--time"]);
    assert!(output.status.success(), "退出码：{:?}", output.status);
    assert_eq!(stdout_lines(&output), vec!["test.zeta", "test.alpha"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("sort Topological"), "缺少计时：{stderr}");
}

#[test]
fn cycle_exits_with_code_four() {
    let root = workspace("cycle");
    write_mod(&root, "a", "test.a", "A", &["test.b"]);
    write_mod(&root, "b", "test.b", "B", &["test.a"]);

    let output = run(&["sort", "--mods", root.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(4), "环应退出 4");
    assert!(stdout_lines(&output).is_empty(), "有环时不能给部分结果");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("循环依赖"), "缺少环提示：{stderr}");
    assert!(stderr.contains("test.a"), "缺少环路径：{stderr}");
}

#[test]
fn config_limits_sort_to_active_mods() {
    let root = workspace("config");
    write_mod(&root, "a", "test.a", "A", &[]);
    write_mod(&root, "b", "test.b", "B", &[]);
    write_mod(&root, "c", "test.c", "C", &[]);

    let config = root.join("ModsConfig.xml");
    fs::write(
        &config,
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <ModsConfigData>\n\
         \x20 <version>1.5.4104</version>\n\
         \x20 <activeMods>\n\
         \x20   <li>test.b</li>\n\
         \x20   <li>test.c</li>\n\
         \x20 </activeMods>\n\
         \x20 <knownExpansions/>\n\
         </ModsConfigData>\n",
    )
    .expect("写 ModsConfig.xml");

    let output = run(&[
        "sort",
        "--mods",
        root.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
    ]);
    assert!(output.status.success(), "退出码：{:?}", output.status);
    assert_eq!(stdout_lines(&output), vec!["test.b", "test.c"]);

    // 激活列表里出现扫描不到的模组时只提示，不阻断。
    fs::write(
        &config,
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <ModsConfigData>\n\
         \x20 <version>1.5.4104</version>\n\
         \x20 <activeMods>\n\
         \x20   <li>test.a</li>\n\
         \x20   <li>test.ghost</li>\n\
         \x20 </activeMods>\n\
         \x20 <knownExpansions/>\n\
         </ModsConfigData>\n",
    )
    .expect("改写 ModsConfig.xml");
    let output = run(&[
        "sort",
        "--mods",
        root.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
    ]);
    assert!(
        output.status.success(),
        "缺模组不应失败：{:?}",
        output.status
    );
    assert_eq!(stdout_lines(&output), vec!["test.a"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("test.ghost"),
        "应提示未找到的模组：{stderr}"
    );
}
