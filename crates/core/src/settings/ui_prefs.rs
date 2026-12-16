//! Rust 独有的界面偏好（主题、列表显示用户标签），落在数据根的 `ui-prefs.json`。
//!
//! 这两项不在 Python 版 `Settings` 里：Python 保存设置时只写自己认识的字段
//! （`_to_dict` 丢弃未知键），塞进 `settings.json` 会在两版交替运行时丢值；
//! 所以单独放一个文件，Python 版不读也不写，数据根下与 `settings.json` 并列。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::paths::Paths;

/// 界面主题（CSS 变量色板，ADR 0007 D9）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiTheme {
    #[default]
    Dark,
    Light,
}

impl UiTheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }
}

/// 界面偏好。未知键在读取时忽略，写回只写这两个字段。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    pub theme: UiTheme,
    pub show_tags: bool,
}

/// `ui-prefs.json` 的读写入口。文件不在 [`Paths::ensure_layout`] 里预建——
/// 首次保存设置时才写出；只读打开不创建文件。
#[derive(Debug, Clone)]
pub struct UiPrefsStore {
    path: PathBuf,
}

impl UiPrefsStore {
    pub fn new(paths: &Paths) -> Self {
        Self {
            path: paths.ui_prefs_file(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 读不到 / 解析失败一律回落默认值：界面偏好坏了不该拦启动，也不改文件。
    pub fn load(&self) -> UiPrefs {
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return UiPrefs::default();
        };
        serde_json::from_str::<UiPrefs>(&text).unwrap_or_default()
    }

    /// 原子写（先写同目录临时文件再 rename，H9），4 空格缩进 + 末尾换行。
    pub fn save(&self, prefs: &UiPrefs) -> CoreResult<()> {
        if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|err| CoreError::io(parent, err))?;
        }
        let mut bytes = serde_json::to_vec_pretty(prefs)
            .map_err(|err| CoreError::io(&self.path, std::io::Error::other(err)))?;
        bytes.push(b'\n');
        crate::fs::atomic_write(&self.path, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("系统时间应晚于 UNIX_EPOCH")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "rimsort-ui-prefs-{tag}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn missing_file_falls_back_to_defaults_without_creating_it() {
        let root = temp_root("missing");
        let store = UiPrefsStore::new(&Paths::from_root(&root));
        assert_eq!(store.load(), UiPrefs::default());
        assert!(!store.path().exists());
    }

    #[test]
    fn save_and_load_round_trip() {
        let root = temp_root("round-trip");
        let store = UiPrefsStore::new(&Paths::from_root(&root));
        let prefs = UiPrefs {
            theme: UiTheme::Light,
            show_tags: true,
        };
        store.save(&prefs).expect("保存界面偏好");
        let text = std::fs::read_to_string(store.path()).expect("读文件");
        assert!(text.contains("\"theme\": \"light\""), "实际：{text}");
        assert!(text.ends_with('\n'));
        assert_eq!(store.load(), prefs);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn broken_file_falls_back_to_defaults() {
        let root = temp_root("broken");
        std::fs::create_dir_all(&root).expect("建目录");
        let store = UiPrefsStore::new(&Paths::from_root(&root));
        std::fs::write(store.path(), b"{ not json").expect("写坏文件");
        assert_eq!(store.load(), UiPrefs::default());
        std::fs::remove_dir_all(&root).ok();
    }
}
