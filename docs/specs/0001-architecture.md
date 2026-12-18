# S0001 架构总览

规格编号：S0001
来源代码：`crates/core/src/lib.rs`、`crates/server/src/lib.rs`、`crates/server/src/static_files.rs`、`crates/integrations/src/rentry.rs`、`crates/server/src/rentry.rs`、`crates/cli/src/main.rs`、`apps/desktop/src-tauri/src/main.rs`
最后核对：2026-12-16（P0–P2 已落地；P3 已接规则库、日志、本地元数据、Steam 公开详情 / 全量发现与 SteamCMD、Git / GitHub 状态 / 更新检查 / PR、TODDS、CLI `serve --instance --open --static-dir` 与静态资源托管、rentry 导入 / 上传）
相关 ADR：ADR 0001、ADR 0007、ADR 0009
相关约束：H4、H5、H11

## 1. 形态

riman（Rust 版）是一个桌面应用：Tauri 2 窗口承载 Svelte 5 界面，进程内嵌一个只监听回环的 axum 服务，
领域逻辑在 `riman-core`，外部世界（Steam / GitHub / git / SteamCMD / TODDS / rentry）在 `riman-integrations`。

| 进程 | 职责 | 生命周期 |
|---|---|---|
| 桌面主进程 | 窗口 + 内嵌 server + 领域调用 | 用户启动到关闭 |
| `riman serve` | 独立 server（无窗口），供浏览器 / 自动化；`--open` 同时托管并打开前端页面 | 命令行控制 |
| SteamCMD | 子进程，按需拉起 | 单次下载任务 |
| 游戏进程 | 由 `steam://` 协议拉起 | 游戏自身 |

## 2. crate 与依赖方向

```text
apps/desktop (Svelte + TS)
      |  HTTP / SSE (127.0.0.1, token)
apps/desktop/src-tauri  -->  crates/server  -->  crates/integrations
                                   |                    |
                                   +----> crates/core <--+
crates/cli -----------------------------------------+
```

| crate | 依赖允许 | 依赖禁止 |
|---|---|---|
| `riman-core` | serde、quick-xml、rusqlite、rayon、thiserror、tracing | tauri、axum、reqwest、tokio 运行时 |
| `riman-integrations` | core、reqwest、git2、tokio、tracing | tauri、axum |
| `riman-server` | core、integrations、axum、tokio、tower | tauri |
| `riman-cli` | core、integrations、server、clap、tokio | tauri |
| `apps/desktop/src-tauri` | tauri、server、rfd（仅原生保存对话框） | 领域逻辑 |

H4 的可判定口径：`cargo tree -p riman-core` 的输出里不出现上表「禁止」列的任何 crate。

## 3. 模块划分（core）

| 模块 | 职责 | 主要类型 |
|---|---|---|
| `mods` | 模组模型、About.xml、ModsConfig、扫描 | `ListedMod`、`AboutXml`、`ModsConfig` |
| `rules` | About / Community / User 规则合并 | `Rules`、`RuleSource` |
| `sort` | tier 划分、两种算法、环检测 | `Sorter`、`SortError` |
| `db` | steamDB / communityRules / userRules / ModIdsToFix / replacements | `SteamDb`、`ExternalRules` |
| `aux` | 辅助 SQLite（颜色 / 标签 / 备注 / ACF 时间） | `AuxStore` |
| `settings` | 设置读写、迁移、备份 | `Settings`、`SettingsHealth` |
| `instances` | 实例生命周期（克隆 / 备份 / 恢复） | `Instance` |
| `paths` | 目录解析、单实例锁 | `Paths` |
| `fs` | 原子写、临时目录、zip | `atomic_write` |
| `check` / `fix_plan` | 模组健康检查与一键修复计划 | `CheckReport`、`FixPlan` |
| `logs` / `crash_report` | Player.log 分类脱敏、尾部块读取、窗口扫描、崩溃归因与最近变更 | `PlayerLogReport`、`CrashReport` |


## 4. HTTP 面

所有端点前缀 `/api`，除 `/api/health` 外都要求 `X-Riman-Token`。端点表与请求响应契约见 S0006（`docs/specs/0006-http-api.md`）；外部集成端点、前端契约与 CLI `serve` 口径见 S0007（`docs/specs/0007-http-api-integrations.md`）。

CORS（`crates/server/src/cors.rs`）：webview 文档页（`http://tauri.localhost` / `https://tauri.localhost` / `tauri://localhost`）
与 `tauri dev` 的 `http://localhost:1420`、`http://127.0.0.1:1420` 是白名单 Origin。带 `Origin` 且带
`Access-Control-Request-Method` 的 `OPTIONS` 预检在 token 中间件之前直接回 `204`（`Allow-Methods: GET, POST,
PUT, PATCH, DELETE, OPTIONS`，`Allow-Headers` 只回 `content-type` / `accept` / `x-riman-token` 的交集，
`Max-Age: 600`）；实际响应补 `Access-Control-Allow-Origin` 与 `Vary: Origin`。非白名单 Origin 不加任何 CORS 头（预检落到
token 检查得 `401`）。SSE 的 `GET /api/events` 同样带 `Access-Control-Allow-Origin`。

