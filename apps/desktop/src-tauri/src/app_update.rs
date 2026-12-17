//! 桌面壳应用更新安装交接（ADR 0027 / S0013）。
//!
//! 只消费 server 已下载并校验的安装包：Windows 启动交互式安装程序，
//! Linux 把当前 AppImage 原子替换为新包。错误文案固定，不携带本机路径（H12）。

use std::path::Path;
#[cfg(any(unix, test))]
use std::path::PathBuf;
use std::process::Command;

/// `install_app_update` 成功时的返回值（S0013）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallOutcome {
    InstallerStarted,
    #[cfg(unix)]
    AppImageReplaced,
}

impl InstallOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InstallerStarted => "installer_started",
            #[cfg(unix)]
            Self::AppImageReplaced => "appimage_replaced",
        }
    }
}

/// 按安装器类型交接已校验的安装包；`appimage` 仅 Linux AppImage 使用。
pub fn install_prepared(
    prepared: &Path,
    installer: &str,
    appimage: Option<&Path>,
) -> Result<InstallOutcome, String> {
    if !prepared.is_file() {
        return Err("更新包文件不存在，请重新下载".to_string());
    }
    match installer {
        "windows-exe" => launch_windows_exe(prepared).map(|()| InstallOutcome::InstallerStarted),
        "windows-msi" => launch_windows_msi(prepared).map(|()| InstallOutcome::InstallerStarted),
        "appimage" => install_appimage(prepared, appimage),
        _ => Err("当前安装包不支持自动安装".to_string()),
    }
}

