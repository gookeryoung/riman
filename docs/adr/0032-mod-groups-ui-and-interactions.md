# ADR 0032: 分组管理与联动拖动交互

Status: Implemented
Date: 2026-12-17
Related: ADR 0031（数据模型与端契）、ADR 0030（活动列表分隔线）、ADR 0007（前端契约）、ADR 0012（aux 编辑）；S0006、S0007、S0016
相关约束：H2、H3、H7、H8、H14、H16、H18

## 背景

ADR 0031 只给了数据与端点；本 ADR 定前端交互。现状证据：

- `ModList.svelte` 已有共享多选选择、指针拖拽、右键菜单与键盘导航（`apps/desktop/src/lib/list/ModList.svelte:156-373`），拖拽会话是纯函数状态机（`apps/desktop/src/lib/dnd/session.ts`），`ModsStore.move`（`apps/desktop/src/lib/stores/mods.svelte.ts:415-494`）把 `DropPayload` 落成乐观更新 + `POST /api/mods/active`。
- `FilterCard.svelte` 有来源 / 类型 / TODDS / 标签筛选（`apps/desktop/src/components/FilterCard.svelte:173-294`），没有分组筛选。
- 没有分组管理界面、没有联动概念、没有撤销 / 重做、没有标签管理界面（`knownTags` 只是从已加载模组收集的字符串，`apps/desktop/src/lib/stores/mods.svelte.ts:144-166`）。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 分组管理界面 | 新增 `GroupsDialog.svelte`（入口：FilterCard 分组行的「管理分组」链接 + 模组页工具菜单）：列出分组（颜色点、名称、成员数），支持新建（名称 + 色板，取自 `DetailDrawer` 的 `COLOR_PRESETS` 同款十六进制值）、重命名、改色、上移 / 下移调整顺序（`PUT /api/groups/order`）、删除（`ConfirmDialog` 确认，成员变未分组）；成功后刷新分组 store 与两个列表 | 复用现有对话框 / 确认框 / 色板与 `tools/*Dialog.svelte` 结构，无新依赖（H2） | 把分组管理塞进 FilterCard 行内（筛选区太挤，重命名输入框难放）；新独立页面（导航栏只留 5 页） | `apps/desktop/src/components/GroupsDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/stores/groups.svelte.ts` |
| D2 | 批量工具条（选区动作） | `ModList.svelte` 在 `selectionInList` 时于 pane-head 显示工具条：`设组` 下拉（「未分组」+ 各分组，选中即 `POST /api/mods/group`）、`设为联动`、`取消联动`、`启用`（list = inactive 时把所选按当前相对顺序移到活动列表末尾）、`停用`（list = active 时移到未启用列表顶部）。官方内容（`source = "expansion"`）在设组 / 联动前由前端剔除，剔完为空则 toast 提示且不发请求；启用 / 停用不剔除官方（DLC 可停用，见 S0008） | 选区已有一处集中显示位置；批量设组走一个端点一次请求（ADR 0031 D3）；与既有单行双击 / 右键语义一致（启用追加末尾、停用移出） | 每个动作拆成独立按钮再挤在行尾（760 宽溢出）；右键菜单逐项挂批量（发现性差）；对官方内容静默 400（体验差） | `apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/lib/stores/mods.svelte.ts` |
| D3 | 联动集建立 / 解除与行内标记 | 「设为联动」：剔除官方、去重后 < 2 → toast；否则 `POST /api/mod-links { ids }` 并刷新 `groups.links`；「取消联动」：`POST /api/mod-links/unlink { ids }`。`ModRow`：`link_id != null` 显示联动徽标（`title` 说明）；当**无活动筛选**且该集在活动列表的活跃成员不连续时，徽标带「松散」样式与提示（`looseLinkIds` 由 `ModsStore` 计算）。右键菜单项：`聚拢联动组`（仅 `link_id != null` 时可用）→ `mods.gatherLink(id)`：取全量活动顺序，把该集活跃成员整块移动到该集首位成员的当前位置；已连续则 no-op toast | 联动数据来自服务端，刷新 / 重启不丢；松散只在无筛选时可判定（筛选隐藏成员会误判），有筛选时不给假提示 | 前端自行维护联动（刷新丢失）；筛选态也判松散（误报）；「聚拢」自动在排序后触发（违反 ADR 0031 D7） | `apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/lib/stores/groups.svelte.ts` |
| D4 | 联动拖动（块移动） | `ModsStore.move` 把 `payload.ids` 扩展为所在联动集的成员：同一活动列表内拖动扩展到当前活动的联动成员（按全量活动列表，覆盖被筛选隐藏的成员）；跨列表拖动（active→inactive、inactive→active）扩展到联动集两端的全部成员，整体进入目标列表（拖到未活动时全部活动成员一起停用；拖到活动时整块插入活动顺序，含原本已在活动列表的成员，按目标可见列表的非移动锚点落位）。后续乐观更新、`computeActiveOrder`（含 anchor 是否属于移动集的判断）与 `setActive` 统一使用扩展后的 ids，成功提示计数用扩展后数量。`DragLayer` 在拖起的是联动成员时显示「联动 · N 个」；`Alt+↑/↓` 与右键置顶 / 置底走 `move`，自动享受块移动 | 联动语义应覆盖跨列表整体迁移，拖起任一成员即整组一起过去；同一联动集可跨两列表，按全量 active + inactive 展开才能一次带走 | 仍只扩展 active→active（跨列表拖动只动被拖项，联动形同虚设，用户反馈）；跨列表只扩 source 端成员（目标端已有联动成员会留在原位，破坏联动块连续性） | `apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/components/DragLayer.svelte`、`apps/desktop/src/lib/dnd/session.ts` |
| D5 | 分组筛选 / 排序 / 折叠 | `ModQuery.group`（组 id 数字、「ungrouped」或 null，默认 null，`encodeModQuery` 写 `group` 参数），`hasActiveFilters` / `countFilters` / `resetFilters` 与 FilterCard chips 同步；FilterCard 新增「分组」行：`未分组` + 各分组单 chips +「管理分组」链接；`SortKey` 增加 `"group"`。**折叠**：`ModListState.collapsedGroups: number[]`（仅未启用列表生效，内存态）；在 FilterCard 分组行每个组 chip 旁放折叠开关（`aria-pressed`），折叠后 `ModList` 用派生 `items` 过滤掉该组成员（虚拟窗口 / 命中测试 / 键盘导航全部基于过滤后的 `items`），列表底部提示「已折叠 N 个分组（M 个模组）」并提供「全部展开」 | 折叠不改服务端查询与分页契约，纯展示层过滤；分组筛选与排序走 ADR 0031 D6 端点 | 把折叠状态写进 settings（无必要持久化）；用分组标题行重写虚拟列表（`windowing.ts` 假定等高行，改动面与回归风险大） | `apps/desktop/src/components/FilterCard.svelte`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/lib/api.ts` |
| D6 | 撤销 / 重做（内存态活动列表） | `ModsStore` 维护 `undoStack` / `redoStack`（各最多 50 步，元素为完整活动列表 id 顺序）：`move` 成功改动活动顺序、`clearActive` 改动时把变更前的全量顺序压入 undo 并清空 redo；`undo()` / `redo()` 调 `setActive` → `dirty = true` → `refreshAll()` → `onChanged`；`loadAll()`（实例切换 / 首屏）清空两栈。窗口级快捷键：`Ctrl/Cmd+Z` 撤销、`Ctrl/Cmd+Shift+Z` 或 `Ctrl+Y` 重做（焦点在 input / textarea / select / contenteditable 时不拦截）；头部出现「撤销 / 重做」小按钮并带 disabled 与 tooltip | 只存 id 数组，快照成本低；与现有「内存态活动列表 + 保存才落盘」模型一致（ADR 0010 I3） | 服务端持久化撤销历史（越权扩大范围，无需求）；基于拖拽逆操作推算（多步与 clearActive 难以还原） | `apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/components/pages/ModsPage.svelte` |
| D7 | 标签管理（P2） | 新增端点：`GET /api/tags` → `{ items: [{ tag, count }] }`；`POST /api/tags/rename { from, to }` → `{ renamed }`（`to` 规范化为去空白小写，与 `normalize_tags` 一致；`to` 已存在则合并并去重）；`POST /api/tags/delete { tag }` → `{ deleted }`（删 `tags_table` 引用与 `mod_tags` 行）。新增 `TagsDialog.svelte`（入口：FilterCard 标签行「管理标签」链接）：列出标签与计数，可重命名 / 删除，成功后 `mods.refreshAll()` 与重新拉取标签列表 | 避免前端逐模组 `PATCH aux` 循环（N 次请求且中途失败半完成）；标签全局管理需要跨模组事务 | 前端循环调用 `patchModAux`（慢且非原子）；只允许删除不允许重命名（合并标签是常见需求） | `crates/core/src/aux_db/mod.rs`、`crates/server/src/mods_groups.rs`、`apps/desktop/src/components/TagsDialog.svelte`、`apps/desktop/src/components/FilterCard.svelte` |
| D8 | 与 ADR 0030 分隔线的边界 | 分隔线仍是纯视觉锚点（`ui-prefs` / settings，不进 ModsConfig、不参与成员关系）；分组是成员关系，不在活动列表里重排显示（活动列表严格按加载顺序），分组折叠仅用于未启用列表；两者字段不重叠。**例外（ADR 0035）**：用户主动开启的联动视图仅在展示层聚拢联动成员并画连线，默认关闭，不改实际加载顺序 | ADR 0030 尚未落地 / 评审，保持其口径不被本需求污染 | 把分隔线改成「无成员分组」（两个概念耦合，ADR 0030 范围膨胀）；活动列表默认按组 / 按联动重排显示（显示顺序 ≠ 加载顺序，违反排序可视化与 H7 预期） | `apps/desktop/src/lib/list/ModList.svelte` |

## 不变量

- **I1 活动列表显示顺序 = 加载顺序**：分组 / 折叠不重排活动列表的可见顺序（折叠仅未启用列表）；例外见 ADR 0035：仅用户主动开启的联动视图在展示层聚拢联动成员，默认关闭且不改实际加载顺序。
- **I2 联动移动的扩展范围**：同一活动列表内拖动扩展到当前活动的联动成员（含筛选隐藏）；跨列表（active↔inactive）移动到联动集两端全部成员并整体进入目标列表；未联动模组保持现有多选语义。
- **I3 前端不维护「假」分组 / 联动数据**：分组与联动的真值来自 ADR 0031 的端点；前端只在 `groups.svelte.ts` 缓存并在每次写操作后重拉。
- **I4 官方内容不进组 / 不联动**：前端在发请求前剔除 `source = "expansion"` 的 id；后端仍按 ADR 0031 D5 强校验。
- **I5 撤销 / 重做只改内存态活动顺序**：不改 `ModsConfig.xml`，不写 aux，`dirty` 语义与普通拖动一致。
- **I6 筛选 / 折叠不破坏命中与键盘**：`ModList` 的行索引、拖拽命中、键盘导航都基于同一份过滤后的 `items`。

## 方案

### 前端组件与状态

- `apps/desktop/src/lib/stores/groups.svelte.ts`（新）：`groups.items: ModGroup[]`、`groups.links: Record<string, number>`（`path_hash → link_id`）、`load()` / `refresh()`、CUD 调用与排序。
- `ModsStore`：`setGroup(ids, groupId)`、`linkMods(ids)`、`unlinkMods(ids)`、`gatherLink(id)`、`bulkSetActive(ids, active)`、`undo()` / `redo()` / `canUndo` / `canRedo`、`looseLinkIds`。
- `ModQuery.group`、`SortKey | "group"`、`ModSummary.group_id / link_id` 类型在 `apps/desktop/src/lib/types.ts`；`encodeModQuery` 在 `api.ts`；`fixtures.ts` / `mockApi.ts` 补齐字段与 mock 行为。
- i18n：`apps/desktop/src/lib/i18n/zh.ts` / `en.ts` 新增 `group.*`、`link.*`、`filter.group`、`filter.sort.group`、`list.collapsed_hint`、`action.undo` / `action.redo`、`tags.*` 等文案。
- `apps/desktop/src/components/DragLayer.svelte`：联动拖起时展示「联动 · N 个」（N = 联动集在活动列表的活跃成员数，由 `groups.links` + `mods.active.items` 计算）。

### 边界与例外

- 筛选生效时拖动联动成员：扩展包含被隐藏成员；`computeActiveOrder` 的 anchor 若被扩进移动集，按现有「visible 里重新取 anchor」分支处理。
- 联动集的活跃成员不足 2 个时（部分停用）：拖动单个成员不产生额外扩展；`gatherLink` no-op。
- `undo` / `redo` 后若服务端拒绝了 `setActive`，toast 报错并 `refreshAll()` 回滚。
- `GroupsDialog` / `TagsDialog` 打开时若 settings 只读：写按钮 disabled 并提示（服务端仍 409 兜底）。

## 测试清单

- 前端单测：`apps/desktop/src/lib/dnd/session.test.ts`（既有）；新增 `apps/desktop/src/lib/stores/mods.test.ts` 覆盖 `expandLinkIds`（纯函数）/ `gatherLink` 顺序 / undo-redo；`apps/desktop/src/lib/dev/mockApi.test.ts` 覆盖分组、联动、`group` 筛选与 `sort=group`、tags 管理。
- 手动验证：`make ui`；`?mock=1` 下走通分组 CRUD、批量设组、联动拖动、聚拢、折叠、撤销重做、标签重命名 / 删除。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 分组管理对话框、批量设组入口、FilterCard 分组筛选行、`group` 查询字段 / 排序项、行内分组色条与 mock / i18n | 中（列表虚拟化的派生逻辑改动） |
| **P1** | 联动创建 / 解除、联动块拖动、松散徽标与聚拢、批量工具条补全（启用 / 停用 / 取消联动）、折叠视图 | 中（`ModsStore.move` 的扩展点需要配合筛选锚点测试） |
| **P2** | 撤销 / 重做、快捷键与头部按钮、标签管理器与 `/api/tags*` 端点 | 低 |

## 后果

- **正向**：对齐 RimCrow 的分组 / 联动便捷体验；数据与前端职责清晰（ADR 0031 管真值，本 ADR 管交互）；复用现有拖拽与选择机制，无新依赖。
- **负向**：`ModList` / `ModsStore` 复杂度上升；批量工具条与工具菜单多出若干入口需要 i18n 维护。
- **风险与缓解**：联动扩展误伤可通过只限 active→active + 筛选锚点测试收敛；折叠过滤影响命中索引，靠统一 `items` 派生 + 手动验证收敛；所有新写操作遇只读设置 409 兜底。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `apps/desktop/src/components/GroupsDialog.svelte`、`apps/desktop/src/components/FilterCard.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/stores/groups.svelte.ts`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/dev/fixtures.ts`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` | `apps/desktop/src/lib/dev/mockApi.test.ts`、`apps/desktop/src/lib/api.test.ts` | 81bfc12 |
| P1 | 已落地 | `apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/components/DragLayer.svelte`、`apps/desktop/src/components/FilterCard.svelte` | `apps/desktop/src/lib/stores/mods.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | 81bfc12 |
| P2 | 已落地 | `apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/components/TagsDialog.svelte`、`crates/server/src/mods_groups.rs`、`crates/core/src/aux_db/mod.rs` | `crates/server/tests/groups_e2e.rs`、`apps/desktop/src/lib/stores/mods.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | c41812e、81bfc12 |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented，P0 / P1 / P2 均已落地并通过门禁
- 已完成：D1–D8 与 I1–I6；分组管理对话框、批量工具条（设组 / 设为联动 / 取消联动 / 启停）、分组筛选行与未启用列表折叠、联动块拖动 / 松散徽标 / 聚拢联动组、撤销重做（快捷键与头部按钮）、标签管理对话框
- 后续调整：页头动作栏「排序」左侧新增「分组与标签」下拉入口（管理分组 / 管理标签），模组行右键菜单新增「管理分组 / 管理标签」；工具菜单与 FilterCard 链接入口保留（S0016 §4）。联动拖动扩展到跨列表整体移动：拖到未活动 / 活动时联动集两端成员一起过去，不再限于活动列表内拖动（D4 / I2）。后续新增可切换的联动视图与连线，作为 D8 / I1 的展示层例外由 ADR 0035 约束
- 下一步：无未完成项；若要给活动列表也加折叠或按组重排显示，另起 ADR（ADR 0030 分隔线与 I1 仍有效）
- 已知坑：折叠过滤后 `ModList` 的虚拟窗口 / 命中 / 键盘统一用派生 `items`；`make ui` 的 svelte-check 要求所有 `ModSummary` 字面量补齐 `group_id` / `link_id`；`ConfirmDialog.svelte` 与对话框同目录，用 `./ConfirmDialog.svelte` 引入