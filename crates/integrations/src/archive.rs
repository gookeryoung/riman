//! ZIP 归档解压公共工具（ADR 0015 D4）。
//!
//! 两种策略：
//! - [`extract_zip_lenient`]：安装器沿用原行为，跳过越界路径与符号链接；
//! - [`extract_zip_strict`]：数据库下载使用，遇到越界路径 / 符号链接 / 超条目或
//!   超解压总大小直接整包拒绝（I4）。

use std::fs;
use std::io::{self, Read as _};
use std::path::Path;

use crate::error::{Error, Result};

/// 严格解压的上限参数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtractLimits {
    pub max_entries: usize,
    pub max_total_bytes: u64,
}

/// 数据库压缩包默认上限：与 ADR 0015 I4 一致（256 MiB 解压总量、2 万条目）。
pub const DATABASE_ARCHIVE_LIMITS: ExtractLimits = ExtractLimits {
    max_entries: 20_000,
    max_total_bytes: 256 * 1024 * 1024,
};

/// 宽松解压 ZIP，跳过越界路径与符号链接（zip slip 防护）。
pub fn extract_zip_lenient(zip_path: &Path, destination: &Path) -> Result<()> {
    let file = fs::File::open(zip_path).map_err(|error| Error::io(zip_path, error))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|error| Error::InvalidArchive {
        message: error.to_string(),
    })?;

    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| Error::InvalidArchive {
                message: error.to_string(),
            })?;

        // `enclosed_name` 会拒绝绝对路径与 `..`；不安全的条目直接跳过（与 Python 版一致）。
        let Some(relative) = entry.enclosed_name() else {
            continue;
        };
        let path = destination.join(relative);

        if entry.is_dir() {
            fs::create_dir_all(&path).map_err(|error| Error::io(&path, error))?;
            continue;
        }
        if !entry.is_file() {
            // 符号链接 / 设备文件：不解压，避免把目标目录变成越界写入口。
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| Error::io(parent, error))?;
        }
        let mut output = fs::File::create(&path).map_err(|error| Error::io(&path, error))?;
        io::copy(&mut entry, &mut output).map_err(|error| Error::io(&path, error))?;
    }
    Ok(())
}

/// 严格解压 ZIP：越界路径、符号链接 / 设备文件、超条目数或超解压总大小都整包拒绝。
pub fn extract_zip_strict(
    zip_path: &Path,
    destination: &Path,
    limits: &ExtractLimits,
) -> Result<()> {
    let file = fs::File::open(zip_path).map_err(|error| Error::io(zip_path, error))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|error| Error::InvalidArchive {
        message: error.to_string(),
    })?;
    if archive.len() > limits.max_entries {
        return Err(Error::InvalidArchive {
            message: format!("条目数 {} 超过上限 {}", archive.len(), limits.max_entries),
        });
    }

    let mut total: u64 = 0;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| Error::InvalidArchive {
                message: error.to_string(),
            })?;
        let Some(relative) = entry.enclosed_name() else {
            return Err(Error::InvalidArchive {
                message: format!("条目路径越界：{}", entry.name()),
            });
        };
        let path = destination.join(relative);

        if entry.is_dir() {
            fs::create_dir_all(&path).map_err(|error| Error::io(&path, error))?;
            continue;
        }
        // 符号链接 / 设备文件等非普通文件：严格策略整包拒绝。
        if let Some(mode) = entry.unix_mode() {
            let kind = mode & 0o170000;
            if kind != 0 && kind != 0o100000 {
                return Err(Error::InvalidArchive {
                    message: format!("不允许的条目类型：{}", entry.name()),
                });
            }
        }
        if !entry.is_file() {
            return Err(Error::InvalidArchive {
                message: format!("不允许的条目类型：{}", entry.name()),
            });
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| Error::io(parent, error))?;
        }
        let mut output = fs::File::create(&path).map_err(|error| Error::io(&path, error))?;
        let remaining = limits.max_total_bytes.saturating_sub(total);
        let mut limited = (&mut entry).take(remaining.saturating_add(1));
        let written =
            io::copy(&mut limited, &mut output).map_err(|error| Error::io(&path, error))?;
        total = total.saturating_add(written);
        if total > limits.max_total_bytes {
            return Err(Error::InvalidArchive {
                message: format!("解压总大小超过上限 {} 字节", limits.max_total_bytes),
            });
        }
    }
    Ok(())
}

