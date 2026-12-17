# ADR 0027: 应用更新下载与桌面壳安装交接

Status: Implemented
Date: 2026-12-17
Related: ADR 0006（GitHub 集成）、ADR 0012（对齐路线 P4 应用更新）、ADR 0024（SteamCMD / TODDS 自更新）；S0007、S0013
相关约束：H1、H4、H5、H6、H12、H14、H18、H19

## 背景

ADR 0012 P4 的「应用更新」目前只完成前半段：

- `crates/integrations/src/update.rs` 已有 `Platform::current`、`InstallerKind`、`check_for_app_update`、`select_asset`、`download_and_prepare`（release asset 必须带 `sha256:` 摘要，校验失败即拒绝）。
- `POST /api/github/update/check` 只能查最新稳定版并截断 release notes（200 字符）；没有下载端点，也没有任务进度或取消。
- 桌面壳 `apps/desktop/src-tauri/src/main.rs` 只注册 `save_modlist_export` 原生命令；`AppState` 在 server task 内使用，未交给 Tauri managed state。
- 前端集成面板只有「检查更新」，发现新版本后没有下载 / 安装入口。

应用更新的完整闭环需要三件事：服务端把安装包下载到应用缓存并校验 sha256；桌面壳在用户确认后把已校验的安装包交给系统安装器（Windows）或替换当前 AppImage（Linux）；界面展示下载进度并处理取消 / 失败 / 安装提示。新增 HTTP 端点、任务类型与原生命令属于对外契约变更，按 `AGENTS.md` §3 定级为 S2，以本 ADR 固化。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 下载端点与任务 | 新增受保护端点 `POST /api/github/update/download`（无 body）：受 `github_update_check_enabled` 门控（关闭 `400 invalid_request`）；同 kind 任务互斥（已有进行中的 `app-update` 任务返回 `409 conflict`）；成功 `202 + { task_id }`，任务 `kind = "app-update"`。任务不落盘，终态写 `detail`：成功 `{ asset_name, installer, sha256 }`，失败 `{ code }` | 与现有写操作「202 + task_id + 轮询 / SSE」一致；同 kind 互斥避免两个下载写同一缓存目录；成功 detail 让前端只在确实校验通过后调用原生命令 | 同步阻塞下载并直接返回文件（大文件超时、无进度、无取消）；每个下载独立端点带版本参数（可被诱导下载任意版本，绕过「最新稳定版」策略）；把安装包绝对路径放进 detail 或响应（违 H12） | `crates/server/src/app_update.rs`、`crates/server/src/lib.rs`、`crates/server/src/state.rs` |
| D2 | 下载实现与校验 | 复用 `check_for_app_update` + `select_asset` + `download_and_prepare`：只接受当前平台最新稳定版；资产必须带 `sha256:` 摘要；下载先写 `<asset>.part`，校验通过后原子替换为最终文件，失败 / 取消删除 `.part`；限制单包 ≤ 100 MiB（`MAX_APP_UPDATE_BYTES`，asset 声明大小与落盘大小都检查）。只允许 `WindowsExe` / `WindowsMsi` / `AppImage`，其余（zip / deb / dmg / unknown）在发起下载前返回任务失败 `update.unsupported_installer` | 沿用 integrations 已有下载客户端（超时、重试、分片取消、限速）；`.part` 避免半截文件被当作已校验；大小上限防异常资产占满磁盘（H1 安装包预算远小于 100 MiB）；不支持的安装包提前失败，不浪费流量 | 直接把下载内容写到最终路径（取消留下半截文件）；缺摘要也下载（无法校验来源）；在 server 里另写 HTTP 下载逻辑（破坏 H5 且重复限速 / 取消逻辑）；自动执行 deb / zip 解压（平台差异大，P4 不做） | `crates/integrations/src/update.rs`、`crates/server/src/app_update.rs` |
| D3 | 缓存目录与 prepared 状态 | 安装包落在 `<RIMSORT_HOME>/cache/updates/`（`Paths::updates_dir`）；`AppState` 增加内存态 `prepared_update: RwLock<Option<PreparedUpdate>>`；任务开始清空旧 prepared 与缓存目录内残留文件，成功校验后写入 prepared；壳取走后清空。prepared 不落盘，进程重启后需重新下载 | 缓存目录在 ADR 0014 `full` 迁移的排除范围内，不污染用户数据；内存态避免重启后把旧文件误当新版本；任务开始清理避免多次下载堆积旧安装包 | 放 `backups/` 或数据根（迁移会带走无用大文件）；落盘记录 prepared 路径（重启后文件可能已失效，还需维护清理）；任务开始不清旧状态（下载期间可能安装旧包） | `crates/core/src/paths.rs`、`crates/server/src/state.rs`、`crates/server/src/app_update.rs` |
| D4 | 原生安装交接 | Tauri 壳新增命令 `install_app_update`（无参数），初始化脚本注入 `window.__RIMSORT__.installAppUpdate`。壳从 managed `AppState` 取 prepared 副本并校验文件存在：WindowsExe 直接交互式启动安装程序；WindowsMsi 用 `msiexec /i <path>` 交互式启动；Linux AppImage 把 prepared 复制为 `<当前 AppImage>.new`、设 `0755`、`当前 → .bak`、`.new → 当前`，任一步失败回滚。成功后清空 prepared，前端提示后壳优雅停 server 并退出（约 1.5 s）。启动时清理 `$APPIMAGE.bak` | 交互式安装由用户确认 UAC / 安装向导，静默安装（`/S`）在提权取消时静默失败且不可见；AppImage 自替换用同目录 `.new` 中转避免跨文件系统 rename；退出前多留 1.5 s 让前端展示提示 | 原生命令接收前端传入路径（可被利用替换任意文件）；静默安装 ` /S`（失败无反馈、权限问题难诊断）；直接 `rename(prepared, AppImage)`（跨挂载点失败）；替换后壳内立刻拉起新进程（旧进程仍持单实例锁，新进程启动失败） | `apps/desktop/src-tauri/src/main.rs`、`apps/desktop/src-tauri/src/app_update.rs`、`apps/desktop/src-tauri/capabilities/default.json` |
| D5 | 前端下载与安装流程 | 集成面板 GitHub 卡片在发现新版本时显示「下载并安装更新」：有原生桥时点击调用 `downloadGithubUpdate()` → 按 800 ms 轮询 `GET /api/tasks` 直到终态并显示 `task.message` → `succeeded` 后调用原生 `installAppUpdate`，提示「安装程序已启动 / 更新已替换，应用即将退出」；浏览器 / mock 无原生桥时按钮禁用并显示说明。失败 / 取消显示任务 `message` 与 toast，恢复可重试。`mockApi` 返回一个立即成功的演示 `app-update` 任务；`types.ts` / `i18n`（zh、en）同步 | 轮询与现有 TODDS 安装 / Git 更新一致，不引入新依赖；原生桥缺失时明确禁用，避免发出无法交接的下载；mock 保持类型契约 | 下载成功即自动安装不提示（用户无法预期应用退出）；在浏览器模式隐藏按钮且不解释（用户不知道原因）；直接用 SSE 监听单任务（需要额外订阅过滤与断线重连，轮询已足够） | `apps/desktop/src/components/IntegrationsPanel.svelte`、`apps/desktop/src/lib/runtime.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/{zh,en}.ts` |
| D6 | 安全与隐私 | 端点响应与任务 `message` / `detail` 只含版本、资产名、安装器类型、sha256 与稳定错误码，不含缓存目录、安装目标路径或 GitHub 原始错误文本；任务失败文案按错误码映射为固定中文；日志同样不打印路径与 token；测试只走回环 stub 与临时 `RIMSORT_HOME` | 满足 H12 与 H14；资产名来自 GitHub release 元数据用于界面展示，不含本机路径 | 直接把 `UpdateError::Io` / `GitHubError` 的 `to_string()` 作为任务消息（可能含本机路径或 URL）；在响应里返回 `PreparedUpdate.path` 供前端调试（前端不需要且泄露路径） | `crates/server/src/app_update.rs`、`crates/integrations/src/update.rs` |

