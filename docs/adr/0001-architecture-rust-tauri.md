# ADR 0001: 用 Rust 工作区 + Tauri 2 重建 RimSort，并保留本地 HTTP 面

Status: Proposed
Date: 2026-12-15
Related: `docs/specs/0001-architecture.md`、ADR 0002、ADR 0007、ADR 0009；Python 原版 `app/__main__.py`、`app/controllers/`

## 背景

Python 版 RimSort 是单进程 PySide6 应用，领域逻辑与 Qt 控件、单例、信号槽深度耦合：

- `app/sort/topo_sort.py:8` 让领域排序模块直接导入 `app.views.dialogue.show_warning`，排序无法在无 GUI 环境复用；
- `app/models/settings.py:35` 的 `Settings` 继承 `QObject`，配置模型离不开 Qt 事件循环；
- `app/services/instance_service.py:10` 的服务层直接导入 `QMessageBox` / `QInputDialog`；
- `app/sort/mod_sorting.py` 的排序辅助函数依赖 `MetadataController.instance()` 单例。

这些耦合的代价是可测性与可复用性：`app/` 下约 5.3 万行 Python 中，真正能脱离 Qt 跑单测的比例不高，
DB Builder 只能靠 `app/utils/db_builder_core.py` 二次抽取得以在 CLI 复用。
分发侧依赖 Nuitka 打包 Python 运行时与 Qt，安装包体积和冷启动都受制于解释器初始化。

用 Rust + Tauri 重写的目标是**行为保真 + 分发变轻 + 领域可测**，不是重做产品：
用户可见的排序规则、数据库格式、目录布局必须与 Python 版一致（H7 / H8 / H10）。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 总体形态 | Rust workspace + Tauri 2 桌面壳 + 本地 HTTP API + Svelte 前端 | 领域可测、界面可独立开发、CLI 与桌面共用一套 API | ① 纯 Tauri IPC：无 headless 与 HTTP E2E 面，CLI 无法复用；② 继续 Python + Qt：体积与启动目标不达成；③ Electron：比 Tauri 多一个 Chromium 运行时，违反 H1 | `apps/desktop/src-tauri/`、`crates/server/` |
| D2 | 分层与 crate 切分 | `core`（领域 + 存储）/ `integrations`（网络与外部进程）/ `server`（HTTP + SSE）/ `cli` / `apps/desktop` | 依赖方向单一，编译边界与测试边界一致 | ① 单 crate：依赖倒挂无法用编译器拦截；② 按功能切 10+ crate（mods / sort / db / steam…）：维护成本高于收益，跨 crate 改动频繁 | `crates/core`、`crates/integrations`、`crates/server`、`crates/cli` |
| D3 | 桌面与 API 的关系 | server 内嵌在桌面进程内，绑 `127.0.0.1:0`（系统分配端口），启动时生成一次性 token；webview 通过注入的 base URL 访问 | 窗口与 API 同生共死，无残留端口；token 防本机其他进程误调 | ① 固定端口：冲突与占用；② Unix socket：Windows 不支持且 fetch 不能用；③ 只开 IPC：见 D1 | `crates/server/src/lib.rs`、`apps/desktop/src-tauri/src/main.rs` |
| D4 | 状态管理 | 单一 `AppState`（`Arc<RwLock<..>>` + `broadcast` 事件总线）；写操作只经 core 的用例函数 | 避免多个面板各持副本导致状态分叉 | 每个面板自持状态 + 事件回灌：竞态与重复刷新难排查 | `crates/server/src/state.rs` |
| D5 | 错误模型 | core 用 `thiserror` 定义领域错误；server 映射为 `{code, message, details}`；`anyhow` 只用于 integrations / cli 边界 | UI 需要按错误码分支（如「循环依赖」要展示环） | 全链路 `anyhow`：无法按类型分支，错误文案与 UI 行为绑死 | `crates/core/src/error.rs`、`crates/server/src/error.rs` |
| D6 | 依赖方向 | `core ← integrations ← server ← {cli, desktop}`；反向依赖由门禁脚本拦截 | H4 / H5 的机器可判定口径 | 靠 review 记忆：一定会漂 | `scripts/check-deps.mjs`、各 `Cargo.toml` |
| D7 | 单实例 | 数据目录文件锁（`instances.lock`），第二个进程提示并退出 | 两个实例同时写 `ModsConfig.xml` 会互相覆盖 | 不做限制：真实用户会双击两次 | `crates/core/src/paths.rs` |

## 不变量

