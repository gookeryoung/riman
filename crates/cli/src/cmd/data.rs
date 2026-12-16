//! `rimsort data`：数据根状态与旧目录迁移（ADR 0014 P0）。
//!
//! 迁移只读复制旧根到当前根，成功后旧根原样保留可回滚；`--dry-run` 只打印计划不写盘。

use std::io::{IsTerminal as _, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Subcommand, ValueEnum};
use rimsort_core::Paths;
use rimsort_core::migration::{self, MANIFEST_FILE, MigrationMode};

#[derive(Debug, Args)]
pub struct DataArgs {
    #[command(subcommand)]
    command: DataCommand,
}

#[derive(Debug, Subcommand)]
enum DataCommand {
    /// 把旧数据目录只读复制到当前数据根（需确认）
    Migrate {
        /// 旧数据目录；缺省取探测到的最新旧根
        #[arg(long, value_name = "DIR")]
        from: Option<PathBuf>,
        /// 迁移模式：full（全部用户数据）或 config（仅设置、列表与数据库）
        #[arg(long, value_enum, default_value = "full")]
        mode: ModeArg,
        /// 只打印迁移计划与路径改写，不写任何文件
        #[arg(long)]
        dry_run: bool,
        /// 在非交互环境显式确认迁移
        #[arg(long)]
        yes: bool,
    },
    /// 显示当前数据根、来源、旧根候选与上次迁移清单摘要
    Status,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ModeArg {
    Full,
    Config,
}

impl From<ModeArg> for MigrationMode {
    fn from(value: ModeArg) -> Self {
        match value {
            ModeArg::Full => MigrationMode::Full,
            ModeArg::Config => MigrationMode::Config,
        }
    }
}

pub fn run(args: DataArgs, paths: Paths) -> anyhow::Result<ExitCode> {
    match args.command {
        DataCommand::Migrate {
            from,
            mode,
            dry_run,
            yes,
        } => migrate(&paths, from, mode.into(), dry_run, yes),
        DataCommand::Status => status(&paths),
    }
}

fn resolve_source(paths: &Paths, from: Option<PathBuf>) -> anyhow::Result<PathBuf> {
    if let Some(from) = from {
        return Ok(from);
    }
    let status = migration::inspect(paths);
    status.pending_legacy.ok_or_else(|| {
        anyhow::anyhow!(
            "未找到可迁移的旧数据目录（当前数据根已初始化或旧根不存在）；请用 --from <DIR> 指定旧根"
        )
    })
}

fn confirm(
    from: &std::path::Path,
    paths: &Paths,
    mode: MigrationMode,
    yes: bool,
) -> anyhow::Result<()> {
    if yes {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        anyhow::bail!("非交互环境需要 --yes 确认迁移（迁移只读取旧目录，不会修改旧数据）");
    }
    println!(
        "将把旧数据目录 {} 只读复制到 {}（模式：{}）",
        from.display(),
        paths.root().display(),
        mode.as_str()
    );
    print!("确认迁移？[y/N] ");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let answer = line.trim().to_ascii_lowercase();
    if answer == "y" || answer == "yes" {
        Ok(())
    } else {
        anyhow::bail!("已取消迁移")
    }
}

fn migrate(
    paths: &Paths,
    from: Option<PathBuf>,
    mode: MigrationMode,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<ExitCode> {
    let source = resolve_source(paths, from)?;
    if !dry_run {
        confirm(&source, paths, mode, yes)?;
    }
    let report = migration::migrate(paths, &source, mode, dry_run, None)?;
    println!("source {}", report.source_root);
    println!("target {}", report.target_root);
    println!("mode {}", report.mode.as_str());
    println!("files {}", report.files);
    println!("bytes {}", report.bytes);
    for rewrite in &report.rewritten {
        println!(
            "rewrite {}: {} -> {}",
            rewrite.field, rewrite.from, rewrite.to
        );
    }
    for warning in &report.warnings {
        eprintln!("warning: {warning}");
    }
    if dry_run {
        println!("dry_run true");
        println!("note 未写入任何文件");
    } else {
        println!("migrated true");
        println!("manifest {}", paths.root().join(MANIFEST_FILE).display());
    }
    Ok(ExitCode::SUCCESS)
}

fn status(paths: &Paths) -> anyhow::Result<ExitCode> {
    let status = migration::inspect(paths);
    println!("data {}", paths.root().display());
    println!("source {}", paths.root_source().as_str());
    println!("initialized {}", status.initialized);
    println!("migration_required {}", status.required);
    match &status.pending_legacy {
        Some(root) => println!("pending_legacy {}", root.display()),
        None => println!("pending_legacy none"),
    }
    println!("legacy_roots {}", status.legacy_roots.len());
    for root in &status.legacy_roots {
        println!("legacy {}", root.display());
    }
    match status.legacy_stats {
        Some(stats) => println!("legacy_stats files={} bytes={}", stats.files, stats.bytes),
        None => println!("legacy_stats none"),
    }
    match migration::read_manifest(paths.root()) {
        Some(manifest) => {
            println!("manifest {}", paths.root().join(MANIFEST_FILE).display());
            println!("manifest_source {}", manifest.source_root);
            println!("manifest_mode {}", manifest.mode.as_str());
            println!("manifest_files {}", manifest.files);
            println!("manifest_bytes {}", manifest.bytes);
            println!("manifest_migrated_at {}", manifest.migrated_at);
        }
        None => println!("manifest none"),
    }
    Ok(ExitCode::SUCCESS)
}
