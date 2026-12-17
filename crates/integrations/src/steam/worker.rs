//! Steamworks 一次性子进程桥（ADR 0018 真实验证发现）。
//!
//! Steam 客户端按进程追踪 App Running 状态：同一进程里 `SteamAPI_Init` 后即使
//! `SteamAPI_Shutdown`，Steam 仍会认为 App 294100 在运行，取消订阅后的 ACF 条目移除与
//! 内容清理会推迟到该进程退出。长期驻留的 server 进程不能初始化 Steamworks，因此所有原生
//! 调用都放在短命子进程里执行：由当前可执行文件的隐藏子命令 `steamworks-worker` 启动，
//! 完成一次性动作并打印一行 JSON 后退出，Steam 随即提交清理。
//!
//! 子进程结果协议：stdout 打印一行 `RIMSORT_STEAMWORKS_RESULT {json}`，其中 JSON 为
//! `{ "ok": bool, "detail": ..., "error": ... }`。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::RIMWORLD_APP_ID;
use super::steamworks::{Steamworks, SteamworksStatus};

/// 子进程结果行前缀。
pub const RESULT_PREFIX: &str = "RIMSORT_STEAMWORKS_RESULT ";
/// 指定 worker 可执行文件的环境变量（缺省用当前可执行文件）。
pub const WORKER_ENV: &str = "RIMSORT_STEAMWORKS_WORKER";

/// 串行化父进程里的子进程调用，避免多个任务同时初始化 Steamworks。
static WORKER_LOCK: Mutex<()> = Mutex::new(());

/// 是否编译了 `steamworks` feature。
pub fn feature_compiled() -> bool {
    cfg!(feature = "steamworks")
}

#[derive(Debug, Serialize, Deserialize)]
struct WorkerEnvelope {
    ok: bool,
    #[serde(default)]
    detail: Value,
    #[serde(default)]
    error: Option<String>,
}

/// 在短命子进程里探测 Steamworks 能否初始化（对应 `POST /api/steam/ensure` 的重试）。
pub fn probe() -> Result<(), String> {
    if !feature_compiled() {
        return Err("Steamworks 支持未编译（需要用 --features steamworks 构建）".to_string());
    }
    spawn_worker("probe", &[]).map(|_| ())
}

/// 在短命子进程里执行订阅类动作，返回可直接写入任务 `detail` 的 JSON。
///
/// `action` 取 `subscribe` / `unsubscribe` / `resubscribe`；`ignored` 字段由调用方补充。
pub fn run_subscription(action: &str, pfids: &[String]) -> Result<Value, String> {
    if !feature_compiled() {
        return Err("Steamworks 支持未编译（需要用 --features steamworks 构建）".to_string());
    }
    spawn_worker(action, pfids)
}

/// 在短命子进程里查询 DLC 软依赖（`ISteamUGC::GetAppDependencies`）。
pub fn app_dependencies(pfids: &[String]) -> Result<BTreeMap<String, Vec<u32>>, String> {
    if !feature_compiled() {
        return Err("Steamworks 支持未编译（需要用 --features steamworks 构建）".to_string());
    }
    let detail = spawn_worker("app-dependencies", pfids)?;
    let dependencies = detail.get("dependencies").cloned().unwrap_or(Value::Null);
    serde_json::from_value(dependencies).map_err(|error| format!("解析 DLC 依赖结果失败：{error}"))
}

/// 隐藏子命令 `rimsort steamworks-worker <action> [pfid...]` 的入口：打印结果行并返回退出码。
pub fn run_worker_command(action: &str, pfids: &[String]) -> u8 {
    let result = execute_worker(action, pfids);
    let succeeded = result.is_ok();
    let envelope = match result {
        Ok(detail) => json!({ "ok": true, "detail": detail }),
        Err(error) => json!({ "ok": false, "error": error }),
    };
    println!("{RESULT_PREFIX}{envelope}");
    if succeeded { 0 } else { 1 }
}

