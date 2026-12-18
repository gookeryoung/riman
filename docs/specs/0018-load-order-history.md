# S0018 加载顺序历史与一键回滚

规格编号：S0018
来源代码：`crates/core/src/backups.rs`、`crates/core/src/mods/mods_config.rs`、`crates/core/src/settings/mod.rs`、`crates/server/src/api.rs`、`crates/server/src/settings.rs`、`crates/server/src/instance.rs`、`apps/desktop/src/components/LoadOrderHistoryDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/api.ts`
最后核对：2026-12-18
相关 ADR：ADR 0036、ADR 0012
相关约束：H8、H9、H10、H12、H18

本规格补充 S0002 / S0006 的加载顺序历史与回滚增量；与既有规格冲突时以本规格为准。

## 1. 备份目录与保留设置

- 目录：`<数据根>/backups/mods_config/`，由 `apply` 与 `restore` 共用；`troubleshoot` 的 `reset_mods_config` 仍写 `backups/troubleshoot/`，不并入本目录。
- 文件名：`ModsConfig-<unix 秒>.xml`；同秒冲突依次追加 `-1`、`-2`，溢出为 `-overflow`（`unique_backup_path`，见 `crates/core/src/mods/mods_config.rs`）。
- 每次写回目标前，若目标文件存在则先把原字节原子写入同目录新备份；随后渲染新配置并原子写回（H8 / H9）。
- 保留份数由设置 `max_backups` 控制：范围 `1..=100`，新建配置或缺字段文档的缺省值为 30；已有 `settings.json` 中写明的数值（包括旧默认 3）原样保留，`schema_version` 保持 1（H10）。写回或恢复成功后按 `prune_files` 保留最新 `max_backups` 份（按 mtime 降序、同时间文件名降序），剪枝失败只记 warning。

## 2. HTTP 接口

### 2.1 `GET /api/mods/config-backups`

- 只读端点，只读模式可用；不创建目录、不写文件、不改内存状态。
- 响应 `200 { items: [{ id, created_at, mod_count }] }`：
  - `id`：纯文件名（无目录、无绝对路径，只允许 ASCII 字母数字与 `._-`，以 `.xml` 结尾，不以 `.` 开头，不含 `..`）。
  - `created_at`：文件名 `ModsConfig-<unix 秒>[-...]` 里的 Unix 秒；文件名无合法时间戳时回落文件 mtime（取不到为 0）。
  - `mod_count`：备份 `activeMods` 去空条目后的条数。
- 只列出可被 `ModsConfig` 解析且 `activeMods` 非空的 `.xml` 文件；损坏 XML、空 `activeMods`、其他扩展名、子目录一律跳过，不报错。
- 排序：`created_at` 降序，同秒按 `id` 降序；最多返回 200 条。
- 目录不存在返回 `{ "items": [] }`；列表、任务消息与错误中不出现绝对路径（H12）。

### 2.2 `POST /api/mods/config-restore`

- 请求体：`{ "id": "<文件名>" }`，必须且只能包含字符串 `id`。
- 同步前置校验（起任务前返回）：
  - `id` 非法（路径分隔符、`..`、非 `.xml`、非常规字符等）→ `400 invalid_request`；
  - 备份文件不存在 → `404 not_found`；
  - 备份解析失败或 `activeMods` 为空 → `422 parse_error`；
  - 无活动实例、当前 `ModsConfig.xml` 不存在或解析失败 → `400 invalid_request`；
  - 已有未终态的 `apply` 或 `restore` 任务 → `409 conflict`。
- 成功返回 `202 { task_id }`，任务 `kind = restore`。
- 任务流程：读取备份并解析 `activeMods` → 读取当前 `ModsConfig.xml` → `set_active_mods` 只替换当前配置的激活列表（条目写规范小写 packageId，空条目跳过；保留当前文件的 `version`、`knownExpansions`、未知字段与编码）→ `write_to_with_backup` 先把当前原文件备份到 `backups/mods_config/` 再原子写回 → 按 `max_backups` 剪枝 → 用 `active_order_from_config` 刷新内存激活顺序（只映射本实例已安装模组，保留先扫到者并去重）→ 推 `mods_changed`（`active`、`inactive`）。
- 任务成功消息：`已恢复 {写回条目数} 个 activeMods 条目（其中 {未匹配数} 个未匹配本实例已安装模组）`；未安装的 packageId 照常写入磁盘配置，不擅自去重。

