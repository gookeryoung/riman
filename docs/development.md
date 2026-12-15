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
| `make check-fast` | 文档 + 约束 + ADR + fmt + clippy | 每轮改完 |
| `make check` | `check-fast` + `cargo test --workspace` | 提交前 |
| `make ui` | 前端类型检查 + 构建 | 改前端 |
| `make dev` | 桌面开发模式（tauri dev） | 调界面 |
| `make b` | 打包安装包 | 出产物 |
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
├── packaging/             # 随包脚本与安装器资产（P5 起）
├── scripts/               # make.sh 与门禁脚本
└── docs/                  # adr / specs / 指南
```

## 5. 运行时配置

| 变量 | 作用 | 默认 |
|---|---|---|
| `RIMSORT_HOME` | 数据根目录 | 平台标准目录（见 S0002） |
| `RIMSORT_DEV` | `1` 时数据根为 `./data` | 空 |
| `RIMSORT_PORT` | `rimsort serve` 端口 | `0`（系统分配） |
| `RIMSORT_GITHUB_TOKEN` | GitHub token | 空 |
| `RUST_LOG` | 日志过滤 | `info` |

配置优先级：CLI 参数 > 环境变量 > `settings.json` > 内置默认。

## 6. 数据与调试

- 开发数据：`RIMSORT_DEV=1` 时写 `./data`，该目录已被 `.gitignore` 忽略。
- 测试隔离：所有测试用临时目录作为 `RIMSORT_HOME`（H14），禁止读写真实用户目录。
- 日志：`logs/` 下按天滚动；调试日志由 `debug_logging_enabled` 打开。
- 只读模式：设置迁移失败时进入只读模式，写操作按钮禁用，顶部横幅给出原因与备份路径。

## 7. 前端开发

```bash
cd apps/desktop
npm ci
npm run dev          # 仅前端，配合 rimsort serve 的固定端口
npm run check        # svelte-check
npm run tauri dev    # 或直接用 make dev
```

约定：不引入组件库（H2）；新增端点先加 `src/lib/types.ts`；所有请求走 `src/lib/api.ts`。

## 8. 打包

| 平台 | 目标 | 产物 |
|---|---|---|
| Windows | `npm run tauri build -- --bundles nsis` | `.exe` 安装包 + 便携 zip |
| Linux | `npm run tauri build -- --bundles appimage,deb` | `.AppImage` / `.deb` |
| macOS | `npm run tauri build -- --bundles dmg` | `.dmg`（x64 / arm64） |

体积预算见 H1；打包后必须记录实际体积到 `docs/specs/0005-migration-roadmap.md` §8。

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
| GitHub Actions | `.github/workflows/ci.yml` | `docs`（治理）、`rust`（`Cargo.toml` 存在时启用） |
| CNB 云原生构建 | `.cnb.yml` | `governance`（node:22）、`rust`（rust:1.100.0，无工作区时跳过）、`ui`（无 `apps/desktop` 时跳过） |

- 触发：`main` 的 push 与 `pull_request`；CNB 的构建记录在仓库「云原生构建」页。
- 不在 CI 里加重试、`--no-verify` 或条件跳过绕过失败：红了修根因（`AGENTS.md` §3.2）。
- `target`、cargo registry 走 CNB 卷缓存；`Cargo.lock` 提交后 `build` 阶段才可复现。