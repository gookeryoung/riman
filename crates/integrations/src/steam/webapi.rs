//! Steam WebAPI 客户端（ADR 0005 D1 / D2 / D9）。
//!
//! - `IPublishedFileService/QueryFiles`：分页拉全量 pfid；
//! - `IPublishedFileService/GetDetails`：每批 200 个取详情；
//! - `ISteamRemoteStorage/GetCollectionDetails`：展开合集（本模块只取原始响应，
//!   递归展开见 [`super::collection`]）。
//!
//! 端点与参数与 Python 版 `app/utils/steam/webapi/wrapper.py` 对齐；
//! 所有请求都经过 [`HttpClient`] 的令牌桶与退避。

use std::collections::HashMap;
use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use tokio::task::JoinSet;

use super::collection::CollectionDetails;
use super::{ApiKey, RIMWORLD_APP_ID, validate_published_file_id};
use crate::cancel::CancelToken;
use crate::http::{HttpClient, HttpClientConfig};
use crate::{Error, Result};

/// 官方 WebAPI 根地址。
pub const DEFAULT_BASE_URL: &str = "https://api.steampowered.com/";
/// `GetDetails` 每批 pfid 数；Python 注释指出 213 是服务端上限，取 200 留余量。
pub const DETAILS_CHUNK_SIZE: usize = 200;
/// 单次建库的并发请求上限（ADR 0005 D2）。
pub const MAX_CONCURRENCY: usize = 4;
/// 合集详情每批上限，与 Python 版一致。
pub const COLLECTION_CHUNK_SIZE: usize = 5_000;
/// 分页保护：RimWorld 创意工坊远小于此，防止 cursor 异常导致死循环。
const MAX_PAGES: u32 = 10_000;

/// WebAPI 客户端参数。
#[derive(Debug, Clone)]
pub struct WebApiConfig {
    /// 32 位 API key。
    pub api_key: ApiKey,
    /// 根地址；测试时指向本地 wiremock。
    pub base_url: String,
    /// 游戏 AppID，默认 RimWorld。
    pub app_id: u32,
    /// HTTP 客户端参数。
    pub http: HttpClientConfig,
    /// `GetDetails` 每批数量。
    pub chunk_size: usize,
    /// 并发上限，会被收敛到 1..=4。
    pub concurrency: usize,
}

impl WebApiConfig {
    /// 默认指向官方地址与 RimWorld。
    pub fn new(api_key: ApiKey) -> Self {
        Self {
            api_key,
            base_url: DEFAULT_BASE_URL.to_string(),
            app_id: RIMWORLD_APP_ID,
            http: HttpClientConfig::default(),
            chunk_size: DETAILS_CHUNK_SIZE,
            concurrency: MAX_CONCURRENCY,
        }
    }

    /// 换根地址（测试 / 代理）。
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    /// 换 HTTP 参数（测试里缩短超时与退避）。
    pub fn with_http(mut self, http: HttpClientConfig) -> Self {
        self.http = http;
        self
    }
}

/// 分页进度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueryProgress {
    /// 已拉取的页号（从 1 起）。
    pub page: u32,
    /// 服务端声明的总数；未知时为 `None`。
    pub total: Option<u64>,
    /// 已收集（去重后）的 pfid 数。
    pub collected: usize,
}

/// 详情批次进度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetailsProgress {
    /// 已处理的 pfid 数。
    pub done: usize,
    /// 总数。
    pub total: usize,
}

/// Workshop 条目的原始详情。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishedFileDetails {
    /// Workshop id。
    pub publishedfileid: String,
    /// 1 = 正常；其余表示下架 / 私密 / 删除。
    #[serde(default)]
    pub result: u32,
    /// Steam 上的标题。
    #[serde(default)]
    pub title: String,
    /// 标签。
    #[serde(default)]
    pub tags: Vec<SteamTag>,
    /// 合集的子项（普通模组为空）。
    #[serde(default)]
    pub children: Vec<SteamChild>,
    /// 创建时间（Unix 秒）。公开端点会把它序列化成字符串，两种都收；缺失为 `0`。
    #[serde(default, deserialize_with = "de_u64_or_string")]
    pub time_created: u64,
    /// 上次更新时间（Unix 秒）。公开端点会把它序列化成字符串，两种都收。
    #[serde(default, deserialize_with = "de_u64_or_string")]
    pub time_updated: u64,
    /// 文件大小（字节）。同上，公开端点用字符串。
    #[serde(default, deserialize_with = "de_u64_or_string")]
    pub file_size: u64,
    /// 作者 SteamID。
    #[serde(default)]
    pub creator: String,
    /// Workshop 预览图地址；公开详情端点会返回，缺失时为空串。
    #[serde(default)]
    pub preview_url: String,
}