## 不变量

- **I1 只更新到最新稳定版**：下载任务内部重新查询 latest release，仅当 `is_stable` 且 `is_newer(current, tag)` 才继续；不复用前端传入的版本或 URL。
- **I2 未通过 sha256 校验的文件绝不进入 prepared**：缺摘要、摘要不匹配、大小超限、下载失败或取消都会清理 `.part` 且不设置 prepared。
- **I3 任务与响应零路径**：`app-update` 任务的 `message` / `detail` 与 HTTP 错误响应不含本机绝对路径、缓存目录、目标安装路径或 token。
- **I4 原生安装只信服务端 prepared**：`install_app_update` 不接收参数；只取 `AppState` 中由下载任务写入的 `PreparedUpdate`；文件不存在或安装器类型不支持时返回固定错误，不消费 prepared。
- **I5 平台替换可回滚**：Linux AppImage 替换失败时恢复 `.bak` 为原 AppImage 并删除 `.new`；`.new` 权限为 `0755`。
- **I6 不新增网络域名与后台服务**：下载只访问 release 资产地址（GitHub 或 stub），不引入遥测；测试不访问真实 GitHub / 游戏目录（H14 / H19）。

## 方案

### 服务端契约

- `POST /api/github/update/download` → `202 + { "task_id": "task-000001" }`，任务 `kind = "app-update"`。
  - 设置关闭 `github_update_check_enabled` → `400 invalid_request`。
  - 已有未终态的 `app-update` 任务 → `409 conflict`。
  - 运行中 `progress` 为 `2`（获取版本）/ `20`（下载）/ `80`（校验），终态 `100`；无法估计下载字节进度时 `progress` 只表示阶段。
