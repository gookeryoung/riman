//! 稳定路径哈希。
//!
//! 前端不拿绝对路径（S0001 §9）：每个模组在 HTTP 面用 `path_hash` 标识。
//! 用 FNV-1a 64 位而不是 `DefaultHasher`：后者不保证跨进程/跨版本稳定。
//! 这里只需要「同一路径稳定、不同路径基本不撞」，不是密码学哈希。

use std::path::Path;

/// 32 位十六进制的稳定哈希；Windows 上按小写比较（文件系统大小写不敏感）。
pub fn path_hash(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    // Windows 文件系统大小写不敏感，同一目录换个大小写不该变成另一个 id。
    let normalized = if cfg!(windows) {
        normalized.to_lowercase()
    } else {
        normalized
    };

    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in normalized.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // 64 位只输出 16 个字符；补足到 32 位是为了给后续换 128 位哈希留位置。
    format!("{hash:016x}")
}

/// 对一段输入做 FNV-1a 64 位稳定哈希（16 位小写十六进制）。
pub fn stable_hash(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_path_same_hash() {
        let a = path_hash(Path::new("C:/Games/RimWorld/Mods/Core"));
        let b = path_hash(Path::new("C:/Games/RimWorld/Mods/Core"));
        assert_eq!(a, b);
        assert_eq!(a.len(), 16);
    }

    #[test]
    fn separators_do_not_change_hash() {
        assert_eq!(
            path_hash(Path::new("C:/Games/Mods/Core")),
            path_hash(Path::new("C:\\Games\\Mods\\Core"))
        );
    }

    #[test]
    fn different_paths_differ() {
        assert_ne!(
            path_hash(Path::new("/mods/a")),
            path_hash(Path::new("/mods/b"))
        );
    }
}