静态资源托管（`crates/server/src/static_files.rs`）：`riman serve` 可用 `--static-dir <DIR>` 指定前端构建产物目录（缺省自动在可执行文件旁的 `dist` / `static` / `ui`、当前目录及上级的 `apps/desktop/dist` 查找含 `index.html` 的目录；仅 `--open` 要求必须找到）。托管不要求 token，只接受 `GET` / `HEAD`（其他方法 `405`，`Allow: GET, HEAD`）；`/` 回 `index.html`，资源按扩展名给 `Content-Type`（`index.html` / 无扩展名 `no-cache`，`assets/**` 长缓存 `immutable`，响应带 `X-Content-Type-Options: nosniff`）。未知路径与 `/api/**` 未匹配路径都是 `404`，不做 SPA 回退；路径百分号解码后拒绝空段、`.` / `..`、反斜杠、控制字符、`:` 与盘符，并用 canonicalize 确认文件仍在静态根目录内。`--open` 用默认浏览器打开 `http://<addr>/?api=<api>&token=<token>`（走前端已有的查询参数注入），API 仍强制 `X-Riman-Token`。

## 5. 启动与关闭

| 阶段 | 动作 | 失败处理 |
|---|---|---|
| 1 | 解析 `RIMAN_HOME` / `RIMAN_DEV` / 默认根 `~/.riman`（ADR 0014）并只读探测旧根；无法确定主目录时回退当前目录并告警 | 主目录无法确定：回退 `<cwd>/data` 并告警 |
| 2 | 已初始化或全新安装时取单实例锁；`migration_required` 时不写盘、不取实例锁，进入迁移模式（只开放健康 / SSE / 迁移 / 初始化端点） | 已有实例：提示并退出（退出码 3） |
| 3 | 读设置 + 迁移 | 失败：只读模式启动（ADR 0008） |
| 4 | 起 tokio runtime 与 axum（端口 0） | 端口不可用：重试 3 次，失败则退出 |
| 5 | 打开窗口并注入 `baseUrl` + `token` + `saveModlistExport` 原生桥（仅 `save_modlist_export` 自定义命令：弹原生保存对话框，默认目录 `Paths::modlists_dir()` 即 `~/.riman/modlists`，默认文件名 `ModsConfig.xml`，原子写入后返回路径；浏览器 / mock 模式无此桥，回退下载） | 前端加载失败：显示内置错误页 |
| 6 | 后台预扫描（可取消） | 扫描失败：列表为空 + 错误横幅 |

关闭：窗口关闭事件 → 通知 server（SSE 长连接随之结束）→ 等待写任务（≤ 5 s）→ 释放锁 → 退出；重复关窗共享同一次收尾，不跳过等待。

## 6. 错误码

| code | 含义 | HTTP |
|---|---|---|
| `invalid_request` | 参数不合法 | 400 |
| `unauthorized` | token 缺失或错误 | 401 |
| `not_found` | 资源不存在 | 404 |
| `conflict` | 状态冲突（如实例被占用） | 409 |
| `sort_cycle` | 存在循环依赖（含路径） | 422 |
| `parse_error` | XML / JSON 解析失败（含位置） | 422 |
| `upstream_error` | Steam / GitHub / Rentry 失败 | 502 |
| `internal` | 未分类（不含敏感信息） | 500 |

## 7. 与 Python 版的对应关系

| Python | Rust | 说明 |
|---|---|---|
| `app/models/metadata/` | `core::mods`、`core::rules` | 模型 + 规则 |
| `app/controllers/sort_controller.py` | `core::sort` | 排序编排 |
| `app/utils/db_builder_core.py` | `core::db` + `integrations::steam` | 建库 |
| `app/utils/steam/` | `integrations::steam` | 三通道 |
| `app/utils/todds/`、`app/controllers/todds_controller.py` | `integrations::todds`、`server::todds` | TODDS 纹理优化 / 清理 |
| `app/utils/rentry/wrapper.py`、`app/services/import_export_service.py` | `integrations::rentry`、`server::rentry` | Rentry 导入 / 上传与报告生成 |
| `app/views/`、`app/windows/` | `apps/desktop` | 界面 |
| `app/cli/` | `crates/cli` | 命令行 |

## 8. 开发命令

| 命令 | 用途 |
|---|---|
| `make preflight` | 开工体检 |
| `make check-fast` | 文档 + fmt + clippy |
| `make check` | 加测试 |
| `make ui` | 前端检查与构建 |
| `make dev` | 桌面开发模式 |
| `make b` | 打包 |

## 9. 已知边界

- 桌面壳与 server 同进程，server 崩溃会带崩窗口；用 `catch_unwind` 包裹请求处理并对 panic 返回 `internal`（P2 验证）。
- 前端不直接读文件；所有路径以 `path_hash`（稳定哈希）暴露，避免把用户路径写进 DOM。
- 不支持多窗口共享同一 server（第二窗口复用同一 token，随主窗口关闭）。
