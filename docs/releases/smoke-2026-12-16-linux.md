# Linux 冒烟记录（2026-12-16，部分）

> 口径：同一份冒烟清单（[smoke-checklist.md](smoke-checklist.md)）在 Linux 的首份记录。本机为 WSL2
> Ubuntu 26.04（ext4，WebKitGTK 2.52.6，Xvfb 虚拟显示），**不是独立 Linux 桌面**；本次只覆盖
> 「deb 产物 + Linux clippy + CLI 排序 + 无头 GUI 启动」，六项桌面交互冒烟未完成。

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
  桌面启动项；macOS 无环境，记录未做。