/// 解压后的目录如果只有一个顶层子目录（GitHub ZIP 的 `<repo>-<branch>/` 包装），
/// 把它的内容提到 `root` 下并删掉空壳；其他形态保持不变。
pub fn unwrap_single_top_directory(root: &Path) -> Result<()> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(root).map_err(|error| Error::io(root, error))? {
        entries.push(entry.map_err(|error| Error::io(root, error))?);
    }
    if entries.len() != 1 {
        return Ok(());
    }
    let only = &entries[0];
    let file_type = only
        .file_type()
        .map_err(|error| Error::io(only.path(), error))?;
    if !file_type.is_dir() || only.file_name() == "__MACOSX" {
        return Ok(());
    }
    let wrapper = only.path();
    for child in fs::read_dir(&wrapper).map_err(|error| Error::io(&wrapper, error))? {
        let child = child.map_err(|error| Error::io(&wrapper, error))?;
        let from = child.path();
        let to = root.join(child.file_name());
        fs::rename(&from, &to).map_err(|error| Error::io(&from, error))?;
    }
    fs::remove_dir(&wrapper).map_err(|error| Error::io(&wrapper, error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-archive-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("时间")
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("建目录");
        dir
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = fs::File::create(path).expect("建 zip");
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in entries {
            writer.start_file(*name, options).expect("写 zip 条目");
            writer.write_all(bytes).expect("写条目内容");
        }
        writer.finish().expect("完成 zip");
    }

    #[test]
    fn strict_extracts_and_unwraps_single_top_directory() {
        let dir = temp_dir("strict");
        let zip_path = dir.join("db.zip");
        write_zip(
            &zip_path,
            &[
                ("Community-Rules-Database-main/communityRules.json", b"{}"),
                ("Community-Rules-Database-main/README.md", b"hi"),
            ],
        );
        let out = dir.join("out");
        fs::create_dir_all(&out).expect("建输出目录");
        extract_zip_strict(&zip_path, &out, &DATABASE_ARCHIVE_LIMITS).expect("严格解压");
        unwrap_single_top_directory(&out).expect("拆单层目录");
        assert!(out.join("communityRules.json").is_file());
        assert!(out.join("README.md").is_file());
        assert!(!out.join("Community-Rules-Database-main").exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn strict_rejects_zip_slip_and_oversized_entries() {
        let dir = temp_dir("reject");
        let zip_path = dir.join("evil.zip");
        write_zip(&zip_path, &[("../escape.txt", b"x")]);
        let out = dir.join("out");
        fs::create_dir_all(&out).expect("建输出目录");
        assert!(
            extract_zip_strict(&zip_path, &out, &DATABASE_ARCHIVE_LIMITS).is_err(),
            "越界路径应整包拒绝"
        );
        assert!(!dir.join("escape.txt").exists());

        let big_zip = dir.join("big.zip");
        write_zip(&big_zip, &[("a.txt", b"12345")]);
        let out2 = dir.join("out2");
        fs::create_dir_all(&out2).expect("建输出目录");
        let limits = ExtractLimits {
            max_entries: 10,
            max_total_bytes: 3,
        };
        assert!(extract_zip_strict(&big_zip, &out2, &limits).is_err());

        let many_zip = dir.join("many.zip");
        write_zip(&many_zip, &[("a.txt", b"1"), ("b.txt", b"2")]);
        let out3 = dir.join("out3");
        fs::create_dir_all(&out3).expect("建输出目录");
        let limits = ExtractLimits {
            max_entries: 1,
            max_total_bytes: 100,
        };
        assert!(extract_zip_strict(&many_zip, &out3, &limits).is_err());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn strict_rejects_symlink_entries() {
        let dir = temp_dir("symlink");
        let zip_path = dir.join("symlink.zip");
        {
            let file = fs::File::create(&zip_path).expect("建 zip");
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            writer
                .add_symlink("link.txt", "/etc/passwd", options)
                .expect("写符号链接条目");
            writer.finish().expect("完成 zip");
        }
        let out = dir.join("out");
        fs::create_dir_all(&out).expect("建输出目录");
        let error = extract_zip_strict(&zip_path, &out, &DATABASE_ARCHIVE_LIMITS)
            .expect_err("符号链接应整包拒绝");
        assert!(error.to_string().contains("不允许的条目类型"), "{error}");
        assert!(!out.join("link.txt").exists());
        // 安装器的宽松策略保持原行为：跳过符号链接，不报错。
        extract_zip_lenient(&zip_path, &out).expect("宽松解压跳过符号链接");
        assert!(!out.join("link.txt").exists());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn lenient_skips_zip_slip_entries() {
        let dir = temp_dir("lenient");
        let zip_path = dir.join("mixed.zip");
        write_zip(&zip_path, &[("../escape.txt", b"x"), ("ok.txt", b"ok")]);
        let out = dir.join("out");
        fs::create_dir_all(&out).expect("建输出目录");
        extract_zip_lenient(&zip_path, &out).expect("宽松解压");
        assert!(out.join("ok.txt").is_file());
        assert!(!dir.join("escape.txt").exists());
        fs::remove_dir_all(&dir).ok();
    }
}
