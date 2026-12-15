//! 用 `steam://rungameid/294100` 拉起游戏（ADR 0005 D6）。
//!
//! 不直接 exec 游戏二进制：那会绕过 Steam DRM 与云存档。协议由系统注册，
//! 三平台分别用 `cmd /C start`、`open`、`xdg-open` 转交。
//!
//! 参数按 Steam 的写法接在 `//` 之后（如 `-quicktest`），空格与引号做百分号编码；
//! 与 Python 版「协议启动忽略 run_args」不同，这里按 ADR 0005 的决策透传。

use tokio::process::Command;

use crate::{Error, Result};

/// 拼出 `steam://` URI；参数为空时只启动游戏本体。
pub fn rungame_uri(app_id: u32, args: &str) -> String {
    let args = args.trim();
    if args.is_empty() {
        format!("steam://rungameid/{app_id}")
    } else {
        format!("steam://rungameid/{app_id}//{}", encode_args(args))
    }
}

/// 交给系统打开 URI；返回后不等待游戏退出。
pub async fn launch_game(app_id: u32, args: &str) -> Result<()> {
    let uri = rungame_uri(app_id, args);
    let mut command = platform_command(&uri);
    let status = command.status().await.map_err(|error| Error::Launch {
        message: format!("无法调用系统打开 {uri}：{error}"),
    })?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Launch {
            message: format!("系统未能打开 {uri}（退出码 {:?}）", status.code()),
        })
    }
}

fn encode_args(args: &str) -> String {
    let mut encoded = String::with_capacity(args.len());
    for byte in args.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(char::from(byte));
            }
            other => encoded.push_str(&format!("%{other:02X}")),
        }
    }
    encoded
}

#[cfg(windows)]
fn platform_command(uri: &str) -> Command {
    let mut command = Command::new("cmd");
    // `start` 的第一个带引号参数会被当成窗口标题，这里显式给空标题。
    command.args(["/C", "start", "", uri]);
    command
}

#[cfg(target_os = "macos")]
fn platform_command(uri: &str) -> Command {
    let mut command = Command::new("open");
    command.arg(uri);
    command
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_command(uri: &str) -> Command {
    let mut command = Command::new("xdg-open");
    command.arg(uri);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_launch_has_no_argument_separator() {
        assert_eq!(rungame_uri(294_100, ""), "steam://rungameid/294100");
        assert_eq!(rungame_uri(294_100, "   "), "steam://rungameid/294100");
    }

    #[test]
    fn arguments_are_appended_and_encoded() {
        assert_eq!(
            rungame_uri(294_100, "-quicktest"),
            "steam://rungameid/294100//-quicktest"
        );
        assert_eq!(
            rungame_uri(294_100, "-quicktest \"my save\""),
            "steam://rungameid/294100//-quicktest%20%22my%20save%22"
        );
    }

    #[test]
    fn leading_and_trailing_spaces_are_ignored() {
        assert_eq!(
            rungame_uri(294_100, "  -logfile out.log  "),
            "steam://rungameid/294100//-logfile%20out.log"
        );
    }
}
