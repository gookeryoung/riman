//! RimSort 桌面壳（ADR 0001 P2）：内嵌 server + 主窗口 + 关窗收尾。
//!
//! 三条边界：
//! - 只绑回环 `127.0.0.1`（H11），端口由系统分配，token 一次性；
//! - token 只经 initialization script 注入 webview，不写日志、不进命令行（H12）；
//! - 壳不做领域计算：扫描 / 排序 / 落盘都在 `rimsort-core` 与 `rimsort-server`（H5）。

// Release 构建用 GUI 子系统，Windows 上打开桌面壳不附带控制台窗口；
// 调试构建保留控制台，方便看 `eprintln!` 诊断输出。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_update;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rimsort_core::fs::atomic_write;
use rimsort_core::migration;
use rimsort_core::{InstanceLock, Paths};
use rimsort_server::{AppState, bind_local, instance, serve_with_shutdown};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tokio::sync::{OnceCell, oneshot};

/// 关窗时给 server 的收尾预算（S0001 §5：≤ 5 s）。
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// 导出模组的默认文件名（`GET /api/mods/export` 返回的 ModsConfig.xml 文本）。
const EXPORT_FILE_NAME: &str = "ModsConfig.xml";

struct Shell {
    /// 单实例锁活到进程结束（ADR 0001 D7）；迁移态不取锁，为 `None`。
    _lock: Option<InstanceLock>,
    shutdown: Mutex<Option<oneshot::Sender<()>>>,
    server_done: Mutex<Option<oneshot::Receiver<()>>>,
    /// 收尾只做一次：连点两次关窗时后一次也等前一次完成，不能直接退出跳过等待。
    stopped: OnceCell<()>,
}

impl Shell {
    /// 通知 server 关闭并等它退出；超时就交给进程退出兜底。
    async fn stop(&self) {
        self.stopped
            .get_or_init(|| async {
                if let Some(sender) = take(&self.shutdown) {
                    let _ = sender.send(());
                }
                if let Some(done) = take(&self.server_done)
                    && tokio::time::timeout(SHUTDOWN_GRACE, done).await.is_err()
                {
                    eprintln!(
                        "warning: rimsort server 未在 {SHUTDOWN_GRACE:?} 内退出，直接结束进程"
                    );
                }
            })
            .await;
    }
}

/// 取走 Mutex 里的值；锁中毒时用内部值继续（这里只放 Option，没有半写状态）。
fn take<T>(slot: &Mutex<Option<T>>) -> Option<T> {
    match slot.lock() {
        Ok(mut guard) => guard.take(),
        Err(poisoned) => poisoned.into_inner().take(),
    }
}

fn main() {
    // Steamworks 一次性子进程（ADR 0024）：桌面壳默认编译 steamworks，
    // worker 以当前 exe 的隐藏子命令启动，必须在初始化 Tauri / 窗口前分流。
    if let Some(code) = steamworks_worker_exit_code() {
        std::process::exit(code);
    }
    let app = match tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            save_modlist_export,
            install_app_update
        ])
        .setup(setup)
        .build(tauri::generate_context!())
    {
        Ok(app) => app,
        Err(error) => {
            eprintln!("error: 桌面壳初始化失败：{error}");
            std::process::exit(1);
        }
    };

    // 收尾已经在 CloseRequested 里做完；进程退出即释放文件锁。
    app.run(|_app, _event| {});
}

