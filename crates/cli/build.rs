//! CLI 构建脚本：Windows 下启用 `steamworks` feature 时把随包的 `steam_api64.dll`
//! 拷到产物目录（与 `rimsort.exe` 同目录，ADR 0024）。
//! 未启用 feature 时不拷贝，也不影响 `cargo test --workspace` 的默认构建。

fn main() {
    if std::env::var_os("CARGO_FEATURE_STEAMWORKS").is_none() {
        return;
    }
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
        std::path::PathBuf::from(&manifest).join("../../packaging/windows/steam_api64.dll");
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
