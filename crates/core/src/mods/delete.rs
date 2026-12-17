//! 模组删除的文件系统操作（对齐 Python 版 `ModDeletionMenu` 的删除动作）。
//!
//! 只允许操作「模组根目录的直接子目录」：调用方传入允许的根目录，本模块用
//! canonicalize 后检查父子关系，防止越界删除。官方内容（Ludeon）与 Steam 订阅
//! 联动不在这里处理，由调用方按 `DeleteAction` 决定。

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// 删除动作（与 HTTP `POST /api/mods/delete` 的 `action` 一一对应）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteAction {
    /// 删除模组目录。
    Delete,
    /// 删除模组目录，但保留 `.dds` 文件。
    DeleteKeepDds,
    /// 仅删除 `.dds` 文件（空目录一并清理）。
    DeleteDdsOnly,
    /// 删除模组目录，随后取消订阅对应工坊条目。
    DeleteUnsubscribe,
    /// 删除模组目录，随后重新订阅对应工坊条目。
    DeleteResubscribe,
}

impl DeleteAction {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "delete" => Some(Self::Delete),
            "delete_keep_dds" => Some(Self::DeleteKeepDds),
            "delete_dds_only" => Some(Self::DeleteDdsOnly),
            "delete_unsubscribe" => Some(Self::DeleteUnsubscribe),
            "delete_resubscribe" => Some(Self::DeleteResubscribe),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Delete => "delete",
            Self::DeleteKeepDds => "delete_keep_dds",
            Self::DeleteDdsOnly => "delete_dds_only",
            Self::DeleteUnsubscribe => "delete_unsubscribe",
            Self::DeleteResubscribe => "delete_resubscribe",
        }
    }

    /// 是否带 Steam 订阅联动（删除后取消订阅 / 重新订阅）。
    pub fn is_steam_action(self) -> bool {
        matches!(self, Self::DeleteUnsubscribe | Self::DeleteResubscribe)
    }
}

/// 删除失败原因（对外只暴露稳定机器码，不带真实路径）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteError {
    /// 目录已不存在。
    Missing,
    /// 路径不在允许的模组根目录直接子目录内，或是符号链接。
    NotAllowed,
    /// 文件系统操作失败（权限、占用等）。
    Io,
}

impl DeleteError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::NotAllowed => "not_allowed",
            Self::Io => "io_error",
        }
    }
}

/// 删除结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeleteOutcome {
    /// 操作结束后模组目录是否已不存在。
    ///
    /// `Delete` 系列恒为 `true`；`DeleteKeepDds` / `DeleteDdsOnly` 在有文件保留时为 `false`。
    pub removed_dir: bool,
}

/// 执行一次删除动作。
///
/// - `allowed_roots` 是模组根目录（本地模组目录 / 创意工坊目录等），不存在或无法
///   canonicalize 的根会被忽略；
/// - 目标必须是某个根的**直接子目录**，且目标本身不能是符号链接；
/// - 所有递归操作都不跟随符号链接（链接本身按普通文件删除）。
pub fn remove_mod(
    path: &Path,
    allowed_roots: &[PathBuf],
    action: DeleteAction,
) -> Result<DeleteOutcome, DeleteError> {
    let canonical = match fs::canonicalize(path) {
        Ok(path) => path,
        Err(error) if error.kind() == ErrorKind::NotFound => return Err(DeleteError::Missing),
        Err(_) => return Err(DeleteError::Io),
    };
    let meta = fs::symlink_metadata(path).map_err(|error| match error.kind() {
        ErrorKind::NotFound => DeleteError::Missing,
        _ => DeleteError::Io,
    })?;
    if meta.file_type().is_symlink() {
        return Err(DeleteError::NotAllowed);
    }
    let roots: Vec<PathBuf> = allowed_roots
        .iter()
        .filter_map(|root| fs::canonicalize(root).ok())
        .collect();
    let inside = canonical
        .parent()
        .is_some_and(|parent| roots.iter().any(|root| root == parent));
    if !inside {
        return Err(DeleteError::NotAllowed);
    }

    match action {
        DeleteAction::Delete
        | DeleteAction::DeleteUnsubscribe
        | DeleteAction::DeleteResubscribe => {
            remove_tree(&canonical)?;
            Ok(DeleteOutcome { removed_dir: true })
        }
        DeleteAction::DeleteKeepDds => {
            let removed_dir = delete_by_condition(&canonical, &|name| !is_dds(name))?;
            Ok(DeleteOutcome { removed_dir })
        }
        DeleteAction::DeleteDdsOnly => {
            let removed_dir = delete_by_condition(&canonical, &is_dds)?;
            Ok(DeleteOutcome { removed_dir })
        }
    }
}

fn is_dds(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dds"))
}

