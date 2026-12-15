//! 无需 API key 的公开 Workshop 详情端点。
//!
//! Python 版用 `ISteamRemoteStorage/GetPublishedFileDetails` 刷新**已知** pfid 的
//! `steamName` / `url` / `tags` / 依赖；它不需要 key，也不做全量发现。
//! 全量发现仍然要 `IPublishedFileService/QueryFiles`（见 [`super::webapi`]），
//! 那条路必须配 `steam_apikey`。

use std::collections::HashMap;

use serde::Deserialize;

use super::validate_published_file_id;
use super::webapi::{DEFAULT_BASE_URL, PublishedFileDetails};
use crate::cancel::CancelToken;
use crate::error::Result;
use crate::http::{HttpClient, HttpClientConfig};

/// 公开端点单批上限；Python 版用 5000，这里留一半余量。
pub const PUBLIC_DETAILS_CHUNK_SIZE: usize = 2000;

const ENDPOINT: &str = "ISteamRemoteStorage/GetPublishedFileDetails/v1/";

/// 公开详情客户端：只要 base_url 与 HTTP 参数，没有凭据。
#[derive(Clone)]
pub struct SteamPublicApi {
    base_url: String,
    http: HttpClient,
    chunk_size: usize,
}

impl SteamPublicApi {
    /// 指向官方地址（`https://api.steampowered.com/`）。
    pub fn official(cancel: CancelToken) -> Result<Self> {
        Self::new(DEFAULT_BASE_URL, HttpClientConfig::default(), cancel)
    }

    /// 指定根地址；测试指向本地 wiremock。
    pub fn new(
        base_url: impl Into<String>,
        config: HttpClientConfig,
        cancel: CancelToken,
    ) -> Result<Self> {
        let http = HttpClient::new(config, cancel, None)?;
        Ok(Self {
            base_url: ensure_trailing_slash(base_url.into()),
            http,
            chunk_size: PUBLIC_DETAILS_CHUNK_SIZE,
        })
    }

    /// 换单批数量（测试用）。
    pub fn with_chunk_size(mut self, chunk_size: usize) -> Self {
        self.chunk_size = chunk_size.max(1);
        self
    }

    /// 批量取详情；按输入顺序输出，服务端多返回的条目按 pfid 排序追加。
    pub async fn get_details(&self, pfids: &[String]) -> Result<Vec<PublishedFileDetails>> {
        for pfid in pfids {
            validate_published_file_id(pfid)?;
        }
        if pfids.is_empty() {
            return Ok(Vec::new());
        }

        let mut collected: HashMap<String, PublishedFileDetails> = HashMap::new();
        for chunk in pfids.chunks(self.chunk_size) {
            let mut form = vec![("itemcount".to_string(), chunk.len().to_string())];
            for (index, pfid) in chunk.iter().enumerate() {
                form.push((format!("publishedfileids[{index}]"), pfid.clone()));
            }
            let url = format!("{}{ENDPOINT}", self.base_url);
            let response: DetailsResponse = self.http.post_form_json(&url, &form).await?;
            for detail in response.response.publishedfiledetails {
                collected.insert(detail.publishedfileid.clone(), detail);
            }
        }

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
}

fn ensure_trailing_slash(mut base: String) -> String {
    if !base.ends_with('/') {
        base.push('/');
    }
    base
}

#[derive(Debug, Deserialize)]
struct DetailsResponse {
    response: DetailsBody,
}

#[derive(Debug, Deserialize)]
struct DetailsBody {
    #[serde(default)]
    publishedfiledetails: Vec<PublishedFileDetails>,
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::error::Error;
    use crate::http::limit::RetryPolicy;

    fn api(server: &MockServer) -> SteamPublicApi {
        let config = HttpClientConfig {
            request_timeout: Duration::from_secs(5),
            task_deadline: Duration::from_secs(5),
            retry: RetryPolicy {
                max_attempts: 1,
                base_delay: Duration::from_millis(1),
                max_delay: Duration::from_millis(1),
            },
            ..HttpClientConfig::default()
        };
        SteamPublicApi::new(server.uri(), config, CancelToken::new())
            .expect("建公开详情客户端")
            .with_chunk_size(2)
    }

    #[tokio::test]
    async fn fetches_details_in_chunks_without_key() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/ISteamRemoteStorage/GetPublishedFileDetails/v1/"))
            .and(body_string_contains("itemcount=2"))
            .and(body_string_contains("publishedfileids%5B0%5D=111"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "response": {
                    "resultcount": 2,
                    "publishedfiledetails": [
                        {"publishedfileid": "111", "result": 1, "title": "Alpha", "tags": [{"tag": "1.5"}]},
                        {"publishedfileid": "222", "result": 1, "title": "Beta"}
                    ]
                }
            })))
            .mount(&server)
            .await;

        let details = api(&server)
            .get_details(&["111".into(), "222".into()])
            .await
            .expect("应取到详情");
        assert_eq!(details.len(), 2);
        assert_eq!(details[0].title, "Alpha");
        assert_eq!(details[1].publishedfileid, "222");
    }

    #[tokio::test]
    async fn rejects_non_numeric_pfid_before_request() {
        let server = MockServer::start().await;
        let error = api(&server)
            .get_details(&["../etc".into()])
            .await
            .expect_err("非数字 id 应被拒绝");
        assert!(matches!(error, Error::InvalidPublishedFileId(_)));
    }
}
