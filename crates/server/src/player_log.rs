//! `Player.log` 的默认位置（ADR 0001 P3）。
//!
//! 路径按 Unity 的固定目录推导，不扫盘、不猜实例：日志跟着游戏本体走，
//! 与实例的 `config_folder` 无关。读不到时端点返回 `available = false`。

use std::path::PathBuf;

/// 各平台的 `Player.log` 位置；拿不到用户目录时返回 `None`。
///
/// `RIMSORT_PLAYER_LOG` 可覆盖：开发机不装游戏、或要分析别人给的日志时用。
pub fn default_player_log_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RIMSORT_PLAYER_LOG") {
        let path = PathBuf::from(path);
        if !path.as_os_str().is_empty() {
            return Some(path);
        }
    }

    #[cfg(target_os = "windows")]
    {
        let home = std::env::var_os("USERPROFILE")?;
        Some(
            PathBuf::from(home)
                .join("AppData")
                .join("LocalLow")
                .join("Ludeon Studios")
                .join("RimWorld by Ludeon Studios")
                .join("Player.log"),
        )
    }
    #[cfg(target_os = "linux")]
    {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join(".config")
                .join("unity3d")
                .join("Ludeon Studios")
                .join("RimWorld by Ludeon Studios")
                .join("Player.log"),
        )
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join("Library")
                .join("Logs")
                .join("Ludeon Studios")
                .join("RimWorld by Ludeon Studios")
                .join("Player.log"),
        )
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        None
    }
}
