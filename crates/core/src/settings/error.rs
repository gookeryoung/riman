//! 设置层错误（ADR 0008 D3 / D5）。
//!
//! 与 [`crate::error::CoreError`] 的分工：`CoreError` 表达「读写失败」，这里补上
//! **失败发生在设置的哪一步**——JSON 解析、schema 版本过高、备份失败。
//! 迁移失败不是错误退出，而是转成只读状态（D5）；只有「连内存里的设置都建不出来」
//! 才返回 `Err`。

use std::path::PathBuf;

use thiserror::Error;

use crate::error::CoreError;

pub type SettingsResult<T> = Result<T, SettingsError>;

#[derive(Debug, Error)]
pub enum SettingsError {
    #[error(transparent)]
    Core(#[from] CoreError),

    #[error("设置文件不是合法 JSON {path}：{message}")]
    Json { path: PathBuf, message: String },

    #[error("设置文件的顶层必须是 JSON 对象 {path}")]
    NotAnObject { path: PathBuf },

    #[error("设置文件的 schema_version 不可用 {path}：{value}")]
    InvalidSchema { path: PathBuf, value: String },

    #[error("设置文件的 schema_version={found} 高于本版支持的 {supported} {path}")]
    UnsupportedSchema {
        path: PathBuf,
        found: u32,
        supported: u32,
    },

    #[error("备份设置失败 {path}：{message}")]
    Backup { path: PathBuf, message: String },

    #[error("序列化设置失败：{message}")]
    Serialize { message: String },
}

impl SettingsError {
    /// 面向用户的分类，与 S0001 §6 的错误码对齐。
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Core(err) => err.kind(),
            Self::Json { .. }
            | Self::NotAnObject { .. }
            | Self::InvalidSchema { .. }
            | Self::UnsupportedSchema { .. } => "parse_error",
            Self::Backup { .. } | Self::Serialize { .. } => "internal",
        }
    }
}
