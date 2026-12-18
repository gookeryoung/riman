//! 纹理转换 / 优化清单与回滚的领域模型（ADR 0041 D4 / D5 / D6）。
//!
//! 清单目录固定为 `<root>/backups/textures/<manifest_id>/manifest.json`，
//! 覆盖旧目标时的备份为同目录 `prior-<index>.bin`。清单与备份只记录模组内
//! 相对路径与 `path_hash`，不落任何真实绝对路径（H12）。

use std::fs::{self, File};
use std::io::{Read as _, Write as _};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{CoreError, CoreResult};
use crate::fs::atomic_write;
use crate::textures::{DdsFormat, TextureBackend};

pub const TEXTURE_MANIFEST_SCHEMA_VERSION: u32 = 1;
pub const TEXTURE_MANIFEST_SOURCE: &str = "texture_convert";

/// 单条写入模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextureManifestMode {
    Created,
    Overwritten,
}

impl TextureManifestMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Overwritten => "overwritten",
        }
    }
}

/// 清单中的单个文件条目（`source_file` / `target_file` 为模组内 `/` 分隔相对路径）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextureManifestEntry {
    pub mod_id: String,
    pub source_file: String,
    pub target_file: String,
    pub sha256: String,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    pub mode: TextureManifestMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_file: Option<String>,
}

/// 一份转换任务的清单（`schema_version = 1`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextureManifest {
    pub schema_version: u32,
    pub id: String,
    pub created_at: i64,
    pub source: String,
    pub backend: TextureBackend,
    pub format: DdsFormat,
    #[serde(default)]
    pub max_edge: Option<u16>,
    #[serde(default)]
    pub rolled_back_at: Option<i64>,
    #[serde(default)]
    pub entries: Vec<TextureManifestEntry>,
}

/// 列表视图的摘要（不含 entries 与路径）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextureManifestSummary {
    pub id: String,
    pub created_at: i64,
    pub source: String,
    pub backend: TextureBackend,
    pub format: DdsFormat,
    #[serde(default)]
    pub max_edge: Option<u16>,
    pub file_count: usize,
    pub total_bytes: u64,
    #[serde(default)]
    pub rolled_back_at: Option<i64>,
}

impl TextureManifest {
    pub fn summary(&self) -> TextureManifestSummary {
        TextureManifestSummary {
            id: self.id.clone(),
            created_at: self.created_at,
            source: self.source.clone(),
            backend: self.backend,
            format: self.format,
            max_edge: self.max_edge,
            file_count: self.entries.len(),
            total_bytes: self.entries.iter().map(|entry| entry.size).sum(),
            rolled_back_at: self.rolled_back_at,
        }
    }
}

/// 清单 id：非空、不超过 128 字节、只允许 ASCII 小写字母 / 数字 / `-`。
pub fn is_valid_manifest_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// 生成清单 id：`m-<unix_secs>-<task_id>`；结果一定通过 [`is_valid_manifest_id`]。
pub fn make_manifest_id(created_at: i64, task_id: &str) -> String {
    let sanitized: String = task_id
        .chars()
        .filter(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || *ch == '-')
        .collect();
    let fallback = if sanitized.is_empty() {
        "task"
    } else {
        sanitized.as_str()
    };
    let id = format!("m-{created_at}-{fallback}");
    if id.len() <= 128 {
        id
    } else {
        id[..128].to_string()
    }
}

/// 模组内纹理相对路径安全检查：必须是 `Textures/` 下的安全相对路径。
///
/// 拒绝绝对路径、盘符、反斜杠、`.` / `..` 段、空段、控制字符与前后空白；
/// `require_dds = true` 时还要求最后一段扩展名为 `.dds`（大小写不敏感），
/// `require_dds = false` 时要求 `.png`。
pub fn is_safe_texture_relative_path(relative: &str, require_dds: bool) -> bool {
    if relative.is_empty()
        || relative.len() > 4096
        || relative.starts_with('/')
        || relative.ends_with('/')
        || relative.contains('\\')
        || relative.contains(':')
        || relative.chars().any(|ch| ch.is_control())
        || relative.trim() != relative
    {
        return false;
    }
    let mut parts = relative.split('/');
    let Some(first) = parts.next() else {
        return false;
    };
    if !first.eq_ignore_ascii_case("textures") {
        return false;
    }
    let rest: Vec<&str> = parts.collect();
    if rest.is_empty() {
        return false;
    }
    for part in &rest {
        if part.is_empty() || *part == "." || *part == ".." || part.len() > 255 {
            return false;
        }
    }
    let Some(last) = rest.last() else {
        return false;
    };
    let lower = last.to_ascii_lowercase();
    if require_dds {
        lower.ends_with(".dds") && lower.len() > 4
    } else {
        lower.ends_with(".png") && lower.len() > 4
    }
}

