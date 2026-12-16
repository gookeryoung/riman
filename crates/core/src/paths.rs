//! 路径解析与单实例锁（ADR 0001 D7、S0002 §1/§2）。
//!
//! 所有目录都从数据根派生，调用方不再自己拼字符串；Windows 反斜杠原样保留。

use std::env;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::error::{CoreError, CoreResult};

/// 数据根目录的解析顺序：`RIMSORT_HOME` > `RIMSORT_DEV=1` > 平台默认目录。
#[derive(Debug, Clone)]
pub struct Paths {
    root: PathBuf,
}

impl Paths {
    /// 按环境变量与平台默认值解析数据根。
    pub fn resolve() -> CoreResult<Self> {
        if let Some(home) = non_empty_var("RIMSORT_HOME") {
            return Ok(Self::from_root(PathBuf::from(home)));
        }
        if non_empty_var("RIMSORT_DEV").as_deref() == Some("1") {
            let cwd = env::current_dir().map_err(|e| CoreError::io(".", e))?;
            return Ok(Self::from_root(cwd.join("data")));
        }
        Ok(Self::from_root(default_root()?))
    }

    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn settings_file(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    /// Rust 独有的界面偏好（主题 / 标签显示）；Python 版不读写（S0002 §1）。
    pub fn ui_prefs_file(&self) -> PathBuf {
        self.root.join("ui-prefs.json")
    }

    pub fn dbs_dir(&self) -> PathBuf {
        self.root.join("dbs")
    }

    pub fn instances_dir(&self) -> PathBuf {
        self.root.join("instances")
    }

    pub fn modlists_dir(&self) -> PathBuf {
        self.root.join("modlists")
    }

    pub fn themes_dir(&self) -> PathBuf {
        self.root.join("themes")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.root.join("backups")
    }

    pub fn settings_backups_dir(&self) -> PathBuf {
        self.backups_dir().join("settings")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }

    /// 单实例锁文件；两个进程同时写 `ModsConfig.xml` 会互相覆盖。
    pub fn instance_lock_file(&self) -> PathBuf {
        self.root.join("instances.lock")
    }

    /// 建出首版需要的目录。只创建，不清理。
    pub fn ensure_layout(&self) -> CoreResult<()> {
        for dir in [
            self.root.clone(),
            self.dbs_dir(),
            self.instances_dir(),
            self.modlists_dir(),
            self.settings_backups_dir(),
            self.cache_dir(),
        ] {
            std::fs::create_dir_all(&dir).map_err(|e| CoreError::io(&dir, e))?;
        }
        Ok(())
    }

    /// 取单实例锁。已有实例持锁时返回 [`CoreError::InstanceLocked`]。
    ///
    /// 用操作系统的文件锁（`File::try_lock`）：进程退出即释放，不会像「锁文件存在性」
    /// 那样在崩溃后留下假锁。锁文件本身留在磁盘上，不做删除（删除会与等待者竞态）。
    pub fn acquire_instance_lock(&self) -> CoreResult<InstanceLock> {
        let path = self.instance_lock_file();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| CoreError::io(parent, e))?;
        }
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| CoreError::io(&path, e))?;

        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(CoreError::InstanceLocked { path });
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(CoreError::io(&path, e)),
        }

        // 记下持有者，方便用户看锁文件时知道是谁占着；写失败不影响加锁结果。
        file.set_len(0).ok();
        let _ = writeln!(file, "pid={}", std::process::id());

        Ok(InstanceLock { file, path })
    }
}

/// 持有单实例锁；drop 时关闭文件句柄，由操作系统释放锁。
#[derive(Debug)]
pub struct InstanceLock {
    file: File,
    path: PathBuf,
}

impl InstanceLock {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // 显式解锁，避免依赖句柄关闭时机；失败说明锁已不在，忽略即可。
        let _ = self.file.unlock();
    }
}

fn non_empty_var(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn default_root() -> CoreResult<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        // 与 Python 版 `PlatformDirs(appname="RimSort", appauthor=False).user_data_dir`
        // 对齐：Windows 上是 `%LOCALAPPDATA%\RimSort`，不是漫游 `%APPDATA%`（ADR 0008 D1/D7）。
        if let Some(local_appdata) = non_empty_var("LOCALAPPDATA") {
            return Ok(PathBuf::from(local_appdata).join("RimSort"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = non_empty_var("HOME") {
            return Ok(PathBuf::from(home).join("Library/Application Support/RimSort"));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(data) = non_empty_var("XDG_DATA_HOME") {
            return Ok(PathBuf::from(data).join("RimSort"));
        }
        if let Some(home) = non_empty_var("HOME") {
            return Ok(PathBuf::from(home).join(".local/share/RimSort"));
        }
    }

    // 回退到当前目录下的 data/，并明确告警（S0001 §5 启动第 1 步）。
    let cwd = env::current_dir().map_err(|e| CoreError::io(".", e))?;
    let fallback = cwd.join("data");
    tracing::warn!(
        path = %fallback.display(),
        "无法确定平台数据目录，回退到当前目录"
    );
    Ok(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "rimsort-paths-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("系统时间应晚于 UNIX_EPOCH")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    #[test]
    fn layout_is_derived_from_root() {
        let root = PathBuf::from("rimsort-root");
        let paths = Paths::from_root(&root);
        assert_eq!(paths.settings_file(), root.join("settings.json"));
        assert_eq!(paths.dbs_dir(), root.join("dbs"));
        assert_eq!(
            paths.settings_backups_dir(),
            root.join("backups").join("settings")
        );
        assert_eq!(paths.instance_lock_file(), root.join("instances.lock"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_default_root_matches_python_local_appdata() {
        let Some(local) = non_empty_var("LOCALAPPDATA") else {
            return;
        };
        let root = default_root().expect("LOCALAPPDATA 存在时应解析出默认根");
        assert_eq!(root, PathBuf::from(local).join("RimSort"));
    }

    #[test]
    fn ensure_layout_creates_directories() {
        let root = temp_root("layout");
        let paths = Paths::from_root(&root);
        paths.ensure_layout().expect("建目录");
        assert!(paths.dbs_dir().is_dir());
        assert!(paths.instances_dir().is_dir());
        assert!(paths.settings_backups_dir().is_dir());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn second_lock_is_rejected_until_first_is_dropped() {
        let root = temp_root("lock");
        let paths = Paths::from_root(&root);
        paths.ensure_layout().expect("建目录");

        let first = paths.acquire_instance_lock().expect("首次加锁");
        let second = paths.acquire_instance_lock();
        assert!(matches!(second, Err(CoreError::InstanceLocked { .. })));

        drop(first);
        let third = paths.acquire_instance_lock();
        assert!(third.is_ok(), "释放后应能重新加锁：{third:?}");
        drop(third);
        std::fs::remove_dir_all(&root).ok();
    }
}