impl PublishedFileDetails {
    /// 条目是否仍公开可访问。
    pub fn is_published(&self) -> bool {
        self.result == 1
    }

    /// 标签名，保持服务端顺序。
    pub fn tag_names(&self) -> impl Iterator<Item = &str> {
        self.tags.iter().map(|tag| tag.tag.as_str())
    }
}

/// 公开端点把数字写成字符串；两种形态都收到 `u64`。
fn de_u64_or_string<'de, D>(deserializer: D) -> std::result::Result<u64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum NumberOrText {
        Number(u64),
        Text(String),
    }

    match NumberOrText::deserialize(deserializer)? {
        NumberOrText::Number(value) => Ok(value),
        NumberOrText::Text(text) => text.parse().map_err(serde::de::Error::custom),
    }
}

/// Steam 标签。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SteamTag {
    /// 标签名。
    #[serde(default)]
    pub tag: String,
}

/// 合集 / 详情响应里的子项。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SteamChild {
    /// 子项 pfid。
    pub publishedfileid: String,
    /// 合集内排序。
    #[serde(default)]
    pub sortorder: u32,
    /// 0 = 普通条目，2 = 合集。
    #[serde(default)]
    pub filetype: u32,
}

/// 分页响应。
#[derive(Debug, Clone, Deserialize)]
pub struct QueryFilesPage {
    /// 服务端总数。
    #[serde(default)]
    pub total: u64,
    /// 下一页游标；空表示结束。
    #[serde(default)]
    pub next_cursor: Option<String>,
    /// 本页条目。
    #[serde(default)]
    pub publishedfiledetails: Vec<QueryFileItem>,
}

/// 分页里的单个条目（只请求了 id）。
#[derive(Debug, Clone, Deserialize)]
pub struct QueryFileItem {
    /// Workshop id。
    pub publishedfileid: String,
}

#[derive(Debug, Deserialize)]
struct Envelope<T> {
    response: T,
}

#[derive(Debug, Deserialize)]
struct DetailsResponse {
    #[serde(default)]
    publishedfiledetails: Vec<PublishedFileDetails>,
}

#[derive(Debug, Deserialize)]
struct CollectionsResponse {
    #[serde(default)]
    collectiondetails: Vec<CollectionDetails>,
}

/// Steam WebAPI 客户端；克隆后共享同一个连接池与令牌桶。
#[derive(Debug, Clone)]
pub struct SteamWebApi {
    http: HttpClient,
    base_url: String,
    key: ApiKey,
    app_id: u32,
    chunk_size: usize,
    concurrency: usize,
}

impl SteamWebApi {
    /// 建客户端。
    pub fn new(config: WebApiConfig, cancel: CancelToken) -> Result<Self> {
        let secret = config.api_key.as_str().to_string();
        let http = HttpClient::new(config.http, cancel, Some(secret))?;
        Ok(Self {
            http,
            base_url: config.base_url.trim_end_matches('/').to_string(),
            key: config.api_key,
            app_id: config.app_id,
            chunk_size: config.chunk_size.max(1),
            concurrency: config.concurrency.clamp(1, MAX_CONCURRENCY),
        })
    }

    /// 当前 token 是否已取消。
    pub fn is_cancelled(&self) -> bool {
        self.http.cancel_token().is_cancelled()
    }

