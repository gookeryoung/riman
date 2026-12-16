//! 用 `steam://rungameid/294100` 拉起游戏（ADR 0005 D6）。
//!
//! 不直接 exec 游戏二进制：那会绕过 Steam DRM 与云存档。协议由系统注册，
//! 三平台分别用 `cmd /C start`、`open`、`xdg-open` 转交。
//!
//! 参数按 Steam 的写法接在 `//` 之后（如 `-quicktest`），空格与引号做百分号编码；
//! 与 Python 版「协议启动忽略 run_args」不同，这里按 ADR 0005 的决策透传。

use std::path::{Path, PathBuf};

use tokio::process::Command;

use crate::{Error, Result};

/// RimWorld 的 Steam AppID（`steam_appid.txt` 内容）。
pub const RIMWORLD_APP_ID_TEXT: &str = "294100";

/// 同步游戏目录的 `steam_appid.txt`（对齐 Python 版 `_do_run_game`，ADR 0018 D4）。
///
/// - `enabled = true`：文件不存在或内容不是 `294100` 时写入 `294100`（内容一致不重写）；
/// - `enabled = false`：文件存在时删除；
/// - macOS 放在 `.app` 的上一级目录，Windows / Linux 放在游戏目录内；
/// - 返回实际写入 / 删除的路径；无需改动时为 `None`。
pub fn sync_steam_appid_txt(game_folder: &Path, enabled: bool) -> Result<Option<PathBuf>> {
    let path = appid_txt_path(game_folder);
    if enabled {
        if let Ok(existing) = std::fs::read(&path)
            && existing == RIMWORLD_APP_ID_TEXT.as_bytes()
        {
            return Ok(None);
        }
        rimsort_core::fs::atomic_write(&path, RIMWORLD_APP_ID_TEXT.as_bytes()).map_err(
            |error| {
                let source = match error {
                    rimsort_core::CoreError::Io { source, .. } => source,
                    other => std::io::Error::other(other.to_string()),
                };
                Error::io(&path, source)
            },
        )?;
        Ok(Some(path))
    } else if path.exists() {
        std::fs::remove_file(&path).map_err(|error| Error::io(&path, error))?;
        Ok(Some(path))
    } else {
        Ok(None)
    }
}

fn appid_txt_path(game_folder: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        // macOS：`steam_appid.txt` 必须放在 `.app` 包外。
        game_folder
            .parent()
            .unwrap_or(game_folder)
            .join("steam_appid.txt")
    }
    #[cfg(not(target_os = "macos"))]
    {
        game_folder.join("steam_appid.txt")
    }
}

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

    #[test]
    fn steam_appid_txt_is_created_kept_and_removed() {
        let base = std::env::temp_dir().join(format!(
            "rimsort-steam-appid-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or_default()
        ));
        let game_folder = base.join("Game");
        std::fs::create_dir_all(&game_folder).expect("建游戏目录");

        // 开启：写入 294100。
        let path = sync_steam_appid_txt(&game_folder, true)
            .expect("应写入")
            .expect("首次应改动");
        assert_eq!(path, appid_txt_path(&game_folder));
        assert_eq!(std::fs::read(&path).expect("读回"), b"294100");
        // 内容一致：不重写，返回 None。
        assert!(
            sync_steam_appid_txt(&game_folder, true)
                .expect("无改动")
                .is_none()
        );
        // 内容不同：覆盖成 294100。
        std::fs::write(&path, b"123").expect("写旧内容");
        assert!(
            sync_steam_appid_txt(&game_folder, true)
                .expect("应覆盖")
                .is_some()
        );
        assert_eq!(std::fs::read(&path).expect("读回"), b"294100");
        // 关闭：删除已存在的文件。
        assert!(
            sync_steam_appid_txt(&game_folder, false)
                .expect("应删除")
                .is_some()
        );
        assert!(!path.exists());
        // 再关闭：无文件，无改动。
        assert!(
            sync_steam_appid_txt(&game_folder, false)
                .expect("无改动")
                .is_none()
        );

        std::fs::remove_dir_all(&base).ok();
    }
}
