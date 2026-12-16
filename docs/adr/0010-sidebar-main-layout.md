# ADR 0010: 侧边栏 + 主页面外壳与 SPEEDA 风格界面改造

Status: Implemented
Date: 2026-12-16
Related: `apps/desktop/src/App.svelte`、`apps/desktop/src/app.css`、`apps/desktop/src/lib/list/windowing.ts`、ADR 0001、ADR 0007、ADR 0008、S0002

## 背景

当前桌面壳（`apps/desktop/src/App.svelte:228-262`）是「三栏工作区 + 底部操作栏 + 状态栏」的三段结构，视觉令牌集中在 `apps/desktop/src/app.css:3-54`，默认深色。主要问题：

- **纵向占位偏多**：常驻外壳 118px（顶栏 48，`app.css:106`；操作栏 44，`app.css:873`；状态栏 26，`app.css:933`），每个列表还要再占约 66px 的「标题行 + 搜索行」两排列表头（`app.css:190-272`）。
- **入口与按钮重复**：刷新、设置同时出现在 `AppHeader.svelte:56-72` 与 `ActionBar.svelte:23-26,52-54`。
- **主次不分、缺未保存态**：排序与保存同为蓝色主按钮（`ActionBar.svelte:38-51`）；启停或移动模组只写服务端内存，不点保存就退出会丢改动（ADR 0001 已注明），但界面没有「未保存」提示。
- **工具藏在弹窗**：规则编辑器、数据库、日志挤在 980×720 的 `ToolsDialog.svelte` 弹窗里（`app.css:1278-1289`），设置也是弹窗（`SettingsDialog.svelte`）。
- **视觉层次不足**：深色画布上用 1px 网格分隔三栏（`app.css:162-170`）；选中态 `--selected: #213a55` 色块偏重；`--faint` 小字在浅色主题白底上约 3.1:1，低于 AA 4.5:1。
- **窄屏打断**：≤1023px 时选中任意一行会自动弹出全屏详情（`App.svelte:41-43`、`app.css:1244-1249`）。

参考对象：SPEEDA（Uzabase 经济信息平台）的界面形态——深蓝灰窄图标侧栏、白色顶栏内嵌全局搜索、浅灰画布上的白色卡片、蓝色主色、密集数据表（2026-12-16 依据公开截图整理）。本次决策把 RimSort 改成「侧边栏 + 主页面」，并采用 SPEEDA 风格的浅色默认主题。

