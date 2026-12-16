# ADR 0007: 前端形态——Tauri 2 + Svelte 5，虚拟列表与自研拖拽

Status: Implemented
Date: 2026-12-15
Related: `docs/specs/0001-architecture.md`、ADR 0001、ADR 0009；Python 原版 `app/views/mods_panel.py`、`app/views/main_content_panel.py`、`app/views/settings_dialog.py`、`app/windows/rule_editor_panel.py`

## 背景

Qt 版的界面由约 20 个面板 / 对话框组成，其中三处最难迁移：

- `app/views/mods_panel.py`（约 5.2k 行）同时承担列表渲染、拖拽、右键菜单、颜色 / 标签、过滤联动；
- `app/views/main_content_panel.py`（约 2.8k 行）把「活动列表 / 未活动列表 / 详情 / 日志」拼在一个 QSplitter 里；
- `app/views/description_widget.py:9` 的 `DescriptionWidget` 继承 `QTextBrowser`，用来渲染 Unity 富文本（`<b>`、`<color>`、`<size>`）。

Qt 版的模组列表是 `QListWidget` + `setItemWidget`：**每一行都是一个 QWidget**（`app/views/mods_panel.py:2865`），
而 `setUniformItemSizes` 在代码里被注释掉了（`app/views/mods_panel.py:1149`）。
几千行时内存与滚动都吃紧。换成 WebView 后，「虚拟列表 + 拖拽」必须自己写，
不能指望浏览器原生 `drag` 事件在长列表上稳定。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 框架 | Svelte 5 + TypeScript + Vite | 编译期产出小（H2）、无运行时框架开销、拖拽与虚拟列表可直接操作 DOM | ① React：运行时 + 生态体积更容易超预算；② 继续 Qt：与 Rust 领域层集成成本高；③ Leptos / Dioxus：WASM 体积与调试体验不占优 | `apps/desktop/src/` |
| D2 | 组件库 | 不引入 UI 组件库；按钮 / 弹窗 / 菜单自建，图标用内联 SVG | H2 | Element Plus / shadcn：单是图标与样式就接近 1 MB | `apps/desktop/src/lib/ui/` |
| D3 | 列表 | 自研 windowing：固定行高 + overscan 10 行，只渲染视口内节点 | 2000 行仍能 60fps | 第三方虚拟列表：拖拽集成要改其内部实现 | `apps/desktop/src/lib/list/` |
| D4 | 拖拽 | Pointer Events + 占位符 + `transform` 位移；跨列表（活动 / 未活动）用同一套拖拽会话 | 需要跨两个列表拖拽与多选拖拽，HTML5 DnD 在长列表上不可控 | HTML5 drag & drop：拖影不可定制、自动滚动行为不一致 | `apps/desktop/src/lib/dnd/` |
| D5 | 状态 | Svelte stores：`settings`、`mods`、`selection`、`tasks`；服务端事件通过 SSE 写入 `tasks` | 无全局状态框架，数据流单向 | Redux 类方案：样板代码与体积都不划算 | `apps/desktop/src/lib/stores/` |
| D6 | API 访问 | 统一 `api.ts`：fetch + 一次性 token + 错误码映射；类型集中在 `types.ts` | 端点与类型一一对应，便于生成 | 每处直接 fetch：token 与错误处理会散落 | `apps/desktop/src/lib/api.ts` |
| D7 | 富文本 | Unity 富文本转安全 HTML 子集：`b/i/u`、`color`、`size`、换行；其余标签转义 | 描述来自第三方，必须防注入 | 直接 `{@html}`：XSS 风险 | `apps/desktop/src/lib/richtext.ts` |
| D8 | i18n | JSON 资源（由 Qt `.ts` 脚本转换），运行时 `t(key)`；语言切换即时生效 | 复用现有翻译资产 | 只做英文：丢失现有社区翻译 | `apps/desktop/src/lib/i18n/` |
| D9 | 主题 | CSS 变量 + 内置主题（由 QSS 转换）；用户主题目录仍可放 CSS | 保留用户自定义能力 | 只留一套深色：用户迁移阻力大 | `apps/desktop/src/lib/theme.svelte.ts` |
| D10 | Steam 页面 | 独立 Tauri 窗口加载 `steamcommunity.com`，不做脚本注入 | 替代 QtWebEngine 的内置浏览器 | 内嵌 CEF：体积与安全维护成本高 | `apps/desktop/src-tauri/src/windows.rs` |
| D11 | 大列表筛选 | 筛选在 Rust 侧做（一次返回 id 列表），前端只做渲染与本地排序 | 2000 行 × 多条件在 JS 侧会卡 | 全量下发后前端过滤：首次加载与内存都吃亏 | `crates/server/src/routes/mods.rs` |

## 不变量

- **I1 三档不溢出**：760 / 1024 / 1440 宽度下无横向滚动（AGENTS §5.3）。
- **I2 大列表流畅**：2000 行滚动、拖拽、筛选在参考机上 ≥ 55fps。
- **I3 无文件系统访问**：前端不持有路径写权限，一切落盘经 API。
- **I4 用户内容安全**：任何来自模组 / 数据库的文本按白名单渲染，不执行脚本、不加载远程资源。

## 方案

### 页面结构

| 区域 | 内容 | 对应 Qt 面板 |
|---|---|---|
| 左栏 | 活动 / 未活动模组列表、搜索框、排序菜单、分隔条 | `mods_panel` |
| 中栏 | 模组详情（描述、依赖、预览图、操作按钮） | `mod_info_panel` |
| 右栏 | 过滤器（作者 / 版本 / 类型 / 标签 / 状态）与统计 | `filter_panel` |
| 底栏 | 任务进度、状态摘要、日志入口 | `status_panel` |
| 模态 | 设置、规则编辑器、DB Builder、日志分析、缺失依赖、重复模组、Use This Instead | `settings_dialog`、`rule_editor_panel` 等 |

