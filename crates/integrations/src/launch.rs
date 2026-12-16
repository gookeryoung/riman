//! 直启游戏目录里的 RimWorld 可执行文件（不经过 Steam 协议，ADR 0012 P1）。
//!
//! `run_args` 对齐 Python `launch_command_parser`：
//! - 没有 `%command%`：所有 token 都是游戏参数；
//! - 有 `%command%`：之前的 `KEY=VALUE` 是环境变量，其余 token 是 wrapper；之后的 token 是游戏参数；
//! - Windows 下反斜杠不是转义符，只按空白与引号切分。

use std::path::Path;
use std::process::Stdio;

use tokio::process::Command;

use crate::{Error, Result};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedLaunchArgs {
    pub env: Vec<(String, String)>,
    pub wrappers: Vec<String>,
    pub game_args: Vec<String>,
}

/// 解析 `run_args`（见模块注释的规则）。
pub fn parse_launch_args(args: &str) -> ParsedLaunchArgs {
    let tokens = tokenize(args);
    let Some(command_index) = tokens.iter().position(|token| token == "%command%") else {
        return ParsedLaunchArgs {
            game_args: tokens,
            ..ParsedLaunchArgs::default()
        };
    };
    let mut env = Vec::new();
    let mut wrappers = Vec::new();
    for token in &tokens[..command_index] {
        match token.split_once('=') {
            Some((key, value)) if !key.is_empty() && is_env_key(key) => {
                env.push((key.to_string(), value.to_string()));
            }
            _ => wrappers.push(token.clone()),
        }
    }
    ParsedLaunchArgs {
        env,
        wrappers,
        game_args: tokens[command_index + 1..].to_vec(),
    }
}

/// 直接启动游戏可执行文件；返回后不等待游戏退出。
pub async fn launch_direct(game_folder: &Path, args: &str) -> Result<()> {
    let executable =
        rimsort_core::rimworld_executable(game_folder).ok_or_else(|| Error::Launch {
            message: "游戏目录中找不到可执行的 RimWorld 程序".to_string(),
        })?;
    let parsed = parse_launch_args(args);

    #[cfg(target_os = "macos")]
    let (program, command_args) = {
        let mut open_args = vec![
            "-n".to_string(),
            executable.to_string_lossy().into_owned(),
            "--args".to_string(),
        ];
        open_args.extend(parsed.game_args.iter().cloned());
        match parsed.wrappers.split_first() {
            Some((first, rest)) => {
                let mut value = rest.to_vec();
                value.push("open".to_string());
                value.extend(open_args);
                (first.clone(), value)
            }
            None => ("open".to_string(), open_args),
        }
    };
    #[cfg(not(target_os = "macos"))]
    let (program, command_args) = {
        let mut launch = vec![executable.to_string_lossy().into_owned()];
        launch.extend(parsed.game_args.iter().cloned());
        match parsed.wrappers.split_first() {
            Some((first, rest)) => {
                let mut value = rest.to_vec();
                value.extend(launch);
                (first.clone(), value)
            }
            None => {
                let mut value = launch;
                let program = value.remove(0);
                (program, value)
            }
        }
    };

    let mut command = Command::new(&program);
    command
        .args(&command_args)
        .current_dir(game_folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (key, value) in &parsed.env {
        command.env(key, value);
    }
    command.spawn().map_err(|error| Error::Launch {
        message: format!("无法启动游戏：{error}"),
    })?;
    Ok(())
}

fn is_env_key(key: &str) -> bool {
    key.chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        && !key.chars().next().is_some_and(|ch| ch.is_ascii_digit())
}

fn tokenize(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for ch in input.chars() {
        match quote {
            Some(active) if ch == active => {
                quote = None;
            }
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                started = true;
            }
            None if ch.is_whitespace() => {
                if started {
                    tokens.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            None => {
                current.push(ch);
                started = true;
            }
        }
    }
    if started {
        tokens.push(current);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_without_command_marker_are_all_game_args() {
        let parsed = parse_launch_args("-quicktest \"my save\" -logfile out.log");
        assert!(parsed.env.is_empty());
        assert!(parsed.wrappers.is_empty());
        assert_eq!(
            parsed.game_args,
            vec!["-quicktest", "my save", "-logfile", "out.log"]
        );
    }

    #[test]
    fn env_and_wrappers_before_command_marker_are_split() {
        let parsed = parse_launch_args("MANGOHUD=1 gamemoderun %command% -quicktest");
        assert_eq!(parsed.env, vec![("MANGOHUD".to_string(), "1".to_string())]);
        assert_eq!(parsed.wrappers, vec!["gamemoderun".to_string()]);
        assert_eq!(parsed.game_args, vec!["-quicktest"]);
    }

    #[test]
    fn windows_backslash_is_literal() {
        let parsed = parse_launch_args(r"C:\RimWorld\RimWorldWin64.exe -logfile C:\logs\game.log");
        assert_eq!(parsed.game_args.len(), 3);
        assert_eq!(parsed.game_args[2], r"C:\logs\game.log");
    }

    #[tokio::test]
    async fn direct_launch_rejects_missing_executable_without_spawning() {
        let dir =
            std::env::temp_dir().join(format!("rimsort-launch-missing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        let error = launch_direct(&dir, "")
            .await
            .expect_err("缺可执行文件应失败");
        assert!(error.to_string().contains("找不到可执行的 RimWorld"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
