//! 落盘基础设施：原子写（H9、ADR 0001 I2）。
//!
//! 所有 JSON / XML 写的统一入口。实现是「同目录临时文件 + rename」：
//! rename 在同一分区上是原子的，失败时旧文件保持完整，也不会留下半写文件。

use std::fs::{self, File};
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{CoreError, CoreResult};

/// 同一进程内并发写同一目标时，临时文件名不能撞：用自增序号区分。
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 原子写：内容先落到同目录临时文件，落盘后再替换目标文件。
pub fn atomic_write(path: &Path, bytes: &[u8]) -> CoreResult<()> {
    atomic_write_with(path, |file| file.write_all(bytes))
}

/// 流式原子写：把「怎么生成内容」交给调用方，其余步骤（临时文件 / fsync / rename）不变。
///
/// 大库（ADR 0004 P2）不能先拼出整份字节再写，否则内存会翻倍；闭包直接往临时文件里写，
/// 失败时临时文件被删除，目标文件保持原样。
pub fn atomic_write_with<F>(path: &Path, write: F) -> CoreResult<()>
where
    F: FnOnce(&mut File) -> std::io::Result<()>,
{
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| CoreError::io(parent, e))?;

    let file_name = path
        .file_name()
        .ok_or_else(|| CoreError::io(path, std::io::Error::from(std::io::ErrorKind::InvalidInput)))?
        .to_string_lossy()
        .into_owned();
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));

    let write_tmp = || -> std::io::Result<()> {
        let mut file = File::create(&tmp)?;
        write(&mut file)?;
        file.sync_all()
    };

    if let Err(source) = write_tmp() {
        let _ = fs::remove_file(&tmp);
        return Err(CoreError::io(&tmp, source));
    }

    if let Err(source) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(CoreError::io(path, source));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rimsort-fs-{tag}-{}-{}",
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
    fn writes_new_file_and_replaces_existing() {
        let dir = temp_dir("atomic");
        let target = dir.join("settings.json");

        atomic_write(&target, b"{\"a\":1}").expect("首次写");
        assert_eq!(std::fs::read(&target).expect("读回"), b"{\"a\":1}");

        atomic_write(&target, b"{\"a\":2}").expect("覆盖写");
        assert_eq!(std::fs::read(&target).expect("读回"), b"{\"a\":2}");

        // 不留临时文件。
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .expect("列目录")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "残留临时文件：{leftovers:?}");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn creates_missing_parent_directories() {
        let dir = temp_dir("mkdir");
        let target = dir.join("dbs").join("steamDB.json");
        atomic_write(&target, b"{}").expect("建父目录并写");
        assert!(target.is_file());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 多线程同时写同一目标：每次都要成功，最终内容必须是某一次完整结果，不能是残片。
    #[test]
    fn concurrent_writes_do_not_collide_on_temp_file() {
        let dir = temp_dir("concurrent");
        let target = dir.join("settings.json");
        let payloads: Vec<Vec<u8>> = (0..8)
            .map(|index| format!("{{\"n\":{index},\"pad\":\"{}\"}}", "x".repeat(4096)).into_bytes())
            .collect();

        std::thread::scope(|scope| {
            for payload in &payloads {
                let target = target.clone();
                scope.spawn(move || atomic_write(&target, payload).expect("并发写不应失败"));
            }
        });

        let written = std::fs::read(&target).expect("读回");
        assert!(
            payloads.contains(&written),
            "最终内容必须是某一次完整写入，不能是交错残片"
        );

        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .expect("列目录")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "残留临时文件：{leftovers:?}");

        std::fs::remove_dir_all(&dir).ok();
    }
}
