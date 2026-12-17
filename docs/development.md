# 开发环境与命令

本文件只讲「怎么把仓库跑起来、怎么验证」。规则见 `AGENTS.md`，决策见 `docs/adr/`，现状见 `docs/specs/`。

## 1. 工具链

| 工具 | 版本 | 说明 |
|---|---|---|
| Rust | 1.100.0（`rust-toolchain.toml` 固定） | MSRV 1.90（H17） |
| Node | 22.x | 前端与文档门禁脚本 |
| Git for Windows | 2.40+ | Windows 上 make 会显式找 `C:\Program Files\Git\bin\bash.exe` |
| GNU Make | 3.81+ | 只做目标映射 |
| WebView2 | 系统自带（Win10/11） | Tauri 运行时依赖 |

Linux 额外依赖（与 `.ide/Dockerfile` 保持一致）：
`libwebkit2gtk-4.1-dev`、`libayatana-appindicator3-dev`、`librsvg2-dev`、`patchelf`、`libxdo-dev`、`libssl-dev`。

首次初始化：

```bash
git init -b main        # 如尚未初始化
make hooks              # 安装提交钩子
make doctor             # 检查工具链
make preflight          # 环境 + 脏工作区 + 快速门禁
```

## 2. 命令

| 命令 | 用途 | 何时跑 |
|---|---|---|
| `make help` | 目标清单 | — |
| `make doctor` | 工具链体检 | 换机 / CI 异常 |
| `make preflight` | 开工体检 | 每次开工 |
| `make check-fast` | 文档 + 约束 + ADR + 依赖方向 + fmt + clippy | 每轮改完 |
| `make check` | `check-fast` + `cargo test --workspace` | 提交前 |
| `make ui` | 前端类型检查 + 构建 | 改前端 |
| `make dev` | 桌面开发模式（tauri dev） | 调界面 |
| `make b` | 直接 `tauri build`（调试单个平台） | 出产物 |
| `make dist` | 按交付矩阵打包并归集到 `dist/`（`DRY=1` 只打印计划） | 出正式产物 |
| `make version` | 打印版本并校验各落点一致 | 发版前 |
| `make bump` | 升版并同步落点：`make bump V=X.Y.Z` | 发版 |
| `make scripts-test` | 治理脚本单测 | 改 `scripts/` |
| `make bench` | 跑性能基准，结果写 `target/bench/*.json` | 改 `crates/core` 性能敏感路径（见 [基准口径](benchmarks/README.md)） |
| `make bench-check` | 基准 + 与 `docs/benchmarks/baseline.json` 比（退化 > 20% 失败） | 发版前 |
| `make adr` | 只读查看 ADR 阶段 | 找决策 |
| `make doc-lint` | 文档门禁 | 改文档 |

工作区尚未建立时（没有 `Cargo.toml`），Rust 步骤会打印 `skip`，文档门禁照常执行。

## 3. 门禁分层

| 级别 | 范围 | 必跑 |
|---|---|---|
| L0 | 仅 `*.md` | `make doc-lint` + `make constraint-check` + `make adr-check` |
| L1 | `Makefile`、`scripts/`、`.github/`、`.ide/`、`Cargo.lock`、前端配置 | `make check-fast` |
| L2 | `crates/`、`apps/` | `make check`；动前端加 `make ui` |

门禁红的唯一处理方式是修根因：不加 `#[ignore]`、不注释断言、不放宽阈值、不用 `--no-verify`（H15）。

## 4. 目录

```text
rimsort-rs/
├── AGENTS.md              # agent 与开发者规则
├── .agents/skills/        # 五个角色卡
├── .pi/                   # Pi 项目级配置与提示
├── .cargo/                # cargo 配置（默认空，镜像按需开启）
├── .github/workflows/     # CI（GitHub）
├── .cnb.yml               # CI（CNB 云原生构建）
├── .ide/Dockerfile        # 容器 / 云开发镜像
├── crates/                # Rust 工作区（P0 起）
├── apps/desktop/          # Svelte + Tauri（P2 起）
├── packaging/             # 随包脚本与安装器资产（便携包说明、图标源）
├── scripts/               # make.sh 与门禁脚本
└── docs/                  # adr / specs / 指南
```

