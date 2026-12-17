//! TODDS 已转换模组的持久化状态（ADR 0025）。
//!
//! 状态文件 `<root>/todds-converted.json` 记录每个模组最近一次被 TODDS
//! 转换 / 优化成功时的身份指纹；模组被更新、重新安装或目录内容变化后指纹失配，
//! 标签自动失效。这里只做领域模型、指纹计算与原子读写，串行化与告警由 server
//! 负责（H4 / H5）。

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::fs::atomic_write;
use crate::hash::stable_hash;
use crate::mods::{ListedMod, find_about};

pub const TODDS_CONVERTED_SCHEMA_VERSION: u32 = 1;

/// 转换来源（ADR 0025 P1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToddsConvertedSource {
    TextureConvert,
    ToddsOptimize,
    LaunchHook,
}

impl ToddsConvertedSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TextureConvert => "texture_convert",
            Self::ToddsOptimize => "todds_optimize",
            Self::LaunchHook => "launch_hook",
        }
    }
}

/// 单条已转换记录。`published_file_id` 与服务端 `steam.rs` 的 pfid 对齐，
/// 用于 SteamCMD 下载完成 / 订阅变更后按 pfid 清除（ADR 0025 D6）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToddsConvertedEntry {
    pub package_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_file_id: Option<String>,
    pub fingerprint: String,
    #[serde(default)]
    pub converted_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ToddsConvertedSource>,
}

/// 状态文件整体结构。`mods` 以 `path_hash` 为键，不落绝对路径（H12）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToddsConvertedState {
    pub schema_version: u32,
    #[serde(default)]
    pub mods: BTreeMap<String, ToddsConvertedEntry>,
}

impl Default for ToddsConvertedState {
    fn default() -> Self {
        Self {
            schema_version: TODDS_CONVERTED_SCHEMA_VERSION,
            mods: BTreeMap::new(),
        }
    }
}

impl ToddsConvertedState {
    pub fn new() -> Self {
        Self::default()
    }

    /// 记录（或刷新）一个模组的已转换状态；内容有变化时返回 `true`。
    pub fn mark(
        &mut self,
        item: &ListedMod,
        converted_at: i64,
        source: ToddsConvertedSource,
    ) -> bool {
        let entry = ToddsConvertedEntry {
            package_id: mod_package_id(item),
            published_file_id: normalized_pfid(item),
            fingerprint: mod_fingerprint(item),
            converted_at,
            source: Some(source),
        };
        if self.mods.get(&item.path_hash) == Some(&entry) {
            return false;
        }
        self.mods.insert(item.path_hash.clone(), entry);
        true
    }

    /// 按 `path_hash` 清除单个模组的记录；存在时返回 `true`。
    pub fn remove(&mut self, path_hash: &str) -> bool {
        self.mods.remove(path_hash).is_some()
    }

    /// 批量按 `path_hash` 清除（删除 / 安装 / 更新）；有任何移除时返回 `true`。
    pub fn remove_many<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) -> bool {
        let mut changed = false;
        for id in ids {
            changed |= self.mods.remove(id).is_some();
        }
        changed
    }

    /// 按 Workshop 文件编号清除（SteamCMD 下载完成 / 订阅变更）；返回是否有移除。
    ///
    /// 记录没有 `published_file_id` 时不匹配，避免把本地模组误删。
    pub fn remove_by_pfids<'a>(&mut self, pfids: impl IntoIterator<Item = &'a str>) -> bool {
        let targets: Vec<&str> = pfids.into_iter().collect();
        if targets.is_empty() {
            return false;
        }
        let before = self.mods.len();
        self.mods.retain(|_, entry| {
            entry
                .published_file_id
                .as_deref()
                .is_none_or(|pfid| !targets.contains(&pfid))
        });
        self.mods.len() != before
    }

    /// 模组当前仍有效的已转换记录：`path_hash` 命中，且 packageId 与指纹都一致。
    pub fn converted_entry(&self, item: &ListedMod) -> Option<&ToddsConvertedEntry> {
        let entry = self.mods.get(&item.path_hash)?;
        (entry.package_id == mod_package_id(item) && entry.fingerprint == mod_fingerprint(item))
            .then_some(entry)
    }

    /// 模组当前是否仍算「已转换」：`path_hash` 命中，且 packageId 与指纹都一致。
    pub fn is_converted(&self, item: &ListedMod) -> bool {
        self.converted_entry(item).is_some()
    }
}

fn mod_package_id(item: &ListedMod) -> String {
    item.package_id()
        .map(|id| id.key().to_string())
        .unwrap_or_default()
}

fn normalized_pfid(item: &ListedMod) -> Option<String> {
    item.published_file_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn file_mtime_ns(path: &Path) -> u128 {
    fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0)
}

fn about_signature(mod_root: &Path) -> String {
    let Some(path) = find_about(mod_root, true) else {
        return "-".to_string();
    };
    match fs::metadata(&path) {
        Ok(meta) => {
            let mtime = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            format!("{}:{mtime}", meta.len())
        }
        Err(_) => "-".to_string(),
    }
}

