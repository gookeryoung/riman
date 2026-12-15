//! 排序错误（ADR 0003 D6 / S0003 §6）。

use std::fmt;

use crate::mods::PackageId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SortError {
    /// 存在循环依赖；`cycles` 每条都是首尾相同的闭合路径。
    Cycle { cycles: Vec<Vec<PackageId>> },
}

impl SortError {
    /// 与 server 错误体 / HTTP 422 对应的稳定错误码（S0001 §6）。
    pub fn code(&self) -> &'static str {
        match self {
            Self::Cycle { .. } => "sort_cycle",
        }
    }
}

impl fmt::Display for SortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cycle { cycles } => {
                write!(f, "循环依赖：")?;
                for (index, cycle) in cycles.iter().enumerate() {
                    if index > 0 {
                        write!(f, "；")?;
                    }
                    for (position, package_id) in cycle.iter().enumerate() {
                        if position > 0 {
                            write!(f, " → ")?;
                        }
                        write!(f, "{package_id}")?;
                    }
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for SortError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_lists_cycle_path() {
        let cycle = vec![
            PackageId::new("a"),
            PackageId::new("b"),
            PackageId::new("a"),
        ];
        let error = SortError::Cycle {
            cycles: vec![cycle],
        };
        assert_eq!(error.to_string(), "循环依赖：a → b → a");
        assert_eq!(error.code(), "sort_cycle");
    }
}
