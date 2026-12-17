# ADR 0020: 模组删除动作与订阅入口收口

Status: Implemented
Date: 2026-12-17
Related: ADR 0007、ADR 0018；S0006、S0007、S0009

## 背景

模组页列表只呈现已订阅 / 已安装的模组，但右键菜单与详情抽屉仍保留「订阅」入口（`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/components/DetailDrawer.svelte`），容易让用户误以为列表里可以订阅未安装条目；同时 Rust 版缺少 Python 原版 `ModDeletionMenu` 的删除入口（`F:\StudyCodes\RimSort-OLD\app\views\deletion_menu.py` 提供完全删除、保留 `.dds`、仅删 `.dds`、删除并取消订阅、删除并重新订阅五个动作）。新增删除动作涉及删除磁盘目录、更新 aux 库与 Steam 订阅联动，属于对外 HTTP 面与破坏性文件操作，按 `AGENTS.md` §3 / `docs/adr/README.md` 必须先定契约再实现。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 订阅入口收口 | 模组右键菜单与详情抽屉移除「订阅」入口，只保留「取消订阅 / 重新订阅」；「订阅」只保留在合集导入结果等未安装条目列表（`ModListIoDialog.svelte`）。不按订阅状态过滤模组列表：列表来源仍是扫描结果（含本地 / Git / SteamCMD 模组），只保证不在已安装模组上提供订阅入口 | 用户反馈：列表中只能是已订阅 / 已安装模组，不应在模组上提供订阅选项；Python 原版删除菜单也不含订阅项 | 保留「订阅」按钮并对已订阅模组置灰（入口语义仍混淆）；新增按 Steam 订阅状态过滤列表（本地 / Git / SteamCMD 模组无订阅态，且会改变既有扫描列表口径） | `apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/components/DetailDrawer.svelte` |
| D2 | 删除动作与领域规则 | 提供五个动作：`delete`（整目录删除）、`delete_keep_dds`（删除 `.dds` 以外条目，保留 `.dds`）、`delete_dds_only`（仅删除 `.dds`，扩展名大小写不敏感）、`delete_unsubscribe`、`delete_resubscribe`（后两者同整目录删除 + Steam 联动）。领域逻辑放 core：只允许当前实例 `local_folder`、`workshop_folder` 与 SteamCMD 内容目录的直接子目录；模组目录本身是符号链接直接拒绝，目录内符号链接只删链接不跟随；Windows 只读文件去属性重试；`mod_type = Ludeon` 或 `package_id` 以 `ludeon.rimworld` 开头的官方内容一律跳过（`official_expansion`） | 对齐 Python 版 `ModDeletionMenu` 五个动作与 `attempt_chmod` / `is_valid` 保护；H4 要求领域规则在 core；避免越界删用户目录 | 在 server / 前端拼路径删文件（绕过路径隔离、难测且违反 H4 / H5）；只提供整目录删除（丢失 Python 版保留 `.dds` 的清理用法）；允许删除官方内容（不可恢复且破坏游戏本体） | `crates/core/src/mods/delete.rs`、`crates/core/src/mods/mod.rs`、`crates/core/src/lib.rs` |
| D3 | HTTP 契约与删除后联动 | 新增 `POST /api/mods/delete`，body 严格 `{ action, ids }`，返回 `200 + ModDeleteResult = { deleted, failed[{id,reason}], skipped[{id,reason}], subscription_task_id, warning }`。全部校验与 Steam 门控（`delete_unsubscribe` / `delete_resubscribe` 需至少一个合法 pfid、`steam_client_integration=true` 且 Steamworks 就绪、无未终态 `steamworks` 任务）在删文件前完成；删除后除 `delete_dds_only` 外按 `aux_db_time_limit` 更新 aux（`<0` 保留 / `0` 删除行与标签关联 / `>0` 标 `outdated`）；SteamCMD 模组整目录删除且 `steamcmd_auto_clear_depot_cache=true` 时调 `acf_ops::purge_mods`；订阅动作用整目录删除成功且有合法 pfid 的模组复调 `/api/steam/unsubscribe` 或 `/api/steam/resubscribe` handler；有删除时重扫当前实例、保留有效激活顺序并推 `mods_changed`。失败原因只回固定码（`missing` / `not_allowed` / `io_error` / `official_expansion`），不含真实路径 | 对齐 Python 版删除后 aux / SteamCMD 清理语义；订阅任务复用 ADR 0018 的一次性子进程任务与门控；H11 / H12 要求本地回环鉴权且不暴露真实路径 | 前端直接删盘（绕过只读 / Steam 门控）；删除前先提交 Steam 订阅任务（删除失败时订阅状态已被改动）；逐条请求端点（多选删除需批量且一次事件刷新）；返回绝对路径（H12） | `crates/server/src/mods_delete.rs`、`crates/server/src/lib.rs`、`crates/core/src/aux_db/mod.rs` |
| D4 | 前端交互 | `ModsPage.svelte` 顶部操作栏在「清空」左侧新增「删除模组」下拉，五项按 `delete` / `delete_keep_dds` / `delete_dds_only` / 分隔线 / `delete_unsubscribe` / `delete_resubscribe` 排列；选中 ≥ 1 个模组且非只读 / 非阻塞时可用；选择动作先二次确认，确认后调 `deleteMods`，根据结果刷新列表与计数、清理详情缓存并 toast 成功 / 跳过 / 失败 / 订阅任务已提交 / 告警。类型与 API 补齐 `ModDeleteAction`、`ModDeleteRequest`、`ModDeleteFailure`、`ModDeleteResult`、`deleteMods`（含 mock） | 五选项需要分组避免误触订阅联动项；破坏性操作必须二次确认（与设置重置 / 排查动作一致）；H2 不引入组件库 | 每个动作平铺成五个顶栏按钮（拥挤且 760 宽度溢出）；无确认直接执行（破坏性操作）；复用右键菜单（多选批量删除无入口） | `apps/desktop/src/lib/modDelete.ts`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/stores/mods.svelte.ts` |

## 不变量

- **I1 先校验后删除**：任何 `400` / `404` / `409` 拒绝都发生在触碰磁盘之前；批内单条失败只进 `failed`，不中断同批其他条目。
- **I2 路径白名单与官方内容保护**：只删允许根目录的直接子目录，模组目录为符号链接直接记 `not_allowed`，删除过程不跟随目录内符号链接；官方内容（`Ludeon` / `ludeon.rimworld*`）永不删除。
- **I3 领域逻辑在 core**：动作枚举、路径限定、递归删除、`.dds` 过滤与只读重试在 `crates/core/src/mods/delete.rs`；server 只做协议校验、门控、aux / Steam 联动、重扫与事件（H4 / H5）。
- **I4 路径零泄露**：请求、响应、错误消息与任务文案都不含真实绝对路径（H12）。

## 方案

### 兼容与迁移

无破坏性变更：只新增端点、core 导出与前端下拉；不修改 `settings.json` / `aux.db` schema（沿用已有 `aux_db_time_limit` 与 `outdated` 字段）。既有 `/api/mods/active`、`/api/mods/import` 等端点不受影响；`ModsPage` 的删除下拉位于原有清空按钮左侧，窄屏按现有操作栏折行规则处理。

### 边界与例外

- `delete` 系列目录不存在记 `missing`；路径越界 / 模组目录为符号链接记 `not_allowed`；权限等 IO 失败记 `io_error`。
- `delete_keep_dds` 与 `delete_dds_only` 只有在目录内容被清空时才返回 `removed_dir = true`；未整目录移除时不触发 SteamCMD purge 与订阅联动，但仍重扫实例。
- aux 更新失败只记日志告警，不回滚已删除文件；SteamCMD ACF 缺失 / 不可解析 / 清理失败、订阅任务提交失败只写 `warning`，删除结果仍为 `200`。
- 没有活动实例时 `409 conflict`；设置只读时 `409 conflict`；任一 id 未知 `404 not_found`（整批不执行）。

## 测试清单

- core 单测：`crates/core/src/mods/delete.rs`（动作解析；整目录删除；保留 `.dds`；仅删 `.dds`；越界 / 嵌套 / 缺失拒绝；只读文件；unix 符号链接不跟随）。
- HTTP E2E：`crates/server/tests/api_e2e.rs`（`mods_delete_*`：请求 / 只读 / 未知 id / Steam 门控校验；五个动作磁盘结果、aux 删除与 `outdated`、SteamCMD purge、跳过官方内容、`mods_changed` 事件）。
- 前端：`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`；`make ui`。
- 手动验证（2026-12-17，Windows 本机 + 运行中的 Steam 客户端）：`make check`、`make ui` 全绿；真实前端（headless Edge 加载同一份 `dist`）验证删除下拉五项顺序与分隔线、无独立「订阅」入口、本地模组订阅项置灰、工坊模组在 Steamworks 就绪后启用、二次确认文案正确；隔离目录实测五个删除动作（含只读文件、官方内容跳过、SteamCMD ACF 与 depotcache 清理）；真实工坊模组实测 `delete_unsubscribe`（任务 `取消订阅完成：1 个条目`，Steam 日志 `Unsubscribed from item 3679611484`，目录已删除）与 `delete_resubscribe`（任务 `重新订阅完成：1 个条目`，Steam 日志 `Subscribed to item` / `Download item result : OK`，重新下载的 7 个文件 SHA256 与删除前一致）；`rimsort-desktop.exe` 桌面壳可启动并加载 WebView2。已知行为：`delete_resubscribe` 的 Steam 重新下载完成后服务端不自动重扫，需重启或重扫后该模组才会重新出现在列表。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | `POST /api/mods/delete` 五个动作、core 删除域逻辑、aux / SteamCMD / 订阅联动、前端删除下拉与订阅入口收口 | 中（破坏性文件操作，靠路径白名单、先校验后删除与二次确认收敛） |

## 后果

- **正向**：补齐 Python 版删除菜单五个动作；已安装模组的订阅入口语义清晰；批量删除一次校验、一次刷新并保留可恢复信息（aux 可标 `outdated`）。
- **负向**：新增端点与核心删除模块；删除后重扫全量模组列表，超大模组目录删除耗时随目录大小增长。
- **风险与缓解**：路径越界 / 符号链接由 core 白名单拒绝并配单测；Steam 门控在删文件前完成，避免删后才发现无法联动；订阅任务失败只告警不丢删除结果。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/mods/delete.rs`、`crates/core/src/aux_db/mod.rs`、`crates/server/src/mods_delete.rs`、`apps/desktop/src/lib/modDelete.ts`、`apps/desktop/src/components/pages/ModsPage.svelte` | `crates/core/src/mods/delete.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | `7315da0` |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented；P0 已落地（`7315da0`）。
- 已完成：core 删除域逻辑与 aux 清理、server `POST /api/mods/delete` 与 E2E、前端删除下拉与订阅入口移除、规格书 S0006 / S0007 / S0009；`make check` 与 `make ui` 通过。
- 下一步：无；后续若需按订阅状态过滤模组列表或增加更多删除动作，另起 ADR 重新评估。
- 已知坑：Windows 下 unix 符号链接单测被 `cfg(unix)` 跳过；未启用 Steamworks feature 的构建只覆盖订阅门控，不创建真实 Steamworks 子进程任务；`delete_keep_dds` / `delete_dds_only` 未整目录移除时不触发 Steam 联动。