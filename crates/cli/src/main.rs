//! `riman` 命令行：薄封装，只做参数解析与进程编排（H5）。
//!
//! 目前落地 `serve`、`version`、`db verify`、`settings export|import`、`sort`
//! 与 `build-db`。

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use riman_core::migration;
use riman_core::{CoreError, InstanceLock, ModType, Paths, ScanOptions, scan_root};
use riman_server::{AppState, bind_local, serve_with_shutdown};

mod cmd;

/// 已有实例持锁时的退出码（S0001 §5 第 2 步）。
const EXIT_LOCKED: u8 = 3;
/// 默认根未初始化且检测到旧数据目录时的退出码（ADR 0014）。
const EXIT_MIGRATION_REQUIRED: u8 = 4;

#[derive(Debug, Parser)]
#[command(name = "riman", version, about = "riman 命令行")]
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
        /// 启动时扫描的模组目录，可重复；与 --instance 互斥
        #[arg(long = "mods", value_name = "DIR", conflicts_with = "instance")]
        mods: Vec<PathBuf>,
        /// 按 settings.json 里的指定实例扫描并还原激活顺序（不写设置）
        #[arg(long = "instance", value_name = "NAME")]
        instance: Option<String>,
        /// 用默认浏览器打开前端页面（需要已构建的 apps/desktop/dist）
        #[arg(long = "open")]
        open: bool,
        /// 前端构建产物目录；缺省自动查找 apps/desktop/dist
        #[arg(long = "static-dir", value_name = "DIR")]
        static_dir: Option<PathBuf>,
        /// SteamCMD 可执行文件或安装目录；缺省读 RIMAN_STEAMCMD
        #[arg(long = "steamcmd", value_name = "PATH")]
        steamcmd: Option<PathBuf>,
        /// TODDS 可执行文件或含 todds(.exe) 的目录；缺省读 RIMAN_TODDS 或随包目录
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
    /// 数据根状态与旧目录迁移
    Data(cmd::data::DataArgs),
    /// 内部：一次性 Steamworks 子进程（不面向用户）
    #[command(name = "steamworks-worker", hide = true)]
    SteamworksWorker {
        /// 动作：probe / subscribe / unsubscribe / resubscribe / app-dependencies
        action: String,
        /// Workshop id 列表
        pfids: Vec<String>,
    },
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
            let paths = Paths::resolve()?;
            println!("riman {}", env!("CARGO_PKG_VERSION"));
            println!("data {}", paths.root().display());
            println!("source {}", paths.root_source().as_str());
            Ok(ExitCode::SUCCESS)
        }
        Command::Serve {
            port,
            mods,
            instance,
            open,
            static_dir,
            steamcmd,
            todds,
        } => {
            serve(
                port,
                &mods,
                instance.as_deref(),
                open,
                static_dir,
                steamcmd,
                todds,
            )
            .await
        }
        Command::Db(args) => {
            if !args.explicit_data_dir()
                && let Some(code) = migration_gate(&Paths::resolve()?)
            {
                return Ok(code);
            }
            cmd::db::run(args)
        }
        Command::SteamworksWorker { action, pfids } => Ok(ExitCode::from(
            riman_integrations::steam::worker::run_worker_command(&action, &pfids),
        )),
        Command::BuildDb(args) => {
            if !args.explicit_data_dir()
                && let Some(code) = migration_gate(&Paths::resolve()?)
            {
                return Ok(code);
            }
            cmd::build_db::run(args).await
        }
        Command::Settings(args) => {
            if !args.explicit_data_dir()
                && let Some(code) = migration_gate(&Paths::resolve()?)
            {
                return Ok(code);
            }
            cmd::settings::run(args)
        }
        Command::Sort(args) => {
            if let Some(code) = migration_gate(&Paths::resolve()?) {
                return Ok(code);
            }
            cmd::sort::run(args)
        }
        Command::Data(args) => {
            let paths = Paths::resolve()?;
            cmd::data::run(args, paths)
        }
    }
}

/// 默认根处于 `migration_required` 时，非迁移类子命令退出码 4 并提示迁移命令。
fn migration_gate(paths: &Paths) -> Option<ExitCode> {
    let status = migration::inspect(paths);
    if !status.required {
        return None;
    }
    if let Some(old) = &status.pending_legacy {
        eprintln!("error: 检测到需要迁移的旧数据目录：{}", old.display());
        eprintln!(
            "提示: 运行 `riman data migrate --from \"{}\"` 完成迁移，或设置 RIMAN_HOME 指定数据根",
            old.display()
        );
    }
    Some(ExitCode::from(EXIT_MIGRATION_REQUIRED))
}

