//! `ISteamUGC::GetAppDependencies` 的最小安全封装（ADR 0005 P2）。
//!
//! `steamworks 0.13` 暴露了 `Client`、回调泵和 `steamworks-sys` 的原始绑定，
//! 但没有为 `GetAppDependencies` 提供安全封装。本 crate 只补这一个缺口：
//!
//! - 调用前检查 `SteamAPI_SteamUGC_v021()` 返回的接口指针非空；
//! - 只把 `PublishedFileId` 传给原生函数，不持有任何原生指针；
//! - 回调结构体按值 `read_unaligned` 复制，字段全是整数 / 固定数组，不含指针；
//! - [`steamworks::Client::register_callback`] 的回调句柄在等待期间保持存活，
//!   超时或返回后自动注销。
//!
//! 调用方必须保证 `client` 已经初始化，并且只在 `run_callbacks` 所在线程调用
//! [`get_app_dependencies`]；[`crate`] 不负责初始化 SteamAPI。
//!
//! H6 的例外仅限本 crate（`Cargo.toml` 里 `unsafe_code = "allow"`）；工作区其他
//! crate 仍由根 `Cargo.toml` 的 `unsafe_code = "forbid"` 约束。

use std::ffi::c_void;
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};

use steamworks::{Callback, CallbackHandle, Client};
use steamworks_sys as sys;

/// 一次 DLC 软依赖查询的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppDependencies {
    /// 本次回调里实际带回的 AppID；SDK 单次最多 32 个。
    pub app_ids: Vec<u32>,
    /// Steam 报告的总依赖数；大于 `app_ids.len()` 时表示结果被 SDK 截断。
    pub total: u32,
}

/// 把 `GetAppDependenciesResult_t` 注册成 `steamworks` 的回调。
///
/// `Callback` 是 `unsafe trait`：实现者承诺 `ID` 与 `from_raw` 读取的布局一致。
/// 这里 `ID` 直接取 `steamworks-sys` 生成的常量，布局由 bindgen 保证。
struct AppDependenciesCallback(sys::GetAppDependenciesResult_t);

unsafe impl Callback for AppDependenciesCallback {
    const ID: i32 = sys::GetAppDependenciesResult_t_k_iCallback as i32;

    unsafe fn from_raw(raw: *mut c_void) -> Self {
        // SAFETY: `raw` 由 steamworks 回调泵按 `ID` 传入，指向一个
        // `GetAppDependenciesResult_t`；`read_unaligned` 复制固定布局，不保留引用。
        Self(unsafe {
            raw.cast::<sys::GetAppDependenciesResult_t>()
                .read_unaligned()
        })
    }
}

/// 查询一个 Workshop 物品的 DLC 软依赖。
///
/// 失败返回可读字符串；调用方应把它当作“这条查不到”，回退 About.xml / WebAPI，
/// 而不是伪造空依赖。
pub fn get_app_dependencies(
    client: &Client,
    published_file_id: u64,
    timeout: Duration,
) -> Result<AppDependencies, String> {
    let (sender, receiver) = mpsc::channel();
    let _handle: CallbackHandle =
        client.register_callback::<AppDependenciesCallback, _>(move |callback| {
            let _ = sender.send(callback.0);
        });

    // SAFETY: SteamAPI 已由 `Client::init_app` 初始化；该函数返回进程级单例指针。
    // 空指针在下面显式拒绝，不把空指针传给后续调用。
    let ugc = unsafe { sys::SteamAPI_SteamUGC_v021() };
    if ugc.is_null() {
        return Err("SteamAPI_SteamUGC_v021 返回空指针，Steamworks 未就绪".to_string());
    }

    // SAFETY: `ugc` 已判非空；`published_file_id` 是值类型，函数只登记异步调用。
    let api_call = unsafe { sys::SteamAPI_ISteamUGC_GetAppDependencies(ugc, published_file_id) };
    if api_call == 0 {
        return Err("Steamworks 拒绝了 GetAppDependencies 调用".to_string());
    }

    let deadline = Instant::now() + timeout;
    loop {
        client.run_callbacks();
        match receiver.try_recv() {
            Ok(raw) => {
                if raw.m_nPublishedFileId != published_file_id {
                    continue;
                }
                if raw.m_eResult as i32 != sys::EResult::k_EResultOK as i32 {
                    return Err(format!("GetAppDependencies 返回 {:?}", raw.m_eResult));
                }

                // `GetAppDependenciesResult_t` 是 `repr(C, packed(4))`；先按值复制
                // 固定数组，再切片，避免对 packed 字段取引用。
                let ids = raw.m_rgAppIDs;
                let count = (raw.m_nNumAppDependencies as usize).min(ids.len());
                return Ok(AppDependencies {
                    app_ids: ids[..count].to_vec(),
                    total: raw.m_nTotalNumAppDependencies,
                });
            }
            Err(TryRecvError::Disconnected) => {
                return Err("Steamworks 回调通道已断开".to_string());
            }
            Err(TryRecvError::Empty) => {}
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "等待 GetAppDependencies 回调超时（{} 秒）",
                timeout.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_id_matches_generated_binding() {
        assert_eq!(
            <AppDependenciesCallback as Callback>::ID,
            sys::GetAppDependenciesResult_t_k_iCallback as i32
        );
    }
}