/// 递归删除目录内容；目录内的符号链接按普通条目处理，不跟随。
fn remove_tree(dir: &Path) -> Result<(), DeleteError> {
    let entries = fs::read_dir(dir).map_err(|_| DeleteError::Io)?;
    for entry in entries {
        let entry = entry.map_err(|_| DeleteError::Io)?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|_| DeleteError::Io)?;
        if file_type.is_dir() {
            remove_tree(&path)?;
        } else if file_type.is_symlink() {
            remove_link(&path)?;
        } else {
            remove_file_force(&path)?;
        }
    }
    fs::remove_dir(dir).map_err(|_| DeleteError::Io)
}

/// 删除满足条件的文件并清理空目录；返回模组目录是否已被整体移除。
fn delete_by_condition(
    dir: &Path,
    should_delete: &dyn Fn(&str) -> bool,
) -> Result<bool, DeleteError> {
    let empty = walk_delete(dir, should_delete)?;
    if empty {
        fs::remove_dir(dir).map_err(|_| DeleteError::Io)?;
    }
    Ok(empty)
}

fn walk_delete(dir: &Path, should_delete: &dyn Fn(&str) -> bool) -> Result<bool, DeleteError> {
    let mut empty = true;
    let entries = fs::read_dir(dir).map_err(|_| DeleteError::Io)?;
    for entry in entries {
        let entry = entry.map_err(|_| DeleteError::Io)?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|_| DeleteError::Io)?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if file_type.is_dir() {
            if walk_delete(&path, should_delete)? {
                fs::remove_dir(&path).map_err(|_| DeleteError::Io)?;
            } else {
                empty = false;
            }
        } else if file_type.is_symlink() {
            if should_delete(&name) {
                remove_link(&path)?;
            } else {
                empty = false;
            }
        } else if should_delete(&name) {
            remove_file_force(&path)?;
        } else {
            empty = false;
        }
    }
    Ok(empty)
}

/// 删除普通文件；Windows 只读文件先去掉只读属性再重试一次（对齐原版 `attempt_chmod`）。
fn remove_file_force(path: &Path) -> Result<(), DeleteError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {
            #[cfg(windows)]
            {
                let meta = fs::symlink_metadata(path).map_err(|_| DeleteError::Io)?;
                let mut permissions = meta.permissions();
                if permissions.readonly() {
                    // 仅 Windows 分支：清除 DOS 只读属性（Unix 只读位影响的是文件内容而非删除）。
                    #[allow(clippy::permissions_set_readonly_false)]
                    permissions.set_readonly(false);
                    let _ = fs::set_permissions(path, permissions);
                }
                fs::remove_file(path).map_err(|_| DeleteError::Io)
            }
            #[cfg(not(windows))]
            {
                let _ = path;
                Err(DeleteError::Io)
            }
        }
        Err(_) => Err(DeleteError::Io),
    }
}

