//! `rimsort` 命令行：薄封装，只做参数解析与进程编排（H5）。
//!
//! 目前落地 `serve`、`version`、`db verify`、`settings export|import`、`sort`
//! 与 `build-db`。

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use rimsort_core::{CoreError, ModType, Paths, ScanOptions, scan_root};
use rimsort_server::{AppState, bind_local, serve_with_shutdown};

mod cmd;

/// 已有实例持锁时的退出码（S0001 §5 第 2 步）。
const EXIT_LOCKED: u8 = 3;

#[derive(Debug, Parser)]
#[command(name = "rimsort", version, about = "RimSort 命令行")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// 启动本地 HTTP 服务（只绑 127.0.0.1）
    Serve {
        /// 端口；0 表示由系统分配
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// 启动时扫描的模组目录，可重复
        #[arg(long = "mods", value_name = "DIR")]
        mods: Vec<PathBuf>,
        /// SteamCMD 可执行文件或安装目录；缺省读 RIMSORT_STEAMCMD
        #[arg(long = "steamcmd", value_name = "PATH")]
        steamcmd: Option<PathBuf>,
        /// TODDS 可执行文件或含 todds(.exe) 的目录；缺省读 RIMSORT_TODDS 或随包目录
        #[arg(long = "todds", value_name = "PATH")]
        todds: Option<PathBuf>,
    },
    /// 打印版本与数据目录
    Version,
    /// 元数据库体检（只读，不改文件）
    Db(cmd::db::DbArgs),
    /// 从 Steam WebAPI 构建 Workshop 元数据库
    BuildDb(cmd::build_db::BuildDbArgs),
    /// 设置导出 / 导入
    Settings(cmd::settings::SettingsArgs),
    /// 排序扫描到的模组并打印加载顺序
    Sort(cmd::sort::SortArgs),
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            match err.downcast_ref::<CoreError>() {
                Some(CoreError::InstanceLocked { .. }) => ExitCode::from(EXIT_LOCKED),
                _ => ExitCode::FAILURE,
            }
        }
    }
}

async fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    match cli.command {
        Command::Version => {
            println!("rimsort {}", env!("CARGO_PKG_VERSION"));
            println!("data {}", Paths::resolve()?.root().display());
            Ok(ExitCode::SUCCESS)
        }
        Command::Serve {
            port,
            mods,
            steamcmd,
            todds,
        } => serve(port, &mods, steamcmd, todds).await,
        Command::Db(args) => cmd::db::run(args),
        Command::BuildDb(args) => cmd::build_db::run(args).await,
        Command::Settings(args) => cmd::settings::run(args),
        Command::Sort(args) => cmd::sort::run(args),
    }
}

async fn serve(
    port: u16,
    mods: &[PathBuf],
    steamcmd: Option<PathBuf>,
    todds: Option<PathBuf>,
) -> anyhow::Result<ExitCode> {
    let paths = Paths::resolve()?;
    paths.ensure_layout()?;

    // 锁必须活到进程结束：两个实例同时写 ModsConfig.xml 会互相覆盖（ADR 0001 D7）。
    let _lock = paths.acquire_instance_lock()?;

    let state = AppState::new(paths.clone());
    state.set_player_log(rimsort_server::default_player_log_path());
    let steamcmd = match steamcmd {
        Some(path) => Some(rimsort_server::resolve_steamcmd(path)),
        None => rimsort_server::steamcmd_from_env(),
    };
    state.set_steamcmd(steamcmd.clone());
    let todds = match todds {
        Some(path) => Some(rimsort_server::resolve_todds(path)),
        None => rimsort_server::todds_from_env_or_bundled(),
    };
    state.set_todds(todds.clone());
    let mut listed = Vec::new();
    for dir in mods {
        let scanned = scan_root(dir, ModType::Local, &ScanOptions::default())?;
        listed.extend(scanned);
    }
    let count = listed.len();
    state.set_mods(listed);

    let listener = bind_local(port).await?;
    let addr = listener.local_addr()?;

    println!("rimsort {}", env!("CARGO_PKG_VERSION"));
    println!("data {}", paths.root().display());
    println!("api http://{addr}");
    println!("token {}", state.token().as_str());
    println!("mods {count}");
    match &steamcmd {
        Some(path) => println!("steamcmd {}", path.display()),
        None => println!("steamcmd none"),
    }
    match &todds {
        Some(path) => println!("todds {}", path.display()),
        None => println!("todds none"),
    }

    serve_with_shutdown(listener, state.clone(), async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::warn!(%err, "监听 Ctrl-C 失败，服务将只能被进程终止");
        }
    })
    .await?;

    Ok(ExitCode::SUCCESS)
}