### 交互要点

- 多选（Shift / Ctrl）+ 拖拽整组；拖到列表首尾自动滚动。
- 右键菜单：启用 / 禁用、颜色、标签、备注、打开目录、复制 packageId、删除。
- 详情面板的「依赖 / 被依赖」可点击跳转到对应模组。
- 所有长任务显示进度与取消按钮，完成后 toast + 列表局部刷新。

### 兼容与迁移

- 翻译：脚本 `scripts/ts-to-json.mjs`（P3）把 `locales/*.ts` 转成 JSON，保留 key。
- 主题：内置主题先移植 `themes/` 下的 QSS 变量，用户主题支持「CSS 片段」模式。
- 快捷键：沿用 Qt 版的常用组合（Ctrl+F 搜索、Ctrl+S 保存、F5 刷新）。

### 边界与例外

- WebView2 缺失（旧 Windows）：启动时提示安装，不静默白屏。
- 超长描述：详情面板内部滚动，不撑开布局。
- 图片加载失败：显示占位图与「打开文件」入口。

## 测试清单

- 单元：`richtext.ts` 的标签白名单与转义、`api.ts` 的错误映射、`rules.ts` 的规则增删与额外字段保留、`logs.ts` 的分类 / 统计 / 路径脱敏。
- 组件：列表 windowing 计算、拖拽会话状态机（Vitest）。
- E2E（可选）：Playwright 连 `rimsort serve` 的固定端口，跑「排序 → 写回」主路径。
- 手动：三档宽度截图；2000 行列表滚动录屏；拖拽跨列表。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 应用骨架、API 客户端、列表 + 详情只读 | 中 |
| **P1** | 拖拽、筛选、排序、写回、设置 | 高（交互复杂度） |
| **P2** | 规则编辑器、DB Builder、日志分析、主题与 i18n | 中 |

## 后果

- **正向**：界面与领域解耦，UI 可在浏览器里开发调试；包体与启动优于 Qt。
- **负向**：虚拟列表与拖拽要自己维护；无障碍与输入法细节需要额外测试。
- **风险与缓解**：自研拖拽容易出现「快速拖动丢目标」；P1 用状态机 + 录制回放用例覆盖边界。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `apps/desktop/src/App.svelte`、`apps/desktop/src/lib/api.ts` | `apps/desktop/src/lib/api.test.ts` | aa45ae4 |
| P1 | 已落地 | `apps/desktop/src/lib/dnd/session.ts`、`apps/desktop/src/lib/list/ModList.svelte` | `apps/desktop/src/lib/dnd/session.test.ts`、`apps/desktop/src/lib/list/windowing.test.ts` | aa45ae4 |
| P2 | 已落地 | `apps/desktop/src/lib/rules.ts`、`logs.ts`、`theme.svelte.ts`、`i18n/`、`components/tools/` | `apps/desktop/src/lib/rules.test.ts`、`logs.test.ts`、`api.test.ts`、`richtext.test.ts` | 39ec7cf |

## 交接（会话结束更新）

- 当前阶段：P0–P2 全部已落地，ADR 0007 完成（2026-12-16 由 Accepted 改 Implemented）；界面默认走真 server，`?mock=1` 只用于 Vite 开发服务器的纯前端调试
- 已完成：P0–P2 的全部前端结构与交互（见 `apps/desktop/src/components/`、`apps/desktop/src/lib/`）；server 的 `/api/rules/{source}`、`/api/logs/player`、`/api/dbs/update` 已接线（`683846a` / `a827813` / `b74b66c`），外部集成（Steam / Git / GitHub / TODDS）HTTP 面与设置页入口已补（`11b6b05`），实例列表与页头切换已补（`2d0851f`，ADR 0011）；列表 / 详情 / 排序 / 写回 / 规则编辑器 / 数据库面板 / 日志分析 / 主题与中英切换均有对应测试
- 未做：规则编辑器不编辑 `incompatibilities`；GitHub PR 界面入口当前只提交 1 个 UTF-8 文本文件；数据库面板不包含从本地模组完整重建 steamDB（走 `rimsort build-db`）；真实外部账号（Rentry / Steam WebAPI / GitHub token）在线验证留给发布前
- 下一步：无阻塞开发项；发布前按 ADR 0001 P3 / ADR 0009 P1 的清单做真实在线冒烟与打包体积复测
- 已知坑：`npm run check` 对 `svelte-check --fail-on-warnings` 是硬门禁；本地变量不要叫 `state`，否则 `$state` 会被当成 store 自动订阅；Vite 的 `$lib` 别名必须与 `tsconfig.json` 的 `paths` 同时维护；工具面板的新类名要避开详情面板已有的 `.db-row` / `.db-name`；`?mock=1` 只在 `import.meta.env.DEV` 生效，`vite preview` / 生产构建下带 `?mock=1` 不走演示数据
- 验证：`npm test`（80 tests / 8 files）、`npm run check`（0 errors / 0 warnings）、`make ui`、`make check` 全绿；无头 Edge + Vite 开发模式 `?mock=1`：760 / 1024 / 1440 三档文档与滚动容器无横向溢出，设置页外部集成卡片交互与页头实例切换通过；此前 74 tests / 7 files 为 2026-12-16 早期快照