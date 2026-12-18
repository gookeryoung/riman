# S0023 行内诊断、关系高亮与检查定位

规格编号：S0023
来源代码：`crates/core/src/mods/relations.rs`、`crates/server/src/mod_diagnostics.rs`、`crates/server/src/mod_relations.rs`、`crates/server/src/api.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/lib/list/diagnostics.ts`、`apps/desktop/src/lib/list/relations.ts`、`apps/desktop/src/lib/checkFilter.ts`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/components/CheckDialog.svelte`
最后核对：2026-12-18
相关 ADR：ADR 0040
相关约束：H4、H10、H12、H18、H19

本规格补充 S0006 的 HTTP 端点与 S0007 的前端契约；与既有规格冲突时以本规格为准。

## 1. 只读端点

### `GET /api/mods/diagnostics`

- 沿用 mods 端点 token 与迁移门禁；只读模式可用；不写盘、不改内存、不联网。
- 复用 `/api/check` 同一检查管线（`build_check_view`）后的视图归并，响应 `{ "items": [{ "id", "kinds" }] }`：
  - `missing_dependencies.owner_id` → `missing_dependency`；
  - `load_order_violations.owner_id` → `load_order`（只标违规拥有者，不标目标）；
  - `duplicate_packages.kept_id` 与 `duplicate_id` → `duplicate`（双边）；
  - `version_issues` 仅 `code == "version_mismatch"` → `version_mismatch`（`use_this_instead` 不计）。
- `kinds` 去重且固定顺序 `missing_dependency → load_order → duplicate → version_mismatch`；仅含至少命中一项的模组；`items` 按 `id`（`path_hash`）升序；空库 / 无问题 `{ "items": [] }`。
- 响应不含模组名、路径、packageId 或问题正文；错误口径与 `/api/check` 一致且不泄漏路径。

### `GET /api/mods/relations?id=<path_hash>`

- 同一门禁与只读约束。`id` 必填、非空、长度 ≤ 256、仅 ASCII 字母数字与 `- _ . :`；缺失或非法返回 `400 invalid_request`；未知 `id` 或无实例返回 `404 not_found`；固定错误消息不含路径。
- 响应 `{ "id", "dependencies", "dependents", "linked", "translations" }`：四组均为已安装模组的 `path_hash`，去重、不含自身、按字典序升序。
- 口径（`riman_core::compute_relations` 纯函数）：
  - `dependencies`：选中模组 `dependencies` 按声明顺序以主 packageId（不区分大小写）匹配首个已安装模组；不解析备选 id、不含缺失依赖、排除自身。
  - `dependents`：其他已安装模组的 `dependencies` 主 id 或 `alternativePackageIds` 命中选中主 packageId；排除自身。
  - `linked`：与选中共享同一非空 `link_id` 的其他已安装模组（aux 联动归属；aux 缺失 / 不可读按无联动降级）。
  - `translations`：参考性启发式。候选须为有效且非官方模组，名称或 packageId 含线索词（`translation` / `translate` / `localization` / `localisation` / `language pack` / `languagepack` / `zh-cn` / `zh_cn` / `simplified chinese` / `汉化` / `翻译` / `翻譯` / `简中` / `簡中` / `简体中文` / `簡體中文` / `中文化`，不区分大小写），且满足任一：声明依赖选中（主或备选 packageId）；规范化名称包含选中规范化名称且选中名 ≥ 2 字符；packageId 以「选中主 packageId + `.`」开头。不读 `Languages/`、不联网、不保证完整或精确。
- 无 `About.xml` / packageId 的候选跳过；不设人为截断。

## 2. 行内诊断徽标与关系高亮

- `types.ts`：`ModIssueKind`、`ModIssueFlags`、`ModDiagnosticItem`、`ModDiagnosticsResponse`、`ModRelations`；`api.ts`：`getModDiagnostics()`、`getModRelations(id)`（`id` 经 `encodeURIComponent`）。`mockApi.ts` 提供同形诊断与关系（至少覆盖活动与未活动行，未知关系 id 返回 404）。
- `diagnostics.ts`：`DIAGNOSTIC_KINDS` 固定四类；`DIAGNOSTIC_META` 定义图标（`layers` / `sort` / `copy` / `refresh`）与 i18n key `list.issue.*`；`issueFlagsFromItems` 合并重复 id、忽略未知 kind；`diagnosticItemsFromReport` 与 Rust 同映射供 mock 使用。
- `ModRow.svelte` 在既有徽标后按固定顺序追加最多四个诊断徽标（`data-issue-kind`、`title`、`aria-label`）；`.row-badges` 单行、空间不足横向裁剪（`min-width: 0` / `overflow: hidden`）；不换行、不改 `--row-height`、padding、`DEFAULT_ROW_HEIGHT` 与虚拟窗口命中假设。
- `ModsStore` 持有 `diagnostics` / `diagnosticsLoaded`，在 `ModsPage` 挂载、`loadAll`、`refreshAll` 静默加载；请求序号防竞态；失败保留旧值或空对象、不弹 toast。
- 选中行（`selectedId`）驱动 `loadRelations(id)`：`select(id)` 时清空旧关系并请求，空选择 / 切换 / 删除选中时清空；过期响应按序号与 `selectedId` 丢弃；失败置空不报错。
- `relations.ts`：`relationRoleFor(id, selectedId, relations)` 返回单值角色，优先级 `dependency > dependent > translation > linked`；自身、空选、`relations.id` 与选中不一致返回 `null`；文案 key `list.relation.*`。
- `ModRow` 根节点带 `relation-<role>` 类与 `data-relation`，`app.css` 仅用背景色 / inset 左侧条强调（`.selected` 优先），不改变行高、padding 或布局；两栏均按同一选中状态高亮；`title` / `aria-label` 附带关系说明。

## 3. 检查弹窗筛选与定位行

- `checkFilter.ts`：`CheckSeverityFilter`（`all` / `error` / `warning` / `info`）、`CheckCategoryFilter`（`all` / `version` / `dependency` / `compatibility` / `load_order` / `integrity` / `duplicate` / `configuration`）、`DEFAULT_CHECK_FILTER`、`emptyCheckReport()`、`filterCheckReport(report, filter)`。默认全选时原样返回报告；过滤只改展示字段并重算 `error_count` / `warning_count` / `info_count` / `total_issues`，保留 `active_mods` / `inactive_mods` / `game_version`，不修改原报告。
- 严重度口径：版本 `warning`；缺失依赖 `kind == "not_active"` 或 `owner_active` 为 `error` 否则 `warning`；环 `error`；不兼容 `both_active` 为 `error` 否则 `warning`；顺序违规 `warning`；无效模组 `error`；重复 `warning`；配置取 `issue.severity`；`unknown_active_paths` 视为 1 条 `warning` 且仅在类别 `configuration` 与严重度 `all` / `warning` 下计入。类别映射：`cycles` 归 `dependency`；`unknown_active_paths` 归 `configuration`。
- `CheckDialog.svelte` 顶部提供严重度 / 类别下拉、激活筛选时的「显示 N / 共 M 项」与重置按钮；`report.total_issues == 0` 显示全部通过；原文有但过滤后 `view.total_issues == 0` 显示「当前筛选没有匹配问题」与重置；所有卡片基于过滤视图渲染；修复计划生成 / 应用仍基于完整报告 `plan`，完整性勾选不变。
- 问题中的模组名按钮改为关闭弹窗并调用 `mods.revealMod(id)`：先查当前两列表，未命中则用默认查询拉全量快照确认所属列表；若目标不在当前过滤结果则重置该列表筛选与折叠组并重载，仅展开目标折叠组；仍不可见或不存在则 toast `toast.mod_not_found` 并返回 `false`。成功时设置 `revealRequest = { id, list, nonce }`，仅对应列表的 `ModList` 消费：选中、`scrollRowIntoView`、加约 1.3 s 的 `reveal-flash` 动画并 `consumeReveal(nonce)`；窄屏切到目标列表。定位只改界面状态，不改激活顺序、不写盘。

## 4. i18n 与测试

- `zh.ts` / `en.ts` 同步 `list.issue.*`、`list.relation.*`、`check.filter.*`、`toast.mod_not_found`。
- 测试：core `relations` 单测；server `mod_diagnostics` 单测与 `api_e2e.rs` 端点 / 排序 / 400 / 404 / 401 / 只读模式 / 手稿与 aux 字节不变 / 响应脱敏；前端 `diagnostics.test.ts`、`relations.test.ts`、`checkFilter.test.ts`、`mods.test.ts`（诊断静默、关系竞态、reveal 定位）、`api.test.ts`、`mockApi.test.ts`。
- 只读 / 离线降级：两端点与前端辅助全部离线可用；诊断或关系失败不阻塞列表与检查弹窗，徽标高亮静默缺失（H19）。