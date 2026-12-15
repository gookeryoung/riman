//! SteamCMD 子进程：下载 / 更新 Workshop 内容（ADR 0005 D3）。
//!
//! 命令行与 Python 版保持一致：`+force_install_dir <staging> +login anonymous
//! +workshop_download_item 294100 <id> validate +quit`。区别只在落盘策略：
//! **先下到 staging，成功后再移入目标目录**（I3 不半写），失败不会破坏已有内容。
//!
//! SteamCMD 的输出没有版本契约：这里只按关键字解析进度，认不出的行原样
//! 作为 [`DownloadEvent::Output`] 抛给调用方显示（ADR 0005「风险与缓解」）。

use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use super::{RIMWORLD_APP_ID, validate_published_file_id};
use crate::cancel::CancelToken;
use crate::{Error, Result};

/// 每批下载的条目数；Python 版用 25 规避 SteamCMD 的 vprof 线程上限。
pub const BATCH_SIZE: usize = 25;

/// SteamCMD 参数。
#[derive(Debug, Clone)]
pub struct SteamCmdConfig {
    /// `steamcmd` 可执行文件。
    pub executable: PathBuf,
    /// 内容安装根目录（`steamcmd_install_path`）。
    pub install_dir: PathBuf,
    /// 游戏 AppID。
    pub app_id: u32,
    /// 下载后是否 `validate`。
    pub validate: bool,
    /// 更新前是否删除旧内容。
    pub delete_before_update: bool,
    /// 每批条目数。
    pub batch_size: usize,
}

impl SteamCmdConfig {
    /// 默认 RimWorld、开启 validate、每批 25。
    pub fn new(executable: impl Into<PathBuf>, install_dir: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            install_dir: install_dir.into(),
            app_id: RIMWORLD_APP_ID,
            validate: true,
            delete_before_update: false,
            batch_size: BATCH_SIZE,
        }
    }
}

/// 下载过程中的事件；SSE 直接转发这些事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadEvent {
    /// 开始下载某个条目。
    ItemStarted(String),
    /// 某个条目下载成功。
    ItemCompleted(String),
    /// 某个条目失败。
    ItemFailed(String),
    /// Steam 登录失败（匿名登录被拒 / 网络问题）。
    LoginFailed,
    /// 解包 / 安装进度行。
    Stage(String),
    /// 未识别的原始输出；格式变化时仍能展示。
    Output(String),
}

/// 一次下载任务的结果。
#[derive(Debug, Clone, Default)]
pub struct DownloadReport {
    /// 成功并已移入目标目录的条目。
    pub completed: Vec<String>,
    /// 失败的条目。
    pub failed: Vec<String>,
    /// 最后一个进程的退出码。
    pub exit_code: Option<i32>,
    /// 输出尾部，失败时用于定位。
    pub raw_tail: Vec<String>,
}

/// SteamCMD 适配器。
#[derive(Debug, Clone)]
pub struct SteamCmd {
    config: SteamCmdConfig,
}

impl SteamCmd {
    /// 建适配器；不检查可执行文件是否存在（保存设置时不能因为没装就报错）。
    pub fn new(config: SteamCmdConfig) -> Self {
        Self { config }
    }

    /// 可执行文件是否存在。
    pub fn is_available(&self) -> bool {
        self.config.executable.is_file()
    }

    /// 可执行文件路径。
    pub fn executable(&self) -> &Path {
        &self.config.executable
    }

    /// 内容安装根目录。
    pub fn install_dir(&self) -> &Path {
        &self.config.install_dir
    }

    /// 临时目录：下载先落这里，校验通过后再移动。
    pub fn staging_dir(&self) -> PathBuf {
        self.config.install_dir.join(".steamcmd-staging")
    }

    /// 拼出 SteamCMD 参数；单独暴露便于测试参数口径。
    pub fn command_args(&self, pfids: &[String]) -> Vec<String> {
        let mut args = vec![
            "+force_install_dir".to_string(),
            self.staging_dir().to_string_lossy().into_owned(),
            "+login".to_string(),
            "anonymous".to_string(),
        ];
        for pfid in pfids {
            args.push("+workshop_download_item".to_string());
            args.push(self.config.app_id.to_string());
            args.push(pfid.clone());
            if self.config.validate {
                args.push("validate".to_string());
            }
        }
        args.push("+quit".to_string());
        args
    }

