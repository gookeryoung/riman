//! 模组形态判定：是否含 C# 程序集（对应 Python `MetadataItem.is_csharp_mod`）。
//!
//! Python 版口径（`app/models/metadata/metadata_structure.py`）：模组目录或它的**直接子目录**
//! 下的 `Assemblies` 目录（递归）里存在任意 `.dll`，即视为 C# 模组；文件名比较不区分大小写。

use std::path::Path;

/// `Assemblies` 递归查找时的深度上限，防止异常目录结构拖慢列表。
const MAX_DEPTH: usize = 8;

/// 模组目录是否带 C# 程序集。
pub fn is_csharp_mod(mod_dir: &Path) -> bool {
    if assemblies_contains_dll(&mod_dir.join("Assemblies"), 0) {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(mod_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_dir && assemblies_contains_dll(&entry.path().join("Assemblies"), 0) {
            return true;
        }
    }
    false
}

fn assemblies_contains_dll(dir: &Path, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if assemblies_contains_dll(&entry.path(), depth + 1) {
                return true;
            }
        } else if entry
            .file_name()
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(".dll")
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_mod(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("系统时间应晚于 UNIX_EPOCH")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("rimsort-kind-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("建模组目录");
        dir
    }

    #[test]
    fn xml_mod_without_assemblies_is_not_csharp() {
        let dir = temp_mod("xml");
        std::fs::create_dir_all(dir.join("About")).expect("建 About");
        assert!(!is_csharp_mod(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn dll_in_assemblies_is_csharp() {
        let dir = temp_mod("dll");
        let assemblies = dir.join("Assemblies");
        std::fs::create_dir_all(&assemblies).expect("建 Assemblies");
        std::fs::write(assemblies.join("Example.MOD.DLL"), b"stub").expect("写 dll");
        assert!(is_csharp_mod(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn nested_version_folder_inside_assemblies_counts() {
        let dir = temp_mod("nested");
        let nested = dir.join("Assemblies").join("1.5");
        std::fs::create_dir_all(&nested).expect("建版本子目录");
        std::fs::write(nested.join("Example.dll"), b"stub").expect("写 dll");
        assert!(is_csharp_mod(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn non_dll_files_in_assemblies_do_not_count() {
        let dir = temp_mod("txt");
        let assemblies = dir.join("Assemblies");
        std::fs::create_dir_all(&assemblies).expect("建 Assemblies");
        std::fs::write(assemblies.join("readme.txt"), b"text").expect("写文本");
        assert!(!is_csharp_mod(&dir));
        std::fs::remove_dir_all(&dir).ok();
    }
}
