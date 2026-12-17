//! 设置页路径与数据库来源的可用性 / 可访问性快照（ADR 0026）。
//!
//! 状态文件 `<root>/availability.json` 保存最近一次检测结果：只落配置指纹（哈希）、
//! 状态码与原因码，不落绝对路径、URL 或仓库地址（H12 / I1）。读取时指纹与当前配置
//! 不一致的条目由 server 降级为 `unknown`，提醒重新检测。这里只做领域模型与原子读写，
//! 探测与串行化由 server / integrations 负责（H4 / H5）。

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::fs::atomic_write;
use crate::hash::stable_hash;
use crate::instances::Instance;

pub const AVAILABILITY_SCHEMA_VERSION: u32 = 1;

/// 单项状态。`Unknown` 只在响应里出现（未检测或配置已变更），不写入状态文件。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AvailabilityStatus {
    Available,
    Unavailable,
    Disabled,
    Unset,
    Unknown,
}

impl AvailabilityStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Unavailable => "unavailable",
            Self::Disabled => "disabled",
            Self::Unset => "unset",
            Self::Unknown => "unknown",
        }
    }
}

/// 单个路径字段 / 数据库来源的检测记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailabilityRecord {
    /// 配置指纹（`stable_hash`），用于判断记录是否仍对应当前设置。
    pub fingerprint: String,
    pub state: AvailabilityStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default)]
    pub checked_at: u64,
}

/// 状态文件整体结构；键为固定的四个路径字段与五个数据库来源键。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailabilitySnapshot {
    pub schema_version: u32,
    #[serde(default)]
    pub paths: BTreeMap<String, AvailabilityRecord>,
    #[serde(default)]
    pub sources: BTreeMap<String, AvailabilityRecord>,
}

impl Default for AvailabilitySnapshot {
    fn default() -> Self {
        Self {
            schema_version: AVAILABILITY_SCHEMA_VERSION,
            paths: BTreeMap::new(),
            sources: BTreeMap::new(),
        }
    }
}

impl AvailabilitySnapshot {
    pub fn new() -> Self {
        Self::default()
    }
}

/// 当前实例四个路径字段的联合指纹：任一字段变化都会让四条路径记录一起失效。
pub fn instance_paths_fingerprint(instance: &Instance) -> String {
    stable_hash(&format!(
        "game={}\nconfig={}\nlocal={}\nworkshop={}",
        instance.game_folder.trim(),
        instance.config_folder.trim(),
        instance.local_folder.trim(),
        instance.workshop_folder.trim(),
    ))
}

/// 单个数据库来源配置（来源类型、文件、URL、仓库）的联合指纹。
pub fn source_fingerprint(source: &str, file_path: &str, url: &str, repo: &str) -> String {
    stable_hash(&format!(
        "source={}\nfile={}\nurl={}\nrepo={}",
        source.trim(),
        file_path.trim(),
        url.trim(),
        repo.trim(),
    ))
}

/// 读取状态文件：不存在返回 `Ok(None)`；IO / JSON / 版本错误返回 `Err(reason)`，
/// 由调用方降级为空状态并记 warning；坏条目逐条忽略。
pub fn load_availability_file(path: &Path) -> Result<Option<AvailabilitySnapshot>, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读取可用性状态失败：{error}")),
    };
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| "可用性状态文件不是有效 JSON".to_string())?;
    let Some(object) = value.as_object() else {
        return Err("可用性状态文件顶层不是对象".to_string());
    };
    if object
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        != Some(u64::from(AVAILABILITY_SCHEMA_VERSION))
    {
        return Err("不支持的可用性状态文件版本".to_string());
    }
    let mut snapshot = AvailabilitySnapshot::new();
    snapshot.paths = parse_records(object.get("paths"));
    snapshot.sources = parse_records(object.get("sources"));
    Ok(Some(snapshot))
}

fn parse_records(raw: Option<&serde_json::Value>) -> BTreeMap<String, AvailabilityRecord> {
    let mut records = BTreeMap::new();
    let Some(map) = raw.and_then(serde_json::Value::as_object) else {
        return records;
    };
    for (key, raw_record) in map {
        let Ok(record) = serde_json::from_value::<AvailabilityRecord>(raw_record.clone()) else {
            continue;
        };
        if record.fingerprint.is_empty() || record.state == AvailabilityStatus::Unknown {
            continue;
        }
        records.insert(key.clone(), record);
    }
    records
}