    /// 拉一页 pfid。
    pub async fn query_files_page(&self, cursor: &str, page: u32) -> Result<QueryFilesPage> {
        let app_id = self.app_id.to_string();
        let mut params: Vec<(String, String)> = vec![
            ("key".into(), self.key.as_str().to_string()),
            ("format".into(), "json".into()),
            ("query_type".into(), "1".into()),
            ("page".into(), page.to_string()),
            ("numperpage".into(), "50000".into()),
            ("creator_appid".into(), app_id.clone()),
            ("appid".into(), app_id),
            ("filetype".into(), "0".into()),
            ("ids_only".into(), "1".into()),
            ("return_children".into(), "1".into()),
            ("search_text".into(), String::new()),
        ];
        if !cursor.is_empty() {
            params.push(("cursor".into(), cursor.to_string()));
        }

        let envelope: Envelope<QueryFilesPage> = self
            .http
            .get_json(&self.url("IPublishedFileService/QueryFiles/v1/"), &params)
            .await?;
        Ok(envelope.response)
    }

    /// 按 cursor 拉完整库的 pfid，保持服务端顺序并去重。
    pub async fn query_all_pfids<F>(&self, mut progress: F) -> Result<Vec<String>>
    where
        F: FnMut(QueryProgress),
    {
        let mut cursor = "*".to_string();
        let mut page = 1u32;
        let mut seen = HashSet::new();
        let mut collected = Vec::new();

        loop {
            if page > MAX_PAGES {
                return Err(Error::Unavailable("分页次数超过上限，疑似 cursor 异常"));
            }
            // Python 版每次都传 `page=1`，翻页完全交给 cursor；这里保持一致。
            let response = self.query_files_page(&cursor, 1).await?;
            for item in &response.publishedfiledetails {
                if seen.insert(item.publishedfileid.clone()) {
                    collected.push(item.publishedfileid.clone());
                }
            }
            progress(QueryProgress {
                page,
                total: (response.total > 0).then_some(response.total),
                collected: collected.len(),
            });

            let next = response.next_cursor.unwrap_or_default();
            if next.is_empty() || response.publishedfiledetails.is_empty() {
                break;
            }
            cursor = next;
            page += 1;
        }

        Ok(collected)
    }

    /// 批量取详情；输出按输入顺序排列，便于 golden / 缓存比对。
    pub async fn get_details(&self, pfids: &[String]) -> Result<Vec<PublishedFileDetails>> {
        self.get_details_with_progress(pfids, |_| {}).await
    }

    /// 批量取详情，并回报处理进度。
    pub async fn get_details_with_progress<F>(
        &self,
        pfids: &[String],
        mut progress: F,
    ) -> Result<Vec<PublishedFileDetails>>
    where
        F: FnMut(DetailsProgress),
    {
        for pfid in pfids {
            validate_published_file_id(pfid)?;
        }
        if pfids.is_empty() {
            return Ok(Vec::new());
        }

        let total = pfids.len();
        let chunks: Vec<Vec<String>> = pfids
            .chunks(self.chunk_size)
            .map(<[String]>::to_vec)
            .collect();

        let mut collected: HashMap<String, PublishedFileDetails> = HashMap::new();
        let mut done = 0usize;
        let mut next_chunk = 0usize;
        let mut inflight = 0usize;
        let mut set: JoinSet<Result<(usize, Vec<PublishedFileDetails>)>> = JoinSet::new();

        while next_chunk < chunks.len() || !set.is_empty() {
            while inflight < self.concurrency && next_chunk < chunks.len() {
                let chunk = chunks[next_chunk].clone();
                let api = self.clone();
                set.spawn(async move {
                    let processed = chunk.len();
                    let details = api.get_details_chunk(&chunk).await?;
                    Ok((processed, details))
                });
                next_chunk += 1;
                inflight += 1;
            }

            let joined = tokio::select! {
                () = self.http.cancel_token().cancelled() => {
                    set.abort_all();
                    return Err(Error::Cancelled);
                }
                joined = set.join_next() => joined,
            };
            let Some(joined) = joined else {
                break;
            };
            inflight = inflight.saturating_sub(1);

            match joined {
                Ok(Ok((processed, details))) => {
                    done += processed;
                    for detail in details {
                        collected.insert(detail.publishedfileid.clone(), detail);
                    }
                    progress(DetailsProgress { done, total });
                }
                Ok(Err(error)) => {
                    set.abort_all();
                    return Err(error);
                }
                Err(join_error) => {
                    set.abort_all();
                    if join_error.is_cancelled() {
                        return Err(Error::Cancelled);
                    }
                    return Err(Error::Network {
                        message: format!("元数据请求任务异常结束：{join_error}"),
                    });
                }
            }
        }

        // 按输入顺序输出；服务端多返回的条目按 pfid 排序追加，保证可复现。
        let mut ordered = Vec::with_capacity(collected.len());
        for pfid in pfids {
            if let Some(detail) = collected.remove(pfid) {
                ordered.push(detail);
            }
        }
        let mut extras: Vec<(String, PublishedFileDetails)> = collected.into_iter().collect();
        extras.sort_by(|left, right| left.0.cmp(&right.0));
        ordered.extend(extras.into_iter().map(|(_, detail)| detail));
        Ok(ordered)
    }