用户已确认的两点：① 新装默认浅色主题；② 第一阶段全局搜索与两栏列内搜索并存。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 整体外壳 | 左侧 64px 图标导航栏（随主题：浅色白底 / 深色暗底）+ 顶部 48px 栏 + 主内容区（浅灰画布白色卡片）+ 26px 状态栏；取消底部操作栏，页面级动作收进页面标题行 | 纵向常驻外壳从 118px 降到约 74px；对齐参考形态；侧栏与顶栏 / 画布随主题同步切换 | 保留三栏工作区只换肤（纵向占位与入口分散未解决）；纯顶部标签导航（与参考形态不符，760 档横向不够）；侧栏固定深色（浅色主题下与其余界面割裂） | `apps/desktop/src/App.svelte`、`apps/desktop/src/app.css` |
| D2 | 一级导航 | 侧栏一级页 = 模组 / 规则 / 数据库 / 日志；侧栏底部 = 主题切换 / 设置；工具弹窗解散为整页，设置由弹窗改整页 | 菜单与现有功能一一对应，不新增后端接口 | 保留工具弹窗（入口不直观、受 980×720 尺寸限制）；新增「概览 / 仪表盘」一级页（没有新数据源，徒增跳转） | `apps/desktop/src/components/NavRail.svelte`、`apps/desktop/src/components/pages/` |
| D3 | 模组页布局 | 页面标题行（标题 + 计数摘要 + 还原 / 排序 / 保存）；可折叠筛选卡片；一张白卡内左右两栏列表；右侧 400px 详情抽屉（非模态） | 仿 SPEEDA Find Companies 的条件区 + 密集表格；保留双列表拖拽上下文 | 详情改独立页面（丢失拖拽与连续浏览上下文）；筛选留右侧常驻栏（挤占列表宽度、与卡片布局冲突） | `apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/components/FilterCard.svelte`、`apps/desktop/src/components/DetailDrawer.svelte` |
| D4 | 搜索口径（用户已确认「先并存」） | 顶栏全局搜索带作用域切换（全部 / 活动 / 未活动，默认全部）；「全部」同时过滤活动与未活动两栏并让两栏搜索词保持同步，单栏作用域仍跟随最近聚焦列表；与两栏列内搜索并存，同一列表的搜索词实时同步，以最后编辑为准 | 先验证交互，再决定是否收敛为单一入口；2026-12-16 按用户要求追加「全部」为默认作用域 | 立即合并为单一全局搜索（需改两个 `ModListState` 的查询模型）；只保留列内搜索（失去参考形态的搜索优先观感） | `apps/desktop/src/components/ShellHeader.svelte`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/lib/stores/mods.svelte.ts` |
| D5 | 主题与色板（用户已确认默认浅色） | 新装默认 `theme=light`，令牌按 SPEEDA 风格重定（见方案）；显式保存过主题偏好的用户保持原值；深色主题保留同结构、换暗色令牌 | 用户确认；ADR 0007 D9；S0002 | 保持深色默认（与参考风格不符）；强制所有用户重置浅色（破坏已有偏好） | `apps/desktop/src/app.css`、`apps/desktop/src/lib/theme.svelte.ts`、`apps/desktop/src/lib/stores/settings.svelte.ts`、`crates/core/src/settings/ui_prefs.rs` |
| D6 | 默认主题实现口径 | 三处默认值必须同改：`UiTheme::default()` 改为 `Light`（`ui_prefs.rs:15-21`）、前端 `DEFAULTS.theme` 与 `theme.restore()` 回落值改为 `light`，并同步更新 `api_e2e.rs` 的新装默认断言与 S0002 默认值说明 | 漏改任一处会出现首屏闪深色或被 bootstrap 覆盖回深色；H15 禁止弱化断言，但跟随行为变更改期望值不属于弱化 | 只改前端 CSS 不改默认值（server bootstrap 会把主题改回 dark） | `crates/core/src/settings/ui_prefs.rs`、`apps/desktop/src/lib/theme.svelte.ts`、`apps/desktop/src/lib/stores/settings.svelte.ts`、`crates/server/tests/api_e2e.rs` |
| D7 | 密度与尺寸 | 行高 30px（`--row-height` 与 `DEFAULT_ROW_HEIGHT` 同改）；侧栏 64px（≤1024 收 52px 纯图标）；顶栏 48；内容边距 16、卡片间距 12、圆角 8；抽屉 400（≤1024 为 360）；控件 30、chip 24；不引入组件库，图标沿用内联 SVG | H2、ADR 0007 D2 / D3 | 引入 UI 组件库（触碰 H2）；把行高做成可持久化偏好（需扩 `ui-prefs.json` schema，本轮不做） | `apps/desktop/src/app.css`、`apps/desktop/src/lib/list/windowing.ts`、`apps/desktop/src/lib/ui/` |
| D8 | 持久化范围 | 本轮不新增或修改任何配置 schema：导航当前页、筛选卡折叠状态只存内存；筛选条件继续走现有 `ModListState` 与 API 查询 | AGENTS §3.1；ADR 0008 D10 | 把折叠状态 / 行密度 / 导航记忆写进 `ui-prefs.json`（配置 schema 变更应另评 ADR） | — |
| D9 | 响应式 | 保留 760 / 1024 / 1440 三档无横向溢出；≤1024 侧栏纯图标、抽屉 360；≤820 双列表改为「活动 / 未活动」分段切换；详情抽屉不在 `selectedId` 变化时自动全屏 | AGENTS §5.3、ADR 0007 I1 | 取消窄屏适配（违反 I1）；沿用全屏详情覆盖列表（键盘浏览被打断） | `apps/desktop/src/app.css`、`apps/desktop/src/components/pages/ModsPage.svelte` |
| D10 | 被替换 / 删除的组件 | 删除 `ActionBar.svelte`、筛选侧栏 `components/Sidebar.svelte`、`ToolsDialog.svelte`；`AppHeader.svelte` 由 `ShellHeader.svelte` 替代；`SettingsDialog.svelte` 由设置页替代；`DetailPanel.svelte` 改为抽屉 | 减少双实现，避免新旧两套布局并存 | 新旧布局并存开关（维护成本翻倍、测试矩阵膨胀） | `apps/desktop/src/components/` |

## 不变量

- **I1 三档不溢出**：760 / 1024 / 1440 宽度下无横向滚动（沿用 ADR 0007 I1）。
- **I2 单一主操作**：任一页面同一时刻只有一个 primary 按钮；模组页为「保存 / 保存更改」。
- **I3 未保存可见**：启停或移动模组后未保存时，页面标题行必须出现未保存提示，刷新或关闭前有确认。
- **I4 行高单一真源**：虚拟列表行高以 `windowing.ts` 的 `DEFAULT_ROW_HEIGHT` 与 CSS `--row-height` 同步为 30，单边修改即 bug。
- **I5 无组件库**：不引入 UI 组件库或图标包，图标保持内联 SVG（H2、ADR 0007 D2）。
- **I6 列表性能不退化**：2000 行滚动、拖拽、筛选仍 ≥ 55fps（ADR 0007 I2）；虚拟列表与 Pointer Events 拖拽机制不变。
- **I7 主题令牌化**：浅色 / 深色共用同一套语义令牌，组件不写死颜色；`--faint` 等小字颜色在两套主题下均 ≥ 4.5:1。

## 方案

### 外壳与尺寸

| 区域 | 尺寸 | 说明 |
|---|---|---|
| 侧栏 | 64px，≤1024px 为 52px 纯图标 | 随主题：浅色白底 `#ffffff`（右边框 `#dfe5ed`），深色 `#0f131a`；顶部品牌标；一级项图标 + 文字；当前项蓝色高亮胶囊；底部主题切换与设置 |
| 顶栏 | 48px | 白色；左：RIMSORT 字标 + 实例名；中：全局搜索（带作用域切换）；右：演示徽章、连接状态、刷新 |
| 内容区 | 1fr | 浅灰画布 `#f4f6f9`，内边距 16，卡片间距 12，卡片白底 1px 浅边框、圆角 8 |
| 状态栏 | 26px | 状态文案（错误可点击直达日志页）+ 任务进度与取消 |
| 详情抽屉 | 400px，≤1024px 为 360px | 右侧滑出，无全屏遮罩，不随选中自动全屏 |
| 列表行 | 30px | 同步修改 CSS 变量与 `windowing.ts` 常量 |