/// 原子写出状态文件（H9）。
pub fn save_availability_file(path: &Path, snapshot: &AvailabilitySnapshot) -> CoreResult<()> {
    let bytes = serde_json::to_vec_pretty(snapshot).map_err(|error| {
        CoreError::io(
            path,
            std::io::Error::new(std::io::ErrorKind::InvalidData, error),
        )
    })?;
    atomic_write(path, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-availability-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn sample_record(
        fingerprint: &str,
        state: AvailabilityStatus,
        reason: Option<&str>,
    ) -> AvailabilityRecord {
        AvailabilityRecord {
            fingerprint: fingerprint.to_string(),
            state,
            reason: reason.map(str::to_string),
            checked_at: 1_700_000_000,
        }
    }

    #[test]
    fn snapshot_round_trips_and_omits_config_values() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("availability.json");
        let mut snapshot = AvailabilitySnapshot::new();
        snapshot.paths.insert(
            "game_folder".to_string(),
            sample_record("abc123", AvailabilityStatus::Available, None),
        );
        snapshot.sources.insert(
            "use_this_instead".to_string(),
            sample_record("def456", AvailabilityStatus::Unavailable, Some("not_found")),
        );

        save_availability_file(&path, &snapshot).expect("save snapshot");
        let loaded = load_availability_file(&path)
            .expect("load")
            .expect("some snapshot");
        assert_eq!(loaded, snapshot);

        let raw = fs::read_to_string(&path).expect("read raw");
        assert!(!raw.contains("C:/Game"));
        assert!(!raw.contains("github.com"));
        assert!(!raw.contains("https://"));
        assert!(!raw.contains("reason\" : \"missing"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_is_none_and_bad_files_are_errors() {
        let dir = temp_dir("bad");
        let path = dir.join("availability.json");
        assert!(load_availability_file(&path).expect("missing").is_none());

        fs::write(&path, b"{not json").expect("write bad json");
        assert!(load_availability_file(&path).is_err());

        fs::write(&path, b"[]").expect("write array");
        assert!(load_availability_file(&path).is_err());

        fs::write(&path, br#"{"schema_version":99,"paths":{},"sources":{}}"#)
            .expect("write new schema");
        assert!(load_availability_file(&path).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_entries_are_skipped_individually() {
        let dir = temp_dir("skip");
        let path = dir.join("availability.json");
        fs::write(
            &path,
            br#"{
              "schema_version": 1,
              "paths": {
                "game_folder": {"fingerprint": "fp1", "state": "available", "checked_at": 10},
                "config_folder": {"fingerprint": "", "state": "available", "checked_at": 10},
                "local_folder": {"fingerprint": "fp2", "state": "unknown", "checked_at": 10},
                "workshop_folder": {"fingerprint": "fp3", "state": "bogus", "checked_at": 10}
              },
              "sources": {
                "steam": {"fingerprint": "fp4", "state": "disabled", "checked_at": 20},
                "community_rules": "not-an-object"
              }
            }"#,
        )
        .expect("write snapshot");
        let loaded = load_availability_file(&path)
            .expect("load")
            .expect("some snapshot");
        assert_eq!(loaded.paths.len(), 1);
        assert!(loaded.paths.contains_key("game_folder"));
        assert_eq!(loaded.sources.len(), 1);
        assert_eq!(
            loaded.sources.get("steam").map(|record| record.state),
            Some(AvailabilityStatus::Disabled)
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fingerprints_change_with_any_field() {
        let mut instance = Instance::default();
        instance.game_folder = "C:/RimWorld".to_string();
        instance.config_folder = "C:/RimWorld/Config".to_string();
        instance.local_folder = "C:/RimWorld/Mods".to_string();
        instance.workshop_folder = "C:/Workshop".to_string();
        let base = instance_paths_fingerprint(&instance);
        assert_eq!(base.len(), 16);
        assert_eq!(base, instance_paths_fingerprint(&instance));

        let mut changed = instance.clone();
        changed.workshop_folder = "D:/Workshop".to_string();
        assert_ne!(base, instance_paths_fingerprint(&changed));

        let mut whitespace = instance.clone();
        whitespace.game_folder = " C:/RimWorld ".to_string();
        assert_eq!(base, instance_paths_fingerprint(&whitespace));

        let source_base = source_fingerprint(
            "Configured URL",
            "",
            "https://a/b.zip",
            "https://github.com/a/b",
        );
        assert_eq!(
            source_base,
            source_fingerprint(
                "Configured URL",
                " ",
                "https://a/b.zip",
                "https://github.com/a/b"
            )
        );
        assert_ne!(
            source_base,
            source_fingerprint(
                "Configured URL",
                "",
                "https://a/c.zip",
                "https://github.com/a/b"
            )
        );
    }
}
