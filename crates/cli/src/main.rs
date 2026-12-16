//! `rimsort` 命令行：薄封装，只做参数解析与进程编排（H5）。
//!
//! 目前落地 `serve`、`version`、`db verify`、`settings export|import`、`sort`
//! 与 `build-db`。

use std::net::SocketAddr;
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
        Command::Db(args) => cmd::db::run(args),
        Command::BuildDb(args) => cmd::build_db::run(args).await,
        Command::Settings(args) => cmd::settings::run(args),
        Command::Sort(args) => cmd::sort::run(args),
    }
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
    state.set_static_dir(static_dir.clone());

    let mut instance_name = None;
    let count = if let Some(name) = instance {
        let boot =
            rimsort_server::instance::bootstrap_named(&paths, name).map_err(anyhow::Error::msg)?;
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
    let addr = listener.local_addr()?;

    println!("rimsort {}", env!("CARGO_PKG_VERSION"));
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
