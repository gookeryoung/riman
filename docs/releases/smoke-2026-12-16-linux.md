# Linux 冒烟记录（2026-12-16）

> 口径：同一份冒烟清单（[smoke-checklist.md](smoke-checklist.md)）在 Linux 的记录。前 1–3 节为 WSL2
> Ubuntu 26.04 的预检记录（**不是独立 Linux 桌面**）；第 4 节为 `v0.1.0` tag 在 WSL2 Ubuntu 24.04 的
> 收官复测：补出 AppImage 并完成两平台 Linux 产物上传。六项桌面交互冒烟仍未在独立 Linux 桌面完成。

## 1. 代码与产物

- 源码：`main` 当前工作树（含 `5dd2a99` 规则库接入排序修复，以及本轮的 Linux `dead_code` 修复）。
  构建在 `/root/rimsort-build`（ext4 副本，避开 `/mnt/f` 的 9p 文件系统）。
- 修复：`crates/integrations/src/autodetect.rs` 的 `parse_reg_install_path` 只在 `#[cfg(windows)]` 的
  `steam_roots_from_registry` 中调用，Linux 下会报 `function is never used`；`cargo clippy -D warnings`
  会因此失败。改为 `#[cfg(any(windows, test))]` 后，Linux 上
  `cargo clippy --workspace --all-targets -- -D warnings` 通过（12.8 s）。
- `npm run tauri build -- --bundles deb` 成功：`RimSort_0.1.0_amd64.deb` 7,258,060 B（6.92 MiB），
  已复制到 `dist/RimSort-0.1.0-linux-x64.deb`（SHA-256 前缀 `CEBC6AF8`；`dist/` 不入库）。
- AppImage 仍未本地出包：打包需现下 `linuxdeploy`，本机到 GitHub 不通，留给 `release.yml` 验证。

## 2. CLI 排序（合成 2000 模组，ext4）

把 `F:\DevCache\rimsort-smoke\synth-2000` 拷到 WSL ext4 `/root/rimsort-smoke`，用本轮构建的
release `rimsort` 跑 `rimsort sort --mods game/Mods --config config/ModsConfig.xml --time` 三次：

- 排序计时：22.6 / 22.3 / 21.4 ms（中位数 **22.3 ms**，≤ 300 ms 预算）；
- 含扫描与打印的进程墙钟：41 / 41 / 39 ms；输出 2000 行。

## 3. GUI 启动（Xvfb，无真实桌面交互）

- 环境：`env -u WAYLAND_DISPLAY`、`GDK_BACKEND=x11`、`WEBKIT_DISABLE_COMPOSITING_MODE=1`、
  `xvfb-run -a -s "-screen 0 1280x800x24"`；`RIMSORT_HOME=/root/rimsort-smoke/home`，settings 的
  实例路径指向 ext4 上的合成夹具。
- 结果（重建后的 release 桌面壳）：进程存活，X 窗口树出现
  `0x200004 "RimSort": ("rimsort-desktop" "Rimsort-desktop") 1280x800+0+0`，
  日志 `info: 扫描到 2000 个模组，激活 2000 个`；Mesa / WebKitGTK 的渲染警告不影响启动，无崩溃。
- 未做：真实桌面环境（非 Xvfb）首屏渲染与点击、冷启动计时、六项清单的 GUI 交互、安装 deb 后的
  桌面启动项。

## 4. v0.1.0 tag 收官复测（WSL2 Ubuntu 24.04，2026-12-16）

- 源码：`git archive v0.1.0`（`9ea065d`）解压到 WSL ext4 `/root/rimsort-rs`；工具链 Node 22.24.0、
  Rust 1.100.0（rsproxy 镜像）、Ubuntu 24.04 系统依赖（WebKitGTK 2.52.6）。
- deb：`npm run tauri build -- --bundles deb` 成功，`RimSort_0.1.0_amd64.deb` 8,492,048 B（8.10 MiB），
  `dpkg-deb -I` 显示 `Package: rim-sort`、`Version: 0.1.0`、`Depends: libwebkit2gtk-4.1-0, libgtk-3-0`；
  复制为 `dist/RimSort-0.1.0-linux-x64.deb`（SHA-256 `f535ffdec1fb94029a03a60d354351ff7f54d7c03eed788bef16012a10e1e495`）。
- AppImage：Tauri CLI 2.13.1 / tauri-bundler 2.11.1 默认 `linuxdeploy --plugin gtk --output appimage`
  会把 WebKitGTK、JavaScriptCore、ICU 一起打包，产物 `RimSort_0.1.0_amd64.AppImage` 82.52 MiB，**超出
  H1 的 35 MB**；仓库口径 Linux 依赖系统 WebKitGTK，故从 Tauri 生成的 `RimSort.AppDir` 中移除
  `libwebkit2gtk-4.1.so*`、`libjavascriptcoregtk-4.1.so*`、`libicu*.so*`、`usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/`
  与 WebKit / JavaScriptCore typelib 后，用同一 `linuxdeploy-plugin-appimage`（appimagetool）重打：
  `RimSort-0.1.0-linux-x64.AppImage` 32,082,424 B（30.6 MiB，≤ 35 MB 预算；SHA-256
  `772946e451802adbfffd49ed78ab47e229e0635b7c7be0fadf5a9d571b1d3fb0`）。
  注：Tauri 打包工具经 `gh-proxy.com` 预置到 `~/.cache/tauri`（本机直连 GitHub 不通）；`scripts/package.mjs`
  尚未内置该裁剪步骤，Linux 自动出包前需补齐。
- CLI 排序（合成 2000 模组，ext4）：`rimsort sort --mods ... --config ... --time` 三次
  20.2 / 20.5 / 21.3 ms（中位数 **20.5 ms**，≤ 300 ms 预算），输出 2000 行。
- GUI 启动（Xvfb 1280x800，无真实桌面交互）：AppImage（`--appimage-extract-and-run`）与 deb 解包后的
  `/usr/bin/rimsort-desktop` 均进程存活，X11 窗口树出现 `0x200003 'RimSort' 1280x800+0+0`，日志
  `info: 扫描到 2000 个模组，激活 2000 个`；AppImage 额外有 `GStreamer element appsink not found`
  警告不影响启动；截图中文标签因最小化环境缺 CJK 字体显示为方框，非应用崩溃。
- 上传：以上 deb / AppImage 已挂到 CNB Release `v0.1.0`（与 Windows 两个产物共 4 个附件）。
- 未做：真实 Linux 桌面（非 Xvfb）六项清单、冷启动计时、真实桌面安装 deb 后的启动项与字体验证。

> 2026-12-17 补齐：`scripts/package.mjs` 已内置上述 AppImage 裁剪与重打（不再需要手工从 `RimSort.AppDir` 删库；
> 裁剪/重打阶段不联网），桌面壳独立 Cargo 项目加 `[profile.release] strip = "symbols"`，并修复 Linux 专属
> `availability.rs::run_status` 编译错误；WSL2 Ubuntu 26.04 复跑 `node scripts/package.mjs` 得 AppImage
> 36,325,880 B（34.6 MiB，≤ 35 MB）/ deb 8,574,516 B，AppImage 在 Xvfb 下扫描 2000 模组存活。