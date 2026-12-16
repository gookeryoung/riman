//! `rimsort db verify`：库文件只读体检（ADR 0004 D9、S0004 §8）。
//!
//! 只打印与退出码，不改文件：
//!
//! | 退出码 | 含义 |
//! |---|---|
//! | 0 | 没有发现问题 |
//! | 1 | 有可修复问题（重复键 / 空 packageId / 失效 URL） |
//! | 2 | 文件不存在或不可解析 |
//!
//! `all` 会依次检查六个库；不存在的文件跳过（首次使用还没建库是正常状态）。

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Subcommand, ValueEnum};
use rimsort_core::Paths;
use rimsort_core::db::{DbKind, VerifyReport, db_path, verify};

#[derive(Debug, Args)]
pub struct DbArgs {
    #[command(subcommand)]
    command: DbCommand,
}

#[derive(Debug, Subcommand)]
enum DbCommand {
    /// 只读体检：条目数、重复键、空 packageId、失效 URL、未知字段
    Verify {
        /// 要检查的库：steam / community / user / no-version-warning / use-this-instead / rimworld-versions / all
        #[arg(value_enum)]
        target: Target,
        /// 数据根目录；不传时按 RIMSORT_HOME > RIMSORT_DEV > 平台目录解析
        #[arg(long, value_name = "DIR")]
        data_dir: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Target {
    Steam,
    Community,
    User,
    NoVersionWarning,
    UseThisInstead,
    RimworldVersions,
    All,
}

impl DbArgs {
    /// 显式 `--data-dir` 时不做默认根的迁移门禁（ADR 0014 状态表 `explicit`）。
    pub(crate) fn explicit_data_dir(&self) -> bool {
        match &self.command {
            DbCommand::Verify { data_dir, .. } => data_dir.is_some(),
        }
    }
}

pub fn run(args: DbArgs) -> anyhow::Result<ExitCode> {
    match args.command {
        DbCommand::Verify { target, data_dir } => verify_cmd(target, data_dir),
    }
}

fn verify_cmd(target: Target, data_dir: Option<PathBuf>) -> anyhow::Result<ExitCode> {
    let paths = match data_dir {
        Some(dir) => Paths::from_root(dir),
        None => Paths::resolve()?,
    };
    let dbs_dir = paths.dbs_dir();
    let kinds: &[DbKind] = match target {
        Target::Steam => &[DbKind::Steam],
        Target::Community => &[DbKind::CommunityRules],
        Target::User => &[DbKind::UserRules],
        Target::NoVersionWarning => &[DbKind::NoVersionWarning],
        Target::UseThisInstead => &[DbKind::UseThisInstead],
        Target::RimworldVersions => &[DbKind::RimworldVersions],
        Target::All => &[
            DbKind::Steam,
            DbKind::CommunityRules,
            DbKind::UserRules,
            DbKind::UseThisInstead,
            DbKind::RimworldVersions,
            DbKind::NoVersionWarning,
        ],
    };

    let mut exit = 0u8;
    let mut checked = 0usize;
    for kind in kinds {
        let path = db_path(&dbs_dir, *kind);
        if target == Target::All && !path.exists() {
            println!("{} 跳过（文件不存在）", display(&path));
            continue;
        }
        match verify(*kind, &path) {
            Ok(report) => {
                checked += 1;
                print_report(kind, &path, &report);
                if report.has_issues() && exit == 0 {
                    exit = 1;
                }
            }
            Err(err) => {
                eprintln!("error: {err}");
                exit = 2;
            }
        }
    }

    if checked == 0 && exit == 0 {
        println!("没有可检查的库文件（{}）", dbs_dir.display());
    }
    Ok(ExitCode::from(exit))
}

fn print_report(kind: &DbKind, path: &Path, report: &VerifyReport) {
    println!("{} ({})", kind.file_name(), display(path));
    println!("  {:<17}{}", "entries", report.entries);
    println!(
        "  {:<17}{}",
        "duplicate_keys",
        list_or_dash(&report.duplicate_keys)
    );
    println!("  {:<17}{}", "empty_package_id", report.empty_package_id);
    println!("  {:<17}{}", "invalid_url", report.invalid_url);
    println!(
        "  {:<17}{}",
        "unknown_fields",
        list_or_dash(&report.unknown_fields)
    );
    println!(
        "  {:<17}{}",
        "status",
        if report.has_issues() { "issues" } else { "ok" }
    );
}

fn list_or_dash(items: &[String]) -> String {
    if items.is_empty() {
        "-".to_string()
    } else {
        items.join(", ")
    }
}

fn display(path: &Path) -> String {
    path.display().to_string()
}