    /// 取合集详情（`result != 1` 表示不是合集 / 不可访问）。
    pub async fn get_collection_details(&self, pfids: &[String]) -> Result<Vec<CollectionDetails>> {
        for pfid in pfids {
            validate_published_file_id(pfid)?;
        }
        if pfids.is_empty() {
            return Ok(Vec::new());
        }

        let mut details = Vec::new();
        for chunk in pfids.chunks(COLLECTION_CHUNK_SIZE) {
            let mut form: Vec<(String, String)> = Vec::with_capacity(chunk.len() + 2);
            form.push(("format".into(), "json".into()));
            form.push(("collectioncount".into(), chunk.len().to_string()));
            for (index, pfid) in chunk.iter().enumerate() {
                form.push((format!("publishedfileids[{index}]"), pfid.clone()));
            }
            let envelope: Envelope<CollectionsResponse> = self
                .http
                .post_form_json(
                    &self.url("ISteamRemoteStorage/GetCollectionDetails/v1/"),
                    &form,
                )
                .await?;
            details.extend(envelope.response.collectiondetails);
        }
        Ok(details)
    }

    /// Workshop 页面链接。
    pub fn workshop_url(pfid: &str) -> String {
        format!("https://steamcommunity.com/sharedfiles/filedetails/?id={pfid}")
    }

    async fn get_details_chunk(&self, chunk: &[String]) -> Result<Vec<PublishedFileDetails>> {
        let app_id = self.app_id.to_string();
        let mut params: Vec<(String, String)> = vec![
            ("key".into(), self.key.as_str().to_string()),
            ("format".into(), "json".into()),
            ("includetags".into(), "1".into()),
            ("includeadditionalpreviews".into(), "0".into()),
            ("includechildren".into(), "1".into()),
            ("includekvtags".into(), "1".into()),
            ("includevotes".into(), "0".into()),
            ("short_description".into(), "0".into()),
            ("includeforsaledata".into(), "0".into()),
            ("includemetadata".into(), "1".into()),
            ("return_playtime_stats".into(), "0".into()),
            ("appid".into(), app_id),
            ("strip_description_bbcode".into(), "0".into()),
            ("includereactions".into(), "0".into()),
            ("admin_query".into(), "0".into()),
        ];
        for (index, pfid) in chunk.iter().enumerate() {
            params.push((format!("publishedfileids[{index}]"), pfid.clone()));
        }

        let envelope: Envelope<DetailsResponse> = self
            .http
            .get_json(&self.url("IPublishedFileService/GetDetails/v1/"), &params)
            .await?;
        Ok(envelope.response.publishedfiledetails)
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{}", self.base_url, path.trim_start_matches('/'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workshop_url_matches_python_side() {
        assert_eq!(
            SteamWebApi::workshop_url("123"),
            "https://steamcommunity.com/sharedfiles/filedetails/?id=123"
        );
    }

    #[test]
    fn published_flag_follows_result() {
        let mut detail = PublishedFileDetails {
            publishedfileid: "1".into(),
            result: 1,
            title: String::new(),
            tags: Vec::new(),
            children: Vec::new(),
            time_created: 0,
            time_updated: 0,
            file_size: 0,
            creator: String::new(),
            preview_url: String::new(),
        };
        assert!(detail.is_published());
        detail.result = 9;
        assert!(!detail.is_published());
    }
}
