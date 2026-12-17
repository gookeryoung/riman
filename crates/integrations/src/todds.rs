//! TODDS 子进程：批量纹理优化 / 清理（对照 Python 版 `app/utils/todds/wrapper.py`）。
//!
//! 参数口径与 Python 版保持一致：内置 `optimized` / `clean` 预设直接映射到 todds
//! 的命令行开关；`custom` 用 shell 风格分词解析 `todds_custom_command`。路径列表由
//! 调用方写到临时文件，最后作为位置参数传给 todds；本模块只负责这一外部进程的
//! 参数拼装、执行与取消（不复制「哪些目录参与」的业务规则）。

use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use rimsort_core::textures::DdsFormat;

use crate::cancel::CancelToken;

/// 路径列表最多保留的输出行数（失败时用于定位，不把整份日志塞进任务消息）。
const OUTPUT_TAIL_LINES: usize = 20;

/// 一次 TODDS 操作的入口：优化（按设置预设）或清理（强制 `clean` 预设）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToddsMode {
    Optimize,
    Clean,
}

/// Python 版包装器的预设归类（字符串包含匹配：`custom` > `clean` > `optimized`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToddsPreset {
    Optimized,
    Clean,
    Custom,
}

impl ToddsPreset {
    pub fn parse(raw: &str) -> Self {
        let lower = raw.to_ascii_lowercase();
        if lower.contains("custom") {
            Self::Custom
        } else if lower.contains("clean") {
            Self::Clean
        } else {
            Self::Optimized
        }
    }
}

/// TODDS 运行配置（来自 `settings.json` 的 `todds_*` 字段）。
#[derive(Debug, Clone)]
pub struct ToddsConfig {
    /// todds 可执行文件。
    pub executable: PathBuf,
    /// `todds_preset`（`optimized` / `clean` / `custom`；其他值按 optimized）。
    pub preset: String,
    /// `todds_dry_run`。
    pub dry_run: bool,
    /// `todds_overwrite`（只影响 optimized 预设的 `-o` / `-on`）。
    pub overwrite: bool,
    /// `todds_custom_command`（custom 预设的完整附加参数）。
    pub custom_command: String,
}

impl ToddsConfig {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            preset: "optimized".to_string(),
            dry_run: false,
            overwrite: false,
            custom_command: String::new(),
        }
    }
}

/// 单图转换（ADR 0023）选项：由 core 校验后的选项映射成 TODDS 开关。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToddsConvertOptions {
    pub format: DdsFormat,
    pub mipmaps: bool,
    pub fix_size: bool,
}

/// 拼出转换单个 / 批量 PNG 的参数（输入是逐行列出 PNG 的 TXT）。
///
/// `Auto` 沿用 `optimized` 预设口径（`-f BC1 -af BC7`）；TODDS 没有 BC3。
/// 始终带 `-o`（在隔离暂存目录里覆盖旧输出）、`-vf`（RimWorld 纹理需要垂直翻转）、
/// `-p` 与 `-t`；`-fs` 把宽高修正到 4 的倍数（不是 2 的幂）；`-nm` 关闭 mipmap。
pub fn convert_command_args(options: &ToddsConvertOptions, path_list: &Path) -> Vec<String> {
    let (format, alpha_format) = match options.format {
        DdsFormat::Auto => ("BC1", "BC7"),
        DdsFormat::Bc1 => ("BC1", "BC1"),
        DdsFormat::Bc7 => ("BC7", "BC7"),
    };
    let mut args = vec![
        "-f".to_string(),
        format.to_string(),
        "-af".to_string(),
        alpha_format.to_string(),
        "-o".to_string(),
        "-vf".to_string(),
    ];
    if options.fix_size {
        args.push("-fs".to_string());
    }
    if !options.mipmaps {
        args.push("-nm".to_string());
    }
    args.push("-p".to_string());
    args.push("-t".to_string());
    args.push(path_list.to_string_lossy().into_owned());
    args
}

/// TODDS 适配器错误。
#[derive(Debug, thiserror::Error)]
pub enum ToddsError {
    #[error("TODDS 不可用：{path}")]
    Unavailable { path: PathBuf },

    #[error("自定义 TODDS 命令无法解析：{message}")]
    InvalidCustomCommand { message: String },

    #[error("TODDS 执行失败（退出码 {code}）：{tail}")]
    Failed { code: String, tail: String },

    #[error("操作已取消")]
    Cancelled,

