# S0009 模组删除契约

规格编号：S0009
来源代码：`crates/core/src/mods/delete.rs`、`crates/core/src/aux_db/mod.rs`、`crates/server/src/mods_delete.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/lib/modDelete.ts`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/components/DetailDrawer.svelte`
最后核对：2026-12-17
相关 ADR：ADR 0020
相关约束：H2、H4、H5、H11、H12、H14、H18

`POST /api/mods/delete` 批量删除已扫描模组，对齐 Python 原版 `ModDeletionMenu` 的五个动作，并可联动 Steam 取消 / 重新订阅。端点沿用 S0006 的鉴权与错误体约定：除 `/api/health` 外需 `X-RimSort-Token`，错误体为 `{ code, message, details }`。

## 1. 请求与校验

- body 严格为 JSON 对象 `{ "action": string, "ids": string[] }`。未知字段、非对象、缺少字段、非法 `action`、`ids` 非数组 / 空数组 / 含非字符串或空字符串均 `400 invalid_request`；`ids` 去重保序。
- `action` 只取 `delete` / `delete_keep_dds` / `delete_dds_only` / `delete_unsubscribe` / `delete_resubscribe`（见 §2）。
- 任一 `id` 不在当前内存模组列表 `404 not_found`；设置只读 `409 conflict`；没有活动实例 `409 conflict`。
- 所有校验与 Steam 门控都在删文件之前完成，拒绝时磁盘保持原样（I1）。
- `delete_unsubscribe` / `delete_resubscribe` 额外门控（同 `/api/steam/*`）：所选模组至少有一个合法纯数字 `published_file_id`，否则 `400`；当前实例 `steam_client_integration = true` 且 Steamworks 就绪（`AppState::require_steamworks`），否则 `400`；已存在未终态 `kind = steamworks` 任务 `409 conflict`。

## 2. 删除动作

| action | 磁盘效果 | 订阅联动 |
|---|---|---|
| `delete` | 递归删除整个模组目录（只读文件去属性后重试） | 无 |
| `delete_keep_dds` | 删除除 `.dds`（扩展名大小写不敏感）以外的全部条目并清理空目录，保留 `.dds` | 无 |
| `delete_dds_only` | 只删除 `.dds` 文件（含指向 `.dds` 的符号链接本身）并清理空目录 | 无 |
| `delete_unsubscribe` | 同 `delete` | 删除后对整目录删除成功且有合法 pfid 的模组提交 `/api/steam/unsubscribe` 任务 |
| `delete_resubscribe` | 同 `delete` | 删除后对整目录删除成功且有合法 pfid 的模组提交 `/api/steam/resubscribe` 任务 |

删除规则：

- 只允许删除当前实例 `local_folder`、`workshop_folder` 与 SteamCMD 内容目录（`<steamcmd_install_path>/steamapps/workshop/content/294100`）的**直接子目录**；模组目录本身是符号链接或路径不在任一已规范化根目录的下一层时记 `failed`（`reason = not_allowed`），不删任何文件。
- 目录内符号链接一律只删链接本身、不跟随（`remove_tree` / `walk_delete`），避免越界删除。
- 官方内容保护：`mod_type = Ludeon` 或 `package_id` 以 `ludeon.rimworld` 开头（大小写不敏感）的模组记 `skipped`（`reason = official_expansion`），不触碰任何文件。
- 单条磁盘失败记入 `failed`，不中断同批其他模组：目录不存在 `missing`、越界 / 拒绝 `not_allowed`、其他 IO `io_error`。失败原因只回固定码，不回显真实路径（H12）。

## 3. 删除后联动

- **TODDS 已转换状态**：存在成功删除（`deleted` 非空）时按 `path_hash` 清除 `<root>/todds-converted.json` 记录（含 `delete_dds_only` / `delete_keep_dds`；写失败只记告警，ADR 0025）。
- **aux 库**：除 `delete_dds_only` 外，删除成功的条目按设置 `aux_db_time_limit` 更新 `dbs/aux.db`：`< 0` 保留、`0` 删除 aux 行及标签关联并清理孤立标签、`> 0` 仅对已有 aux 行标记 `outdated`；写失败只记日志告警，不回滚已删除文件、不影响响应。
- **SteamCMD 清理**：`mod_type = SteamCmd`、整目录删除且有合法 pfid 的条目，在 `steamcmd_auto_clear_depot_cache = true` 时调用 `acf_ops::purge_mods` 清理 ACF 与 depotcache；ACF 缺失 / 不可解析 / 清理失败写入 `warning`，不回滚删除。
- **订阅任务**：`delete_unsubscribe` / `delete_resubscribe` 仅对整目录删除成功（`delete` 类语义）且有合法 pfid 的模组收集 pfid（去重保序），在删除与重扫完成后复调 `/api/steam/unsubscribe` 或 `/api/steam/resubscribe` handler 提交任务；成功返回 `subscription_task_id`，提交失败把原因追加进 `warning`，删除结果仍保留。
- **重扫与事件**：存在成功删除（`deleted` 非空）时在 blocking 池重扫当前实例，用重扫结果替换模组列表并保留仍有效的内存激活顺序，推 `mods_changed`（`active` / `inactive`）；重扫失败时按已删除 id 从内存列表剔除，不把旧目录留在列表里。

## 4. 响应

`200 + ModDeleteResult`：

| 字段 | 类型 | 说明 |
|---|---|---|
| `deleted` | `string[]` | 删除成功的 `path_hash`，保持请求顺序 |
| `failed` | `{ id, reason }[]` | 失败条目；`reason` 为 `missing` / `not_allowed` / `io_error` |
| `skipped` | `{ id, reason }[]` | 按规则跳过的条目；`reason` 为 `official_expansion` |
| `subscription_task_id` | `string` 或 `null` | 删除后提交的 `steamworks` 任务 id；未提交为 `null` |
| `warning` | `string` 或 `null` | 非致命告警（SteamCMD ACF 清理失败、订阅任务提交失败等） |

响应与错误消息不含真实文件系统路径（H12）。

## 5. 前置约束（I1–I4）

- **I1 先校验后删除**：任何 `400` / `404` / `409` 拒绝都发生在触碰磁盘前；批内按条目隔离失败。
- **I2 路径白名单**：只删允许根目录的直接子目录，模组目录为符号链接直接拒绝，删除过程不跟随符号链接；官方内容永不删除。
- **I3 领域逻辑在 core**：动作枚举、路径限定、递归删除、`.dds` 过滤、只读重试在 `crates/core/src/mods/delete.rs`；server 只做 HTTP 校验、门控、aux / Steam 联动、重扫与事件（H4 / H5）。
- **I4 路径零泄露**：请求与响应、错误消息、任务文案都不含真实绝对路径。

## 6. 前端

- 类型见 `apps/desktop/src/lib/types.ts`：`ModDeleteAction`、`ModDeleteRequest`、`ModDeleteFailure`、`ModDeleteResult`；`api.ts` 提供 `deleteMods`，`mockApi.ts` 提供同形模拟，`lib/stores/mods.svelte.ts` 暴露 `deleteMods` 动作。
- 动作元数据与结果文案集中在 `apps/desktop/src/lib/modDelete.ts`（标签 / 说明 / 确认文案 / 结果 toast）；`ModsPage.svelte` 顶部操作栏在「清空」左侧新增「删除模组」下拉菜单，列出五个选项（`delete_unsubscribe` 前有分隔线），选中 ≥ 1 个模组且非只读 / 非阻塞时可用；选择动作后先二次确认，确认后调 `POST /api/mods/delete`，按结果刷新列表与计数、清理详情缓存并弹出结果 toast（含跳过官方内容、失败原因、订阅任务已提交、告警）。
- 模组列表只呈现已订阅 / 已安装模组，因此右键菜单（`ModList.svelte`）与详情抽屉（`DetailDrawer.svelte`）移除「订阅」入口，只保留「取消订阅 / 重新订阅」；「订阅」仅在合集导入结果等未安装条目列表（`ModListIoDialog.svelte`）保留。
- 检查结果弹窗（`CheckDialog.svelte`）的「模组完整性」分类支持勾选 `invalid_mods` 条目后清理（全选 / 取消全选、二次确认、只读禁用）：调用 `POST /api/mods/delete` 的 `delete` 动作直接删除所选模组目录，不要求有效 `published_file_id`，也不联动 Steam 取消订阅，避开 `delete_unsubscribe` 的 Workshop 编号门控；清理成功后自动重新请求 `GET /api/check` 并保留仍有效的勾选。

## 7. 测试

- core 单测：`crates/core/src/mods/delete.rs`（动作解析、整目录删除、保留 `.dds`、仅删 `.dds`、越界 / 嵌套 / 缺失拒绝、只读文件、unix 符号链接不跟随）。
- HTTP E2E：`crates/server/tests/api_e2e.rs`（`mods_delete_*`：请求 / 只读 / 未知 id / Steam 门控校验，以及五个动作的磁盘结果、aux 删除 / outdated、SteamCMD purge、跳过官方内容、`mods_changed` 事件）。
- 前端：`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`。