- 成功 `task.detail`：

```json
{ "asset_name": "RimSort-0.1.2-windows-x86_64-setup.exe", "installer": "windows-exe", "sha256": "…64 hex…" }
```

- 失败 `task.detail`：`{ "code": "update.missing_digest" | "update.checksum_mismatch" | "update.too_large" | "update.no_asset" | "update.no_update" | "update.unsupported_installer" | "update.io" | "github.*" }`，`message` 为固定中文说明（不含路径）。
- 缓存目录：`<RIMSORT_HOME>/cache/updates/`；下载先写 `<asset_name>.part`，校验通过后替换为 `<asset_name>`。
- 单文件上限：`100 * 1024 * 1024` 字节（`MAX_APP_UPDATE_BYTES`）。

### 桌面壳契约

- 初始化脚本新增 `installAppUpdate: () => window.__TAURI_INTERNALS__.invoke('install_app_update')`。
- 命令返回 `"installer_started"`（Windows）或 `"appimage_replaced"`（Linux AppImage）；失败返回固定中文错误字符串（如「尚未下载更新包或已安装，请重新下载」「当前安装包不支持自动安装」）。
- Windows：`.exe` 以交互方式启动；`.msi` 以 `msiexec /i <path>` 启动；安装包保留给安装器。
- Linux：目标取 `$APPIMAGE`；未设置或文件不存在返回固定错误；替换流程为复制 prepared → `<AppImage>.new` → 设 `0755` → `AppImage → .bak` → `.new → AppImage`；失败回滚。成功退出应用后由用户重新启动（不在旧进程存活时拉起新实例）。
- 壳在返回结果约 1.5 s 后走关窗收尾流程（`Shell::stop`）并退出。

### 前端

- `IntegrationsPanel.svelte`：发现新版本时显示下载安装按钮；无原生桥时禁用并提示；轮询期间按钮显示任务消息并禁用；成功调用原生安装并 toast；失败 / 取消行内错误 + toast。
- `runtime.ts` 增加 `InstallAppUpdateFn` / `nativeInstallAppUpdate`；`api.ts` 增加 `downloadGithubUpdate`；`types.ts` 增加 `AppUpdateInstallOutcome` 与任务 detail 类型；`mockApi.ts` 返回演示任务；`zh.ts` / `en.ts` 增加下载 / 安装 / 取消 / 无原生桥文案与 `task.kind.app-update`。

### 兼容与迁移

- 不修改 `settings.json`、`ui-prefs.json`、`aux.db`、`instances` schema；`POST /api/github/update/check` 响应保持原样。
- 新增缓存子目录 `cache/updates/`，属于 ADR 0014 排除的缓存范围，迁移不复制；无数据迁移，回滚只需删除缓存目录与端点。
- 规格书：新增 S0013（端点、任务、缓存与桌面壳 / 前端契约），`docs/specs/README.md` 登记；S0007 不改（已满）。

### 边界与例外

- P4 仅支持 Windows 安装器（exe / msi）与 Linux AppImage 自替换；deb、zip 便携包、macOS dmg 不自动安装，返回 `update.unsupported_installer`。
- 不做应用内静默提权、自动重启（Linux 由用户重新启动）与断点续传；大文件重新下载即可。
- 不检查磁盘剩余空间；写入失败映射为 `update.io`。
- 真实 Windows 安装器交互与 AppImage 替换仍需发布前人工验收，自动化只覆盖下载 / 校验 / 状态交接与纯文件替换函数。