## 5. 运行时配置

| 变量 | 作用 | 默认 |
|---|---|---|
| `RIMSORT_HOME` | 数据根目录（显式根，不做旧根探测与迁移） | 默认根 `~/.rimsort-rs`（见 S0002、ADR 0014） |
| `RIMSORT_DEV` | `1` 时数据根为 `./data`（不做旧根探测与迁移） | 空 |
| `RIMSORT_PORT` | `rimsort serve` 端口 | `0`（系统分配） |
| `RIMSORT_STEAMCMD` | SteamCMD 可执行文件或安装目录（`rimsort serve` / 桌面壳；`--steamcmd` 优先） | 空（走自动识别 / 托管目录 / `settings.json` 的 `steamcmd_path`） |
| `RIMSORT_TODDS` | TODDS 可执行文件或安装目录（`rimsort serve` / 桌面壳；`--todds` 优先） | 空（走自动识别 / `settings.json` 的 `todds_path`） |
| `RIMSORT_GITHUB_TOKEN` | GitHub token | 空 |
| `RUST_LOG` | 日志过滤 | `info` |

配置优先级：CLI 参数 > 环境变量 > `settings.json` > 内置默认。

## 6. 数据与调试

- 开发数据：`RIMSORT_DEV=1` 时写 `./data`，该目录已被 `.gitignore` 忽略；默认数据根为 `~/.rimsort-rs`（Windows `%USERPROFILE%\.rimsort-rs`，ADR 0014）。
- 测试隔离：所有测试用临时目录作为 `RIMSORT_HOME`（H14），禁止读写真实用户目录（含旧根 `%LOCALAPPDATA%\RimSort`）。
- 旧数据迁移：默认根首次启动检测到平台旧目录时进入 `migration_required`，桌面端显示全屏向导；CLI 用 `rimsort data status` / `rimsort data migrate --from <旧根> [--mode full|config] [--yes]`，其余子命令退出码 4。迁移只读复制旧根，不改动、不删除旧数据。
- 日志：`<数据根>/logs/` 下按天滚动；调试日志由 `debug_logging_enabled` 打开。
- 只读模式：设置迁移失败时进入只读模式，写操作按钮禁用，顶部横幅给出原因与备份路径。

## 7. 前端开发

```bash
cd apps/desktop
npm ci
npm run dev          # 仅前端，配合 rimsort serve 的固定端口
npm run check        # svelte-check
npm run tauri dev    # 或直接用 make dev
```

浏览器模式（独立 server 托管 `make ui` 的构建产物）：

```bash
make ui
cargo run -p rimsort-cli -- serve --instance Default --open
# 或指定构建产物目录 / 自定义端口：serve --static-dir apps/desktop/dist --port 8765 --open
```

约定：不引入组件库（H2）；新增端点先加 `src/lib/types.ts`；所有请求走 `src/lib/api.ts`。

Steamworks（ADR 0024）：Windows 桌面壳在 `apps/desktop/src-tauri/Cargo.toml` 用
`cfg(target_os = "windows")` 目标依赖默认启用 `rimsort-server/steamworks`，Linux / macOS 桌面不启用；
`main.rs` 在启动 Tauri 前分流隐藏子命令 `steamworks-worker <action> [pfid...]`，所以订阅等一次性子进程
用当前 exe 即可。`packaging/windows/steam_api64.dll`（来自 `steamworks-sys 0.13.0`）由
`src-tauri/build.rs` 复制到 Cargo profile 目录、由 `tauri.windows.conf.json` 随安装包安装到 exe 旁。
单独构建 CLI 验证时用 `cargo build -p rimsort-cli --features steamworks`（`crates/cli/build.rs` 在 Windows
启用 feature 时同样复制 DLL），然后 `rimsort.exe steamworks-worker probe` 应输出
`RIMSORT_STEAMWORKS_RESULT {"ok":true,...}`；`tauri dev` 运行中会锁住 `target/debug` 的 DLL，验证桌面壳
改动可用 `cargo check --release --manifest-path apps/desktop/src-tauri/Cargo.toml` 避免文件占用。