/// 匹配隐藏子命令 `RimSort.exe steamworks-worker <action> [pfid...]`；
/// 不是 worker 调用时返回 `None`，正常启动桌面壳。
fn steamworks_worker_exit_code() -> Option<i32> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("steamworks-worker") {
        return None;
    }
    let action = args.next().unwrap_or_default();
    let pfids: Vec<String> = args.collect();
    Some(i32::from(rimsort_server::run_steamworks_worker(
        &action, &pfids,
    )))
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let paths = Paths::resolve()?;
    let migration_status = migration::inspect(&paths);
    let migration_required = migration_status.required;
    // 迁移态不写盘：不建目录、不取 instances.lock、不扫描实例；由前端向导显式确认（ADR 0014 D3）。
    let lock = if migration_required {
        None
    } else {
        paths.ensure_layout()?;
        Some(paths.acquire_instance_lock()?)
    };
    let state = AppState::new(paths.clone());
    // 桌面壳与 CLI 共用同一环境变量：未配置时下载能力关闭，其余功能不受影响（H19）。
    state.set_steamcmd(rimsort_server::steamcmd_from_env());
    state.set_todds(rimsort_server::todds_from_env_or_bundled());

    if migration_required {
        eprintln!("info: 检测到旧数据目录，进入迁移模式");
        if let Some(old) = &migration_status.pending_legacy {
            eprintln!("info: 待迁移旧根 {}", old.display());
        }
    } else {
        // 首屏数据：读 settings.json 的 active instance，扫本地 / 创意工坊目录，
        // 再按 ModsConfig.xml 还原启用顺序（ADR 0001 P2）。坏一块只记警告，不拦启动。
        let boot = instance::bootstrap(&paths);
        for warning in &boot.warnings {
            eprintln!("warning: {warning}");
        }
        let scanned = boot.mods.len();
        let active = boot.active.len();
        state.set_mods(boot.mods);
        if active > 0 {
            state.set_active_order(boot.active);
        }
        if let Some(instance) = boot.instance {
            state.set_instance(instance);
        }
        eprintln!("info: 扫描到 {scanned} 个模组，激活 {active} 个");
    }
    state.set_player_log(rimsort_server::default_player_log_path());
    // 导出模组的默认目录来自 Paths::modlists_dir()（默认 ~/.rimsort-rs/modlists）。
    app.manage(paths);
    // 应用更新安装交接（ADR 0027）：原生命令需要从 managed AppState 取 prepared 安装包。
    app.manage(state.clone());
    app_update::cleanup_stale_backup();
    // 端口 0 由系统分配：同一台机器开两个实例也不会撞端口。
    let listener = tauri::async_runtime::block_on(bind_local(0))?;
    let base_url = format!("http://{}", listener.local_addr()?);
    let token = state.token().as_str().to_string();

    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let (done_tx, done_rx) = oneshot::channel();
    let server_state = state.clone();
    tauri::async_runtime::spawn(async move {
        let served = serve_with_shutdown(listener, server_state, async {
            let _ = shutdown_rx.await;
        })
        .await;
        if let Err(error) = served {
            eprintln!("error: rimsort server 退出：{error}");
        }
        let _ = done_tx.send(());
    });

    // S0001 §5 第 5 步：把 baseUrl / token 与原生命令桥注入 webview，前端从 window.__RIMSORT__ 读。
    // 文件落盘不经 HTTP：保存对话框只在壳里弹，前端只拿返回的保存路径。
    let script = format!(
        "window.__RIMSORT__ = {{ baseUrl: {base_url:?}, token: {token:?}, \
         saveModlistExport: (content) => window.__TAURI_INTERNALS__.invoke('save_modlist_export', {{ content }}), \
         installAppUpdate: () => window.__TAURI_INTERNALS__.invoke('install_app_update') }};"
    );
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("RimSort")
        .inner_size(1280.0, 800.0)
        .min_inner_size(960.0, 640.0)
        .initialization_script(&script)
        .build()?;

    let shell = Arc::new(Shell {
        _lock: lock,
        shutdown: Mutex::new(Some(shutdown_tx)),
        server_done: Mutex::new(Some(done_rx)),
        stopped: OnceCell::new(),
    });
    app.manage(shell);

    let handle = app.handle().clone();
    window.on_window_event(move |event| {
        // 先拦下关闭：等 server 收尾（最多 5 s）再退出，避免写任务被硬切（S0001 §5）。
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                let shell = handle.state::<Arc<Shell>>().inner().clone();
                shell.stop().await;
                handle.exit(0);
            });
        }
    });

    Ok(())
}

