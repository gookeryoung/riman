# ADR 0035: 可切换的联动视图与连线

Status: Implemented
Date: 2026-12-18
Related: ADR 0032（分组与联动交互）、ADR 0031（分组与联动数据模型）、ADR 0030（活动列表分隔线）、ADR 0007（前端契约）；S0016
相关约束：H2、H7、H16、H18

## 背景

ADR 0032 已提供联动集、联动块拖动与松散徽标，但联动成员分散在列表中时只能靠小徽标判断关系，用户反馈「看不出到底哪些是联动的」。用户要求参考 rimodmanager 的做法：把关联到一起的模组用连线关联显示，并提供一个可切换的联动视图，把联动成员聚拢排序，其余未联动模组仍按现有排序规则排列，便于管理。

现状证据：

- `ModList.svelte` 渲染 `viewItems`（当前为过滤后的列表 `items`）与可选活动列表分隔线，拖拽命中 / 选择 / 键盘导航都基于该顺序；
- `ModRow.svelte` 只有联动徽标与松散样式，行间没有关联线；
- `ModsStore.move` 已支持联动块整体移动，但拖拽落点按底层列表索引计算，展示顺序与底层顺序解耦后需要显式的锚点换算。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 视图定位与开关 | 新增纯展示层的「联动视图」开关：`ModsStore.linkView` 默认 `false`、仅内存态；页头动作栏「排序」左侧按钮切换（`aria-pressed` 高亮，图标 `link`）。关闭时展示顺序与现有行为完全一致。不改写 `ModsConfig.xml`、不触发 `POST /api/sort`、不写 settings | 只是查看 / 管理辅助视图，不改变加载顺序语义（H7）；默认关闭保证旧行为不变 | 默认开启（会改变所有用户看到的活动列表顺序）；持久化到 settings（无必要，且属于用户可见默认值变更）；把聚拢后的顺序直接写回 `active`（把展示视图变成隐式数据迁移，违反 ADR 0032 D8） | `apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/components/pages/ModsPage.svelte` |
| D2 | 展示顺序 | 纯函数 `groupLinkedItems(items)`：按 `link_id` 把当前可见成员聚到该集**首个可见成员**的位置，成员内保持原相对顺序；未联动模组保持原相对顺序（沿用当前加载顺序 / 未活动列表所选排序）；仅作用于当前可见 `items`，两个列表均适用 | 不改筛选、分页与服务端排序契约；未联动项的排序规则不受影响 | 把联动集统一排到列表顶部（丢失当前位置上下文）；重写虚拟列表为分组标题行（改动面与回归风险大，折叠已证明无标题行方案可行） | `apps/desktop/src/lib/list/linkedView.ts`、`apps/desktop/src/lib/list/ModList.svelte` |
| D3 | 连线呈现 | `linkRailMap(items)` 对连续且至少 2 行的联动块在行左侧预留 gutter 画竖向轨道，每行画短横刻度（`ModRow` 的 `.link-rail.first / .middle / .last`，跨过 1px 行边框无缝连接）；单个可见成员不画线；联动视图下徽标显示成员数，并隐藏松散样式提示 | 用 CSS 绝对定位绑定等高行，随虚拟列表窗口与滚动自然移动，无额外覆盖层坐标计算；gutter 避开 3px 颜色条与选中内阴影 | 用绝对定位 SVG 覆盖层统一画线（虚拟列表窗口裁剪 / 分隔线坐标复杂）；只靠徽标颜色区分（用户已反馈看不出关系） | `apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/app.css` |
| D4 | 分隔线与联动块 | 联动视图下派生 `displayDividers`：若分隔线锚点 `after` 落在联动块中间，展示时临时挪到该块最后一个可见成员之后；不改持久化 `after` | 避免连线被分隔线拆断，关闭视图即恢复原锚点位置 | 修改分隔线持久化数据（造成不可逆数据变更）；禁止分隔线落在联动块内（限制用户原有布局能力） | `apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/lib/list/linkedView.ts` |
| D5 | 拖拽落点换算 | 展示顺序与底层 `active.items` 解耦后，`ModsStore.move` 在 `linkView` 开启时：同列表用 `resolveDisplayAnchor(groupLinkedItems(...), target.index, expandedIds, payload.ids)` 换算锚点；跨列表目标为活动列表时用 `resolveDisplayAnchor(groupLinkedItems(active.items), target.index, expandedIds)`；落点指向联动块内部时吸附到块首，跳过本次一起移动的成员；再把扩展后的 `ids` 整块插入底层顺序对应锚点（末尾为追加），提交 `setActive`。同时按展示顺序重排 `ids`，避免拖起块内任意成员时块内顺序反转。未联动模组按展示位置落点 | 联动视图中的拖拽结果应与看到的顺序一致；拖拽本身是用户明确重排，仍需写回真实 active 顺序并保留撤销 / 重做 | 联动视图下仍按底层索引插入（展示位置与落点错位）；只做只读视图不允许拖拽（无法「一并排序」管理） | `apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/lib/list/linkedView.ts` |
| D6 | 与 ADR 0032 的边界 | 作为 ADR 0032 D8 / I1 的显式例外：仅在用户主动开启的联动视图展示层聚拢**联动**成员（不按分组重排），默认关闭；实际加载顺序与排序引擎契约不变；其余 D1–D8 仍有效 | 需求明确要求可切换视图；限定默认关闭与仅展示层，把对 I1 的偏离控制在用户显式选择内 | 修改 I1 为「任何情况都可重排」（丢失加载顺序可视化保证）；为联动视图另建一套列表组件（重复虚拟化 / 选择 / 拖拽逻辑） | `docs/adr/0032-mod-groups-ui-and-interactions.md`、`docs/specs/0016-mod-groups-and-links.md` |

