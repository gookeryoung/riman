//! 游戏目录校验（与 Python 版 `app/utils/generic.py::get_executable_path` / `validate_game_executable` 同口径）。
//!
//! 只回答「这个目录像不像 RimWorld 的游戏目录」，供设置页保存路径前校验；
//! 不负责启动游戏。

use std::path::Path;

/// 游戏目录是否含当前平台可用的 RimWorld 可执行文件。
///
/// - Windows：`RimWorldWin64.exe` 或 `RimWorldWin.exe`；
/// - Linux：`RimWorldLinux`（要求可执行位）或任一 Windows 可执行文件（Proton / Wine 兼容）；
/// - macOS：目录本身是 `*.app` 包（与 Python 版一致：选中的应是 `RimWorldMac.app` 自身）。
pub fn has_rimworld_executable(game_folder: &Path) -> bool {
    if !game_folder.is_dir() {
        return false;
    }
    #[cfg(windows)]
    {
        game_folder.join("RimWorldWin64.exe").is_file()
            || game_folder.join("RimWorldWin.exe").is_file()
    }
    #[cfg(target_os = "macos")]
    {
        game_folder
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let executable = |path: &Path| {
            path.metadata()
                .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        };
        executable(&game_folder.join("RimWorldLinux"))
            || executable(&game_folder.join("RimWorldWin64.exe"))
            || executable(&game_folder.join("RimWorldWin.exe"))
    }
    #[cfg(not(any(windows, unix)))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        std::env::temp_dir().join(format!(
            "rimsort-game-exe-{tag}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn missing_directory_is_not_a_game_folder() {
        assert!(!has_rimworld_executable(&scratch("missing")));
    }

    #[test]
    fn empty_directory_is_not_a_game_folder() {
        let dir = scratch("empty");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!has_rimworld_executable(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(windows)]
    #[test]
    fn windows_detects_win64_and_win_executables() {
        for name in ["RimWorldWin64.exe", "RimWorldWin.exe"] {
            let dir = scratch("win");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(name), b"").unwrap();
            assert!(has_rimworld_executable(&dir), "{name}");
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn linux_requires_executable_bit() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch("linux");
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("RimWorldLinux");
        std::fs::write(&exe, b"").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!has_rimworld_executable(&dir), "没有可执行位不算");
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(has_rimworld_executable(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }
}