    /// 下载一批 Workshop 内容。
    ///
    /// 失败的条目会记进 `report.failed` 并继续处理后续批次；
    /// 进程本身无法启动、或登录失败时返回错误。
    pub async fn download<F>(
        &self,
        pfids: &[String],
        cancel: &CancelToken,
        mut on_event: F,
    ) -> Result<DownloadReport>
    where
        F: FnMut(DownloadEvent),
    {
        let mut unique = Vec::new();
        for pfid in pfids {
            validate_published_file_id(pfid)?;
            if !unique.contains(pfid) {
                unique.push(pfid.clone());
            }
        }
        if unique.is_empty() {
            return Ok(DownloadReport::default());
        }
        if !self.is_available() {
            return Err(Error::SteamCmdUnavailable {
                path: self.config.executable.clone(),
            });
        }

        std::fs::create_dir_all(self.staging_dir())
            .map_err(|error| Error::io(self.staging_dir(), error))?;

        let mut report = DownloadReport::default();
        let batch_size = self.config.batch_size.max(1);
        for batch in unique.chunks(batch_size) {
            let mut batch_report = self.run_batch(batch, cancel, &mut on_event).await?;
            report.exit_code = batch_report.exit_code;
            report.raw_tail.clone_from(&batch_report.raw_tail);
            report.failed.append(&mut batch_report.failed);

            let completed = batch_report.completed;
            self.finalize_batch(&completed).await?;
            report.completed.extend(completed);
        }

        Ok(report)
    }

