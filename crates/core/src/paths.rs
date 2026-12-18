//! 路径解析与单实例锁（ADR 0001 D7、S0002 §1/§2、ADR 0014）。
//!
//! 所有目录都从数据根派生，调用方不再自己拼字符串；Windows 反斜杠原样保留。

use std::env;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::error::{CoreError, CoreResult};

/// 数据根的来源，供健康检查与 CLI 展示（ADR 0014 D1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootSource {
    /// 显式 `RIMAN_HOME`（或子命令的 `--data-dir`，由调用方构造 `Paths`）。
    Env,
    /// `RIMAN_DEV=1`：`<cwd>/data`。
    Dev,
    /// 平台默认根：`<用户主目录>/.riman`。
    Default,
    /// 无法确定用户主目录时的回退：`<cwd>/data`。
    Fallback,
}

impl RootSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Env => "env",
            Self::Dev => "dev",
            Self::Default => "default",
            Self::Fallback => "fallback",
        }
    }
}

/// 数据根目录的解析顺序：`RIMAN_HOME` > `RIMAN_DEV=1` > `<主目录>/.riman`（ADR 0014 D1 / ADR 0033）。
#[derive(Debug, Clone)]
pub struct Paths {
    root: PathBuf,
    source: RootSource,
    /// 旧默认根候选（只读的迁移来源）；显式根为空，测试可显式注入。
    legacy_roots: Vec<PathBuf>,
}