/// 模组身份指纹（16 位十六进制）：小写 packageId、可选的 Workshop 编号、
/// 模组根目录 mtime_ns、`About/About.xml` 的存在标记 + 长度 + mtime_ns。
///
/// 输入都在模组根目录或其直属 `About/` 上取，不递归扫描（H3）。
pub fn mod_fingerprint(item: &ListedMod) -> String {
    let package_id = mod_package_id(item);
    let pfid = normalized_pfid(item).unwrap_or_default();
    let root_mtime = file_mtime_ns(&item.path);
    let about = about_signature(&item.path);
    stable_hash(&format!("{package_id}\n{pfid}\n{root_mtime}\n{about}"))
}

/// 读取状态文件：不存在返回 `Ok(None)`；IO / JSON / 版本错误返回 `Err(reason)`，
/// 由调用方降级为空状态并记 warning（ADR 0025 D4）。坏条目逐条忽略。
pub fn load_todds_converted_file(path: &Path) -> Result<Option<ToddsConvertedState>, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读取 TODDS 转换状态失败：{error}")),
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|_| "TODDS 转换状态文件不是有效 JSON".to_string())?;
    let Some(object) = value.as_object() else {
        return Err("TODDS 转换状态文件顶层不是对象".to_string());
    };
    if object
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        != Some(u64::from(TODDS_CONVERTED_SCHEMA_VERSION))
    {
        return Err("不支持的 TODDS 转换状态文件版本".to_string());
    }
    let mut state = ToddsConvertedState::new();
    if let Some(mods) = object.get("mods").and_then(serde_json::Value::as_object) {
        for (path_hash, raw) in mods {
            let Ok(entry) = serde_json::from_value::<ToddsConvertedEntry>(raw.clone()) else {
                continue;
            };
            if entry.fingerprint.is_empty() {
                continue;
            }
            state.mods.insert(path_hash.clone(), entry);
        }
    }
    Ok(Some(state))
}