/// 备份文件名只允许 `prior-<数字>.bin`；用于防止清单字段被伪造后拼出路径。
pub fn is_safe_backup_file(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("prior-") else {
        return false;
    };
    let Some(digits) = rest.strip_suffix(".bin") else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

/// 读取文件流计算 SHA-256（64 位小写十六进制），不把整文件读进内存。
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex_digest(hasher.finalize()))
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_digest(hasher.finalize())
}

fn hex_digest(digest: impl AsRef<[u8]>) -> String {
    let mut out = String::with_capacity(64);
    for byte in digest.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// 把字节流拷贝到同目录临时文件，再 rename 到目标；用于回滚恢复备份。
///
/// 目标已存在时会先移除再 rename（与 `publish_dds` 相同的替换策略）；
/// 临时文件名不含清单以外的信息，失败时清理临时文件。
pub fn restore_file_atomic(backup: &Path, target: &Path, tag: &str) -> std::io::Result<()> {
    let Some(parent) = target.parent() else {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    };
    let Some(name) = target
        .file_name()
        .map(|value| value.to_string_lossy().into_owned())
    else {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    };
    fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".{name}.riman-tmp-{tag}"));
    let copy_result = (|| -> std::io::Result<()> {
        let mut source = File::open(backup)?;
        let mut destination = File::create(&temp)?;
        std::io::copy(&mut source, &mut destination)?;
        destination.sync_all()
    })();
    if let Err(error) = copy_result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    if target.exists() && fs::remove_file(target).is_err() {
        let _ = fs::remove_file(&temp);
        return Err(std::io::Error::other("remove target failed"));
    }
    if fs::rename(&temp, target).is_err() {
        let _ = fs::remove_file(&temp);
        return Err(std::io::Error::other("rename failed"));
    }
    Ok(())
}

/// 加载清单文件：不存在返回 `Ok(None)`；JSON / 版本 / 路径错误返回固定文案 `Err`。
///
/// 反序列化失败的坏 entry 逐条忽略；保留可反序列化但路径不安全的 entry，
/// 让回滚阶段按 `not_allowed` 明确跳过并展示证据。未知顶层字段忽略。
pub fn load_manifest_file(path: &Path) -> Result<Option<TextureManifest>, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("读取纹理清单失败".to_string()),
    };
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| "纹理清单不是有效 JSON".to_string())?;
    let Some(object) = value.as_object() else {
        return Err("纹理清单顶层不是对象".to_string());
    };
    if object
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        != Some(u64::from(TEXTURE_MANIFEST_SCHEMA_VERSION))
    {
        return Err("不支持的纹理清单版本".to_string());
    }
    let mut base = object.clone();
    let raw_entries = base
        .remove("entries")
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let mut manifest: TextureManifest = serde_json::from_value(serde_json::Value::Object(base))
        .map_err(|_| "纹理清单字段无效".to_string())?;
    manifest.schema_version = TEXTURE_MANIFEST_SCHEMA_VERSION;
    if !is_valid_manifest_id(&manifest.id) {
        return Err("纹理清单 id 无效".to_string());
    }
    let mut entries = Vec::with_capacity(raw_entries.len());
    for raw in raw_entries {
        if let Ok(entry) = serde_json::from_value::<TextureManifestEntry>(raw) {
            entries.push(entry);
        }
    }
    manifest.entries = entries;
    Ok(Some(manifest))
}

/// 原子写出清单（H9）。
pub fn save_manifest_file(path: &Path, manifest: &TextureManifest) -> CoreResult<()> {
    let bytes = serde_json::to_vec_pretty(manifest).map_err(|error| {
        CoreError::io(
            path,
            std::io::Error::new(std::io::ErrorKind::InvalidData, error),
        )
    })?;
    atomic_write(path, &bytes)
}