fn execute_worker(action: &str, pfids: &[String]) -> Result<Value, String> {
    let handle = Steamworks::init(RIMWORLD_APP_ID);
    match handle.status() {
        SteamworksStatus::Ready => {}
        SteamworksStatus::Disabled => {
            return Err("Steamworks 支持未编译（需要用 --features steamworks 构建）".to_string());
        }
        SteamworksStatus::Unavailable(reason) => {
            return Err(format!("Steamworks 初始化失败：{reason}"));
        }
    }
    match action {
        "probe" => Ok(json!({})),
        "subscribe" => handle
            .subscribe_items(pfids)
            .map(|outcomes| json!({ "results": outcomes }))
            .map_err(|error| error.to_string()),
        "unsubscribe" => handle
            .unsubscribe_items(pfids)
            .map(|outcomes| json!({ "results": outcomes }))
            .map_err(|error| error.to_string()),
        "resubscribe" => handle
            .resubscribe_items(pfids)
            .map(|report| {
                json!({
                    "unsubscribed": report.unsubscribed,
                    "subscribed": report.subscribed,
                    "downloads": report.downloads,
                })
            })
            .map_err(|error| error.to_string()),
        "app-dependencies" => handle
            .app_dependencies(pfids)
            .map(|dependencies| json!({ "dependencies": dependencies }))
            .map_err(|error| error.to_string()),
        other => Err(format!("未知的 Steamworks 子进程操作：{other}")),
    }
}

fn spawn_worker(action: &str, pfids: &[String]) -> Result<Value, String> {
    let _guard = WORKER_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let executable = worker_executable()?;
    let mut command = Command::new(&executable);
    command
        .arg("steamworks-worker")
        .arg(action)
        .args(pfids)
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command
        .output()
        .map_err(|error| format!("启动 Steamworks 子进程失败：{error}"))?;
    parse_worker_output(&executable, &output)
}

fn worker_executable() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os(WORKER_ENV)
        && !path.is_empty()
    {
        return Ok(PathBuf::from(path));
    }
    std::env::current_exe()
        .map_err(|error| format!("无法定位 Steamworks 子进程可执行文件：{error}"))
}

fn parse_worker_output(executable: &Path, output: &Output) -> Result<Value, String> {
    let stdout = String::from_utf8_lossy(&output.stdout);
    if let Some(payload) = stdout
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix(RESULT_PREFIX))
    {
        let envelope: WorkerEnvelope = serde_json::from_str(payload)
            .map_err(|error| format!("Steamworks 子进程返回无法解析：{error}"))?;
        if envelope.ok {
            return Ok(envelope.detail);
        }
        return Err(envelope
            .error
            .unwrap_or_else(|| "Steamworks 子进程返回失败".to_string()));
    }
    let status = output
        .status
        .code()
        .map(|code| code.to_string())
        .unwrap_or_else(|| "未知".to_string());
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stderr = stderr.trim();
    if stderr.is_empty() {
        Err(format!(
            "Steamworks 子进程未返回结果（{}，退出码 {status}）",
            executable.display()
        ))
    } else {
        Err(format!(
            "Steamworks 子进程未返回结果（退出码 {status}）：{stderr}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::ExitStatus;

    fn output(stdout: &str, stderr: &str, code: i32) -> Output {
        #[cfg(unix)]
        let status = {
            use std::os::unix::process::ExitStatusExt;
            ExitStatus::from_raw(code << 8)
        };
        #[cfg(windows)]
        let status = {
            use std::os::windows::process::ExitStatusExt;
            ExitStatus::from_raw(code as u32)
        };
        Output {
            status,
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    #[test]
    fn parse_worker_output_reads_result_line() {
        let result = parse_worker_output(
            Path::new("rimsort"),
            &output(
                "noise\nRIMSORT_STEAMWORKS_RESULT {\"ok\":true,\"detail\":{\"results\":[]}}\n",
                "",
                0,
            ),
        )
        .expect("应解析成功行");
        assert_eq!(result, json!({ "results": [] }));
    }

    #[test]
    fn parse_worker_output_surfaces_worker_error() {
        let error = parse_worker_output(
            Path::new("rimsort"),
            &output(
                "RIMSORT_STEAMWORKS_RESULT {\"ok\":false,\"error\":\"Steam 未运行\"}\n",
                "",
                1,
            ),
        )
        .expect_err("应返回子进程错误");
        assert!(error.contains("Steam 未运行"), "{error}");
    }

    #[test]
    fn parse_worker_output_reports_missing_result_line() {
        let error = parse_worker_output(Path::new("rimsort"), &output("", "crash", 2))
            .expect_err("缺少结果行应报错");
        assert!(error.contains("退出码 2"), "{error}");
        assert!(error.contains("crash"), "{error}");
    }

    #[test]
    fn feature_gate_returns_disabled_reason_without_spawning() {
        if feature_compiled() {
            return;
        }
        let error = probe().expect_err("未编译特性应直接返回错误");
        assert!(error.contains("Steamworks"), "{error}");
        let error = run_subscription("subscribe", &["123".to_string()])
            .expect_err("未编译特性应直接返回错误");
        assert!(error.contains("Steamworks"), "{error}");
        let error = app_dependencies(&["123".to_string()]).expect_err("未编译特性应直接返回错误");
        assert!(error.contains("Steamworks"), "{error}");
    }
}
