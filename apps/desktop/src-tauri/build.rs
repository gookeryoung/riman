fn main() {
    copy_steam_api_dll();
    tauri_build::build()
}

/// Windows 构建把随包的 `steam_api64.dll` 拷到产物目录（与 exe 同目录，ADR 0024）：
/// 链接了 Steamworks 的桌面壳 / 一次性子进程启动时由系统加载器按 exe 目录查找。
fn copy_steam_api_dll() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") else {
        return;
    };
    let Ok(out_dir) = std::env::var("OUT_DIR") else {
        return;
    };
    let source =
        std::path::PathBuf::from(&manifest).join("../../../packaging/windows/steam_api64.dll");
    println!("cargo:rerun-if-changed={}", source.display());
    // OUT_DIR = <target>/<profile>/build/<pkg>-<hash>/out
    let Some(profile_dir) = std::path::PathBuf::from(out_dir)
        .ancestors()
        .nth(3)
        .map(std::path::Path::to_path_buf)
    else {
        return;
    };
    let destination = profile_dir.join("steam_api64.dll");
    // 进程运行时会锁住已加载的 DLL；内容一致就跳过，避免 dev 期间无谓重写。
    if std::fs::read(&destination).ok() == std::fs::read(&source).ok() {
        return;
    }
    if let Err(error) = std::fs::copy(&source, &destination) {
        println!(
            "cargo:warning=复制 steam_api64.dll 到 {} 失败：{error}",
            destination.display()
        );
    }
}