### 2.3 `GET /api/mods/config-backup-diff?id=<文件名>`

- 只读端点（ADR 0036 P1）：对比指定备份的 `activeMods` 与当前内存激活列表，返回恢复前差异预览；不写文件、不改内存状态。
- 校验口径与恢复一致：缺少 / 非法 `id` 或无活动实例 → `400 invalid_request`；备份不存在 → `404 not_found`；备份解析失败或 `activeMods` 去空后为空 → `422 parse_error`。
- 响应 `200 { id, added_count, removed_count, moved_count, added, removed, moved }`：
  - `added`：备份有而当前未激活（恢复后启用）；`removed`：当前激活而备份没有（恢复后停用）；`moved`：两边共有但共有序列位置变化。`added` / `moved` 按备份顺序，`removed` 按当前激活顺序。
  - 比较按规范化小写 packageId、去重保序；`added` 条目可能未安装（`installed=false`、`id=null`、`name` 回落 packageId）；已安装条目带 `id`（path_hash）与显示名。
  - 三类列表各最多 50 条，`*_count` 为去重后的总数；响应不含绝对路径（H12）。

## 3. 并发与互斥

- `apply` 与 `restore` 共用互斥集合：任一方存在未终态任务时，创建另一方返回 `409 conflict`。
- 写回与恢复都是单一写者，不会交错写入同一实例的 `ModsConfig.xml`。

## 4. 前端入口

- 模组管理页 `ModsPage` 顶部操作区在「检查」后提供「历史」按钮（不受设置只读限制，仅查看）。
- 新组件 `LoadOrderHistoryDialog.svelte`（`Modal` 承载）：
  - 打开时调用 `GET /api/mods/config-backups`，按返回顺序列出每条备份的本地时间（`formatUnix`）与模组数；空列表展示空状态，加载失败展示错误信息并可刷新。
  - 每条提供「恢复」，点击后经 `ConfirmDialog` 二次确认（展示本地时间与模组数，说明当前文件会先备份、只恢复启用列表）。
  - 每条提供「对比当前」，按需调用差异接口并在行内展开新增（恢复后启用）/ 移除（恢复后停用）/ 重排的计数与名单；与当前一致时显示「与当前激活列表一致」，列表超出 50 条时提示仅显示前 50 条；对比失败在行内展示错误；刷新列表时清空已加载差异并收起。
  - 恢复调用 `POST /api/mods/config-restore` 并轮询任务到终态；期间禁用所有恢复按钮（页面写操作由任务状态禁用）；成功后刷新模组列表、启动摘要与历史列表并提示「已恢复加载顺序」，失败按任务消息 / API 错误展示。
  - 设置只读时隐藏恢复能力并提示只读，仅保留查看与刷新。
- 前端契约：`apps/desktop/src/lib/types.ts` 的 `ConfigBackup` / `ConfigBackupList` / `ConfigBackupDiff` / `ConfigBackupDiffItem`；`apps/desktop/src/lib/api.ts` 的 `listConfigBackups()`、`getConfigBackupDiff(id)` 与 `restoreConfigBackup(id)`；`mockApi` 在 `applySort` 时记录历史、支持 `listConfigBackups` / `getConfigBackupDiff` / `restoreConfigBackup` 演示。
- 设置页「ModsConfig 备份保留份数」输入范围 `1..=100` 与文案同步。

## 5. 不变量

- 历史列表只读；`id` 不含路径；响应与错误不含绝对路径。
- 恢复前必有当前文件新备份；写回失败不得损坏原文件。
- 恢复只替换 `activeMods`，保留当前文件其余字段与编码。
- 同一实例同一时刻最多一个未终态的 `apply` / `restore` 任务。
- 剪枝后最新一份备份仍在，且不在恢复完成前删除本次使用的备份。

## 6. 测试映射

| 范围 | 测试 |
|---|---|
| 列表解析、排序、过滤、上限、id 安全、差异计算与 50 条上限 | `crates/core/src/backups.rs` 单测 |
| 列表接口、恢复写回、保留字段、恢复前备份、任务消息、校验错误码、差异预览、互斥与终态放行 | `crates/server/tests/api_e2e.rs` |
| 设置范围与默认值 | `crates/server/src/settings.rs` 单测、`crates/server/tests/api_e2e.rs` |
| API 包装与 mock 历史 / 差异 / 恢复 | `apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` |