impl Paths {
    /// 按环境变量与平台默认值解析数据根。
    pub fn resolve() -> CoreResult<Self> {
        if let Some(home) = non_empty_var("RIMAN_HOME") {
            return Ok(Self::from_root_with_source(
                PathBuf::from(home),
                RootSource::Env,
            ));
        }
        if non_empty_var("RIMAN_DEV").as_deref() == Some("1") {
            let cwd = env::current_dir().map_err(|e| CoreError::io(".", e))?;
            return Ok(Self::from_root_with_source(
                cwd.join("data"),
                RootSource::Dev,
            ));
        }
        if let Some(home) = user_home() {
            let root = default_root_for(&home);
            let legacy_roots = legacy_roots_from_env(&home);
            return Ok(Self {
                root,
                source: RootSource::Default,
                legacy_roots,
            });
        }

        // 回退到当前目录下的 data/，并明确告警（S0001 §5 启动第 1 步）。
        let cwd = env::current_dir().map_err(|e| CoreError::io(".", e))?;
        let fallback = cwd.join("data");
        tracing::warn!(
            path = %fallback.display(),
            "无法确定用户主目录，回退到当前目录"
        );
        Ok(Self::from_root_with_source(fallback, RootSource::Fallback))
    }

    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        Self::from_root_with_source(root, RootSource::Default)
    }

    fn from_root_with_source(root: impl Into<PathBuf>, source: RootSource) -> Self {
        Self {
            root: root.into(),
            source,
            legacy_roots: Vec::new(),
        }
    }

    /// 测试或迁移工具显式指定旧根候选（生产由 [`Paths::resolve`] 按平台探测）。
    pub fn with_legacy_roots(mut self, legacy_roots: Vec<PathBuf>) -> Self {
        self.legacy_roots = legacy_roots;
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn root_source(&self) -> RootSource {
        self.source
    }

    pub fn legacy_roots(&self) -> &[PathBuf] {
        &self.legacy_roots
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

    /// 临时会话状态目录（ADR 0042 F8）：`sessions/bisect.json`，full / config 迁移不复制。
    pub fn sessions_dir(&self) -> PathBuf {
        self.root.join("sessions")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.root.join("backups")
    }

    pub fn settings_backups_dir(&self) -> PathBuf {
        self.backups_dir().join("settings")
    }

    /// 纹理转换 / 优化清单与覆盖备份（ADR 0041 D4）：随 `backups/` 复制。
    pub fn textures_backups_dir(&self) -> PathBuf {
        self.backups_dir().join("textures")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }

    /// 应用更新安装包缓存（ADR 0027）：位于 `cache/` 下，full 迁移不复制。
    pub fn updates_dir(&self) -> PathBuf {
        self.cache_dir().join("updates")
    }

    /// GitHub Release 列表持久化缓存（ADR 0028 P1）：位于 `cache/` 下，full 迁移不复制。
    pub fn github_releases_cache_file(&self) -> PathBuf {
        self.cache_dir().join("github-releases.json")
    }

    /// 托管 SteamCMD 安装目录（ADR 0024：外部集成面板安装 / 重装的落盘位置）。
    pub fn steamcmd_dir(&self) -> PathBuf {
        self.root.join("steamcmd")
    }

    /// 托管 TODDS 安装目录（ADR 0024：外部集成面板安装 / 更新 / 打开文件夹的位置）。
    pub fn todds_dir(&self) -> PathBuf {
        self.root.join("todds")
    }

    /// TODDS 已转换模组的持久化状态（ADR 0025：随根目录复制，不随配置导出迁移）。
    pub fn todds_converted_file(&self) -> PathBuf {
        self.root.join("todds-converted.json")
    }

    /// 设置页路径 / 数据库来源可用性快照（ADR 0026：只存指纹与状态码，随根目录复制）。
    pub fn availability_file(&self) -> PathBuf {
        self.root.join("availability.json")
    }

    /// 运行日志目录（ADR 0014 D2：所有用户数据都收在根目录下）。
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    /// 单实例锁文件；两个进程同时写 `ModsConfig.xml` 会互相覆盖。
    pub fn instance_lock_file(&self) -> PathBuf {
        self.root.join("instances.lock")
    }

    /// 迁移暂存目录：与目标根同父目录、同文件系统，保证 rename 原子（ADR 0014 D4）。
    pub fn migration_staging_dir(&self) -> PathBuf {
        sibling_with_suffix(&self.root, "migrating")
    }

    /// 迁移互斥锁：独立于 `instances.lock`，迁移期间不创建目标根（ADR 0014 D6）。
    pub fn migration_lock_file(&self) -> PathBuf {
        sibling_with_suffix(&self.root, "migrate.lock")
    }

    /// 建出首版需要的目录。只创建，不清理；Unix 上新建根目录权限 `0700`。
    pub fn ensure_layout(&self) -> CoreResult<()> {
        create_root_dir(&self.root)?;
        for dir in [
            self.dbs_dir(),
            self.instances_dir(),
            self.modlists_dir(),
            self.sessions_dir(),
            self.settings_backups_dir(),
            self.cache_dir(),
            self.logs_dir(),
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

/// 平台默认根：`<用户主目录>/.riman`（三平台一致，ADR 0014 D1 / ADR 0033）。
fn default_root_for(home: &Path) -> PathBuf {
    home.join(".riman")
}

/// 旧默认根候选（ADR 0008 / 0014 D3 / 0033）。纯函数便于在不依赖宿主环境的情况下单测三平台口径。
///
/// 旧版默认根 `<home>/.rimsort-rs` 在三平台都作为只读迁移来源；
/// 其余是旧版平台数据目录。
fn legacy_roots_for(
    platform: LegacyPlatform,
    home: &Path,
    xdg_data_home: Option<&Path>,
    local_appdata: Option<&Path>,
) -> Vec<PathBuf> {
    let mut roots = vec![home.join(".rimsort-rs")];
    match platform {
        LegacyPlatform::Windows => {
            if let Some(dir) = local_appdata {
                roots.push(dir.join("RimSort"));
            }
        }
        LegacyPlatform::MacOs => roots.push(home.join("Library/Application Support/RimSort")),
        LegacyPlatform::Linux => {
            if let Some(xdg) = xdg_data_home {
                let legacy = xdg.join("RimSort");
                if !roots.contains(&legacy) {
                    roots.push(legacy);
                }
            }
            let default = home.join(".local/share/RimSort");
            if !roots.contains(&default) {
                roots.push(default);
            }
        }
    }
    roots
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
enum LegacyPlatform {
    Windows,
    MacOs,
    Linux,
}

fn current_legacy_platform() -> LegacyPlatform {
    #[cfg(target_os = "windows")]
    {
        LegacyPlatform::Windows
    }
    #[cfg(target_os = "macos")]
    {
        LegacyPlatform::MacOs
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        LegacyPlatform::Linux
    }
}

fn legacy_roots_from_env(home: &Path) -> Vec<PathBuf> {
    let xdg = non_empty_var("XDG_DATA_HOME").map(PathBuf::from);
    let local_appdata = non_empty_var("LOCALAPPDATA").map(PathBuf::from);
    legacy_roots_for(
        current_legacy_platform(),
        home,
        xdg.as_deref(),
        local_appdata.as_deref(),
    )
}

fn user_home() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        if let Some(profile) = non_empty_var("USERPROFILE") {
            return Some(PathBuf::from(profile));
        }
        match (non_empty_var("HOMEDRIVE"), non_empty_var("HOMEPATH")) {
            (Some(drive), Some(path)) => Some(PathBuf::from(format!("{drive}{path}"))),
            _ => None,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        non_empty_var("HOME").map(PathBuf::from)
    }
}

fn sibling_with_suffix(root: &Path, suffix: &str) -> PathBuf {
    match (root.parent(), root.file_name()) {
        (Some(parent), Some(name)) => parent.join(format!("{}.{suffix}", name.to_string_lossy())),
        _ => root.with_extension(suffix),
    }
}

fn create_root_dir(root: &Path) -> CoreResult<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(root).map_err(|e| CoreError::io(root, e))
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(root).map_err(|e| CoreError::io(root, e))
    }
}

fn non_empty_var(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "riman-paths-{tag}-{}-{}",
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
        let root = PathBuf::from("riman-root");
        let paths = Paths::from_root(&root);
        assert_eq!(paths.settings_file(), root.join("settings.json"));
        assert_eq!(paths.dbs_dir(), root.join("dbs"));
        assert_eq!(
            paths.settings_backups_dir(),
            root.join("backups").join("settings")
        );
        assert_eq!(paths.logs_dir(), root.join("logs"));
        assert_eq!(paths.sessions_dir(), root.join("sessions"));
        assert_eq!(paths.instance_lock_file(), root.join("instances.lock"));
        assert_eq!(paths.root_source(), RootSource::Default);
    }

    #[test]
    fn default_root_is_dot_riman_under_home() {
        let home = PathBuf::from("/home/tester");
        assert_eq!(default_root_for(&home), home.join(".riman"));
        let windows_home = PathBuf::from(r"C:\Users\tester");
        assert_eq!(default_root_for(&windows_home), windows_home.join(".riman"));
    }

    #[test]
    fn legacy_roots_include_old_rust_root_and_python_platform_dirs() {
        let home = PathBuf::from("/home/tester");
        assert_eq!(
            legacy_roots_for(
                LegacyPlatform::Windows,
                home.as_path(),
                None,
                Some(Path::new(r"C:\Users\tester\AppData\Local"))
            ),
            vec![
                home.join(".rimsort-rs"),
                PathBuf::from(r"C:\Users\tester\AppData\Local").join("RimSort")
            ]
        );
        assert_eq!(
            legacy_roots_for(LegacyPlatform::Windows, home.as_path(), None, None),
            vec![home.join(".rimsort-rs")],
            "没有 LOCALAPPDATA 时仍保留旧 Rust 根"
        );
        assert_eq!(
            legacy_roots_for(LegacyPlatform::MacOs, home.as_path(), None, None),
            vec![
                home.join(".rimsort-rs"),
                home.join("Library/Application Support/RimSort")
            ]
        );
        assert_eq!(
            legacy_roots_for(
                LegacyPlatform::Linux,
                home.as_path(),
                Some(Path::new("/xdg/data")),
                None
            ),
            vec![
                home.join(".rimsort-rs"),
                PathBuf::from("/xdg/data").join("RimSort"),
                home.join(".local/share/RimSort")
            ]
        );
        assert_eq!(
            legacy_roots_for(
                LegacyPlatform::Linux,
                home.as_path(),
                Some(Path::new("/home/tester/.local/share")),
                None
            ),
            vec![home.join(".rimsort-rs"), home.join(".local/share/RimSort")],
            "XDG 指向默认目录时不应重复"
        );
    }

    #[test]
    fn migration_paths_are_siblings_of_root() {
        let home = PathBuf::from("/home/tester");
        let paths = Paths::from_root(home.join(".riman"));
        assert_eq!(paths.migration_staging_dir(), home.join(".riman.migrating"));
        assert_eq!(
            paths.migration_lock_file(),
            home.join(".riman.migrate.lock")
        );
    }

    #[test]
    fn explicit_roots_have_no_legacy_candidates() {
        let paths = Paths::from_root(temp_root("default"));
        assert_eq!(paths.root_source(), RootSource::Default);
        assert!(paths.legacy_roots().is_empty());
    }

    #[test]
    fn ensure_layout_creates_directories() {
        let root = temp_root("layout");
        let paths = Paths::from_root(&root);
        paths.ensure_layout().expect("建目录");
        assert!(paths.dbs_dir().is_dir());
        assert!(paths.instances_dir().is_dir());
        assert!(paths.settings_backups_dir().is_dir());
        assert!(paths.sessions_dir().is_dir());
        assert!(paths.logs_dir().is_dir());
        std::fs::remove_dir_all(&root).ok();
    }

    #[cfg(unix)]
    #[test]
    fn ensure_layout_creates_root_with_owner_only_permissions() {
        use std::os::unix::fs::PermissionsExt as _;
        let base = temp_root("permissions");
        let root = base.join(".riman");
        let paths = Paths::from_root(&root);
        paths.ensure_layout().expect("建目录");
        let mode = std::fs::metadata(&root)
            .expect("元数据")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
        std::fs::remove_dir_all(&base).ok();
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