    #[error("TODDS 文件操作失败：{path}：{source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

fn format_exit_code(code: Option<i32>) -> String {
    code.map(|value| value.to_string())
        .unwrap_or_else(|| "未知".to_string())
}

/// 一次 TODDS 执行的退出信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToddsReport {
    pub exit_code: Option<i32>,
    /// 标准输出 / 标准错误的尾部若干行（成功时也可用于诊断）。
    pub output_tail: Vec<String>,
}

/// TODDS 适配器。
#[derive(Debug, Clone)]
pub struct ToddsRunner {
    config: ToddsConfig,
}

impl ToddsRunner {
    pub fn new(config: ToddsConfig) -> Self {
        Self { config }
    }

    pub fn executable(&self) -> &Path {
        &self.config.executable
    }

    pub fn is_available(&self) -> bool {
        self.config.executable.is_file()
    }

    /// 拼出本次执行的完整参数（含末尾的路径列表文件）。
    pub fn command_args(
        &self,
        mode: ToddsMode,
        path_list: &Path,
    ) -> Result<Vec<String>, ToddsError> {
        let target = path_list.to_string_lossy().into_owned();
        let preset = match mode {
            ToddsMode::Clean => ToddsPreset::Clean,
            ToddsMode::Optimize => ToddsPreset::parse(&self.config.preset),
        };

        let mut args: Vec<String> = match preset {
            ToddsPreset::Clean => vec![
                "-cl".to_string(),
                "-o".to_string(),
                "-ss".to_string(),
                "Textures".to_string(),
                "-p".to_string(),
                "-t".to_string(),
            ],
            ToddsPreset::Optimized => vec![
                "-f".to_string(),
                "BC1".to_string(),
                "-af".to_string(),
                "BC7".to_string(),
                if self.config.overwrite {
                    "-o".to_string()
                } else {
                    "-on".to_string()
                },
                "-vf".to_string(),
                "-fs".to_string(),
                "-ss".to_string(),
                "Textures".to_string(),
                "-t".to_string(),
                "-p".to_string(),
            ],
            ToddsPreset::Custom => split_shell_words(&self.config.custom_command)?,
        };

        if preset != ToddsPreset::Custom && self.config.dry_run {
            remove_flag(&mut args, "-t");
            remove_flag(&mut args, "-p");
            args.push("-v".to_string());
            args.push("-dr".to_string());
        }

        match preset {
            ToddsPreset::Custom => {
                if self.config.dry_run {
                    remove_flag(&mut args, "-p");
                    args.push("-v".to_string());
                    args.push("-dr".to_string());
                } else if !args.iter().any(|arg| arg == "-p") {
                    args.push("-p".to_string());
                }
            }
            ToddsPreset::Clean | ToddsPreset::Optimized => {}
        }

        args.push(target);
        Ok(args)
    }

    /// 执行 TODDS；退出码非 0 返回 [`ToddsError::Failed`]，取消会杀掉子进程。
    pub async fn run(
        &self,
        mode: ToddsMode,
        path_list: &Path,
        cancel: &CancelToken,
    ) -> Result<ToddsReport, ToddsError> {
        if !self.is_available() {
            return Err(ToddsError::Unavailable {
                path: self.config.executable.clone(),
            });
        }
        let args = self.command_args(mode, path_list)?;
        self.run_args(&args, cancel).await
    }

    /// 按转换选项执行 TODDS（ADR 0023）；参数见 [`convert_command_args`]。
    pub async fn convert(
        &self,
        options: &ToddsConvertOptions,
        path_list: &Path,
        cancel: &CancelToken,
    ) -> Result<ToddsReport, ToddsError> {
        if !self.is_available() {
            return Err(ToddsError::Unavailable {
                path: self.config.executable.clone(),
            });
        }
        let args = convert_command_args(options, path_list);
        self.run_args(&args, cancel).await
    }

