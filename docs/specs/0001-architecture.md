# S0001 架构总览

规格编号：S0001
来源代码：`crates/core/src/lib.rs`、`crates/server/src/lib.rs`、`crates/cli/src/main.rs`；`apps/desktop/src-tauri/src/main.rs`（规划中）
最后核对：2026-12-15（P0 已落地：workspace + core 读取链 + server 回环面 + CLI `serve`；桌面壳未建，Svelte 界面 P0/P1 已落地）
相关 ADR：ADR 0001、ADR 0007、ADR 0009
相关约束：H4、H5、H11

## 1. 形态

RimSort（Rust 版）是一个桌面应用：Tauri 2 窗口承载 Svelte 5 界面，进程内嵌一个只监听回环的 axum 服务，
领域逻辑在 `rimsort-core`，外部世界（Steam / GitHub / git / SteamCMD）在 `rimsort-integrations`。

| 进程 | 职责 | 生命周期 |
|---|---|---|
| 桌面主进程 | 窗口 + 内嵌 server + 领域调用 | 用户启动到关闭 |
| `rimsort serve` | 独立 server（无窗口），供浏览器 / 自动化 | 命令行控制 |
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
| `rimsort-core` | serde、quick-xml、rusqlite、rayon、thiserror、tracing | tauri、axum、reqwest、tokio 运行时 |
| `rimsort-integrations` | core、reqwest、git2、tokio、tracing | tauri、axum |
| `rimsort-server` | core、integrations、axum、tokio、tower | tauri |
| `rimsort-cli` | core、integrations、server、clap、tokio | tauri |
| `apps/desktop/src-tauri` | tauri、server | 领域逻辑 |

H4 的可判定口径：`cargo tree -p rimsort-core` 的输出里不出现上表「禁止」列的任何 crate。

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

## 4. HTTP 面（草案）

所有端点前缀 `/api`，除 `/api/health` 外都要求 `X-RimSort-Token`。

| 方法 | 路径 | 用途 |
|---|---|---|
| GET | `/api/health` | 存活与版本（无鉴权，仅回环） |
| GET | `/api/bootstrap` | 设置摘要、实例、模组计数、库状态 |
| GET | `/api/mods` | 模组列表（支持 `?filter=&sort=&limit=&offset=`） |
| GET | `/api/mods/{path_hash}` | 单个模组详情 |
| POST | `/api/mods/active` | 启用 / 禁用 / 重排（批量） |
| POST | `/api/sort` | 触发排序（返回任务 id） |
| POST | `/api/sort/apply` | 写回 `ModsConfig.xml` |
| GET | `/api/dbs` | 数据库状态（版本、条目数、更新时间） |
| POST | `/api/dbs/update` | 更新指定库（任务） |
| GET | `/api/settings` | 读取设置（凭据掩码） |
| PATCH | `/api/settings` | 修改设置（白名单字段） |
| GET | `/api/tasks` | 任务列表 |
| POST | `/api/tasks/{id}/cancel` | 取消任务 |
| GET | `/api/events` | SSE：任务进度、库变更、错误 |

约定：写操作返回 `202 + task_id` 或 `200 + 结果`；错误体统一为 `{code, message, details}`。

前端契约以 `apps/desktop/src/lib/types.ts` 为唯一类型源（字段 snake_case），当前是**待实现契约**：

- `/api/mods` 查询参数：`list`、`query`、`field`、`sources`、`type`、`tags`、`tag_mode`、`include_no_tags`、`sort`、`desc`、`offset`、`limit`；响应 `{ total, offset, limit, items }`，`items` 为 `ModSummary`。
- `/api/bootstrap` 响应：`{ version, instance, counts, dbs, read_only, read_only_reason, settings }`，其中 `counts` 含 `active / inactive / total / warnings / errors`。
- 详情 `ModDetail` 在 `ModSummary` 上增加 `description`、`folder`、`steam_url`、`published_file_id`、`folder_size`、`last_touched`、`filesystem_modified`、`workshop_updated`、`notes`、`dependencies`、`dependents`、`preview_url`。
- P0 的 `crates/server` 目前只实现 `filter / limit / offset` 与精简 bootstrap；对齐前桌面界面用 `?mock=1` 的演示数据，类型定义是后端要补齐的契约。

## 5. 启动与关闭

| 阶段 | 动作 | 失败处理 |
|---|---|---|
| 1 | 解析 `RIMSORT_HOME` / 平台目录 | 回退到当前目录并告警 |
| 2 | 取单实例锁 | 已有实例：提示并退出（退出码 3） |
| 3 | 读设置 + 迁移 | 失败：只读模式启动（ADR 0008） |
| 4 | 起 tokio runtime 与 axum（端口 0） | 端口不可用：重试 3 次，失败则退出 |
| 5 | 打开窗口并注入 `baseUrl` + `token` | 前端加载失败：显示内置错误页 |
| 6 | 后台预扫描（可取消） | 扫描失败：列表为空 + 错误横幅 |

关闭：窗口关闭事件 → 通知 server → 等待写任务（≤ 5 s）→ 释放锁 → 退出。

## 6. 错误码

| code | 含义 | HTTP |
|---|---|---|
| `invalid_request` | 参数不合法 | 400 |
| `unauthorized` | token 缺失或错误 | 401 |
| `not_found` | 资源不存在 | 404 |
| `conflict` | 状态冲突（如实例被占用） | 409 |
| `sort_cycle` | 存在循环依赖（含路径） | 422 |
| `parse_error` | XML / JSON 解析失败（含位置） | 422 |
| `upstream_error` | Steam / GitHub 失败 | 502 |
| `internal` | 未分类（不含敏感信息） | 500 |

## 7. 与 Python 版的对应关系

| Python | Rust | 说明 |
|---|---|---|
| `app/models/metadata/` | `core::mods`、`core::rules` | 模型 + 规则 |
| `app/controllers/sort_controller.py` | `core::sort` | 排序编排 |
| `app/utils/db_builder_core.py` | `core::db` + `integrations::steam` | 建库 |
| `app/utils/steam/` | `integrations::steam` | 三通道 |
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