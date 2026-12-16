//! `/api/events` 的事件形状（S0001 §4，前端契约见 `apps/desktop/src/lib/types.ts`）。
//!
//! 事件总线是 `broadcast`：没有订阅者时发送失败属正常（UI 还没连上），
//! 订阅落后时只丢事件、不阻塞写路径——任务真值永远以 `GET /api/tasks` 为准。

use serde::Serialize;

use crate::task::Task;

/// 一个 SSE 事件。`type` 字段与前端 `ServerEvent` 的判别式同名（snake_case）。
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerEvent {
    /// 任务新建或状态变化。
    Task { task: Task },
    /// 列表内容变化；`lists` 取值 `active` / `inactive`。
    ModsChanged { lists: Vec<String> },
    /// 元数据库变化（ADR 0004，尚未产生）。
    DbsChanged,
    /// 领域错误（如 `sort_cycle`），与任务失败并行发送，方便 UI 直接弹提示。
    Error { code: &'static str, message: String },
    /// 数据目录迁移进度（ADR 0014）；`phase` 终止值 `done` / `failed`。
    MigrationProgress {
        phase: &'static str,
        copied_bytes: u64,
        total_bytes: u64,
        files_done: u64,
        files_total: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
}

impl ServerEvent {
    /// SSE 的 `event:` 名，与 `type` 保持一致。
    pub fn name(&self) -> &'static str {
        match self {
            Self::Task { .. } => "task",
            Self::ModsChanged { .. } => "mods_changed",
            Self::DbsChanged => "dbs_changed",
            Self::Error { .. } => "error",
            Self::MigrationProgress { .. } => "migration_progress",
        }
    }
}
