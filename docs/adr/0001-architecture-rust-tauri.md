# ADR 0001: 用 Rust 工作区 + Tauri 2 重建 RimSort，并保留本地 HTTP 面

Status: Implemented（2026-12-16，P0–P3 代码已落地）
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
| P0 | 已落地 | `crates/core/src/lib.rs`、`crates/core/src/mods/mod.rs`、`crates/core/src/xml/mod.rs` | `crates/core/tests/mods_parse.rs`、`crates/core/tests/scan_perf.rs` | `4107ee3`（随整树提交落地） |
| P1 | 已落地 | `crates/server/src/lib.rs`、`crates/server/src/api.rs`、`crates/server/src/state.rs`、`crates/server/src/task.rs`、`crates/cli/src/cmd/sort.rs` | `crates/server/tests/api_e2e.rs`、`crates/cli/tests/cli_e2e.rs` | `4107ee3`（随整树提交落地） |
| P2 | 已落地 | `apps/desktop/src-tauri/src/main.rs`、`apps/desktop/src-tauri/tauri.conf.json`、`apps/desktop/src-tauri/Cargo.toml`、`crates/server/src/instance.rs` | `crates/server/tests/instance_bootstrap.rs`（2 例；GUI 壳本身仍靠 `cargo check` / `clippy`） | `4590e3d`（壳）、`cce7376`（实例装配） |
| P3 | 已落地 | `crates/server/src/api.rs`（`/api/dbs`、`/api/dbs/{key}/verify`、`/api/sort/apply`、`/api/mods/active`、`/api/rules/{source}`、`/api/logs/player`、`/api/dbs/update`）、`crates/core/src/logs.rs`、`crates/core/src/db/builder.rs`、`crates/server/src/db_build.rs`、`crates/server/src/steam.rs`、`crates/server/src/github.rs`、`crates/server/src/git.rs`、`crates/server/src/todds.rs`、`crates/server/src/static_files.rs`、`crates/server/src/rentry.rs`、`crates/integrations/src/todds.rs`、`crates/integrations/src/rentry.rs`、`crates/cli/src/cmd/build_db.rs`、`crates/cli/src/main.rs`、`apps/desktop/src/components/IntegrationsPanel.svelte`、`apps/desktop/src/components/pages/SettingsPage.svelte` | `crates/server/tests/api_e2e.rs`（含 Steam 6 例、Git / GitHub 5 例、GitHub PR 3 例、TODDS 4 例、静态托管 2 例、Rentry 5 例）、`crates/integrations/src/steam/public_api.rs`（单测）、`crates/integrations/src/git/mod.rs`（`parse_repo_url` 单测）、`crates/integrations/src/todds.rs`（6 例参数 / 分词单测）、`crates/server/src/github.rs`（PR 校验 2 例单测）、`crates/server/src/static_files.rs`（路径 / MIME 3 例单测）、`crates/server/src/rentry.rs`（报告模板 / 截断 3 例单测）、`crates/integrations/tests/rentry_mock.rs`（7 例）、`crates/server/src/instance.rs`（`--instance` 装配单测）、`crates/cli/src/main.rs`（浏览器 URL 编码单测）、`crates/cli/tests/cli_e2e.rs`（serve 参数与错误路径）、`crates/core/src/logs.rs`（单测）、`crates/core/src/db/builder.rs`（单测）、`crates/cli/tests/build_db_e2e.rs`、`apps/desktop/src/lib/api.test.ts`（Rentry 1 例、外部集成端点 1 例） | `103fdc7`（`/api/dbs`）、`cb5b73e`（verify）、`cce7376`（apply）、`95046a8`（mods/active）、`683846a`（rules、五库）、`a827813`（logs）、`b74b66c`（dbs/update）、`6bec7d3`（Steam 公开详情）、`061beb2`（`build-db`、Steam 全量发现）、`25df476`（SteamCMD 下载 / 合集导入 HTTP 面）、`84113f8`（Git 安装、GitHub 状态 / 更新检查 HTTP 面）、`fdd977c`（TODDS 纹理优化 / 清理 HTTP 面）、`4495ae9`（GitHub PR 写操作 HTTP 面）、`8a81c2b`（静态资源托管与 `serve --instance/--open/--static-dir`）、`1af6aac`（Rentry 导入 / 上传）、`3a07268`（Rentry 桌面导入 / 上传界面）、`11b6b05`（外部集成界面入口）、`2d0851f`（实例列表与切换，ADR 0011） |