/// 把备份字节写入清单目录（先写同目录临时文件再 rename）。
pub fn write_backup_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("bin.tmp");
    {
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
        return Err(std::io::Error::other("rename backup failed"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "riman-texture-manifest-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn sample_manifest() -> TextureManifest {
        TextureManifest {
            schema_version: TEXTURE_MANIFEST_SCHEMA_VERSION,
            id: "m-1700000000-task-000001".to_string(),
            created_at: 1_700_000_000,
            source: TEXTURE_MANIFEST_SOURCE.to_string(),
            backend: TextureBackend::Rust,
            format: DdsFormat::Auto,
            max_edge: Some(1024),
            rolled_back_at: None,
            entries: vec![TextureManifestEntry {
                mod_id: "abc123".to_string(),
                source_file: "Textures/Things/Wall.png".to_string(),
                target_file: "Textures/Things/Wall.dds".to_string(),
                sha256: sha256_bytes(b"dds"),
                size: 3,
                width: 1024,
                height: 512,
                mode: TextureManifestMode::Created,
                previous_sha256: None,
                backup_file: None,
            }],
        }
    }

    #[test]
    fn manifest_round_trips_through_file_without_absolute_paths() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("manifest.json");
        let manifest = sample_manifest();
        save_manifest_file(&path, &manifest).expect("save");
        let loaded = load_manifest_file(&path).expect("load").expect("some");
        assert_eq!(loaded, manifest);
        let raw = fs::read_to_string(&path).expect("raw");
        assert!(!raw.contains(&dir.to_string_lossy().to_string()));
        assert!(raw.contains("\"source\": \"texture_convert\""));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_manifest_version_and_bad_entries_are_handled() {
        let dir = temp_dir("bad");
        let path = dir.join("manifest.json");
        assert!(load_manifest_file(&path).expect("missing").is_none());

        fs::write(&path, b"{not json").expect("write");
        assert!(load_manifest_file(&path).is_err());

        fs::write(&path, br#"{"schema_version":99,"entries":[]}"#).expect("write");
        assert!(load_manifest_file(&path).is_err());

        let raw = serde_json::json!({
            "schema_version": 1,
            "id": "m-1-task-000001",
            "created_at": 1,
            "source": "texture_convert",
            "backend": "rust",
            "format": "auto",
            "max_edge": null,
            "entries": [
                {
                    "mod_id": "good",
                    "source_file": "Textures/a.png",
                    "target_file": "Textures/a.dds",
                    "sha256": "aa",
                    "size": 1,
                    "width": 1,
                    "height": 1,
                    "mode": "created"
                },
                { "mod_id": "missing-fields" },
                "oops"
            ]
        });
        fs::write(&path, serde_json::to_vec(&raw).expect("json")).expect("write");
        let loaded = load_manifest_file(&path).expect("load").expect("some");
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].mod_id, "good");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_ids_paths_and_backup_names() {
        assert!(is_valid_manifest_id("m-1700000000-task-000001"));
        assert!(!is_valid_manifest_id(""));
        assert!(!is_valid_manifest_id("../x"));
        assert!(!is_valid_manifest_id("M-1"));
        assert!(!is_valid_manifest_id("a/b"));
        assert!(!is_valid_manifest_id(&"a".repeat(129)));
        assert!(is_valid_manifest_id(&make_manifest_id(1, "task-000001")));
        assert!(is_valid_manifest_id(&make_manifest_id(1, "")));

        assert!(is_safe_texture_relative_path(
            "Textures/Things/Wall.dds",
            true
        ));
        assert!(is_safe_texture_relative_path("textures/Wall.DDS", true));
        assert!(!is_safe_texture_relative_path("About/Wall.dds", true));
        assert!(!is_safe_texture_relative_path(
            "Textures/../About/a.dds",
            true
        ));
        assert!(!is_safe_texture_relative_path("Textures/./a.dds", true));
        assert!(!is_safe_texture_relative_path("/Textures/a.dds", true));
        assert!(!is_safe_texture_relative_path("Textures\\a.dds", true));
        assert!(!is_safe_texture_relative_path("C:/Textures/a.dds", true));
        assert!(!is_safe_texture_relative_path("Textures/a.png", true));
        assert!(is_safe_texture_relative_path("Textures/a.png", false));
        assert!(!is_safe_texture_relative_path("Textures/a.dds", false));
        assert!(!is_safe_texture_relative_path("Textures/\u{7}a.dds", true));
        assert!(is_safe_backup_file("prior-0.bin"));
        assert!(!is_safe_backup_file("prior-x.bin"));
        assert!(!is_safe_backup_file("../prior-0.bin"));
        assert!(!is_safe_backup_file("prior-0.txt"));
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let dir = temp_dir("sha");
        let path = dir.join("a.bin");
        fs::write(&path, b"abc").expect("write");
        assert_eq!(sha256_file(&path).expect("hash"), sha256_bytes(b"abc"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restores_backup_atomically() {
        let dir = temp_dir("restore");
        let backup = dir.join("prior-0.bin");
        let target = dir.join("Textures").join("a.dds");
        fs::create_dir_all(target.parent().expect("parent")).expect("mkdir");
        fs::write(&target, b"new").expect("write new");
        write_backup_file(&backup, b"old").expect("backup");
        restore_file_atomic(&backup, &target, "tag").expect("restore");
        assert_eq!(fs::read(&target).expect("read"), b"old");
        assert_eq!(fs::read(&backup).expect("backup"), b"old");
        let _ = fs::remove_dir_all(&dir);
    }
}
