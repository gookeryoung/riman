//! Steam Workshop 建库编排：WebAPI 发现与取详情 → core 建库 → 可选 Steamworks DLC 依赖。
//!
//! 网络在 `rimsort-integrations`、数据变换在 `rimsort-core::db::builder`（H5）；
//! 这里只负责把两端接起来，并把进度回调转给 CLI / 任务系统。
//! 不落盘：调用方拿到 [`SteamBuildReport::db`] 后自选覆盖（`save_steam_db`）或合并（`update_steam_db`）。

use std::collections::BTreeSet;
use std::fmt;

use rimsort_core::db::{
    SteamDb, WorkshopDetail, apply_workshop_details, merge_app_dependencies,
    pfids_needing_dlc_deps, skeleton_steam_db,
};
use rimsort_integrations::steam::ApiKey;
use rimsort_integrations::steam::client::{SteamClient, SteamClientConfig};
use rimsort_integrations::steam::webapi::{
    DEFAULT_BASE_URL, PublishedFileDetails, SteamWebApi, WebApiConfig,
};
use rimsort_integrations::{CancelToken, Error};

/// 建库进度（0–100 与给 CLI / 任务消息用的一句话）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildProgress {
    pub percent: u8,
    pub message: String,
}

impl BuildProgress {
    fn new(percent: u8, message: impl Into<String>) -> Self {
        Self {
            percent,
            message: message.into(),
        }
    }
}

/// 全量建库参数。`Debug` 对 key 打码（H12）。
#[derive(Clone)]
pub struct SteamBuildConfig {
    /// 32 位 Steam WebAPI key。
    pub api_key: String,
    /// WebAPI 根地址；测试 / 代理时指向本地 stub。
    pub base_url: String,
    /// 只构建发现列表里的前 N 个条目；`None` 表示全部。
    pub limit: Option<usize>,
    /// 写入库的 `version = now + expiry_secs`（与 Python `DynamicQuery.expiry` 同口径）。
    pub expiry_secs: i64,
    /// 是否尝试查 DLC 软依赖；Steamworks 不可用时跳过并记进 warnings。
    pub include_dlc_deps: bool,
}

impl SteamBuildConfig {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            base_url: DEFAULT_BASE_URL.to_string(),
            limit: None,
            expiry_secs: 0,
            include_dlc_deps: false,
        }
    }
}

impl fmt::Debug for SteamBuildConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SteamBuildConfig")
            .field("api_key", &if self.api_key.is_empty() { "" } else { "***" })
            .field("base_url", &self.base_url)
            .field("limit", &self.limit)
            .field("expiry_secs", &self.expiry_secs)
            .field("include_dlc_deps", &self.include_dlc_deps)
            .finish()
    }
}

/// 一次建库的结果与统计。
#[derive(Debug, Clone)]
pub struct SteamBuildReport {
    pub db: SteamDb,
    /// `QueryFiles` 发现（去重后）的条目数。
    pub discovered: usize,
    /// 限额后实际参与构建的条目数。
    pub selected: usize,
    /// 拉到的详情条目数（含第二轮补拉）。
    pub detail_count: usize,
    /// 第一轮缺失子项数。
    pub missing_children: usize,
    /// 可降级问题的说明（例如 Steamworks 不可用）。
    pub warnings: Vec<String>,
}

/// 从 Steam WebAPI 全量构建 Workshop 元数据库（CLI 入口，不需要外部取消句柄）。
pub async fn build_steam_db(
    config: SteamBuildConfig,
    on_progress: impl FnMut(BuildProgress) + Send,
) -> Result<SteamBuildReport, String> {
    build_steam_db_with_cancel(config, CancelToken::new(), on_progress).await
}