## 交接（会话结束更新）

- 当前阶段：P0–P2 完成（壳已按实例扫描并还原激活顺序）；P3 已接数据库面（五库状态、体检、规则库读 / 写回）、排序写回（`/api/sort/apply`）、启用列表（`/api/mods/active`）、日志分析（`/api/logs/player`）、数据库更新（`/api/dbs/update`：本地文件 + Steam 公开详情 + 配置 `steam_apikey` 时的 `QueryFiles` 全量发现）、SteamCMD 下载与合集导入（`25df476`，`--steamcmd` / `RIMSORT_STEAMCMD` 注入可执行文件）、Git 模组安装与 GitHub 状态 / 应用更新检查（`84113f8`）、TODDS 纹理优化 / 清理（`fdd977c`，`--todds` / `RIMSORT_TODDS` 注入）、GitHub PR 写操作（`4495ae9`）、静态资源托管与 `serve --instance / --open / --static-dir`（`8a81c2b`）、Rentry 导入 / 上传（`crates/server/src/rentry.rs`：`POST /api/rentry/import`、`POST /api/rentry/upload`）与 CLI `rimsort build-db`
- 落地核对（2026-12-15，2026-12-16 更新）：P0–P2 的代码落点、测试与提交都可对上；P3 见上表。方案里承诺的 rentry 适配已于 2026-12-16 补齐（另见已知坑）。另外：`/api/settings`、`/api/bootstrap` 与 `ModSummary` / `ModDetail` 契约、`/api/instance` 路径端点与本地 API 的 CORS 已在 ADR 0009 P1 落地；`rimsort build-db` 与 `/api/dbs/update` 的 Steam 全量发现已在 `061beb2` 落地；SteamCMD 下载 / 合集导入 HTTP 面与桌面环境变量注入已在 `25df476` 落地；Git 安装与 GitHub 状态 / 更新检查 HTTP 面已在 `84113f8` 落地；TODDS 纹理优化 / 清理 HTTP 面、`cache/todds.txt` 与 `--todds` 注入已在 `fdd977c` 落地；GitHub PR 写操作 HTTP 面已在 `4495ae9` 落地；`rimsort serve --open`、`--instance` 与 server 静态资源托管已在 `8a81c2b` 落地；Rentry 导入 / 上传已在 `1af6aac` 落地，模组页 Rentry 入口在 `3a07268` 落地。
- 已完成：

