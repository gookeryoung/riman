//! riman 本地 HTTP 面：axum 路由、token 鉴权、装配（ADR 0001 D1 / D3）。
//!
//! 只监听回环（H11）；桌面壳把这个 server 跑在进程内，端口由系统分配（`0`），
//! 启动时生成一次性 token 注入 webview。重活（排序）走「任务 + SSE」：
//! `POST /api/sort` 返回 `202 + task_id`，进度经 `/api/events` 推送，
//! 真值以 `GET /api/tasks` 为准（S0001 §4）。

mod api;
mod app_update;
mod bisect;
mod check_view;
mod cors;
pub mod data;
pub mod db_build;
mod error;
mod event;
mod git;
mod github;
mod github_mods;
pub mod instance;
mod instance_lifecycle;
mod instance_paths;
mod launch;
mod load_history;
mod log_tools;
mod mod_diagnostics;
mod mod_relations;
mod mods_compare;
mod mods_delete;
mod mods_dividers;
mod mods_groups;
mod mods_io;
mod mods_view;
mod mods_zip;
pub mod player_log;
pub mod rentry;
mod saves;
mod settings;
mod settings_availability;
mod sort_detail;
mod state;
mod static_files;
pub mod steam;
mod steamcmd;
mod task;
mod textures;
pub mod todds;
mod todds_install;
mod token;
mod tools;
mod troubleshoot;

use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr};

use axum::Router;
use axum::extract::{DefaultBodyLimit, Request};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{delete, get, patch, post};
use tokio::net::TcpListener;

pub use bisect::recover_on_startup as recover_bisect_on_startup;
pub use error::ApiError;
pub use event::ServerEvent;
pub use player_log::default_player_log_path;
/// 桌面壳隐藏子命令 `steamworks-worker` 的入口（ADR 0024：桌面壳默认编译 Steamworks）。
pub use riman_integrations::steam::worker::run_worker_command as run_steamworks_worker;
pub use state::{
    AppState, AutodetectProbe, InstanceRuntime, LaunchHandler, LaunchRequest, OpenPathHandler,
    ProbeOutcome, ProbeTarget,
};
pub use steam::{STEAMCMD_ENV, resolve_steamcmd, steamcmd_from_env};
pub use task::{Task, TaskStatus};
pub use todds::{
    TODDS_ENV, bundled_todds, resolve_todds, todds_from_env, todds_from_env_or_bundled,
};
pub use token::Token;

/// 默认只绑回环；非回环需要显式配置（H11）。
pub const LOOPBACK: Ipv4Addr = Ipv4Addr::LOCALHOST;