### 页面清单

| 页面 | 页面状态值 | 内容 | 原实现 |
|---|---|---|---|
| 模组 | `mods` | 页面标题行、筛选卡片、活动 / 未活动双列表卡片、详情抽屉 | `ModList` + `FilterPanel` + `DetailPanel` + `ActionBar` |
| 规则 | `rules` | 规则编辑器整页 | `components/tools/RuleEditorTab.svelte` |
| 数据库 | `databases` | 数据库状态与更新整页 | `components/tools/DatabaseTab.svelte` |
| 日志 | `log` | Player.log 分析整页 | `components/tools/LogTab.svelte` |
| 设置 | `settings` | 设置整页：二级分组侧边栏 + 单组面板（外观与语言 / 排序 / 启动 / 备份 / 路径 / 外部集成） | `SettingsDialog.svelte` |

页面状态只存内存（D8），支持 `Ctrl+1..4` 切页放在 P2。

### 色板令牌

| 令牌 | 浅色（新默认） | 深色（沿用结构） |
|---|---|---|
| `--bg` | `#f4f6f9` | `#101216` |
| `--panel` / `--panel-2` | `#ffffff` / `#f8fafc` | `#171a20` / `#1b1f27` |
| `--border` / `--border-soft` | `#dfe5ed` / `#ecf0f5` | `#2a2f3a` / `#232832` |
| `--text` / `--muted` / `--faint` | `#1c2430` / `#5a6676` / `#6b7686` | `#e7e9ee` / `#9aa2b1` / `#8a93a3` |
| `--accent` / `--accent-strong` | `#1f6feb` / `#1558c9` | `#4c9aff` / `#2f6fd0` |
| `--accent-soft` | `rgba(31,111,235,0.10)` | `rgba(76,154,255,0.14)` |
| `--rail` / `--rail-text` | `#ffffff` / `#5a6676` | `#0f131a` / `#8b95a5` |
| `--rail-border` / `--rail-hover` | `#dfe5ed` / `rgba(20,40,70,0.05)` | `rgba(255,255,255,0.08)` / `rgba(255,255,255,0.07)` |
| `--selected` | `#e8f1ff` | `#213a55` |

