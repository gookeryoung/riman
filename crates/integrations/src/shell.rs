//! 用系统默认程序打开文件或文件管理器（ADR 0019 D5）。
//!
//! 仅由 server 的 token 打开端点调用；路径已在 server 侧校验并解析，不在错误
//! 文案里回显绝对路径（H12）。

use std::path::Path;
use std::process::Command;

use crate::{Error, Result};

/// 打开文件、目录，或在文件管理器中定位文件。
///
/// - `reveal = false` 且目标是目录：打开目录；
/// - `reveal = false` 且目标是文件：用系统默认程序打开；
/// - `reveal = true`：在系统文件管理器中定位目标（若目标是目录则直接打开目录）。
pub fn open_path(path: &Path, reveal: bool) -> Result<()> {
    if !path.exists() {
        return Err(Error::Launch {
            message: "目标不存在或已被移动".to_string(),
        });
    }
    let show_in_folder = reveal && path.is_file();
    let mut command = platform_command(path, show_in_folder)?;
    let status = command.status().map_err(|error| Error::Launch {
        message: format!("无法调用系统打开程序：{error}"),
    })?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Launch {
            message: format!("系统打开程序返回失败（退出码 {:?}）", status.code()),
        })
    }
}

/// 用系统默认处理器打开 URI（例如 `steam://validate/294100`）。
///
/// 只由 server 传入固定的 `steam://` 校验地址；拒绝空白与控制字符，避免被当作
/// shell 参数注入。错误文案不回显 URI 内容。
pub fn open_uri(uri: &str) -> Result<()> {
    if uri.is_empty() || uri.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err(Error::Launch {
            message: "URI 不能为空且不能包含空白或控制字符".to_string(),
        });
    }
    let mut command = platform_uri_command(uri)?;
    let status = command.status().map_err(|error| Error::Launch {
        message: format!("无法调用系统 URI 处理器：{error}"),
    })?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Launch {
            message: format!("系统 URI 处理器返回失败（退出码 {:?}）", status.code()),
        })
    }
}

#[cfg(windows)]
fn platform_uri_command(uri: &str) -> Result<Command> {
    let mut command = Command::new("cmd");
    command.args(["/C", "start", "", uri]);
    Ok(command)
}

#[cfg(target_os = "macos")]
fn platform_uri_command(uri: &str) -> Result<Command> {
    let mut command = Command::new("open");
    command.arg(uri);
    Ok(command)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_uri_command(uri: &str) -> Result<Command> {
    let mut command = Command::new("xdg-open");
    command.arg(uri);
    Ok(command)
}

#[cfg(not(any(windows, target_os = "macos", unix)))]
fn platform_uri_command(_uri: &str) -> Result<Command> {
    Err(Error::Launch {
        message: "当前平台不支持打开 URI".to_string(),
    })
}

#[cfg_attr(windows, allow(dead_code))]
fn parent_or_self(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(path)
}

#[cfg(windows)]
fn platform_command(path: &Path, show_in_folder: bool) -> Result<Command> {
    use std::os::windows::process::CommandExt;

    if show_in_folder {
        let mut command = Command::new("explorer.exe");
        // explorer 的 `/select,` 需要和带引号的路径作为同一个原始参数传入，
        // 用普通 arg 会在含空格路径上被额外加一层引号。
        command.raw_arg(format!("/select,\"{}\"", path.display()));
        Ok(command)
    } else if path.is_dir() {
        let mut command = Command::new("explorer.exe");
        command.arg(path);
        Ok(command)
    } else {
        let mut command = Command::new("cmd");
        command.args(["/C", "start", ""]);
        command.arg(path);
        Ok(command)
    }
}

#[cfg(target_os = "macos")]
fn platform_command(path: &Path, show_in_folder: bool) -> Result<Command> {
    let mut command = Command::new("open");
    if show_in_folder {
        command.arg("-R").arg(path);
    } else {
        command.arg(path);
    }
    Ok(command)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_command(path: &Path, show_in_folder: bool) -> Result<Command> {
    let target = if show_in_folder {
        parent_or_self(path)
    } else {
        path
    };
    let mut command = Command::new("xdg-open");
    command.arg(target);
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_or_self_returns_parent_for_files_and_self_for_roots() {
        assert_eq!(
            parent_or_self(Path::new("/tmp/dir/file.xml")),
            Path::new("/tmp/dir")
        );
        assert_eq!(parent_or_self(Path::new("/")), Path::new("/"));
    }

    #[test]
    fn missing_path_is_reported_as_launch_error() {
        let error = open_path(Path::new("/definitely/not/here/rimsort.txt"), false)
            .expect_err("不存在的路径应报错");
        assert!(matches!(error, Error::Launch { .. }));
    }

    #[test]
    fn open_uri_rejects_empty_or_whitespace_uri() {
        for uri in [
            "",
            "steam://validate/294100 extra",
            "steam://validate/294100\n",
        ] {
            assert!(
                matches!(open_uri(uri), Err(Error::Launch { .. })),
                "应拒绝非法 URI：{uri:?}"
            );
        }
    }
}