/// 原子写出状态文件（H9）。
pub fn save_todds_converted_file(path: &Path, state: &ToddsConvertedState) -> CoreResult<()> {
    let bytes = serde_json::to_vec_pretty(state).map_err(|error| {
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
    use std::time::{SystemTime, UNIX_EPOCH as STD_UNIX_EPOCH};

    use crate::mods::{AboutXml, ModType, PackageId, Rules};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-todds-state-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(STD_UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn listed_mod(dir: &Path, package_id: &str, mod_type: ModType) -> ListedMod {
        let about = AboutXml {
            package_id: PackageId::new(package_id),
            name: "Test Mod".to_string(),
            authors: Vec::new(),
            mod_version: None,
            supported_versions: Vec::new(),
            url: None,
            description: None,
            mod_icon_path: None,
            rules: Rules::default(),
        };
        ListedMod {
            path: dir.to_path_buf(),
            path_hash: crate::hash::path_hash(dir),
            mod_type,
            published_file_id: None,
            about: Some(about),
            valid: true,
            invalid_reason: None,
        }
    }

    #[test]
    fn state_round_trips_through_file() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("todds-converted.json");
        let mod_dir = dir.join("mod");
        fs::create_dir_all(mod_dir.join("About")).expect("mkdir about");
        fs::write(mod_dir.join("About").join("About.xml"), "<ModMetaData/>").expect("write about");
        let mut item = listed_mod(&mod_dir, "Author.TestMod", ModType::Local);
        item.published_file_id = Some("  1234567890 ".to_string());

        let mut state = ToddsConvertedState::new();
        assert!(state.mark(&item, 1_700_000_000, ToddsConvertedSource::TextureConvert));
        assert!(state.is_converted(&item));
        let entry = state.converted_entry(&item).expect("entry");
        assert_eq!(entry.converted_at, 1_700_000_000);
        assert_eq!(entry.source, Some(ToddsConvertedSource::TextureConvert));
        // 重复标记但时间不同会刷新记录；完全相同则不动。
        assert!(!state.mark(&item, 1_700_000_000, ToddsConvertedSource::TextureConvert));
        assert!(state.mark(&item, 1_800_000_000, ToddsConvertedSource::ToddsOptimize));
        save_todds_converted_file(&path, &state).expect("save state");

        let loaded = load_todds_converted_file(&path)
            .expect("load")
            .expect("some");
        assert_eq!(loaded, state);
        let entry = loaded.mods.get(&item.path_hash).expect("entry");
        assert_eq!(entry.package_id, "author.testmod");
        assert_eq!(entry.published_file_id.as_deref(), Some("1234567890"));
        assert_eq!(entry.converted_at, 1_800_000_000);
        assert_eq!(entry.source, Some(ToddsConvertedSource::ToddsOptimize));

        // 文件里不落绝对路径。
        let raw = fs::read_to_string(&path).expect("read raw");
        assert!(!raw.contains(&mod_dir.to_string_lossy().to_string()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_is_none_and_bad_files_are_errors() {
        let dir = temp_dir("bad");
        let path = dir.join("todds-converted.json");
        assert!(load_todds_converted_file(&path).expect("missing").is_none());

        fs::write(&path, b"{not json").expect("write bad json");
        assert!(load_todds_converted_file(&path).is_err());

        fs::write(&path, b"[]").expect("write array");
        assert!(load_todds_converted_file(&path).is_err());

        fs::write(&path, br#"{"schema_version":99,"mods":{}}"#).expect("write new schema");
        assert!(load_todds_converted_file(&path).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_entries_are_skipped_without_dropping_good_ones() {
        let dir = temp_dir("entries");
        let path = dir.join("todds-converted.json");
        let raw = serde_json::json!({
            "schema_version": 1,
            "mods": {
                "good": {
                    "package_id": "author.mod",
                    "fingerprint": "0123456789abcdef",
                    "converted_at": 12
                },
                "missing_fp": { "package_id": "author.mod" },
                "empty_fp": { "package_id": "author.mod", "fingerprint": "" },
                "not_object": "oops"
            }
        });
        fs::write(&path, serde_json::to_vec(&raw).expect("json")).expect("write");

        let loaded = load_todds_converted_file(&path)
            .expect("load")
            .expect("some");
        assert_eq!(loaded.mods.len(), 1);
        assert!(loaded.mods.contains_key("good"));
        assert_eq!(loaded.mods["good"].source, None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fingerprint_changes_on_update_or_about_change() {
        let dir = temp_dir("fingerprint");
        let mod_dir = dir.join("mod");
        fs::create_dir_all(mod_dir.join("About")).expect("mkdir about");
        let about_path = mod_dir.join("About").join("About.xml");
        fs::write(&about_path, "<ModMetaData/>").expect("write about");
        let mut item = listed_mod(&mod_dir, "Author.Mod", ModType::Local);
        let original = mod_fingerprint(&item);
        assert_eq!(original.len(), 16);
        assert_eq!(original, mod_fingerprint(&item));

        // packageId 大小写归一。
        let upper = listed_mod(&mod_dir, "AUTHOR.MOD", ModType::Local);
        assert_eq!(original, mod_fingerprint(&upper));

        // About.xml 内容长度变化 → 指纹变化。
        fs::write(
            &about_path,
            "<ModMetaData><name>Changed</name></ModMetaData>",
        )
        .expect("rewrite about");
        let changed_about = mod_fingerprint(&item);
        assert_ne!(original, changed_about);

        // 重装（根目录 mtime 变化）→ 指纹变化。
        item.published_file_id = Some("42".to_string());
        let with_pfid = mod_fingerprint(&item);
        assert_ne!(changed_about, with_pfid);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn official_detection_and_png_check() {
        let dir = temp_dir("official");
        let core_dir = dir.join("Core");
        fs::create_dir_all(core_dir.join("About")).expect("mkdir");
        let core = listed_mod(&core_dir, "Ludeon.RimWorld", ModType::Ludeon);
        assert!(crate::textures::is_official_mod(&core));
        let expansion = listed_mod(&core_dir, "Ludeon.RimWorld.Royalty", ModType::Local);
        assert!(crate::textures::is_official_mod(&expansion));
        let normal = listed_mod(&core_dir, "Author.Mod", ModType::Local);
        assert!(!crate::textures::is_official_mod(&normal));

        assert!(!crate::textures::mod_has_png_textures(&core_dir));
        fs::create_dir_all(core_dir.join("Textures")).expect("mkdir textures");
        fs::write(core_dir.join("Textures").join("a.dds"), b"dds").expect("write dds");
        assert!(!crate::textures::mod_has_png_textures(&core_dir));
        fs::write(core_dir.join("Textures").join("a.png"), b"png").expect("write png");
        assert!(crate::textures::mod_has_png_textures(&core_dir));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_and_pfid_matching_match_only_recorded_entries() {
        let dir = temp_dir("remove");
        let mod_a = listed_mod(&dir.join("a"), "Author.A", ModType::Local);
        let mut mod_b = listed_mod(&dir.join("b"), "Author.B", ModType::SteamCmd);
        mod_b.published_file_id = Some("999".to_string());
        let mod_c = listed_mod(&dir.join("c"), "Author.C", ModType::Local);

        let mut state = ToddsConvertedState::new();
        state.mark(&mod_a, 1, ToddsConvertedSource::TextureConvert);
        state.mark(&mod_b, 2, ToddsConvertedSource::ToddsOptimize);
        state.mark(&mod_c, 3, ToddsConvertedSource::LaunchHook);

        assert!(state.remove(&mod_a.path_hash));
        assert!(!state.remove(&mod_a.path_hash));
        assert!(state.remove_by_pfids(["999"]));
        assert!(!state.remove_by_pfids(["999"]));
        assert!(!state.is_converted(&mod_b));
        // 没有 pfid 的记录不被 pfid 清除误伤。
        assert!(!state.remove_by_pfids(["123"]));
        assert!(state.is_converted(&mod_c));
        assert!(state.remove_many([mod_c.path_hash.as_str(), "missing"]));
        assert!(!state.remove_many(["missing"]));
        let _ = fs::remove_dir_all(&dir);
    }
}