| 层 | 落地内容 |
|---|---|
| workspace | `Cargo.toml` 四个成员 + 排除 `apps/desktop/src-tauri`；`unsafe_code = "forbid"`（H6） |
| core | `error`（thiserror 领域错误）、`xml`（quick-xml 事件流 → `XmlNode`）、`mods`（`PackageId` / About 解析 / 扫描）、`paths`（数据根 + 单实例文件锁）、`fs`（原子写）、`hash`（path_hash） |
| server | 只绑 `127.0.0.1`、一次性 token、`/api/health`（免鉴权）、`/api/bootstrap`、`/api/mods`（含 `list` = active / inactive）、`POST /api/mods/active`（完整顺序替换激活列表）、`/api/mods/{path_hash}`、`POST /api/sort`（202 + task_id）、`POST /api/sort/apply`（按 packageId 写回 `ModsConfig.xml`，先备份）、`/api/tasks`、`/api/tasks/{id}/cancel`、`/api/events`（SSE）、`/api/dbs`（五库版本 / 条目 / 修改时间）、`/api/dbs/{key}/verify`（只读体检，与 `rimsort db verify` 同源）、`/api/rules/{source}` GET / PUT（备份 + 原子写 + 服务端时间戳）、`/api/logs/player`（尾部行、分类、路径脱敏）、`POST /api/dbs/update`（kind=db 任务；steam 按来源分本地文件 / 配置 `steam_apikey` 的 `QueryFiles` 全量发现 / 无 key 时的 Steam 公开详情刷新已知 pfid，社区规则盖服务端 timestamp）、`GET /api/steam/status`、`POST /api/steam/download`（kind=download 任务）、`POST /api/steam/collections/import`（展开合集并追加激活列表）、`GET /api/github/status`（token 只回掩码）、`POST /api/github/update/check`、`POST /api/github/pull-request`（校验后建分支、写文本文件并建 PR，无 token / 参数非法 400，上游失败 502）、`POST /api/git/install`（kind=git-install 任务，浅克隆校验 About 后落入实例 local_folder）、`GET /api/todds/status`（只回布尔值）、`POST /api/todds/run`（kind=todds 任务，optimize / clean、路径列表 `cache/todds.txt`）、静态兜底路由（`crates/server/src/static_files.rs`：GET/HEAD、MIME / 缓存、路径穿越与盘符防护，`/api/**` 未知路径不被吞）、`POST /api/rentry/import`（拉取 `/raw` 或 `/edit` 并解析 packageId / `?id=`，匹配有效模组后替换内存激活列表，输出 active / inactive / missing / not_installed / skipped_invalid）、`POST /api/rentry/upload`（按 Python 模板生成报告、Steam 预览图失败降级默认图标、200,000 字符限制可显式截断、GET 根页取 csrftoken 后 POST `/api/new`，只回 `{ url, mod_count, truncated }`）、`GET /api/instances` 与 `POST /api/instances/switch`（实例列表 / 运行时切换，见 ADR 0011）、`{code,message,details}` 错误体 |
| 日志分析 | `crates/core/src/logs.rs`：`PlayerLogReport` / `LogLine` / `LogStats`、`classify_line`（exception > error > warning > keybind > mod_issue > info > other）、`scrub_paths`（Windows 盘符与 `/Users /home /tmp /var /opt`）、`analyze_player_log(path, tail)`；平台路径在 `crates/server/src/player_log.rs`，可用 `RIMSORT_PLAYER_LOG` 覆盖 |
| 实例装配 | `crates/server/src/instance.rs`：读 `settings.json` 的 active instance，扫 `local_folder`（Local）与 `workshop_folder`（SteamWorkshop）并按 `path_hash` 去重，再按实例 `ModsConfig.xml` 还原激活顺序；缺配置 / 坏目录只记警告 |
| 任务系统 | `AppState` 持 `broadcast` 事件总线与内存任务表；排序在 `spawn_blocking` 里跑，落状态前复查取消标记；终态不被迟到结果覆盖 |
| 桌面壳 | `apps/desktop/src-tauri`：`setup` 里解析 `Paths`、取单实例锁、按实例扫描并还原激活顺序、`bind_local(0)`、`initialization_script` 注入 `window.__RIMSORT__`；关窗先 `prevent_close`，等 server 收尾（≤ 5 s）再退出；`bundle.active = true`（ADR 0009 P1 接上 Windows / Linux 产物，见 `0ddde64`） |
| cli | `rimsort serve`（扫描 `--mods` 或按 `--instance <NAME>` 从 settings 装配、`--static-dir` 托管前端构建产物、`--open` 用默认浏览器打开并注入 api/token 查询参数；打印 api/token；`--steamcmd` / `RIMSORT_STEAMCMD` 注入 SteamCMD；`--todds` / `RIMSORT_TODDS` 或随包目录注入 TODDS）、`rimsort version`、`rimsort sort`（ADR 0003 落地）、`rimsort build-db`（Steam 全量建库，`061beb2`） |
| 门禁 | `scripts/check-deps.mjs` 读 `cargo metadata` 校验依赖方向，接入 `make check-fast` |