/// 删除符号链接本身（Windows 目录符号链接需要 `remove_dir`）。
fn remove_link(path: &Path) -> Result<(), DeleteError> {
    #[cfg(windows)]
    {
        let is_dir_link = fs::metadata(path)
            .map(|meta| meta.is_dir())
            .unwrap_or(false);
        if is_dir_link {
            return fs::remove_dir(path).map_err(|_| DeleteError::Io);
        }
    }
    fs::remove_file(path).map_err(|_| DeleteError::Io)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch(tag: &str) -> (PathBuf, PathBuf) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("系统时间应晚于 UNIX_EPOCH")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "rimsort-delete-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let mod_dir = root.join("mods").join("Sample");
        std::fs::create_dir_all(mod_dir.join("Textures")).expect("建测试目录");
        std::fs::write(mod_dir.join("About.xml"), "<ModMetaData/>").expect("写 About.xml");
        std::fs::write(mod_dir.join("Textures").join("A.dds"), b"dds").expect("写 dds");
        std::fs::write(mod_dir.join("Textures").join("B.png"), b"png").expect("写 png");
        (root, mod_dir)
    }

    #[test]
    fn parse_round_trips_all_actions() {
        for action in [
            DeleteAction::Delete,
            DeleteAction::DeleteKeepDds,
            DeleteAction::DeleteDdsOnly,
            DeleteAction::DeleteUnsubscribe,
            DeleteAction::DeleteResubscribe,
        ] {
            assert_eq!(DeleteAction::parse(action.as_str()), Some(action));
        }
        assert_eq!(DeleteAction::parse("unknown"), None);
    }

    #[test]
    fn delete_removes_whole_mod_directory() {
        let (root, mod_dir) = scratch("all");
        let roots = vec![root.join("mods")];
        let outcome = remove_mod(&mod_dir, &roots, DeleteAction::Delete).expect("删除成功");
        assert!(outcome.removed_dir);
        assert!(!mod_dir.exists());
        assert!(root.join("mods").is_dir(), "根目录本身不能被删除");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn delete_keep_dds_keeps_only_dds_files() {
        let (root, mod_dir) = scratch("keep-dds");
        let roots = vec![root.join("mods")];
        let outcome = remove_mod(&mod_dir, &roots, DeleteAction::DeleteKeepDds).expect("删除成功");
        assert!(!outcome.removed_dir);
        assert!(mod_dir.join("Textures").join("A.dds").is_file());
        assert!(!mod_dir.join("About.xml").exists());
        assert!(!mod_dir.join("Textures").join("B.png").exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn delete_keep_dds_removes_directory_when_no_dds_left() {
        let (root, mod_dir) = scratch("keep-dds-empty");
        std::fs::remove_file(mod_dir.join("Textures").join("A.dds")).expect("删 dds");
        let roots = vec![root.join("mods")];
        let outcome = remove_mod(&mod_dir, &roots, DeleteAction::DeleteKeepDds).expect("删除成功");
        assert!(outcome.removed_dir);
        assert!(!mod_dir.exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn delete_dds_only_removes_dds_and_keeps_other_files() {
        let (root, mod_dir) = scratch("dds-only");
        let roots = vec![root.join("mods")];
        let outcome = remove_mod(&mod_dir, &roots, DeleteAction::DeleteDdsOnly).expect("删除成功");
        assert!(!outcome.removed_dir);
        assert!(!mod_dir.join("Textures").join("A.dds").exists());
        assert!(mod_dir.join("Textures").join("B.png").is_file());
        assert!(mod_dir.join("About.xml").is_file());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn delete_dds_only_removes_directory_when_only_dds_existed() {
        let (root, mod_dir) = scratch("dds-only-empty");
        std::fs::remove_file(mod_dir.join("About.xml")).expect("删 About");
        std::fs::remove_file(mod_dir.join("Textures").join("B.png")).expect("删 png");
        let roots = vec![root.join("mods")];
        let outcome = remove_mod(&mod_dir, &roots, DeleteAction::DeleteDdsOnly).expect("删除成功");
        assert!(outcome.removed_dir);
        assert!(!mod_dir.exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn rejects_paths_outside_allowed_roots() {
        let (root, mod_dir) = scratch("outside");
        let roots = vec![root.join("mods")];
        // 根目录本身。
        assert_eq!(
            remove_mod(&root.join("mods"), &roots, DeleteAction::Delete),
            Err(DeleteError::NotAllowed)
        );
        // 根目录之外的目录。
        let outside = root.join("other");
        std::fs::create_dir_all(&outside).expect("建外部目录");
        std::fs::write(outside.join("keep.txt"), "keep").expect("写文件");
        assert_eq!(
            remove_mod(&outside, &roots, DeleteAction::Delete),
            Err(DeleteError::NotAllowed)
        );
        assert!(outside.join("keep.txt").is_file(), "越界路径不得被删除");
        // 嵌套子目录不是根的直接子目录。
        let nested = mod_dir.join("Textures");
        assert_eq!(
            remove_mod(&nested, &roots, DeleteAction::Delete),
            Err(DeleteError::NotAllowed)
        );
        assert!(mod_dir.join("Textures").join("A.dds").is_file());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn missing_directory_reports_missing() {
        let (root, _mod_dir) = scratch("missing");
        let roots = vec![root.join("mods")];
        let missing = root.join("mods").join("Gone");
        assert_eq!(
            remove_mod(&missing, &roots, DeleteAction::Delete),
            Err(DeleteError::Missing)
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn removes_readonly_files() {
        let (root, mod_dir) = scratch("readonly");
        let readonly_file = mod_dir.join("Textures").join("B.png");
        let mut permissions = std::fs::metadata(&readonly_file)
            .expect("读权限")
            .permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&readonly_file, permissions).expect("设只读");
        let roots = vec![root.join("mods")];
        remove_mod(&mod_dir, &roots, DeleteAction::Delete).expect("只读文件也应被删除");
        assert!(!mod_dir.exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_mod_directory_and_does_not_follow_links_inside() {
        use std::os::unix::fs::symlink;

        let (root, mod_dir) = scratch("symlink");
        let roots = vec![root.join("mods")];
        let link_mod = root.join("mods").join("Linked");
        symlink(&mod_dir, &link_mod).expect("建符号链接");
        assert_eq!(
            remove_mod(&link_mod, &roots, DeleteAction::Delete),
            Err(DeleteError::NotAllowed)
        );
        assert!(mod_dir.join("About.xml").is_file(), "不得删除链接目标");

        let outside = root.join("outside.txt");
        std::fs::write(&outside, "keep").expect("写外部文件");
        let inside_link = mod_dir.join("Textures").join("escape.txt");
        symlink(&outside, &inside_link).expect("建内部符号链接");
        remove_mod(&mod_dir, &roots, DeleteAction::Delete).expect("删除成功");
        assert!(outside.is_file(), "目录内符号链接不得跟随删除目标");
        assert!(!mod_dir.exists());
        std::fs::remove_dir_all(&root).ok();
    }
}
