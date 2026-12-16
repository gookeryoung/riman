//! 任务模型：写操作返回 `202 + task_id`，进度经 `GET /api/tasks` 与 `/api/events` 回传（S0001 §4）。
//!
//! 任务只在内存里活着：进程退出即消失，不落盘（重启后由 UI 重新触发）。

use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl TaskStatus {
    /// 终态一旦到达就不再被后续更新覆盖（取消后迟到的成功结果会被丢掉）。
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Task {
    pub id: String,
    /// 任务类型，如 `sort`（前端按 kind 决定文案）。
    pub kind: String,
    pub status: TaskStatus,
    /// 0–100；无法估计时为 `null`。
    pub progress: Option<u8>,
    pub message: String,
    /// 结构化结果（如排序警告）；无结果时省略，保持旧客户端兼容（ADR 0012 D6）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
    /// unix 秒。
    pub started_at: u64,
    /// unix 秒；未结束时为 `null`。
    pub finished_at: Option<u64>,
}

impl Task {
    pub(crate) fn new(id: String, kind: impl Into<String>) -> Self {
        Self {
            id,
            kind: kind.into(),
            status: TaskStatus::Queued,
            progress: None,
            message: "排队中".to_string(),
            detail: None,
            started_at: now_secs(),
            finished_at: None,
        }
    }
}

/// unix 秒。系统时钟早于 1970 时退化为 0，不让时间戳把任务搞崩。
pub(crate) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