## 8. 打包与版本

版本号只有一处真源：仓库根目录的 `VERSION`。

- `make version`：打印版本，并校验 `Cargo.toml`、`apps/desktop/package.json`、
  `apps/desktop/src-tauri/tauri.conf.json` 与 `VERSION` 一致；不一致退出 1（已并入 `make check-fast`）。
- `make bump V=X.Y.Z`：先改 `VERSION`，再同步上述落点；只由发布角色执行。

打包统一走 `make dist`，平台取自运行环境，产物归集到 `dist/`：

| 平台 | bundler | 产物名 |
|---|---|---|
| Windows | `nsis` | `RimSort-<版本>-windows-<arch>-setup.exe` + `-portable.zip` |
| Linux | `appimage,deb` | `RimSort-<版本>-linux-<arch>.AppImage` / `.deb` |

- `make dist DRY=1` 只打印计划（版本 / bundler / 产物名 / 预算），桌面壳还没建立时也能校验交付矩阵；
  CI 对 Windows / Linux 两平台各跑一遍。
- 体积按 H1 判定：Windows 安装包 > 25 MB 或 AppImage > 35 MB，脚本直接失败，不发版。
- 实测体积记录到 `docs/specs/0005-migration-roadmap.md` §8。
- 便携包不是裸 zip：脚本先拼 staging 目录（exe + `resources/` + `packaging/windows/portable/README.txt`
  + `steam_api64.dll`（Windows 桌面默认编译 Steamworks 的运行库，ADR 0024）+ 根 `LICENSE.md` 拷成的 `LICENSE.txt`）再压缩；随包文件的边界见 `packaging/README.md`。
- Windows 安装包（NSIS）的 `bundle.windows.nsis.installMode` 固定为 `perMachine`：装到
  `%ProgramFiles%\RimSort`，需要管理员权限。不能改回 Tauri 默认的 `currentUser`——它装进
  `$LOCALAPPDATA\RimSort`，那里仍是 Python 版 / 旧版的数据目录（默认数据根已改为
  `%USERPROFILE%\.rimsort-rs`，旧目录作为只读迁移来源，见 S0002 §1、ADR 0014）；不想装安装包的用户用便携 zip。
- 产物目录按 `cargo metadata` 返回的真实 `target_directory` 定位：本仓 `.cargo/config.toml` 把
  `CARGO_TARGET_DIR` 指到工作区外（`F:\DevCache\cargo-target`），写死 `apps/desktop/src-tauri/target`
  会「构建成功但脚本找不到包」。
- Windows 实测（0.1.0，2026-12-16 修正后）：NSIS 安装包 4.7 MB、便携 zip 6.3 MB（zip 内是 17.9 MB 的
  `rimsort-desktop.exe`；早先的 1.4 MB 包误把 CLI 的 `rimsort.exe` 当成桌面壳打了进去）。
- Linux AppImage 不随包携带 WebKitGTK / JavaScriptCore / ICU（§1：Linux 依赖系统 WebKitGTK）。
  Tauri 的 linuxdeploy 默认会把它们打进 AppDir（0.1.0 实测 82.5–88 MiB，超 35 MB 预算）：`scripts/package.mjs`
  在 Tauri 打包后解包 AppImage，删除 `libwebkit2gtk-4.1.so*`、`libjavascriptcoregtk-4.1.so*`、`libicu*.so*`、
  `webkit2gtk-4.1/` 目录与 WebKit / JavaScriptCore typelib，再复用原 AppImage 的 runtime 段、
  用 Tauri 缓存 `linuxdeploy-plugin-appimage` 自带的 appimagetool 重打（不再联网下载 runtime；`APPIMAGETOOL`
  可覆盖，回退到 linuxdeploy 自带工具时需要系统 `desktop-file-validate` 与 `mksquashfs`），最后照常做 H1 体积判定。
  桌面壳独立 Cargo 项目的 `[profile.release] strip = "symbols"` 去掉约 8 MB 符号表，避免超预算。
