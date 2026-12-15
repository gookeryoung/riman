//! 原子写（ADR 0004 I1 / H9）：任何失败都不能损坏旧文件或留下半写文件。

mod db_support;

use db_support::TempDir;
use rimsort_core::db::{SteamDb, save_steam_db};

#[test]
fn successful_write_replaces_file_without_leftovers() {
    let temp = TempDir::new("atomic-ok");
    let path = temp.join("steamDB.json");
    std::fs::write(&path, b"old").expect("写旧文件");

    save_steam_db(&path, &SteamDb::new()).expect("写新文件");
    let text = std::fs::read_to_string(&path).expect("读");
    assert!(text.starts_with("{\n"));

    let leftovers: Vec<String> = std::fs::read_dir(temp.path())
        .expect("列目录")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "残留临时文件：{leftovers:?}");
}

#[cfg(windows)]
#[test]
fn failed_replace_keeps_old_file_on_windows() {
    let temp = TempDir::new("atomic-win");
    let path = temp.join("steamDB.json");
    std::fs::write(&path, b"old").expect("写旧文件");
    set_readonly(&path, true);

    let result = save_steam_db(&path, &SteamDb::new());
    assert!(result.is_err(), "目标只读时替换应失败");
    assert_eq!(
        std::fs::read(&path).expect("读"),
        b"old",
        "旧文件必须保持完整"
    );

    let leftovers = std::fs::read_dir(temp.path())
        .expect("列目录")
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
        .count();
    assert_eq!(leftovers, 0, "失败后应删除临时文件");

    set_readonly(&path, false);
}

/// 制造「临时文件创建失败」时，旧文件必须原样保留，也不能残留临时文件。
///
/// 不用 chmod 0555 目录：测试可能以 root 跑（WSL、容器化 CI），root 无视目录写权限位，
/// 那样「不可写」的前提不成立，断言会失真。改用文件名长度的确定性失败：
/// 正式名取 250 字节，临时名还要拼 `.{name}.{pid}.{seq}.tmp`，必然超过 NAME_MAX（255），
/// 与 uid、文件系统权限无关。
#[cfg(unix)]
#[test]
fn failed_temp_creation_keeps_old_file_on_unix() {
    let temp = TempDir::new("atomic-unix");
    let path = temp.join(&format!("{}.json", "a".repeat(245)));
    std::fs::write(&path, b"old").expect("写旧文件");

    let result = save_steam_db(&path, &SteamDb::new());

    assert!(result.is_err(), "临时文件创建失败时应报错");
    assert_eq!(
        std::fs::read(&path).expect("读"),
        b"old",
        "旧文件必须保持完整"
    );

    let leftovers = std::fs::read_dir(temp.path())
        .expect("列目录")
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
        .count();
    assert_eq!(leftovers, 0, "失败后不应留下临时文件");
}

#[cfg(windows)]
fn set_readonly(path: &std::path::Path, readonly: bool) {
    let mut permissions = std::fs::metadata(path).expect("元数据").permissions();
    permissions.set_readonly(readonly);
    std::fs::set_permissions(path, permissions).expect("改只读属性");
}