排版：正文 13px；页面标题 17px / 600；卡片标题 13px / 600；列头 11px / 600 灰色；中文去掉 `uppercase` 与 `letter-spacing`；计数统一使用等宽数字。

### 模组页结构

1. **页面标题行**：标题「模组管理」+ 摘要「活动 / 未活动 / 警告 / 错误」+ 右侧「还原 / 排序 / 保存」；排序为次级按钮，保存为唯一主按钮；有未保存改动时展示脏点。
2. **筛选卡片**：仿 SPEEDA 可折叠条件区；折叠态只显示已选筛选 chip 与「清除全部」，展开后来源改一行 chip、类型改分段控件、标签 chips 可搜索，清除操作吸底。
3. **列表卡片**：一张白卡内左右两栏，列头放标题、计数、未活动排序与列内搜索；行内省略 workshop 来源徽章，保留模组颜色条、名称、标签、警告图标；选中态为浅蓝底 + 2px 左强调线。
4. **详情抽屉**：头部缩略图 + 名称 + PackageId + 复制；固定操作排（启用 / 禁用、置顶、置底）；信息网格、依赖 / 被依赖、备注、描述分区；超长描述内部滚动（沿用 ADR 0007 边界）。

### 兼容与迁移

- 不改数据目录、`settings.json`、数据库格式，不新增 `ui-prefs.json` 字段（D8）。
- 默认主题变更是唯一对外可见默认值变化：只改默认回落值（D6）。显式保存过 `theme` 的用户不受影响；未保存过偏好的安装升级后首屏为浅色。回滚方式：恢复 `UiTheme::default()` 与前端默认值即可，无数据迁移。
- 旧 UI 的单测（windowing / session / selection）不依赖壳层结构；`windowing.test.ts` 已按参数化行高编写，仅需核对默认常量相关断言。

### 边界与例外

- 760 档：侧栏纯图标（52px）带 title 提示；双列表用分段控件切换；详情抽屉全宽；筛选卡片默认折叠。
- 只读模式：筛选卡片与页面按钮的禁用规则沿用 `settings.readOnly`；设置页只读横幅保留。
- 现有确认弹窗（清空活动列表）与状态栏任务进度 / 取消行为不变。
- 不引入全新后端接口；页面切换、全局搜索、详情抽屉均复用现有 API。

## 测试清单

- 单测：既有 Vitest 用例（`windowing.test.ts`、`session.test.ts`、`selection` 相关）保持全绿；新增未保存状态与主题回落相关的纯逻辑测试。
- 类型与构建：`npm run check`、`make ui`；`cargo test -p rimsort-server` 校验新装默认主题断言（D6）。
- 手动：760 / 1024 / 1440 三档截图确认无横向溢出；2000 行滚动 / 拖拽帧率不低于 55fps；浅 / 深两套主题切换无写死颜色；空数据根首启为浅色。
- 体积：`make ui` 后核对 dist ≤ 1.5 MB gzip（H2），不新增依赖。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 外壳与导航：令牌与浅色默认（D5 / D6）、`NavRail` + `ShellHeader`、页面状态与工具 / 设置整页化、删除旧弹窗 | 中 |
| **P1** | 模组页：页面标题动作与未保存态、筛选卡片、双列表 30px 行高、详情抽屉与操作按钮 | 中 |
| **P2** | 交互补齐：全局搜索作用域与列内搜索联动、右键菜单、快捷键扩展、错误直达日志、窄屏分段切换与三档验收 | 低 |

## 后果