#[cfg(target_os = "windows")]
fn launch_windows_exe(prepared: &Path) -> Result<(), String> {
    let _child = Command::new(prepared)
        .spawn()
        .map_err(|_| "启动安装程序失败".to_string())?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn launch_windows_exe(_prepared: &Path) -> Result<(), String> {
    Err("当前安装包不支持自动安装".to_string())
}

#[cfg(target_os = "windows")]
fn launch_windows_msi(prepared: &Path) -> Result<(), String> {
    let _child = Command::new("msiexec")
        .arg("/i")
        .arg(prepared)
        .spawn()
        .map_err(|_| "启动安装程序失败".to_string())?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn launch_windows_msi(_prepared: &Path) -> Result<(), String> {
    Err("当前安装包不支持自动安装".to_string())
}

#[cfg(unix)]
fn install_appimage(prepared: &Path, appimage: Option<&Path>) -> Result<InstallOutcome, String> {
    let Some(appimage) = appimage.filter(|path| path.is_file()) else {
        return Err("无法定位当前 AppImage 文件，请手动安装".to_string());
    };
    apply_appimage(prepared, appimage)?;
    Ok(InstallOutcome::AppImageReplaced)
}

#[cfg(not(unix))]
fn install_appimage(_prepared: &Path, _appimage: Option<&Path>) -> Result<InstallOutcome, String> {
    Err("当前安装包不支持自动安装".to_string())
}

/// 在文件路径末尾追加后缀（保留原扩展名，如 `a.AppImage` → `a.AppImage.new`）。
#[cfg(any(unix, test))]
pub fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Linux AppImage 替换：同目录 `.new` 中转 → `0755` → 原文件备份为 `.bak` → 替换；失败回滚。
#[cfg(unix)]
pub fn apply_appimage(prepared: &Path, appimage: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;

    if !appimage.is_file() {
        return Err("无法定位当前 AppImage 文件，请手动安装".to_string());
    }
    if !prepared.is_file() {
        return Err("更新包文件不存在，请重新下载".to_string());
    }
    let new_path = with_suffix(appimage, ".new");
    let bak_path = with_suffix(appimage, ".bak");
    let result = (|| -> std::io::Result<()> {
        match std::fs::remove_file(&new_path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        std::fs::copy(prepared, &new_path)?;
        let mut permissions = std::fs::metadata(&new_path)?.permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&new_path, permissions)?;
        std::fs::rename(appimage, &bak_path)?;
        if let Err(error) = std::fs::rename(&new_path, appimage) {
            let _ = std::fs::rename(&bak_path, appimage);
            let _ = std::fs::remove_file(&new_path);
            return Err(error);
        }
        Ok(())
    })();
    result.map_err(|_| "替换 AppImage 失败".to_string())
}

/// 删除指定 AppImage 的 `.bak`（下一次启动时清理上一次成功替换的备份）。
#[cfg(unix)]
pub fn cleanup_backup_for(appimage: &Path) {
    let _ = std::fs::remove_file(with_suffix(appimage, ".bak"));
}

/// 启动时调用：若从 AppImage 运行且存在残留 `.bak`，静默删除。
pub fn cleanup_stale_backup() {
    #[cfg(unix)]
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        let path = PathBuf::from(appimage);
        if !path.as_os_str().is_empty() {
            cleanup_backup_for(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-app-update-{tag}-{}-{}",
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
    fn suffix_preserves_extension() {
        let path = Path::new("/tmp/RimSort-x86_64.AppImage");
        assert_eq!(
            with_suffix(path, ".new"),
            PathBuf::from("/tmp/RimSort-x86_64.AppImage.new")
        );
        assert_eq!(
            with_suffix(path, ".bak"),
            PathBuf::from("/tmp/RimSort-x86_64.AppImage.bak")
        );
    }

    #[test]
    fn rejects_missing_file_and_unsupported_installer() {
        let dir = temp_dir("reject");
        let missing = dir.join("missing.exe");
        assert_eq!(
            install_prepared(&missing, "windows-exe", None).expect_err("缺文件"),
            "更新包文件不存在，请重新下载"
        );

        let file = dir.join("RimSort.zip");
        std::fs::write(&file, b"zip").expect("写夹具");
        assert_eq!(
            install_prepared(&file, "zip", None).expect_err("不支持 zip"),
            "当前安装包不支持自动安装"
        );
        assert_eq!(
            install_prepared(&file, "deb", None).expect_err("不支持 deb"),
            "当前安装包不支持自动安装"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn replaces_appimage_atomically_and_keeps_backup() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = temp_dir("replace");
        let current = dir.join("RimSort-x86_64.AppImage");
        let prepared = dir.join("downloaded.AppImage");
        std::fs::write(&current, b"old-binary").expect("写旧版本");
        std::fs::write(&prepared, b"new-binary").expect("写新版本");
        std::fs::set_permissions(&current, std::fs::Permissions::from_mode(0o644))
            .expect("设置旧权限");

        let outcome = install_prepared(&prepared, "appimage", Some(&current)).expect("替换应成功");
        assert_eq!(outcome, InstallOutcome::AppImageReplaced);
        assert_eq!(std::fs::read(&current).expect("读新版本"), b"new-binary");
        assert_eq!(
            std::fs::read(with_suffix(&current, ".bak")).expect("读备份"),
            b"old-binary"
        );
        assert!(!with_suffix(&current, ".new").exists());
        let mode = std::fs::metadata(&current)
            .expect("元数据")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o755);

        cleanup_backup_for(&current);
        assert!(
            !with_suffix(&current, ".bak").exists(),
            "启动清理应删除 .bak"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn appimage_replace_failure_keeps_original() {
        let dir = temp_dir("rollback");
        let current = dir.join("RimSort-x86_64.AppImage");
        let prepared = dir.join("downloaded.AppImage");
        std::fs::write(&current, b"old-binary").expect("写旧版本");
        std::fs::write(&prepared, b"new-binary").expect("写新版本");
        // `.new` 被目录占位：复制失败，原文件必须保持不动。
        std::fs::create_dir(with_suffix(&current, ".new")).expect("占位 .new 目录");

        let error = install_prepared(&prepared, "appimage", Some(&current)).expect_err("应失败");
        assert_eq!(error, "替换 AppImage 失败");
        assert_eq!(std::fs::read(&current).expect("原版本仍在"), b"old-binary");
        assert!(!with_suffix(&current, ".bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn appimage_requires_current_target() {
        let dir = temp_dir("no-target");
        let prepared = dir.join("downloaded.AppImage");
        std::fs::write(&prepared, b"new").expect("写新版本");
        let missing = dir.join("missing.AppImage");
        assert_eq!(
            install_prepared(&prepared, "appimage", Some(&missing)).expect_err("目标不存在"),
            "无法定位当前 AppImage 文件，请手动安装"
        );
        assert_eq!(
            install_prepared(&prepared, "appimage", None).expect_err("无 APPIMAGE"),
            "无法定位当前 AppImage 文件，请手动安装"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
