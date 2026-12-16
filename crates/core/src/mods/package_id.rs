//! `packageId` 的类型化表示（ADR 0002 D1）。
//!
//! 游戏侧按不区分大小写匹配，展示 / About.xml 与未编辑的 `ModsConfig.xml` 写回保留
//! 作者原文：所以同时存规范化的 `key`（比较、去重、查表）与 `raw`（展示、未编辑写回）。
//! `ModsConfig.xml` 改写启用列表时写回用 `key`（全小写），与游戏保存格式一致。
//! 任何直接比较两个 `PackageId` 原文的写法都是缺陷（ADR 0002 I2）。

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// packageId 缺失时的哨兵值，与 Python 版 `DEFAULT_MISSING_PACKAGEID` 一致。
pub const MISSING_PACKAGE_ID: &str = "missing.packageid";

/// 相等 / 哈希 / 排序**只看 `key`**，不看 `raw`：同一 packageId 的两种大小写必须
/// 视为同一个模组（ADR 0002 I2），否则去重与查表会按作者写法分叉。
#[derive(Debug, Clone)]
pub struct PackageId {
    raw: String,
    key: String,
}

impl PartialEq for PackageId {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for PackageId {}

impl std::hash::Hash for PackageId {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.key.hash(state);
    }
}

impl PartialOrd for PackageId {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PackageId {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key.cmp(&other.key)
    }
}

impl PackageId {
    pub fn new(raw: impl AsRef<str>) -> Self {
        let raw = raw.as_ref().trim().to_string();
        let key = raw.to_lowercase();
        Self { raw, key }
    }

    /// 缺失 packageId 时使用；`is_missing()` 为真。
    pub fn missing() -> Self {
        Self::new(MISSING_PACKAGE_ID)
    }

    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// 规范化比较键（全小写）。
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn is_missing(&self) -> bool {
        self.key == MISSING_PACKAGE_ID
    }
}

impl fmt::Display for PackageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

impl From<&str> for PackageId {
    fn from(raw: &str) -> Self {
        Self::new(raw)
    }
}

impl From<String> for PackageId {
    fn from(raw: String) -> Self {
        Self::new(raw)
    }
}

impl Serialize for PackageId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.raw)
    }
}

impl<'de> Deserialize<'de> for PackageId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::new(raw))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_key_but_keeps_raw() {
        let id = PackageId::new("  Ludeon.RimWorld.Core  ");
        assert_eq!(id.as_str(), "Ludeon.RimWorld.Core");
        assert_eq!(id.key(), "ludeon.rimworld.core");
    }

    #[test]
    fn equality_is_case_insensitive() {
        assert_eq!(PackageId::new("A.B"), PackageId::new("a.b"));
        assert_ne!(PackageId::new("a.b"), PackageId::new("a.bc"));
    }

    #[test]
    fn hash_and_order_use_the_normalized_key() {
        use std::collections::HashSet;

        let mut set = HashSet::new();
        set.insert(PackageId::new("A.B"));
        assert!(
            set.contains(&PackageId::new("a.b")),
            "同一 id 的不同大小写必须命中同一个哈希桶"
        );

        let mut ids = [PackageId::new("b.mod"), PackageId::new("A.mod")];
        ids.sort();
        assert_eq!(
            ids.iter().map(PackageId::as_str).collect::<Vec<_>>(),
            vec!["A.mod", "b.mod"],
            "排序只看规范化键，展示仍是原文"
        );
    }

    #[test]
    fn missing_sentinel_is_detected() {
        assert!(PackageId::missing().is_missing());
        assert!(PackageId::new("MISSING.PACKAGEID").is_missing());
        assert!(!PackageId::new("a.b").is_missing());
    }
}