/// 组装路由：`/api/health` 免鉴权，其余端点都过 token 中间件。
pub fn router(state: AppState) -> Router {
    // 迁移态只开放健康、SSE 进度、迁移与初始化端点（ADR 0014 P1）；
    // 其余受保护端点在迁移完成前返回 409 conflict。
    let ready_only = Router::new()
        .route("/api/bootstrap", get(api::bootstrap))
        .route(
            "/api/settings",
            get(api::get_settings).patch(api::patch_settings),
        )
        .route(
            "/api/settings/availability",
            get(settings_availability::get),
        )
        .route(
            "/api/settings/availability/check",
            post(settings_availability::check),
        )
        .route(
            "/api/instance",
            get(api::get_instance).patch(api::patch_instance),
        )
        .route(
            "/api/instance/autodetect",
            post(api::autodetect_instance_paths),
        )
        .route(
            "/api/instances",
            get(api::list_instances).post(instance_lifecycle::create_instance),
        )
        .route("/api/instances/switch", post(api::switch_instance))
        .route(
            "/api/instances/restore",
            post(instance_lifecycle::restore_instance),
        )
        .route(
            "/api/instances/{name}/backup",
            post(instance_lifecycle::backup_instance),
        )
        .route(
            "/api/instances/{name}",
            delete(instance_lifecycle::delete_instance),
        )
        .route("/api/mods", get(api::list_mods))
        .route("/api/mods/diagnostics", get(mod_diagnostics::get))
        .route("/api/mods/relations", get(mod_relations::get))
        .route(
            "/api/groups",
            get(mods_groups::list_groups).post(mods_groups::create_group),
        )
        .route(
            "/api/groups/order",
            axum::routing::put(mods_groups::reorder_groups),
        )
        .route(
            "/api/groups/{id}",
            patch(mods_groups::update_group).delete(mods_groups::delete_group),
        )
        .route("/api/mods/group", post(mods_groups::set_mod_group))
        .route(
            "/api/mod-links",
            get(mods_groups::list_mod_links).post(mods_groups::link_mods),
        )
        .route("/api/mod-links/unlink", post(mods_groups::unlink_mods))
        .route("/api/tags", get(mods_groups::list_tags))
        .route("/api/tags/rename", post(mods_groups::rename_tag))
        .route("/api/tags/delete", post(mods_groups::delete_tag))
        .route(
            "/api/mods/dividers",
            get(mods_dividers::get).put(mods_dividers::put),
        )
        .route("/api/mods/active", post(api::set_active_mods))
        .route("/api/mods/config-backups", get(api::list_config_backups))
        .route("/api/mods/config-backup-diff", get(api::config_backup_diff))
        .route("/api/mods/config-restore", post(api::restore_config_backup))
        .route("/api/mods/delete", post(mods_delete::delete_mods))
        .route("/api/mods/install-zip", post(mods_zip::install_from_url))
        .route(
            "/api/mods/install-zip/upload",
            post(mods_zip::install_from_upload),
        )
        .route("/api/mods/import", post(mods_io::import_mods))
        .route("/api/mods/import/upload", post(mods_io::import_mods_upload))
        .route("/api/mods/export", get(mods_io::export_mods))
        .route("/api/saves", get(saves::list_saves))
        .route("/api/saves/detail", get(saves::save_detail))
        .route("/api/launch", post(launch::start))
        .route("/api/mods/{path_hash}", get(api::get_mod))
        .route("/api/mods/{path_hash}/aux", patch(api::patch_mod_aux))
        .route("/api/dbs", get(api::list_dbs))
        .route("/api/dbs/update", post(api::update_db))
        .route("/api/dbs/build", post(api::build_db))
        .route("/api/dbs/compare", post(api::compare_db))
        .route("/api/dbs/merge", post(api::merge_db))
        .route("/api/dbs/{key}/verify", get(api::verify_db))
        .route(
            "/api/rules/{source}",
            get(api::get_rules).put(api::put_rules),
        )
        .route("/api/logs/player", get(api::player_log))
        .route("/api/logs/crash-report", get(api::crash_report))
        .route("/api/logs/acf", get(log_tools::acf_log))
        .route("/api/search/files", post(log_tools::search_files))
        .route("/api/files/open", post(log_tools::open_file))
        .route("/api/troubleshoot/audit", get(troubleshoot::audit))
        .route("/api/troubleshoot/apply", post(troubleshoot::apply))
        .route("/api/rentry/import", post(rentry::import))
        .route("/api/rentry/upload", post(rentry::upload))
        .route("/api/bisect", get(bisect::get))
        .route("/api/bisect/start", post(bisect::start))
        .route("/api/bisect/answer", post(bisect::answer))
        .route("/api/bisect/cancel", post(bisect::cancel))
        .route("/api/load-history", get(load_history::list))
        .route("/api/load-history/sync", post(load_history::sync))
        .route("/api/steam/status", get(steam::status))
        .route(
            "/api/steam/apikey/import-legacy",
            post(steam::import_legacy_steam_key),
        )
        .route("/api/steam/ensure", post(steam::ensure))
        .route("/api/steam/download", post(steam::download))
        .route("/api/steam/depotcache/clear", post(steam::clear_depotcache))
        .route("/api/steam/acf/import", post(steam::import_acf))
        .route("/api/steam/subscribe", post(steam::subscribe))
        .route("/api/steam/unsubscribe", post(steam::unsubscribe))
        .route("/api/steam/resubscribe", post(steam::resubscribe))
        .route(
            "/api/steam/workshop/check-updates",
            post(steam::check_workshop_updates),
        )
        .route("/api/steam/workshop/updates", get(steam::workshop_updates))
        .route(
            "/api/steam/collections/import",
            post(steam::import_collection),
        )
        .route("/api/steamcmd/install", post(steamcmd::install))
        .route("/api/tools/status", get(tools::status))
        .route("/api/github/status", get(github::status))
        .route("/api/github/update/check", post(github::check_update))
        .route("/api/github/update/download", post(app_update::download))
        .route("/api/github/mods", get(github_mods::list))
        .route("/api/github/mods/check", post(github_mods::check))
        .route("/api/github/mods/install", post(github_mods::install))
        .route("/api/github/mods/{id}", patch(github_mods::patch))
        .route("/api/github/mods/{id}/switch", post(github_mods::switch))
        .route(
            "/api/github/mods/{id}/convert-to-git",
            post(github_mods::convert_to_git),
        )
        .route(
            "/api/github/pull-request",
            post(github::create_pull_request),
        )
        .route("/api/git/install", post(git::install))
        .route("/api/git/check", post(git::check))
        .route("/api/git/update", post(git::update))
        .route("/api/todds/status", get(todds::status))
        .route("/api/todds/run", post(todds::run))
        .route("/api/todds/open-folder", post(todds_install::open_folder))
        .route("/api/todds/install", post(todds_install::install))
        .route("/api/todds/update/check", post(todds_install::check_update))
        .route("/api/textures/convert", post(textures::convert))
        .route("/api/textures/estimate", get(textures::estimate))
        .route("/api/textures/manifests", get(textures::list_manifests))
        .route(
            "/api/textures/manifests/{id}",
            get(textures::manifest_detail),
        )
        .route("/api/textures/rollback", post(textures::rollback))
        .route("/api/sort", post(api::start_sort))
        .route("/api/sort/apply", post(api::apply_sort))
        .route("/api/check", get(api::check_mods))
        .route("/api/check/fix-plan", post(api::check_fix_plan))
        .route("/api/tasks", get(api::list_tasks))
        .route("/api/tasks/{id}/cancel", post(api::cancel_task))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_ready));

    let data_routes = Router::new()
        .route("/api/settings/health", get(api::settings_health))
        .route("/api/events", get(api::events))
        .route("/api/data/migrate", post(data::migrate))
        .route("/api/data/initialize", post(data::initialize));

    let protected = Router::new()
        .merge(ready_only)
        .merge(data_routes)
        // 规则库整份写回可能上 MB；默认 2 MB 的 body 限制会 413。
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_token));

    Router::new()
        .route("/api/health", get(api::health))
        .merge(protected)
        .fallback(static_files::serve)
        .with_state(state)
        // CORS 必须是最外层：预检（OPTIONS）不带 token，先于 `require_token` 处理。
        .layer(middleware::from_fn(cors::apply))
}

