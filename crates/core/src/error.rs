//! 领域错误。
//!
//! 用 `thiserror` 定义可分支的类型（ADR 0001 D5）：server 靠变体映射 HTTP 状态与
//! `{code, message, details}`，UI 靠 `code` 决定展示方式（例如循环依赖要画环）。
//! `anyhow` 只在 integrations / cli 的边界使用，不进这一层。

use std::path::PathBuf;

use thiserror::Error;

pub type CoreResult<T> = Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("读写失败 {path}：{source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("XML 解析失败 {path}:{line}：{message}")]
    Xml {
        path: PathBuf,
        line: u64,
        message: String,
    },

    #[error("缺少必填字段 `{field}`：{path}")]
    MissingField { path: PathBuf, field: &'static str },

    #[error("另一个 RimSort 实例正在使用 {path}")]
    InstanceLocked { path: PathBuf },
}

impl CoreError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    pub fn xml(path: impl Into<PathBuf>, line: u64, message: impl Into<String>) -> Self {
        Self::Xml {
            path: path.into(),
            line,
            message: message.into(),
        }
    }

    /// 面向用户的简短分类，与 server 的错误码一一对应（S0001 §6）。
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound => "not_found",
            Self::Io { .. } => "internal",
            Self::Xml { .. } | Self::MissingField { .. } => "parse_error",
            Self::InstanceLocked { .. } => "conflict",
        }
    }

    /// 是否是「文件/目录不存在」。调用方常需要把它与真正的 IO 故障区分开。
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound)
    }
}