/// 前端 `installAppUpdate()` 对应的原生命令：消费 server 已校验的更新包并完成平台交接。
///
/// 成功（`installer_started` / `appimage_replaced`）后清空 prepared，约 1.5 s 后走
/// 与关窗一致的 server 收尾流程并退出；失败不退出、不消费 prepared。
#[tauri::command]
async fn install_app_update(app: tauri::AppHandle) -> Result<String, String> {
    let state = app.state::<AppState>().inner().clone();
    let Some(prepared) = state.prepared_update() else {
        return Err("尚未下载更新包或已安装，请重新下载".to_string());
    };
    let path = prepared.path.clone();
    let installer = prepared.installer.as_str();
    let appimage = std::env::var_os("APPIMAGE").map(PathBuf::from);
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        app_update::install_prepared(&path, installer, appimage.as_deref())
    })
    .await
    .map_err(|_| "安装更新失败".to_string())??;
    state.clear_prepared_update_if(&prepared);

    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let shell = handle.state::<Arc<Shell>>().inner().clone();
        shell.stop().await;
        handle.exit(0);
    });
    Ok(outcome.as_str().to_string())
}

/// 前端 `saveModlistExport(content)` 对应的原生命令：弹出保存对话框并写入导出文本。
///
/// 默认目录取 [`Paths::modlists_dir`]（默认 `~/.rimsort-rs/modlists`，受 `RIMSORT_HOME` 覆盖），
/// 默认文件名 `ModsConfig.xml`；用户取消返回 `Ok(None)`，成功返回保存路径。
#[tauri::command]
async fn save_modlist_export(
    app: tauri::AppHandle,
    content: String,
) -> Result<Option<String>, String> {
    let modlists_dir = app.state::<Paths>().modlists_dir();
    let parent = app.get_webview_window("main");
    let saved = tauri::async_runtime::spawn_blocking(move || {
        save_export_with_dialog(&modlists_dir, parent.as_ref(), &content)
    })
    .await
    .map_err(|error| format!("保存对话框任务失败：{error}"))??;
    Ok(saved.map(|path| path.display().to_string()))
}

/// 弹原生保存对话框并原子写入内容；取消返回 `Ok(None)`。
fn save_export_with_dialog(
    modlists_dir: &Path,
    parent: Option<&tauri::WebviewWindow>,
    content: &str,
) -> Result<Option<PathBuf>, String> {
    std::fs::create_dir_all(modlists_dir)
        .map_err(|error| format!("创建默认导出目录 {} 失败：{error}", modlists_dir.display()))?;
    let mut dialog = rfd::FileDialog::new()
        .set_title("导出 ModsConfig.xml")
        .set_directory(modlists_dir)
        .set_file_name(EXPORT_FILE_NAME)
        .add_filter("ModsConfig.xml", &["xml"]);
    if let Some(window) = parent {
        dialog = dialog.set_parent(window);
    }
    let Some(path) = dialog.save_file() else {
        return Ok(None);
    };
    write_export_file(&path, content)?;
    Ok(Some(path))
}

fn write_export_file(path: &Path, content: &str) -> Result<(), String> {
    atomic_write(path, content.as_bytes())
        .map_err(|error| format!("写入 {} 失败：{error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-shell-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("系统时间应晚于 UNIX_EPOCH")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    #[test]
    fn write_export_file_creates_and_replaces_atomically() {
        let dir = temp_dir("export");
        let target = dir.join(EXPORT_FILE_NAME);
        write_export_file(&target, "<ModsConfigData />").expect("首次写");
        assert_eq!(
            std::fs::read_to_string(&target).expect("读取"),
            "<ModsConfigData />"
        );
        write_export_file(
            &target,
            "<ModsConfigData><version>1.5</version></ModsConfigData>",
        )
        .expect("覆盖写");
        assert_eq!(
            std::fs::read_to_string(&target).expect("读取"),
            "<ModsConfigData><version>1.5</version></ModsConfigData>"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