- 下一步：P3 代码已收尾（`11b6b05` 补齐 Steam / Git / GitHub / TODDS 设置页入口；`2d0851f` 补齐实例列表与运行时切换，见 ADR 0011），发布前还需做外部在线验证与打包：rentry 用真实授权码做一次在线导入 / 上传冒烟；合集导入需用真实 `steam_apikey` 做一次在线验证；TODDS 尚未随桌面安装包打包，目前靠 `--todds` / `RIMSORT_TODDS` 或可执行文件旁 `todds/` 目录注入。
- 提交状态：P0 / P1 的代码随 `4107ee3`（消息写的是 ADR 0002、实际含整棵树）落地；P2 壳见 `4590e3d`；
  P3 的 `/api/dbs` 被并行会话的 `103fdc7`（设置快照）一起带进历史；实例装配与 `/api/sort/apply` 见 `cce7376`。
  共用一个工作树时提交边界会互相吞并：`4590e3d` 里混进了 `apps/desktop/src/lib` 下两处他人在途的界面改动，
  `103fdc7` 里含本 ADR 的 `/api/dbs`。历史整理不在本 ADR 的写入边界内，只记录事实。
  另一个并行改动（a4fcb3d 把 `crates/steamworks-ffi` 加进 `workspace.exclude`）让 `check-deps` 的字面串匹配失效，
  红在别人提交上；`cce7376` 把它改成按数组解析（不放宽规则，只修脆弱的匹配方式）。
  本 ADR 自己的切片已逐项验证通过（2026-12-15）：
  `cargo test -p rimsort-core --test mods_parse`（11 passed）、`cargo test -p rimsort-core --test scan_perf`
  （2000 模组 0.091 s，debug 构建、机器相关，仅作 H3 的本地回归信号）、
  `cargo test -p rimsort-server`（9 个状态 / 装配单测 + 40 个 HTTP E2E + 2 个实例装配用例，含排序任务、`/api/tasks`、SSE 头与事件总线、`/api/dbs` 五库、`/api/dbs/{key}/verify`、`/api/dbs/update` 本地源与 Steam 公开详情更新、`/api/mods/active` 顺序替换、`/api/rules` 读写与备份、`/api/logs/player` 尾行与脱敏、`/api/sort/apply` 写回与备份、`/api/settings/health`）、
  `cargo test -p rimsort-core --lib logs`（4 例：分类优先级、Windows / Unix 路径脱敏、缺文件、行号与统计）、
  `cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo fmt --all --check` 通过；
  壳自己 `cargo check` / `cargo clippy --all-targets -- -D warnings` / `cargo fmt --check` 通过（独立 Cargo 项目，不进工作区）；
  文档与治理门禁 `check-docs` / `check-constraints` / `check-adr` / `check-deps` / `version --check` 全绿；
  `rimsort serve` 做过真实端口冒烟（`/api/health`、`/api/mods`、`/api/bootstrap`、`/api/sort`、`/api/events`、`/api/dbs`、`/api/dbs/{key}/verify`、`/api/dbs/update` 均符合预期；fixture 库 3 + 2 条、`user_rules` 缺失时 `exists = false`）。