- Linux 由 `release.yml` 在 tag 时构建，本机不出 Linux 产物（WSL2 Ubuntu 可复跑 `node scripts/package.mjs` 验证）。

性能基准与回归门禁（ADR 0009 D7）的入口、口径与基线维护见
[`docs/benchmarks/README.md`](benchmarks/README.md)：`make bench` 记录、`make bench-check` 与基线比对，
CI 的 `bench` 作业跑同一组命令。

## 9. 常见问题

| 现象 | 原因 | 处理 |
|---|---|---|
| `make` 目标无输出、直接成功 | PATH 里的 bash 是 Gow / WSL 存根 | Makefile 已优先定位 Git for Windows 的 bash，仍失败时手动设 `BASH_BIN` |
| `cargo` 报工具链版本不符 | 未按 `rust-toolchain.toml` 安装 | `rustup toolchain install 1.100.0` |
| 前端页面白屏 | 内嵌 server 未起或 token 未注入 | 看日志 `server listening on 127.0.0.1:<port>`；`make dev` 重试 |
| Linux 启动报 WebKit 缺失 | 缺系统库 | 按 §1 安装依赖 |
| 提交被钩子拦下 | 文档 / 格式问题 | 按提示修根因，不要 `--no-verify` |

## 10. 仓库骨架的来源与取舍

本仓的工程骨架（agent 规则、角色卡、Pi 配置、门禁脚本、文档治理）迁移自 Speeda 仓库的模板，
按 RimSort 的口径改写：

| 类别 | 处理 |
|---|---|
| `AGENTS.md`、`.agents/skills/`、`.pi/` | 直接迁移，规则与路径改为本仓 |
| `Makefile`、`scripts/make.sh`、`scripts/check-*.mjs`、`hooks/pre-commit` | 迁移并重写：去掉 Speeda 的业务目标（引擎包、模型、OCI 发布），保留治理与门禁 |
| `.gitignore`、`.gitattributes`、`.cargo/`、`rust-toolchain.toml` | 迁移并按本仓技术栈调整 |
| `.github/workflows/` | 迁移为 `ci.yml`：文档门禁 + 有条件启用的 Rust 作业 |
| `.ide/Dockerfile` | 迁移并补 Tauri 的 Linux 系统库 |
| `.cnb.yml` | **已按本仓门禁新建**：治理 / Rust / 前端三段，工作区未建立时跳过对应段；与 `.github/workflows/ci.yml` 同一组口径 |
| `docs/CONSTRAINTS.md`、`docs/adr/`、`docs/specs/` 结构 | 迁移模板，内容按本仓重写 |

## 11. CI

两个远端跑同一组门禁，口径只维护一份（`scripts/check-*.mjs` + `Makefile`）：

| 平台 | 配置 | 作业 |
|---|---|---|
| GitHub Actions | `.github/workflows/ci.yml` | `docs`（治理）、`scripts`（版本号 / 脚本单测 / Windows / Linux 打包计划）、`rust`（`Cargo.toml` 存在时启用）、`bench`（基准 + 回归比对） |
| CNB 云原生构建 | `.cnb.yml` | `governance`、`scripts`、`rust`（无工作区时跳过）、`ui`（无 `apps/desktop` 时跳过） |

- 触发：`main` 的 push 与 `pull_request`；CNB 的构建记录在仓库「云原生构建」页。
- tag 构建走 `.github/workflows/release.yml`：先校验 tag 与 `VERSION` 一致，再跑 `make check` / `make ui`，
  然后 Windows / Linux 两平台矩阵打包并上传 artifact；**不自动创建 GitHub Release**（签名与发布由人执行，ADR 0009 D6）。
- 不在 CI 里加重试、`--no-verify` 或条件跳过绕过失败：红了修根因（`AGENTS.md` §3.2）。
- `target`、cargo registry 走 CNB 卷缓存；`Cargo.lock` 提交后 `build` 阶段才可复现。