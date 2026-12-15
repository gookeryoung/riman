//! 存储层错误（ADR 0004 I4）。
//!
//! 与 `CoreError` 的分工：`CoreError` 是领域层对外的统一错误，存储层在它之上补两类
//! 无法用「IO 失败」表达的信息——**解析失败的位置**（行 / 列 / 字节偏移）与
//! **SQLite 的错误码**。解析失败必须能指到文件与位置，否则用户面对一份 50 MB 的库
//! 只能看到「解析失败」四个字，等于没有报错。

use std::path::PathBuf;

use thiserror::Error;

use crate::error::CoreError;

pub type DbResult<T> = Result<T, DbError>;

#[derive(Debug, Error)]
pub enum DbError {
    #[error(transparent)]
    Core(#[from] CoreError),

    #[error("JSON 解析失败 {path}:{line}:{column}：{message}")]
    Json {
        path: PathBuf,
        line: usize,
        column: usize,
        message: String,
    },

    #[error("XML 解析失败 {path}（偏移 {offset}）：{message}")]
    Xml {
        path: PathBuf,
        offset: u64,
        message: String,
    },

    #[error("gzip 解压失败 {path}：{message}")]
    Gzip { path: PathBuf, message: String },

    #[error("SQLite 失败 {path}：{message}")]
    Sqlite { path: PathBuf, message: String },

    #[error("数据格式不符 {path}：{message}")]
    Schema { path: PathBuf, message: String },

    #[error("序列化失败：{message}")]
    Serialize { message: String },
}

impl DbError {
    pub fn json(
        path: impl Into<PathBuf>,
        line: usize,
        column: usize,
        message: impl Into<String>,
    ) -> Self {
        Self::Json {
            path: path.into(),
            line,
            column,
            message: message.into(),
        }
    }

    pub fn xml(path: impl Into<PathBuf>, offset: u64, message: impl Into<String>) -> Self {
        Self::Xml {
            path: path.into(),
            offset,
            message: message.into(),
        }
    }

    pub fn gzip(path: impl Into<PathBuf>, message: impl Into<String>) -> Self {
        Self::Gzip {
            path: path.into(),
            message: message.into(),
        }
    }

    pub fn sqlite(path: impl Into<PathBuf>, source: &rusqlite::Error) -> Self {
        Self::Sqlite {
            path: path.into(),
            message: source.to_string(),
        }
    }

    pub fn schema(path: impl Into<PathBuf>, message: impl Into<String>) -> Self {
        Self::Schema {
            path: path.into(),
            message: message.into(),
        }
    }

    /// 面向用户的分类，与 S0001 §6 的错误码对齐；CLI 用它决定退出码。
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Core(err) => err.kind(),
            Self::Json { .. } | Self::Xml { .. } | Self::Gzip { .. } | Self::Schema { .. } => {
                "parse_error"
            }
            Self::Sqlite { .. } | Self::Serialize { .. } => "internal",
        }
    }

    pub fn is_not_found(&self) -> bool {
        match self {
            Self::Core(err) => err.is_not_found(),
            _ => false,
        }
    }
}
