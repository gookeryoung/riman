//! `rimsort settings`：设置导出 / 导入（ADR 0008 D9）。
//!
//! 导出的是完整文档（含 `schema_version` 与未知字段），可直接给另一台机器导入，
//! 也可以作为排障样本。导入前自动把现有 `settings.json` 备份到
//! `backups/settings/`，失败可手工还原（I2）。

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Subcommand};
use rimsort_core::Paths;
use rimsort_core::settings::{SettingsStore, Warning};

#[derive(Debug, Args)]
pub struct SettingsArgs {
    #[command(subcommand)]
    command: SettingsCommand,
}

#[derive(Debug, Subcommand)]
enum SettingsCommand {
    /// 导出当前设置为 JSON 文件
    Export {
        /// 目标文件；父目录不存在时自动创建
        file: PathBuf,
        /// 数据根目录；不传时按 RIMSORT_HOME > RIMSORT_DEV > 平台目录解析
        #[arg(long, value_name = "DIR")]
        data_dir: Option<PathBuf>,
    },
    /// 导入设置文件（先备份现有配置）
    Import {
        /// 要导入的 JSON 文件
        file: PathBuf,
        /// 数据根目录；不传时按 RIMSORT_HOME > RIMSORT_DEV > 平台目录解析
        #[arg(long, value_name = "DIR")]
        data_dir: Option<PathBuf>,
    },
}

impl SettingsArgs {
    /// 显式 `--data-dir` 时不做默认根的迁移门禁（ADR 0014 状态表 `explicit`）。
    pub(crate) fn explicit_data_dir(&self) -> bool {
        match &self.command {
            SettingsCommand::Export { data_dir, .. } | SettingsCommand::Import { data_dir, .. } => {
                data_dir.is_some()
            }
        }
    }
}

pub fn run(args: SettingsArgs) -> anyhow::Result<ExitCode> {
    match args.command {
        SettingsCommand::Export { file, data_dir } => export(&file, data_dir),
        SettingsCommand::Import { file, data_dir } => import(&file, data_dir),
    }
}

fn store(data_dir: Option<PathBuf>) -> anyhow::Result<SettingsStore> {
    let paths = match data_dir {
        Some(dir) => Paths::from_root(dir),
        None => Paths::resolve()?,
    };
    Ok(SettingsStore::new(paths))
}

fn export(file: &Path, data_dir: Option<PathBuf>) -> anyhow::Result<ExitCode> {
    let settings = store(data_dir)?;
    let loaded = settings.load()?;
    // 加载可能补齐默认值并写回；导出的是写回之后的文档，导入方拿到的字段是完整的。
    settings.export_to(&loaded.settings, file)?;

    println!("schema_version {}", loaded.schema_version);
    println!("exported {}", file.display());
    print_warnings(&loaded.warnings);
    if let Some(read_only) = loaded.read_only {
        eprintln!("warning: 设置处于只读模式：{}", read_only.reason);
    }
    Ok(ExitCode::SUCCESS)
}

fn import(file: &Path, data_dir: Option<PathBuf>) -> anyhow::Result<ExitCode> {
    let outcome = store(data_dir)?.import_from(file)?;

    println!("imported {}", file.display());
    match outcome.backup {
        Some(path) => println!("backup {}", path.display()),
        None => println!("backup -"),
    }
    print_warnings(&outcome.warnings);
    Ok(ExitCode::SUCCESS)
}

fn print_warnings(warnings: &[Warning]) {
    for warning in warnings {
        eprintln!("warning: {}：{}", warning.field, warning.detail);
    }
}