async fn require_ready(
    state: axum::extract::State<AppState>,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let health = state.settings_health();
    if health.migration_required {
        return Err(
            ApiError::conflict("数据目录迁移尚未完成，请先完成迁移或选择全新开始").with_details(
                serde_json::json!({
                    "migration_required": true,
                    "pending_legacy": health.pending_legacy,
                }),
            ),
        );
    }
    Ok(next.run(request).await)
}

async fn require_token(
    state: axum::extract::State<AppState>,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let provided = request
        .headers()
        .get(token::HEADER)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();

    if !state.token().matches(provided) {
        return Err(ApiError::unauthorized());
    }
    Ok(next.run(request).await)
}

/// 绑定回环端口；`port = 0` 时由系统分配。
pub async fn bind_local(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind(SocketAddr::from((LOOPBACK, port))).await
}

/// 一直在前台服务，直到进程结束。
pub async fn serve(listener: TcpListener, state: AppState) -> std::io::Result<()> {
    axum::serve(listener, router(state)).await
}

/// 带优雅关闭的服务循环（桌面壳关闭窗口 / CLI 收到 Ctrl-C 时用）。
pub async fn serve_with_shutdown<F>(
    listener: TcpListener,
    state: AppState,
    shutdown: F,
) -> std::io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    let shutdown_state = state.clone();
    let graceful = async move {
        shutdown.await;
        // 先让 SSE 等长连接收尾：只发 axum 的关闭信号会被无限流一直拖住。
        shutdown_state.signal_shutdown();
    };
    axum::serve(listener, router(state))
        .with_graceful_shutdown(graceful)
        .await
}
