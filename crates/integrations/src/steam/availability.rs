//! Steam 客户端可用性探测与拉起（ADR 0018 D3 / P1）。
//!
//! 原版 `availability.py` 会检查 Steam 是否运行、拉起 Steam 并重试客户端初始化。
//! 这里只提供两个原语：只读探测 [`is_steam_running`] 与显式拉起 [`launch_steam`]；
//! 是否拉起由 HTTP 端点（`POST /api/steam/ensure`）决定，`GET /api/steam/status`
//! 轮询不产生副作用。
//!
//! 进程探测不引入新依赖：Windows 用固定参数的 `tasklist`，Linux 直接读 `/proc/*/comm`，
//! macOS 用 `pgrep`。任何探测失败都按「未运行」保守处理。

use std::process::Stdio;

#[cfg(target_os = "linux")]
use std::io::Read;

use crate::{Error, Result};

/// Steam 是否正在运行。
pub fn is_steam_running() -> bool {
    #[cfg(windows)]
    {
        is_steam_running_windows()
    }
    #[cfg(target_os = "linux")]
    {
        is_steam_running_linux()
    }
    #[cfg(target_os = "macos")]
    {
        is_steam_running_macos()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

#[cfg(windows)]
fn is_steam_running_windows() -> bool {
    let output = match std::process::Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq steam.exe", "/NH"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        Ok(output) if output.status.success() => output,
        _ => return false,
    };
    parse_tasklist_output(&String::from_utf8_lossy(&output.stdout))
}

/// `tasklist /NH` 输出里出现进程名 `steam.exe` 即视为运行中。
///
/// 不同语言版本的 Windows 提示语不一样，只按进程名匹配，不依赖列布局。
#[cfg(any(windows, test))]
fn parse_tasklist_output(output: &str) -> bool {
    output.lines().any(|line| {
        line.to_ascii_lowercase()
            .split_whitespace()
            .any(|token| token == "steam.exe")
    })
}

#[cfg(target_os = "linux")]
fn is_steam_running_linux() -> bool {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let comm = entry.path().join("comm");
        if let Ok(mut file) = std::fs::File::open(comm) {
            let mut buffer = String::new();
            if file.read_to_string(&mut buffer).is_ok() && buffer.trim() == "steam" {
                return true;
            }
        }
    }
    false
}

#[cfg(target_os = "macos")]
fn is_steam_running_macos() -> bool {
    matches!(
        std::process::Command::new("pgrep")
            .args(["-x", "steam_osx"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .status(),
        Ok(status) if status.success()
    )
}

/// 拉起 Steam 客户端（不等待其完成初始化）。
///
/// - Windows：优先直接启动常见安装路径的 `steam.exe`，找不到再交给 `steam://open/main`；
/// - macOS：`open -a Steam`；
/// - Linux：`steam`。
///
/// 找不到可执行文件 / 命令退出非 0 时返回 [`Error::Launch`]。
pub fn launch_steam() -> Result<()> {
    #[cfg(windows)]
    {
        launch_steam_windows()
    }
    #[cfg(target_os = "macos")]
    {
        run_status(
            std::process::Command::new("open").args(["-a", "Steam"]),
            "open -a Steam",
        )
    }
    #[cfg(target_os = "linux")]
    {
        run_status(&mut std::process::Command::new("steam"), "steam")
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        Err(Error::Launch {
            message: "当前平台不支持自动拉起 Steam 客户端".to_string(),
        })
    }
}

#[cfg(windows)]
fn launch_steam_windows() -> Result<()> {
    if let Some(executable) = find_steam_executable_windows() {
        let mut command = std::process::Command::new(executable);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        return command.spawn().map(|_| ()).map_err(|error| Error::Launch {
            message: format!("无法启动 Steam 客户端：{error}"),
        });
    }
    launch_protocol("steam://open/main")
}

/// 常见 Steam 安装位置（HKCU 注册表读取不做，避免额外依赖与命令解析）。
#[cfg(any(windows, test))]
fn steam_executable_candidates() -> Vec<std::path::PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(program_files) = std::env::var("ProgramFiles(x86)") {
        candidates.push(
            std::path::Path::new(&program_files)
                .join("Steam")
                .join("steam.exe"),
        );
    }
    if let Ok(program_files) = std::env::var("ProgramFiles") {
        candidates.push(
            std::path::Path::new(&program_files)
                .join("Steam")
                .join("steam.exe"),
        );
    }
    candidates
}

#[cfg(windows)]
fn find_steam_executable_windows() -> Option<std::path::PathBuf> {
    steam_executable_candidates()
        .into_iter()
        .find(|candidate| candidate.is_file())
}

#[cfg(windows)]
fn launch_protocol(uri: &str) -> Result<()> {
    let mut command = std::process::Command::new("cmd");
    // `start` 的第一个带引号参数会被当成窗口标题，这里显式给空标题。
    command
        .args(["/C", "start", "", uri])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
        .status()
        .map_err(|error| Error::Launch {
            message: format!("无法打开 {uri}：{error}"),
        })
        .and_then(|status| {
            if status.success() {
                Ok(())
            } else {
                Err(Error::Launch {
                    message: format!("系统未能打开 {uri}（退出码 {:?}）", status.code()),
                })
            }
        })
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run_status(command: &mut std::process::Command, label: &str) -> Result<()> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let status = command.status().map_err(|error| Error::Launch {
        message: format!("无法启动 Steam 客户端（{label}）：{error}"),
    })?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Launch {
            message: format!(
                "Steam 客户端启动失败（{label}，退出码 {:?}）",
                status.code()
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasklist_parser_matches_process_name_only() {
        assert!(parse_tasklist_output(
            "steam.exe                    1234 Console                    1    120,000 K\r\n"
        ));
        assert!(parse_tasklist_output("STEAM.EXE 99 Services 0 10,000 K\n"));
        assert!(!parse_tasklist_output(
            "INFO: No tasks are running which match the specified criteria.\r\n"
        ));
        assert!(!parse_tasklist_output("steamwebhelper.exe 1 Console\n"));
        assert!(!parse_tasklist_output(""));
    }

    #[cfg(windows)]
    #[test]
    fn steam_executable_candidates_point_at_steam_exe() {
        for candidate in steam_executable_candidates() {
            assert_eq!(
                candidate.file_name().and_then(|name| name.to_str()),
                Some("steam.exe")
            );
        }
    }
}
