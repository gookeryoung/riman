//! ADR 0005 P2：Steamworks 可选通道的降级契约。
//!
//! 真实订阅 / DLC 依赖查询需要 Steam 客户端与 RimWorld 许可，不能进 CI（H14）；
//! 这里只验证：
//! - 默认关闭时能力位为 false，所有入口明确报不可用；
//! - 非法 pfid 在触达原生 API 之前就被拒绝；
//! - `GetAppDependencies` 未初始化时明确报错，不会被伪装成空结果。

use rimsort_integrations::steam::client::{SteamClient, SteamClientConfig};
use rimsort_integrations::steam::{Steamworks, SteamworksStatus};
use rimsort_integrations::{CancelToken, Error};

#[test]
fn disabled_steamworks_reports_status_and_errors() {
    let steamworks = Steamworks::disabled();
    assert!(!steamworks.is_available());
    assert_eq!(steamworks.status(), SteamworksStatus::Disabled);

    let error = steamworks
        .subscribe_items(&["123".to_string()])
        .expect_err("默认构建不应有原生订阅");
    // feature 关：Unavailable；feature 开但未启用：Steamworks 未初始化。
    assert!(matches!(
        error,
        Error::Unavailable(_) | Error::Steamworks { .. }
    ));
}

#[test]
fn invalid_pfid_is_rejected_before_native_call() {
    let steamworks = Steamworks::disabled();
    let error = steamworks
        .subscribe_items(&["../escape".to_string()])
        .expect_err("非法 id 必须拒绝");
    assert!(matches!(error, Error::InvalidPublishedFileId(_)));
}

#[test]
fn app_dependencies_require_initialized_steamworks() {
    let steamworks = Steamworks::disabled();
    let error = steamworks
        .app_dependencies(&["123".to_string()])
        .expect_err("未初始化的 Steamworks 不能查 DLC 依赖");
    assert!(matches!(
        error,
        Error::Unavailable(_) | Error::Steamworks { .. }
    ));
}

#[tokio::test]
async fn default_client_disables_steamworks() {
    let client = SteamClient::new(SteamClientConfig::default(), CancelToken::new())
        .expect("默认配置应可构造");
    assert!(!client.capabilities().steamworks);
    assert!(!client.steamworks().is_available());

    let error = client
        .subscribe_mods(&["123".to_string()])
        .await
        .expect_err("默认配置不应发起 Steamworks 调用");
    assert!(matches!(
        error,
        Error::Unavailable(_) | Error::Steamworks { .. }
    ));

    let error = client
        .app_dependencies(&["123".to_string()])
        .await
        .expect_err("默认配置不应发起 DLC 依赖查询");
    assert!(matches!(
        error,
        Error::Unavailable(_) | Error::Steamworks { .. }
    ));
}