    async fn run_args(
        &self,
        args: &[String],
        cancel: &CancelToken,
    ) -> Result<ToddsReport, ToddsError> {
        let mut command = Command::new(&self.config.executable);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = command.spawn().map_err(|source| ToddsError::Io {
            path: self.config.executable.clone(),
            source,
        })?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let mut stdout_lines = stdout.map(BufReader::new).map(|reader| reader.lines());
        let mut stderr_lines = stderr.map(BufReader::new).map(|reader| reader.lines());
        let mut stdout_open = stdout_lines.is_some();
        let mut stderr_open = stderr_lines.is_some();
        let mut output_tail = Vec::new();

        while stdout_open || stderr_open {
            let line = tokio::select! {
                () = cancel.cancelled() => {
                    let _ = child.kill().await;
                    return Err(ToddsError::Cancelled);
                }
                line = next_line(&mut stdout_lines), if stdout_open => {
                    match line {
                        Ok(Some(text)) => Some(text),
                        Ok(None) => {
                            stdout_open = false;
                            None
                        }
                        Err(source) => {
                            return Err(ToddsError::Io {
                                path: self.config.executable.clone(),
                                source,
                            });
                        }
                    }
                }
                line = next_line(&mut stderr_lines), if stderr_open => {
                    match line {
                        Ok(Some(text)) => Some(text),
                        Ok(None) => {
                            stderr_open = false;
                            None
                        }
                        Err(source) => {
                            return Err(ToddsError::Io {
                                path: self.config.executable.clone(),
                                source,
                            });
                        }
                    }
                }
            };
            if let Some(line) = line {
                output_tail.push(line);
                if output_tail.len() > OUTPUT_TAIL_LINES {
                    output_tail.remove(0);
                }
            }
        }

        let status = tokio::select! {
            () = cancel.cancelled() => {
                let _ = child.kill().await;
                return Err(ToddsError::Cancelled);
            }
            status = child.wait() => status.map_err(|source| ToddsError::Io {
                path: self.config.executable.clone(),
                source,
            })?,
        };
        let exit_code = status.code();
        if !status.success() {
            return Err(ToddsError::Failed {
                code: format_exit_code(exit_code),
                tail: output_tail.join(" | "),
            });
        }
        Ok(ToddsReport {
            exit_code,
            output_tail,
        })
    }
}

async fn next_line<R>(
    lines: &mut Option<tokio::io::Lines<BufReader<R>>>,
) -> io::Result<Option<String>>
where
    R: tokio::io::AsyncRead + Unpin,
{
    match lines {
        Some(iter) => iter.next_line().await,
        None => Ok(None),
    }
}

/// 把目录列表写成 todds 的路径列表文件（每行一个绝对路径，UTF-8）。
pub fn write_path_list(path_list: &Path, folders: &[PathBuf]) -> Result<(), ToddsError> {
    if let Some(parent) = path_list.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|source| ToddsError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let mut content = String::new();
    for folder in folders {
        let _ = writeln!(content, "{}", folder.display());
    }
    std::fs::write(path_list, content).map_err(|source| ToddsError::Io {
        path: path_list.to_path_buf(),
        source,
    })
}

fn remove_flag(args: &mut Vec<String>, flag: &str) {
    if let Some(position) = args.iter().position(|arg| arg == flag) {
        args.remove(position);
    }
}