/// 同 [`build_steam_db`]，但使用调用方给的取消令牌（server 任务取消 / 关闭时用）。
pub async fn build_steam_db_with_cancel(
    config: SteamBuildConfig,
    cancel: CancelToken,
    mut on_progress: impl FnMut(BuildProgress) + Send,
) -> Result<SteamBuildReport, String> {
    let key = ApiKey::parse(&config.api_key).map_err(|error| error.to_string())?;
    if config.limit == Some(0) {
        return Err("限额必须大于 0".to_string());
    }
    let web_config = WebApiConfig::new(key).with_base_url(config.base_url.clone());
    let api = SteamWebApi::new(web_config, cancel.clone())
        .map_err(|error| format!("初始化 Steam WebAPI 客户端失败：{error}"))?;

    on_progress(BuildProgress::new(2, "查询 Steam Workshop 条目列表"));
    let discovered = api
        .query_all_pfids(|progress| {
            let percent = (4 + progress.page.min(16) as u8).min(20);
            let message = match progress.total {
                Some(total) => format!(
                    "发现条目：第 {} 页，已收集 {}/{}",
                    progress.page, progress.collected, total
                ),
                None => format!(
                    "发现条目：第 {} 页，已收集 {}",
                    progress.page, progress.collected
                ),
            };
            on_progress(BuildProgress::new(percent, message));
        })
        .await
        .map_err(steam_error)?;

    let discovered_count = discovered.len();
    if discovered_count == 0 {
        return Err("未从 Steam Workshop 发现任何条目（QueryFiles 返回为空）".to_string());
    }
    let mut selected = discovered;
    if let Some(limit) = config.limit
        && selected.len() > limit
    {
        selected.truncate(limit);
    }
    let selected_count = selected.len();
    on_progress(BuildProgress::new(
        24,
        format!("发现 {discovered_count} 个条目，开始拉取 {selected_count} 个条目的详情"),
    ));

    let version = crate::task::now_secs() as i64 + config.expiry_secs;
    let mut db = skeleton_steam_db(&selected, version);

    let details = api
        .get_details_with_progress(&selected, |progress| {
            let percent = 25 + (progress.done as u32 * 45 / progress.total.max(1) as u32) as u8;
            on_progress(BuildProgress::new(
                percent.min(70),
                format!("拉取详情 {}/{}", progress.done, progress.total),
            ));
        })
        .await
        .map_err(steam_error)?;
    let workshop_details: Vec<WorkshopDetail> = details.iter().map(workshop_detail).collect();
    let mut cached = workshop_details.clone();
    let missing_children = apply_workshop_details(&mut db, &workshop_details);
    let missing_count = missing_children.len();

    let mut warnings: Vec<String> = Vec::new();
    if !missing_children.is_empty() {
        on_progress(BuildProgress::new(
            72,
            format!("补拉 {} 个缺失子项", missing_children.len()),
        ));
        let round = api
            .get_details_with_progress(&missing_children, |progress| {
                let percent = 72 + (progress.done as u32 * 13 / progress.total.max(1) as u32) as u8;
                on_progress(BuildProgress::new(
                    percent.min(85),
                    format!("补拉缺失子项 {}/{}", progress.done, progress.total),
                ));
            })
            .await;
        match round {
            Ok(extra) => {
                let extra_details: Vec<WorkshopDetail> =
                    extra.iter().map(workshop_detail).collect();
                // 先写入补拉到的子项，重放缓存时父条目的依赖才能解析到它们。
                apply_workshop_details(&mut db, &extra_details);
                cached.extend(extra_details);
            }
            Err(Error::Cancelled) => return Err("操作已取消".to_string()),
            Err(error) => {
                // 与 Python 版一致：补拉失败保留已有结果，不丢整次构建。
                warnings.push(format!("补拉缺失子项失败，保留已有结果：{error}"));
                on_progress(BuildProgress::new(85, "补拉缺失子项失败，保留已有结果"));
            }
        }
    }

    // 重放一次缓存详情：消除页顺序造成的 UNKNOWN 依赖，并吸收第二轮子项名称。
    if !cached.is_empty() {
        apply_workshop_details(&mut db, &cached);
    }
    let detail_count = cached
        .iter()
        .map(|detail| detail.published_file_id.as_str())
        .collect::<BTreeSet<_>>()
        .len();

    if config.include_dlc_deps {
        if cancel.is_cancelled() {
            return Err("操作已取消".to_string());
        }
        on_progress(BuildProgress::new(90, "尝试读取 DLC 依赖（Steamworks）"));
        let client = SteamClient::new(
            SteamClientConfig {
                enable_steamworks: true,
                ..SteamClientConfig::default()
            },
            cancel.clone(),
        )
        .map_err(|error| format!("初始化 Steam 客户端失败：{error}"))?;
        if client.capabilities().steamworks {
            let mut all_pfids = selected;
            for child in &missing_children {
                if !all_pfids.contains(child) {
                    all_pfids.push(child.clone());
                }
            }
            let needing = pfids_needing_dlc_deps(&db, &all_pfids);
            if !needing.is_empty() {
                match client.app_dependencies(&needing).await {
                    Ok(deps) => {
                        let count = deps.len();
                        merge_app_dependencies(&mut db, &deps);
                        on_progress(BuildProgress::new(
                            94,
                            format!("已合并 DLC 依赖：{count} 条"),
                        ));
                    }
                    Err(Error::Cancelled) => return Err("操作已取消".to_string()),
                    Err(error) => warnings.push(format!("DLC 依赖查询失败，已跳过：{error}")),
                }
            }
        } else {
            warnings.push(
                "Steamworks 不可用（默认构建未编译该特性或 Steam 未运行），已跳过 DLC 依赖"
                    .to_string(),
            );
            on_progress(BuildProgress::new(94, "Steamworks 不可用，已跳过 DLC 依赖"));
        }
    }

    on_progress(BuildProgress::new(96, "Steam 元数据构建完成"));
    Ok(SteamBuildReport {
        db,
        discovered: discovered_count,
        selected: selected_count,
        detail_count,
        missing_children: missing_count,
        warnings,
    })
}

/// 把 integrations 的详情响应转成 core 的建库输入（server 的公开详情刷新也复用它）。
pub(crate) fn workshop_detail(detail: &PublishedFileDetails) -> WorkshopDetail {
    WorkshopDetail {
        published_file_id: detail.publishedfileid.clone(),
        published: detail.is_published(),
        title: detail.title.clone(),
        tags: detail.tag_names().map(str::to_string).collect(),
        children: detail
            .children
            .iter()
            .map(|child| child.publishedfileid.clone())
            .collect(),
    }
}

fn steam_error(error: Error) -> String {
    match error {
        Error::Cancelled => "操作已取消".to_string(),
        other => format!("Steam 请求失败：{other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_debug_masks_api_key() {
        let mut config = SteamBuildConfig::new("0123456789abcdef0123456789abcdef");
        config.limit = Some(50);
        let debug = format!("{config:?}");
        assert!(!debug.contains("0123456789"), "调试输出不能含 key：{debug}");
        assert!(debug.contains("***"));
    }
}
