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

#[cfg(unix)]
#[test]
fn failed_temp_creation_keeps_old_file_on_unix() {
    use std::os::unix::fs::PermissionsExt;

    let temp = TempDir::new("atomic-unix");
    let path = temp.join("steamDB.json");
    std::fs::write(&path, b"old").expect("写旧文件");

    let dir = temp.path().to_path_buf();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("去掉写权限");
    let result = save_steam_db(&path, &SteamDb::new());
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("恢复写权限");

    assert!(result.is_err(), "目录不可写时应失败");
    assert_eq!(
        std::fs::read(&path).expect("读"),
        b"old",
        "旧文件必须保持完整"
    );
}

#[cfg(windows)]
fn set_readonly(path: &std::path::Path, readonly: bool) {
    let mut permissions = std::fs::metadata(path).expect("元数据").permissions();
    permissions.set_readonly(readonly);
    std::fs::set_permissions(path, permissions).expect("改只读属性");
}