/// POSIX shlex 风格的简化分词：支持单 / 双引号与反斜杠转义，引号不配对报错。
fn split_shell_words(input: &str) -> Result<Vec<String>, ToddsError> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        match quote {
            Some('\'') => {
                if ch == '\'' {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            Some('"') => {
                if ch == '"' {
                    quote = None;
                } else if ch == '\\' {
                    match chars.next() {
                        Some(next) => current.push(next),
                        None => {
                            return Err(ToddsError::InvalidCustomCommand {
                                message: "双引号里的反斜杠位于末尾".to_string(),
                            });
                        }
                    }
                } else {
                    current.push(ch);
                }
            }
            Some(other) => {
                return Err(ToddsError::InvalidCustomCommand {
                    message: format!("无法识别的引号：{other}"),
                });
            }
            None => match ch {
                '\'' | '"' => {
                    quote = Some(ch);
                    in_word = true;
                }
                '\\' => match chars.next() {
                    Some(next) => {
                        current.push(next);
                        in_word = true;
                    }
                    None => {
                        return Err(ToddsError::InvalidCustomCommand {
                            message: "反斜杠位于末尾".to_string(),
                        });
                    }
                },
                ch if ch.is_whitespace() => {
                    if in_word {
                        words.push(std::mem::take(&mut current));
                        in_word = false;
                    }
                }
                other => {
                    current.push(other);
                    in_word = true;
                }
            },
        }
    }

    if quote.is_some() {
        return Err(ToddsError::InvalidCustomCommand {
            message: "引号没有闭合".to_string(),
        });
    }
    if in_word {
        words.push(current);
    }
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ToddsConfig {
        ToddsConfig::new("todds")
    }

    #[test]
    fn default_optimized_args_match_python_preset() {
        let runner = ToddsRunner::new(config());
        let args = runner
            .command_args(ToddsMode::Optimize, Path::new("/tmp/todds.txt"))
            .expect("参数");
        assert_eq!(
            args,
            vec![
                "-f",
                "BC1",
                "-af",
                "BC7",
                "-on",
                "-vf",
                "-fs",
                "-ss",
                "Textures",
                "-t",
                "-p",
                "/tmp/todds.txt"
            ]
        );
    }

    #[test]
    fn overwrite_and_dry_run_flags_follow_python_wrapper() {
        let mut config = config();
        config.overwrite = true;
        config.dry_run = true;
        let runner = ToddsRunner::new(config);
        let args = runner
            .command_args(ToddsMode::Optimize, Path::new("todds.txt"))
            .expect("参数");
        assert!(args.contains(&"-o".to_string()));
        assert!(!args.contains(&"-on".to_string()));
        assert!(!args.contains(&"-t".to_string()));
        assert!(!args.contains(&"-p".to_string()));
        assert!(args.contains(&"-v".to_string()));
        assert!(args.contains(&"-dr".to_string()));
        assert_eq!(args.last().map(String::as_str), Some("todds.txt"));
    }

    #[test]
    fn clean_mode_forces_clean_preset_and_supports_dry_run() {
        let mut config = config();
        config.preset = "custom".to_string();
        config.custom_command = "-f BC7".to_string();
        config.dry_run = true;
        let runner = ToddsRunner::new(config);
        let args = runner
            .command_args(ToddsMode::Clean, Path::new("todds.txt"))
            .expect("参数");
        assert_eq!(args[0], "-cl");
        assert!(args.contains(&"-o".to_string()));
        assert!(args.contains(&"-v".to_string()));
        assert!(args.contains(&"-dr".to_string()));
        assert!(!args.contains(&"-p".to_string()));
        assert!(!args.contains(&"-f".to_string()));
    }

    #[test]
    fn custom_command_is_split_and_path_is_appended() {
        let mut config = config();
        config.preset = "custom".to_string();
        config.custom_command = "-f 'BC3' --label \"two words\"".to_string();
        let runner = ToddsRunner::new(config);
        let args = runner
            .command_args(ToddsMode::Optimize, Path::new("list.txt"))
            .expect("参数");
        assert_eq!(
            args,
            vec!["-f", "BC3", "--label", "two words", "-p", "list.txt"]
        );
    }

    #[test]
    fn custom_command_rejects_unclosed_quotes() {
        let mut config = config();
        config.preset = "custom".to_string();
        config.custom_command = "-f 'BC3".to_string();
        let runner = ToddsRunner::new(config);
        assert!(matches!(
            runner.command_args(ToddsMode::Optimize, Path::new("list.txt")),
            Err(ToddsError::InvalidCustomCommand { .. })
        ));
    }

    #[test]
    fn preset_strings_are_classified_like_python() {
        assert_eq!(ToddsPreset::parse("optimized"), ToddsPreset::Optimized);
        assert_eq!(ToddsPreset::parse("Clean"), ToddsPreset::Clean);
        assert_eq!(ToddsPreset::parse("my-custom"), ToddsPreset::Custom);
        assert_eq!(ToddsPreset::parse("weird"), ToddsPreset::Optimized);
    }

    #[test]
    fn convert_args_follow_todds_capabilities() {
        let auto = convert_command_args(
            &ToddsConvertOptions {
                format: DdsFormat::Auto,
                mipmaps: true,
                fix_size: true,
            },
            Path::new("list.txt"),
        );
        assert_eq!(
            auto,
            vec![
                "-f", "BC1", "-af", "BC7", "-o", "-vf", "-fs", "-p", "-t", "list.txt"
            ]
        );

        let bc7_no_mip_no_fix = convert_command_args(
            &ToddsConvertOptions {
                format: DdsFormat::Bc7,
                mipmaps: false,
                fix_size: false,
            },
            Path::new("list.txt"),
        );
        assert_eq!(
            bc7_no_mip_no_fix,
            vec![
                "-f", "BC7", "-af", "BC7", "-o", "-vf", "-nm", "-p", "-t", "list.txt"
            ]
        );

        let bc1 = convert_command_args(
            &ToddsConvertOptions {
                format: DdsFormat::Bc1,
                mipmaps: true,
                fix_size: false,
            },
            Path::new("list.txt"),
        );
        assert_eq!(
            bc1,
            vec![
                "-f", "BC1", "-af", "BC1", "-o", "-vf", "-p", "-t", "list.txt"
            ]
        );
    }
}