    /// 把一个已下载的条目从 staging 移入目标目录。
    ///
    /// 目标已存在时先备份再替换；替换失败会回滚旧目录，避免「更新失败还丢内容」。
    pub fn finalize_item(&self, pfid: &str) -> Result<()> {
        validate_published_file_id(pfid)?;
        let source = content_root(&self.staging_dir(), self.config.app_id).join(pfid);
        if !source.is_dir() {
            return Err(Error::SteamCmdFailed {
                code: None,
                tail: format!("下载目录缺失：{}", source.display()),
            });
        }

        let target_dir = content_root(&self.config.install_dir, self.config.app_id);
        std::fs::create_dir_all(&target_dir).map_err(|error| Error::io(&target_dir, error))?;
        let target = target_dir.join(pfid);

        if !target.exists() {
            return move_dir(&source, &target);
        }
        if self.config.delete_before_update {
            std::fs::remove_dir_all(&target).map_err(|error| Error::io(&target, error))?;
            return move_dir(&source, &target);
        }

        let backup = target_dir.join(format!("{pfid}.old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&backup);
        std::fs::rename(&target, &backup).map_err(|error| Error::io(&target, error))?;
        match move_dir(&source, &target) {
            Ok(()) => {
                let _ = std::fs::remove_dir_all(&backup);
                Ok(())
            }
            Err(error) => {
                let _ = std::fs::rename(&backup, &target);
                Err(error)
            }
        }
    }

    async fn finalize_batch(&self, completed: &[String]) -> Result<()> {
        if completed.is_empty() {
            return Ok(());
        }
        let cmd = self.clone();
        let pfids = completed.to_vec();
        tokio::task::spawn_blocking(move || {
            for pfid in &pfids {
                cmd.finalize_item(pfid)?;
            }
            Ok(())
        })
        .await
        .map_err(|error| Error::Network {
            message: format!("落盘任务异常结束：{error}"),
        })?
    }

    async fn run_batch<F>(
        &self,
        batch: &[String],
        cancel: &CancelToken,
        on_event: &mut F,
    ) -> Result<DownloadReport>
    where
        F: FnMut(DownloadEvent),
    {
        let mut command = Command::new(&self.config.executable);
        command
            .args(self.command_args(batch))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = command
            .spawn()
            .map_err(|error| Error::io(&self.config.executable, error))?;
        let stdout = child.stdout.take().ok_or_else(|| Error::SteamCmdFailed {
            code: None,
            tail: "无法读取 SteamCMD 标准输出".to_string(),
        })?;
        let stderr = child.stderr.take().ok_or_else(|| Error::SteamCmdFailed {
            code: None,
            tail: "无法读取 SteamCMD 标准错误".to_string(),
        })?;

        let mut stdout_lines = BufReader::new(stdout).lines();
        let mut stderr_lines = BufReader::new(stderr).lines();
        let mut stdout_open = true;
        let mut stderr_open = true;
        let mut report = DownloadReport::default();
        let mut login_failed = false;

        while stdout_open || stderr_open {
            let line = tokio::select! {
                () = cancel.cancelled() => {
                    let _ = child.kill().await;
                    return Err(Error::Cancelled);
                }
                line = stdout_lines.next_line(), if stdout_open => {
                    match line.map_err(|error| Error::io(&self.config.executable, error))? {
                        Some(text) => Some(text),
                        None => { stdout_open = false; None }
                    }
                }
                line = stderr_lines.next_line(), if stderr_open => {
                    match line.map_err(|error| Error::io(&self.config.executable, error))? {
                        Some(text) => Some(text),
                        None => { stderr_open = false; None }
                    }
                }
            };

            let Some(line) = line else {
                continue;
            };
            report.raw_tail.push(line.clone());
            if report.raw_tail.len() > 20 {
                report.raw_tail.remove(0);
            }

            match parse_line(&line) {
                Some(event) => {
                    match &event {
                        DownloadEvent::ItemCompleted(pfid) => {
                            push_unique(&mut report.completed, pfid)
                        }
                        DownloadEvent::ItemFailed(pfid) => push_unique(&mut report.failed, pfid),
                        DownloadEvent::LoginFailed => login_failed = true,
                        _ => {}
                    }
                    on_event(event);
                }
                None => on_event(DownloadEvent::Output(line)),
            }
        }

        let status = child
            .wait()
            .await
            .map_err(|error| Error::io(&self.config.executable, error))?;
        report.exit_code = status.code();

        if login_failed {
            return Err(Error::SteamCmdFailed {
                code: report.exit_code,
                tail: report.raw_tail.join(" | "),
            });
        }
        // SteamCMD 有时以 0 退出但仍打印 ERROR!（例如 app 无订阅）；没有成功条目时按失败处理。
        let had_error = report.raw_tail.iter().any(|line| line.contains("ERROR!"));
        if report.completed.is_empty() && report.failed.is_empty() && had_error {
            return Err(Error::SteamCmdFailed {
                code: report.exit_code,
                tail: report.raw_tail.join(" | "),
            });
        }
        let success = status.success() || !report.completed.is_empty();
        if !success {
            return Err(Error::SteamCmdFailed {
                code: report.exit_code,
                tail: report.raw_tail.join(" | "),
            });
        }
        Ok(report)
    }
}

/// 解析一行 SteamCMD 输出。
pub fn parse_line(line: &str) -> Option<DownloadEvent> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(pfid) = digits_after(trimmed, "Downloading item ") {
        return Some(DownloadEvent::ItemStarted(pfid));
    }
    if let Some(pfid) = digits_after(trimmed, "Success. Downloaded item ") {
        return Some(DownloadEvent::ItemCompleted(pfid));
    }
    if let Some(pfid) = digits_after(trimmed, "ERROR! Download item ") {
        return Some(DownloadEvent::ItemFailed(pfid));
    }
    if trimmed.contains("ERROR! Not logged on") {
        return Some(DownloadEvent::LoginFailed);
    }
    if trimmed.contains("] Downloading update (")
        || trimmed.contains("] Installing update")
        || trimmed.contains("] Extracting package")
    {
        return Some(DownloadEvent::Stage(trimmed.to_string()));
    }
    None
}

fn digits_after(text: &str, marker: &str) -> Option<String> {
    let start = text.find(marker)? + marker.len();
    let digits: String = text[start..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    (!digits.is_empty()).then_some(digits)
}

fn push_unique(target: &mut Vec<String>, value: &str) {
    if !target.iter().any(|existing| existing == value) {
        target.push(value.to_string());
    }
}

fn content_root(root: &Path, app_id: u32) -> PathBuf {
    root.join("steamapps")
        .join("workshop")
        .join("content")
        .join(app_id.to_string())
}

/// 移动目录：同盘 rename，跨盘退化为复制后删除。
fn move_dir(source: &Path, target: &Path) -> Result<()> {
    match std::fs::rename(source, target) {
        Ok(()) => Ok(()),
        Err(_rename_error) => {
            if let Err(error) = copy_dir_all(source, target) {
                let _ = std::fs::remove_dir_all(target);
                return Err(Error::io(target, error));
            }
            std::fs::remove_dir_all(source).map_err(|error| Error::io(source, error))
        }
    }
}

fn copy_dir_all(source: &Path, target: &Path) -> io::Result<()> {
    std::fs::create_dir_all(target)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let destination = target.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&entry.path(), &destination)?;
        } else {
            std::fs::copy(entry.path(), &destination)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(dir: &Path) -> SteamCmd {
        SteamCmd::new(SteamCmdConfig::new("steamcmd", dir))
    }

    fn ids(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn command_args_match_python_script() {
        let dir = tempfile::tempdir().expect("临时目录");
        let cmd = cmd(dir.path());
        let args = cmd.command_args(&ids(&["111", "222"]));
        let staging = cmd.staging_dir().to_string_lossy().into_owned();
        let expected: Vec<String> = [
            "+force_install_dir",
            staging.as_str(),
            "+login",
            "anonymous",
            "+workshop_download_item",
            "294100",
            "111",
            "validate",
            "+workshop_download_item",
            "294100",
            "222",
            "validate",
            "+quit",
        ]
        .iter()
        .map(|value| value.to_string())
        .collect();
        assert_eq!(args, expected);
    }

    #[test]
    fn validate_can_be_disabled() {
        let dir = tempfile::tempdir().expect("临时目录");
        let mut config = SteamCmdConfig::new("steamcmd", dir.path());
        config.validate = false;
        let args = SteamCmd::new(config).command_args(&ids(&["111"]));
        assert!(!args.iter().any(|arg| arg == "validate"));
    }

    #[test]
    fn parses_progress_lines() {
        assert_eq!(
            parse_line("Downloading item 123456 ..."),
            Some(DownloadEvent::ItemStarted("123456".to_string()))
        );
        assert_eq!(
            parse_line("Success. Downloaded item 123456 to \"/tmp/x\""),
            Some(DownloadEvent::ItemCompleted("123456".to_string()))
        );
        assert_eq!(
            parse_line("ERROR! Download item 999 failed (Failure)."),
            Some(DownloadEvent::ItemFailed("999".to_string()))
        );
        assert_eq!(
            parse_line("ERROR! Not logged on. See https://help.steampowered.com"),
            Some(DownloadEvent::LoginFailed)
        );
        assert!(matches!(
            parse_line("[  0%] Downloading update (12 of 34)..."),
            Some(DownloadEvent::Stage(_))
        ));
        assert_eq!(parse_line("Update state (0x61) downloading..."), None);
    }

    #[test]
    fn finalize_moves_downloaded_item() {
        let dir = tempfile::tempdir().expect("临时目录");
        let cmd = cmd(dir.path());
        let source = content_root(&cmd.staging_dir(), RIMWORLD_APP_ID).join("123");
        std::fs::create_dir_all(source.join("About")).expect("建 staging");
        std::fs::write(source.join("About/About.xml"), b"<ModMetaData/>").expect("写文件");

        cmd.finalize_item("123").expect("应移动成功");

        let target = content_root(cmd.install_dir(), RIMWORLD_APP_ID).join("123");
        assert!(target.join("About/About.xml").is_file());
        assert!(!source.exists(), "staging 应被清理");
    }

    #[test]
    fn finalize_replaces_existing_directory() {
        let dir = tempfile::tempdir().expect("临时目录");
        let cmd = cmd(dir.path());
        let source = content_root(&cmd.staging_dir(), RIMWORLD_APP_ID).join("123");
        std::fs::create_dir_all(&source).expect("建 staging");
        std::fs::write(source.join("new.txt"), b"new").expect("写新文件");

        let target = content_root(cmd.install_dir(), RIMWORLD_APP_ID).join("123");
        std::fs::create_dir_all(&target).expect("建旧目录");
        std::fs::write(target.join("old.txt"), b"old").expect("写旧文件");

        cmd.finalize_item("123").expect("应替换成功");

        assert!(target.join("new.txt").is_file());
        assert!(!target.join("old.txt").exists());
    }

    #[test]
    fn finalize_reports_missing_download() {
        let dir = tempfile::tempdir().expect("临时目录");
        let cmd = cmd(dir.path());
        let error = cmd.finalize_item("404").expect_err("缺目录应报错");
        assert!(matches!(error, Error::SteamCmdFailed { .. }));
    }

    #[test]
    fn finalize_rejects_non_numeric_pfid() {
        let dir = tempfile::tempdir().expect("临时目录");
        let error = cmd(dir.path())
            .finalize_item("../escape")
            .expect_err("应报错");
        assert!(matches!(error, Error::InvalidPublishedFileId(_)));
    }
}