- 已知坑：
  - Rentry 适配（`POST /api/rentry/import` / `POST /api/rentry/upload`）：`rentry_auth_code` 直接读 `settings.json`，非空时导入走 `/raw` + `rentry-auth` + `Referer`，上传在 GET 根页取 `csrftoken` cookie 后的 POST 才带 `rentry-auth`（Python 版靠模块全局 `_HEADERS` 存在调用顺序副作用，Rust 按设置显式发送）；未配置时导入走 `/edit` 且不带该头。`rentry-auth` 不在 reqwest 默认敏感头里，客户端只跟随同主机重定向（≤5 次），错误消息对授权码做替换脱敏；响应不回显 Rentry 的 `edit_code`。导入只接受 `https://rentry.co/<slug>`（可带 `/raw` / `/edit`），`packageid:` 解析按 Python `(?i)` + Unicode 词字符、保留原文顺序与重复；`?id=` 同样保序保留重复；导入会**替换**内存激活列表（不写盘，需再调 `/api/sort/apply`），`_steam` 后缀优先 Workshop 副本；重复 packageId 的优先级表使用 Python 版的 Steam / 默认两套顺序（Rust 暂缺 Ludeon 之外的新来源时回落 Unknown 末尾）。上传报告头部的游戏版本取自当前实例 `ModsConfig.xml`，无实例或读取失败为 `Unknown`；Steam 预览图按公开详情端点拉取，失败只告警并用默认图标；超过 200,000 字符默认 400，传 `truncate: true` 才截断并标注 `(truncated)`。离线 stub E2E 5 例、server 单测 3 例、integrations mock 7 例；模组页新增 `apps/desktop/src/components/RentryDialog.svelte`（导入链接、结果分类汇总、上传、200,000 字符超限时的显式截断入口与链接复制，`3a07268`），接入 `api.ts` 的 `importRentry` / `uploadRentry` 与 mock 实现；`make check` / `make ui` 与前端 78 例测试通过；本机冒烟（2026-12-16）：Vite `?mock=1` 下点击 Rentry 打开对话框、非法链接内联报错、合法导入显示 `启用 320 · 未活动 1680` 并置未保存、上传返回链接；真实 `rimsort serve --instance Smoke --static-dir apps/desktop/dist` + 临时 `RIMSORT_HOME`（3 模组 / 激活 2）下打开对话框显示 `Current active mods: 2`，`http://example.com/x` 与清空激活后上传均由真实 server 返回 400 并内联展示，临时目录与进程已清理；尚未用真实 rentry.co 与真实授权码做在线验证。
  - `rimsort serve` 的浏览器模式（`8a81c2b`）：静态目录按显式 `--static-dir` > 可执行文件旁 `dist/static/ui` > 当前目录及上级的 `apps/desktop/dist` 自动查找；`--open` 要求找到含 `index.html` 的目录，否则启动前报错。浏览器地址把 `api` 与 `token` 放在查询参数里（复用前端 `runtime.ts`），因此 token 会出现在地址栏 / 浏览器历史；服务只绑回环、不记录请求查询，API 仍强制 `X-RimSort-Token`。静态兜底只支持 GET/HEAD、无 SPA 回退，未知 `/api/**` 保持 404；`--instance` 只影响本次运行，不改写 `settings.json` 的 `current_instance`，且与 `--mods` 互斥。本机冒烟（临时 `RIMSORT_HOME` + 自定义实例 Smoke + 两个模组 + 倒序 `ModsConfig.xml`）：`serve --instance Smoke --open` 自动找到 `apps/desktop/dist`，`/` 200、JS 资源 200、无 token `/api/bootstrap` 401、带 token 200 且 active 顺序为 `B.Second,A.First`、路径穿越 / 未知 API 404、POST `/` 405，`current_instance` 仍为 Default。
  - GitHub PR HTTP 面（`POST /api/github/pull-request`，`4495ae9`）只提交 UTF-8 文本文件（一次 1–100 个、路径需为仓库内相对路径且去重），不走本地 git 工作树；目标分支已存在时复用并覆盖同名文件；未配置 token 在联网前 400，GitHub 401 / 403 / 404 / 429 / 5xx / 网络 / 解析失败 502，422 校验拒绝 400；token 只进内存请求头，不写入请求体、响应或错误消息。离线 stub 收不到 `Authorization` 头（`allow_loopback_credentials=false`），E2E 只验证请求顺序与 payload，鉴权头由 integrations 测试覆盖；尚未用真实 token 对测试仓库提 PR。
  - 实例装配只认 `settings.json` 的 active instance：没有实例 / 目录空时首屏就是空列表；CLI `serve` 用 `--mods` 直扫，不读实例，也不接受写回。
  - TODDS 可执行文件不进 `settings.json`：`rimsort serve --todds <路径>` / `RIMSORT_TODDS` / 可执行文件旁 `todds/` 或 `resources/todds/` 注入，状态只回布尔值；`POST /api/todds/run` 同一时刻只允许一个 `kind = todds` 任务，路径列表固定写 `<root>/cache/todds.txt`。自定义命令用内置 POSIX 风格分词（单 / 双引号与反斜杠转义），引号不配对在起任务前 `400`；与 Python 版相比，custom 在 `-p` 已存在且非 dry-run 时仍追加路径列表、dry-run 不会重复追加 `-v -dr`（修正原版标志重复 / 漏路径问题）。真实冒烟（本机 RimSort v1.10.1 随包 `todds.exe` + 临时 64×64 PNG + 临时 `RIMSORT_HOME`）：`status = {available:true}`，optimize 任务 `succeeded / progress=100 / TODDS 优化完成（1 个目录）` 并生成 `test.dds`（2872 字节），clean 任务 `TODDS 清理完成（1 个目录）` 后 `.dds` 删除、`.png` 保留；无真实桌面打包随附测试。
  - 壳只做了 `cargo check` / `clippy` 与编译验证，没有启动冒烟（会弹窗，留给人工或 CI 的 GUI 任务）；首次 `make dev` 需 `npm install` 装好 `@tauri-apps/cli`。
  - `bundle.active = true`（`0ddde64`）：Windows / Linux 产物与安装包实测见 ADR 0009；图标沿用 Python 版 `AppIcon.ico`，许可证核对留给发布期。
  - `/api/dbs` 五库中 `use_this_instead` 与 `rimworld_versions` 没有版本字段，`version` 恒 0，只报条目数；每次请求全量解析（50 MB 库约 0.4 s），后续加 ETag / 缓存。
  - `/api/dbs/update` 的 Steam 网络面：配置非空 `steam_apikey` 时走 `QueryFiles` 全量发现并与现有库合并（`061beb2`），key 格式非法直接 400；没配 key 时降级公开端点，只刷新**已知** pfid（现有库 + 已装模组），不会发现库里没有的新模组。全量发现与 `rimsort build-db` 共用 `rimsort_server::db_build`；`community_rules` 仍只读本地文件，URL / GitHub 下载未接；`user_rules` 没有外部源，直接 400。
  - SteamCMD 可执行文件不进 `settings.json`：`rimsort serve --steamcmd <路径>` 或环境变量 `RIMSORT_STEAMCMD`（桌面壳读同一变量）注入，可传 exe 或安装目录；`GET /api/steam/status` 只回布尔值，不泄露 key / 路径。下载目录取当前实例 `steamcmd_install_path`（空值回落实例目录，必须绝对路径）。下载任务与同 kind 活动任务互斥（409）；取消为协作式杀子进程。真实冒烟（本机 SteamCMD + 公开条目 HugsLib `818773962`）：`status = {metadata:false, download:true}`，任务 `succeeded / progress=100 / 下载完成：1 个条目`，文件落到 `instances/Default/steamapps/workshop/content/294100/818773962`（含 `About/About.xml`，packageId `UnlimitedHugs.HugsLib`）。
  - SteamCMD 首次自更新慢且输出全归 `Output`：任务会停在 `progress=1`、消息「准备下载 N 个条目」直到开始收条目；在 Windows 上旧版首次自更新耗时十余分钟，且曾报 `failed to rename ./crashhandler.dll -> ./crashhandler.dll.old (error 5)` 并还原，但新版 `steamcmd.exe` 已落盘，重新启动后正常登录并下载。`.steamcmd-staging` 的骨架目录下载后仍保留（空目录），不影响 finalize。
  - `/api/steam/collections/import` 只改内存激活列表并推 `mods_changed`，不改 `ModsConfig.xml`（与 `/api/mods/active` 一致，需再调 `/api/sort/apply` 落盘）；无真实 `steam_apikey` 时在线合集仅靠本地 stub E2E 验证，失败 / 限流映射到 400 / 409 / 502。
  - 全量建库的 DLC 软依赖只在 `--features steamworks` 且 Steam 可用时查询，默认构建跳过并在任务消息 / CLI 警告里说明；启用该特性后 `SteamClient::app_dependencies` 对需要查的条目按顺序阻塞执行，全量 3 万条会很久（Python 版多进程并行），后续再分批并行或只查新增条目。CLI `--limit N` 只截取发现列表前 N 个；server 全量更新没有限额。缺失子项补拉失败保留已有结果，warning 写进任务消息 / CLI stderr。
  - `/api/rules` 的 `timestamp` 一律由服务端写当前时间，客户端传什么都不算；备份落在 `backups/rules/`，没有清理策略，也没有并发写锁（单实例锁已覆盖多进程，但同进程两个 PUT 仍可能交叠）。
  - `/api/logs/player` 按平台固定目录找 `Player.log`（Windows 的 `LocalLow\Ludeon Studios\...`、Linux 的 `~/.config/unity3d/...`），可用 `RIMSORT_PLAYER_LOG` 覆盖；整份日志读进内存再切尾部，几十 MB 的大日志会占内存，后续改按块反向读。
  - 日志分类是子串近似（没有 regex），与前端 `logs.ts` 的正则在词边界上可能差一条；两边规则要改就一起改。
  - `/api/sort/apply` 只按 packageId 写 `<activeMods>`：未知 `packageId`、`knownExpansions`、`modListVersion` 等其余字段原样保留（`ModsConfig` 保真）；备份落在 `backups/mods_config/`，没有清理策略。
  - `/api/mods/active` 只改内存：界面改完启用项要再调 `/api/sort/apply` 才落盘；不调就退出会丢改动。
  - 排序任务是「尽力取消」：排序本身是毫秒级，取消只在落状态前生效，已提交的顺序不会回滚。
  - 算法固定 `Topological`：读 `settings.json` 的 `sorting_algorithm` 等设置接线（ADR 0008 的 store 已可用）。
  - `/api/mods` 仍返回精简 `ModSummary`（无 `active` / `authors` / `version` / `tags`），与前端 `types.ts` 的完整契约在 P2 对齐；`?mock=1` 期间界面用演示数据。
  - `name` 缺失时不判无效，回落到 packageId：Python 版如此，官方 DLC 的 About.xml 也没有 `<name>`，判无效会误伤；ADR 0002 D7 里的「名称缺失」原因暂未启用。
  - 官方 DLC 的 `steamAppId` / 内置名称表未建，DLC 目前只能靠 packageId 展示。
  - `rimsort-server` 已依赖 `rimsort-integrations`（`/api/dbs/update` 的 Steam 公开详情，`6bec7d3`）；`check-deps` 允许的 `server → integrations` 边已变成真实调用。
  - Windows 上 Tauri 需要 WebView2；Linux 需 `webkit2gtk-4.1`，见 `.ide/Dockerfile`。
  - 外部集成界面（`11b6b05`，`apps/desktop/src/components/IntegrationsPanel.svelte`，嵌在设置页的「外部集成」卡片）：进入页面并发探测 `GET /api/steam/status` / `GET /api/github/status` / `GET /api/todds/status`，各自失败只在本组显示错误并禁用对应写入；写入按钮受 `settings.readOnly` 禁用；合集导入成功后置未保存并重拉列表（与 `/api/steam/collections/import` 一致，仍需「保存」写盘）；GitHub PR 表单当前只提交 1 个 UTF-8 文本文件；`?mock=1` 只在 `import.meta.env.DEV`（Vite 开发服务器）生效，`vite preview` / 生产构建带 `?mock=1` 会走真实 API 并显示「无法连接本地服务」。界面验证：无头 Edge + Vite `?mock=1`，4 张集成卡片在 760 / 1024 / 1440 三档 `scrollWidth` 等于视口宽无横向溢出，检查更新显示「已是最新」，合集导入显示结果并置未保存，空 Git 仓库地址显示内联错误；`npm run check` / `npm test`（80 passed）/ `make ui` / `make check` 全绿。