## 不变量

- **I1 默认关闭且不改实际数据**：`linkView` 默认 `false`、仅内存态；开启联动视图本身不调用 `setActive`、不修改 `ModsConfig.xml` 与分隔线 `after`。
- **I2 展示与底层顺序解耦**：联动视图只改变 `ModList` 的派生展示顺序；拖拽经 `ModsStore.move` 按展示锚点换算后写回真实活动顺序。
- **I3 未联动项保序**：`groupLinkedItems` 不改变未联动模组之间的相对顺序，两个列表都沿用当前排序规则。
- **I4 连线只标连续块**：只有连续且至少 2 行的联动块画连线；分隔线展示时不会拆断联动块。

## 方案

### 纯函数模块

`apps/desktop/src/lib/list/linkedView.ts`：

- `groupLinkedItems(items)`：按 `link_id` 聚拢可见成员；
- `linkRailMap(items)`：连续联动块（≥2 行）映射为 `first / middle / last`；
- `linkBlockLastIds(items)`：联动块成员 id → 块末可见成员 id，用于分隔线锚点吸附；
- `resolveDisplayAnchor(display, index, skipIds, removedIds?)`：将展示落点换算为锚点 id（`null` = 末尾）。

### 前端状态与界面

- `ModsStore`：新增 `linkView = $state(false)` 与 `toggleLinkView()`；`move` 在联动视图下解析展示锚点、保持联动块内顺序（D5）。
- `ModList.svelte`：派生 `viewItems`、`linkRails`、`displayDividers`；选择、命中测试、拖拽、键盘、右键菜单统一基于 `viewItems`；给 `ModRow` 传入 `rail` 与 `linkedView`。
- `ModRow.svelte`：渲染 `.link-rail` 连线端点；联动视图下联动徽标显示成员数并关闭松散样式。
- `ModsPage.svelte`：页头「排序」左侧新增联动视图切换按钮。
- `app.css`：联动视图 gutter、连线、成员数徽标与按钮激活态样式；`Icon.svelte` 新增 `link` 图标；`zh.ts` / `en.ts` 新增 `mods.link_view.action` / `mods.link_view.hint`。

### 兼容与迁移

无数据迁移、无持久化格式变更；视图默认关闭，关闭后行为与 ADR 0032 完全一致。

### 边界与例外

- 筛选或折叠隐藏部分成员时，仅聚拢当前可见成员；只有一个可见成员时不画线（徽标仍显示联动集总成员数）。
- 拖拽落点指向联动块内部时吸附到块首；跨列表拖动仍沿用 ADR 0032 D4 的联动集两端整体迁移。
- 筛选状态下键盘 `Alt+↑/↓` 与右键置顶 / 置底走同一 `move` 路径，按 `viewItems` 展示索引换算。

## 测试清单

- 前端单测：`apps/desktop/src/lib/list/linkedView.test.ts` 覆盖聚拢 / 保序、连线端点、块尾映射、展示锚点；`apps/desktop/src/lib/stores/mods.test.ts` 覆盖联动视图下拖动联动块到末尾、分散块吸附聚合、未联动项按展示位置落点、跨列表按展示块锚点插入。
- 门禁：`make ui`（`ui-check` + `ui-build`）、前端 `npm test`；`make check`。
- 手动验证：`?mock=1` 下开启 / 关闭联动视图，确认联动块聚拢与连线、分隔线不拆块、拖拽与跨列表迁移、关闭后恢复原顺序。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 联动视图开关、展示聚拢、连线与徽标、分隔线吸附、拖拽锚点换算、单测与文档 | 中（列表展示顺序与拖拽索引解耦） |

## 后果

- **正向**：联动关系在列表里直接可见，拖拽与跨列表迁移保持整块语义，用户可随时开关且不影响加载顺序。
- **负向**：`ModList` 与 `ModsStore.move` 多了一层展示顺序到真实顺序的换算，需要单测守护锚点边界。
- **风险与缓解**：筛选隐藏成员会导致联动块只显示部分成员，已通过仅对连续 ≥2 行画线、徽标显示总数缓解；拖拽边界由 `linkedView.test.ts` 与联动视图 `move` 测试覆盖。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `apps/desktop/src/lib/list/linkedView.ts`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/app.css`、`apps/desktop/src/lib/ui/Icon.svelte`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts`、`docs/specs/0016-mod-groups-and-links.md`、`docs/adr/0032-mod-groups-ui-and-interactions.md` | `apps/desktop/src/lib/list/linkedView.test.ts`、`apps/desktop/src/lib/stores/mods.test.ts`；`make check`、`make ui`、`npm test -- --run`（203 passed）全绿 | 657c6a1 |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented，P0 已落地并通过门禁
- 已完成：`linkedView.ts`、`ModsStore` 联动视图与拖拽锚点换算、`ModList` / `ModRow` 渲染、页头开关、样式、i18n、单测、S0016 与 ADR 0032 / 0035 更新；`make check`、`make ui`、`npm test -- --run`（203 passed）与文档门禁全绿
- 下一步：无未完成项
- 已知坑：联动视图下 `ModList` 的命中 / 选择 / 拖拽 / 键盘统一基于 `viewItems`；`ModsStore.move` 只改真实顺序，展示层聚拢是派生的，不要在 store 里改写 `active.items` 为聚拢顺序；若 IDE 的 `rust-analyzer` 占用默认 `CARGO_TARGET_DIR` 中的 proc-macro DLL，clippy 会报 `LNK1104`，用独立 `CARGO_TARGET_DIR` 跑门禁即可绕过文件锁（不改仓库配置）