- **正向**：常驻外壳由 118px 降至约 74px，列表头由约 66px 降到列头一行；工具与设置不再受弹窗尺寸限制；单一主操作与未保存提示降低误退出丢改动风险；浅色默认更贴近参考形态。
- **负向**：一次较大的前端结构调整，涉及 `App.svelte` 与 `app.css` 多数布局规则；工具页需从弹窗容器改造为整页容器；默认主题变更会改变未保存过偏好用户的首屏观感。
- **风险与缓解**：行高两处真源（I4）靠注释互指并在评审时核对；全局搜索与列内搜索并存可能让用户困惑，方案明确两者写同一 `query.query` 且界面实时同步；旧组件在替换完成并通过三档手测后再删。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `apps/desktop/src/App.svelte`、`apps/desktop/src/app.css`、`apps/desktop/src/components/NavRail.svelte`、`apps/desktop/src/components/ShellHeader.svelte`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`crates/core/src/settings/ui_prefs.rs` | `npm run check`、`npm test`、`make ui`、`cargo test -p rimsort-core --lib`、`cargo test -p rimsort-server --test api_e2e` | 92fb68d |
| P1 | 已落地 | `apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/components/FilterCard.svelte`、`apps/desktop/src/components/DetailDrawer.svelte`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/lib/list/windowing.ts`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/app.css` | `apps/desktop/src/lib/stores/selection.test.ts`、`npm run check`、`npm test`（77 passed）、`make ui`、760 / 1024 / 1440 三档截图 | e49ff5b |
| P2 | 已落地 | `apps/desktop/src/components/ShellHeader.svelte`、`apps/desktop/src/components/StatusBar.svelte`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/lib/stores/selection.svelte.ts`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/App.svelte`、`apps/desktop/src/app.css` | `apps/desktop/src/lib/stores/selection.test.ts`、`npm run check`、`npm test`（77 passed）、`make ui`、760 / 1024 / 1440 三档截图 | e49ff5b |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：P0–P2 全部已落地，ADR 0010 完成
- 已完成：
  - P0（92fb68d）：NavRail + ShellHeader + 整页工具 / 设置、浅色默认主题三处默认值与 api_e2e 断言、S0002 默认值说明；`make check`、`make ui`、`cargo test -p rimsort-core --lib`、`cargo test -p rimsort-server --test api_e2e` 全绿。
  - P1–P2（e49ff5b）：模组页标题动作与未保存态（dirty 标记与离开确认）、可折叠筛选卡片、双列表 30px 行高与单行列头、400px 详情抽屉（置顶 / 置底走 `moveToEdge`）；右键菜单（启用 / 禁用、置顶 / 置底、详情、复制 PackageId）、`Ctrl+A` 全选、`Alt+↑/↓` 移动、`/` 聚焦搜索、`Ctrl+F` / `Ctrl+S` / `F5` / `Ctrl+1..4`、搜索 Esc 清空、错误状态栏点击直达日志页、全局搜索作用域跟随最近聚焦列表；清理旧 `Sidebar` / `FilterPanel` / `DetailPanel` 组件与无用 CSS；新增 `selection.test.ts`，`npm run check`、`npm test`（77 passed）、`make ui` 全绿，760 / 1024 / 1440 三档截图核验无横向溢出。
- 后续调整：顶栏全局搜索新增「全部」作用域并设为默认，同时过滤活动 / 未活动两栏（D4）。
- 下一步：无需继续实现；可在真实桌面壳内抽查右键菜单、快捷键与 2000 行滚动 / 拖拽帧率（虚拟列表与 Pointer Events 机制未改）。后续切片：设置页已嵌入「外部集成」卡片（ADR 0001 P3，`11b6b05`），页头实例名在多实例时变为切换下拉（ADR 0011，`2d0851f`），均保持本 ADR 的 D1 / D2 外壳与一级页不变。
- 已知坑：行高同时存在于 `apps/desktop/src/app.css` 与 `apps/desktop/src/lib/list/windowing.ts`，必须同改；默认主题由 `crates/core/src/settings/ui_prefs.rs` 的 `UiTheme` 与前端 `apps/desktop/src/lib/stores/settings.svelte.ts`、`apps/desktop/src/lib/theme.svelte.ts` 三处共同决定，漏改会被 bootstrap 覆盖回深色；`crates/server/tests/api_e2e.rs` 有两处新装默认 `theme` 断言需随行为更新；pre-commit 的 `cargo fmt --all -- --check` 检查整个工作区，工作区有他人在途 Rust 改动时需先让全仓格式通过再提交（本次已执行 `cargo fmt --all`，未暂存他人文件）；未保存态属 store 与界面集成行为，由类型检查、截图与人工验收覆盖，纯逻辑部分由新增的 `selection.test.ts` 覆盖。