- **I1 领域纯净**：`crates/core` 的依赖图里不出现 `tauri`、`axum`、`reqwest`、`tokio`、`rusqlite` 之外的运行时栈；`cargo tree -p rimsort-core` 可断言。
- **I2 单一写入口**：所有落盘（JSON / XML / SQLite）只经 core 的 `write_*` 函数，server 与 integrations 不直接写文件。
- **I3 回环绑定**：server 默认只监听 `127.0.0.1`；非回环需要显式配置并在启动日志告警（H11）。
- **I4 无 GUI 可测**：core 的全部用例可在无窗口、无网络、无 Steam 的环境下运行（H14）。

## 方案

### crate 职责

| crate | 负责 | 不负责 |
|---|---|---|
| `rimsort-core` | 模组模型、About.xml / ModsConfig 读写、规则合并、排序、数据库模型与原子写、配置与路径、实例与备份 | 网络、子进程、HTTP、UI |
| `rimsort-integrations` | Steam WebAPI、SteamCMD、ACF/VDF、GitHub REST、git2、TODDS、rentry | 业务规则（tier、排序、校验口径） |
| `rimsort-server` | axum 路由、SSE 进度、bootstrap 聚合、静态资源、token 校验 | 领域计算、直接落盘 |
| `rimsort-cli` | `serve` / `sort` / `build-db` / `db verify` / `settings` 子命令 | 领域逻辑 |
| `apps/desktop` | Svelte 5 界面、虚拟列表、拖拽、主题、i18n | 文件系统访问、直接调 Steam |

### 启动时序

1. Tauri `setup`：解析 `RIMSORT_HOME` → 加载 `settings.json`（含 schema 迁移，见 ADR 0008）。
2. 起 tokio runtime 与 axum server（端口 0），拿到实际端口与一次性 token。
3. 建主窗口，把 `http://127.0.0.1:<port>` 与 token 注入前端（`window.__RIMSORT__`）。
4. 前端 `GET /api/bootstrap` 一次拿到设置、实例、模组列表摘要；重活（扫描、排序）走任务 + SSE。

### 关闭时序

窗口关闭 → 通知 server graceful shutdown → 等待进行中的写任务落盘（最多 5 s）→ 释放文件锁。

### 兼容与迁移

新仓无历史包袱；旧数据只读兼容由 ADR 0008 定义。Python 版可继续运行，二者共享数据目录但**不可同时运行**（D7）。

### 边界与例外

- 单文件模式下（`rimsort serve --open`）允许浏览器访问同一 API；token 仍必需。
- 打包后端口随机，因此不允许用户在设置里写死端口；仅 CLI `serve` 支持 `RIMSORT_PORT`。

## 测试清单

- 领域单测：`crates/core/tests/`（不依赖 tokio / axum）。
- HTTP E2E：`crates/server/tests/api_e2e.rs`，用 `tower::ServiceExt::oneshot`，不起真实端口。
- CLI E2E：`crates/cli/tests/cli_e2e.rs`，隔离 `RIMSORT_HOME`。
- 依赖方向：`make check-fast` 调 `scripts/check-deps.mjs`（读 `cargo metadata`）。
- 手动：`make dev` 起窗口，确认 bootstrap、扫描、排序、写回四条链路。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | workspace 骨架、`core` 的模组模型与 About.xml 读取、错误模型 | 低 |
| **P1** | 排序引擎 + server bootstrap + CLI `sort` | 中（行为保真） |
| **P2** | Tauri 壳 + Svelte 首屏（列表 / 详情 / 排序） | 中（前后端契约） |
| **P3** | 数据库、Steam、Git、日志分析等扩展面 | 高（外部依赖） |

## 后果

- **正向**：领域层可单测、CLI 与桌面共用一套用例、安装包不再带 Python/Qt。
- **负向**：多一层 HTTP 契约需要维护；前端与 Rust 两侧类型要同步（用生成的 TS 类型缓解）。
- **风险与缓解**：内嵌 server 的端口与 token 生命周期若处理不当会出现「窗口白屏」；P2 加启动冒烟用例与超时回退（直接读本地静态文件 + 报错页）。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 未开始 | `crates/core/src/lib.rs` | `crates/core/tests/models.rs` | — |
| P1 | 未开始 | `crates/server/src/lib.rs` | `crates/server/tests/api_e2e.rs` | — |
| P2 | 未开始 | `apps/desktop/src-tauri/src/main.rs` | `apps/desktop/src/lib/api.test.ts` | — |
| P3 | 未开始 | `crates/integrations/src/lib.rs` | `crates/integrations/tests/` | — |

## 交接（会话结束更新）

- 当前阶段：P0 之前（规划）
- 已完成：分层与依赖方向定稿；crate 职责表
- 下一步：评审本 ADR 的 D1 / D3，确认后再落 workspace 骨架
- 已知坑：Windows 上 Tauri 需要 WebView2；Linux 需 `webkit2gtk-4.1`，见 `.ide/Dockerfile`