## 测试清单

- integrations 单测：`download_and_prepare` 的 `.part` 清理、大小上限、取消 / 校验失败不产生最终文件；既有选资产 / 版本比较测试保持通过。
- server 单测：任务错误码到固定文案映射；最多错误信息不含路径。
- HTTP E2E：`api_e2e.rs` 覆盖下载成功（detail 三字段、prepared 可被 `take_prepared_update` 取走、缓存无 `.part`）、摘要缺失 / 不匹配、大小超限或 zip 不支持、开关关闭 `400`、并发 `409`、用户取消后任务终态 `cancelled` 且无残留 prepared / `.part`。
- 桌面壳单测：`with_suffix`、未下载 / 文件缺失 / 不支持安装器错误、`#[cfg(unix)]` 的 AppImage 替换与回滚。
- 前端：`api.test.ts` 的下载端点契约、`runtime.test.ts` 的原生桥读取、`mockApi.test.ts`；`make ui` 与 `npm test -- --run`。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | `POST /api/github/update/download` 任务、缓存与 prepared、桌面壳安装交接、前端按钮 / 轮询 / 提示、S0013、E2E 与单测 | 中高（涉及外部下载、磁盘文件与平台安装器；靠摘要校验、part 清理、固定错误文案与回滚收敛） |
| **P1** | 真实 Windows 安装器 / Linux AppImage 发版冒烟；视需要增加下载字节进度、备份旧版本安装包 | 低 |

## 后果

- **正向**：ADR 0012 P4 的「应用更新」从检查闭环到下载、校验与原位交接；下载可取消、失败可重试，错误不泄露路径；Windows / AppImage 两平台共用同一 prepared 契约。
- **负向**：新增一个 HTTP 端点、一个任务 kind 与一个 Tauri 原生命令；AppState 多一份内存态安装包；缓存目录会占用至多一个安装包的空间（下次任务开始清理）。
- **风险与缓解**：release 缺少 digest 或资产不可下载时任务失败并给出稳定错误码；Windows 用户取消 UAC 时安装程序不执行但应用会退出，重新启动仍是旧版本，可再次下载安装；AppImage 替换失败自动恢复 `.bak`；测试全部使用回环 stub，不访问真实 GitHub（H14）。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/paths.rs`、`crates/integrations/src/update.rs`、`crates/server/src/app_update.rs`、`crates/server/src/state.rs`、`crates/server/src/lib.rs`、`apps/desktop/src-tauri/src/main.rs`、`apps/desktop/src-tauri/src/app_update.rs`、`apps/desktop/src/components/IntegrationsPanel.svelte`、`apps/desktop/src/lib/runtime.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` | `crates/integrations/src/update.rs`、`crates/server/src/app_update.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src-tauri/src/app_update.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/runtime.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`；`make check`、`make ui`、`npm test -- --run`（171 passed）全绿 | `fdf3dee` |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented，P0（`fdf3dee`）已落地
- 已完成：D1–D6 落地（`POST /api/github/update/download` 互斥任务与固定错误码、`.part` 临时文件 + sha256 + 100 MiB 上限、`cache/updates/` 与内存 prepared、Tauri `install_app_update`（Windows exe / msi 交互启动、Linux AppImage `.new` / `.bak` 原子替换与启动清理）、集成面板下载 / 轮询 / 安装流程、i18n / mock / 类型，S0013 与 README 规格索引；E2E 覆盖成功 / 缺摘要 / 摘要不匹配 / 不支持安装器 / 超限 / 开关 / 并发 / 取消，桌面壳单测与前端测试通过）
- 下一步：P1 在真实 Windows 安装器与 Linux AppImage 发布流程中做人工冒烟（安装 / 取消 UAC / 重新启动后版本号）；后续按需补下载字节进度与旧安装包备份
- 已知坑：`download_and_prepare` 在失败 / 取消时会同时删除 `.part` 与同名旧最终文件，缓存不留不可信安装包；`AppState` 已被 Tauri 壳 manage，原生命令取 prepared 后再清空；Linux AppImage 仅替换文件并在退出后由用户重新启动（旧进程持锁时不能拉起新实例）；`install_app_update` 成功约 1.5 s 后走 `Shell::stop` 退出；本机验证期间如桌面调试实例正在运行会锁住 Windows 构建产物，Tauri 壳单测用独立 `rustc --test` 或关闭调试实例后再跑