async fn serve(
    port: u16,
    mods: &[PathBuf],
    instance: Option<&str>,
    open: bool,
    static_dir: Option<PathBuf>,
    steamcmd: Option<PathBuf>,
    todds: Option<PathBuf>,
) -> anyhow::Result<ExitCode> {
    let static_dir = match static_dir {
        Some(dir) => Some(require_static_dir(dir)?),
        None => find_static_dir(),
    };
    if open && static_dir.is_none() {
        anyhow::bail!(
            "未找到前端构建产物（apps/desktop/dist）；请先运行 make ui，或用 --static-dir 指定目录"
        );
    }

    let paths = Paths::resolve()?;
    let migration_status = migration::inspect(&paths);
    let migration_required = migration_status.required;
    let _lock: Option<InstanceLock> = if migration_required {
        // 迁移态不写盘：不建目录、不取 instances.lock、不扫描实例（ADR 0014 D3）。
        None
    } else {
        paths.ensure_layout()?;
        // 锁必须活到进程结束：两个实例同时写 ModsConfig.xml 会互相覆盖（ADR 0001 D7）。
        Some(paths.acquire_instance_lock()?)
    };

    let state = AppState::new(paths.clone());
    state.set_player_log(riman_server::default_player_log_path());
    let steamcmd = match steamcmd {
        Some(path) => Some(riman_server::resolve_steamcmd(path)),
        None => riman_server::steamcmd_from_env(),
    };
    state.set_steamcmd(steamcmd.clone());
    let todds = match todds {
        Some(path) => Some(riman_server::resolve_todds(path)),
        None => riman_server::todds_from_env_or_bundled(),
    };
    state.set_todds(todds.clone());
    state.set_static_dir(static_dir.clone());

    let mut instance_name = None;
    let count = if migration_required {
        eprintln!("info: 检测到旧数据目录，进入迁移模式（不写入新数据根）");
        if let Some(old) = &migration_status.pending_legacy {
            eprintln!("info: 待迁移旧根 {}", old.display());
        }
        0
    } else if let Some(name) = instance {
        let boot =
            riman_server::instance::bootstrap_named(&paths, name).map_err(anyhow::Error::msg)?;
        for warning in &boot.warnings {
            eprintln!("warning: {warning}");
        }
        let scanned = boot.mods.len();
        let active = boot.active.len();
        state.set_mods(boot.mods);
        if active > 0 {
            state.set_active_order(boot.active);
        }
        if let Some(runtime) = boot.instance {
            instance_name = Some(runtime.name.clone());
            state.set_instance(runtime);
        }
        eprintln!("info: 扫描到 {scanned} 个模组，激活 {active} 个");
        scanned
    } else {
        let mut listed = Vec::new();
        for dir in mods {
            let scanned = scan_root(dir, ModType::Local, &ScanOptions::default())?;
            listed.extend(scanned);
        }
        let count = listed.len();
        state.set_mods(listed);
        count
    };

    let listener = bind_local(port).await?;
    if !migration_required {
        riman_server::recover_bisect_on_startup(&state);
    }
    let addr = listener.local_addr()?;

    println!("riman {}", env!("CARGO_PKG_VERSION"));
    println!("data {}", paths.root().display());
    println!("api http://{addr}");
    println!("token {}", state.token().as_str());
    if let Some(name) = &instance_name {
        println!("instance {name}");
    }
    println!("mods {count}");
    match &steamcmd {
        Some(path) => println!("steamcmd {}", path.display()),
        None => println!("steamcmd none"),
    }
    match &todds {
        Some(path) => println!("todds {}", path.display()),
        None => println!("todds none"),
    }
    if let Some(dir) = &static_dir {
        println!("ui http://{addr}/");
        println!("static {}", dir.display());
    }
    if open {
        let url = browser_url(addr, state.token().as_str());
        if let Err(error) = open_browser(&url) {
            eprintln!("warning: 无法自动打开浏览器：{error}");
        }
    }

    serve_with_shutdown(listener, state.clone(), async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::warn!(%err, "监听 Ctrl-C 失败，服务将只能被进程终止");
        }
    })
    .await?;

    Ok(ExitCode::SUCCESS)
}

/// 显式指定的静态目录必须含 `index.html`；缺了直接报错，不静默回到 404。
fn require_static_dir(dir: PathBuf) -> anyhow::Result<PathBuf> {
    if dir.join("index.html").is_file() {
        Ok(dir)
    } else {
        anyhow::bail!("静态资源目录缺少 index.html：{}", dir.display())
    }
}

/// 自动找前端构建产物：先看可执行文件旁，再看当前目录及上级的 `apps/desktop/dist`。
fn find_static_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        for name in ["dist", "static", "ui"] {
            candidates.push(parent.join(name));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("apps").join("desktop").join("dist"));
        for ancestor in cwd.ancestors().skip(1).take(3) {
            candidates.push(ancestor.join("apps").join("desktop").join("dist"));
        }
    }
    candidates
        .into_iter()
        .find(|dir| dir.join("index.html").is_file())
}

fn browser_url(addr: SocketAddr, token: &str) -> String {
    let api = format!("http://{addr}");
    format!(
        "http://{addr}/?api={}&token={}",
        query_encode(&api),
        query_encode(token)
    )
}

fn query_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn open_browser(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map(|_| ())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_url_encodes_query_values() {
        let addr: SocketAddr = "127.0.0.1:43123".parse().unwrap();
        assert_eq!(
            browser_url(addr, "abc-123"),
            "http://127.0.0.1:43123/?api=http%3A%2F%2F127.0.0.1%3A43123&token=abc-123"
        );
        assert_eq!(query_encode("a&b=c"), "a%26b%3Dc");
    }
}
