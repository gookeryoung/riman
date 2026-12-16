# ADR 0013: 模组检查端点与排序警告仅覆盖活动模组

Status: Implemented
Date: 2026-12-16
Related: ADR 0003、ADR 0007、ADR 0012；`crates/core/src/check.rs`、`crates/core/src/sort/mod.rs`、`crates/server/src/api.rs`、`crates/server/src/check_view.rs`、`apps/desktop/src/components/CheckDialog.svelte`

## 背景

用户确认界面按原版 RimSort 呈现（左未活动 / 右活动）后提出两项口径：

1. 排序只针对活动列表，排序完成后的警告不应再提示未活动模组的依赖、冲突、无效条目等问题。
2. 操作栏需要一个「检查」按钮，主动识别并分析**活动 + 未活动**模组的依赖等各方面问题。

现状证据：

- `crates/core/src/sort/mod.rs` 旧实现用全部已安装模组调用 `compile_rules`，`missing_dependencies`、`incompatibilities`、`ignored_inferred_edges` 都覆盖未活动模组；重复 packageId 也无论是否活动都写入 `invalid_mods`；只有 `NoAboutXml` 按激活路径产生。
- 缺失依赖按全部已安装集合判断：活动模组依赖「已安装但未激活」的模组时旧实现不会提示，实际激活列表仍无法满足依赖。
- `crates/server/src/sort_detail.rs` 只按 `check_dependencies_on_sort` 抑制缺失依赖，没有活动范围过滤；前端 `SortWarningsDialog` 在排序任务 `detail.total > 0` 时弹出。
- 原版 Python `app/views/mods_panel.py::_check_missing_dependencies` 对 Active 列表按激活 packageId 集合判定依赖（已安装未激活归为 local 缺失），`app/windows/missing_dependencies_dialog.py` 展示本地 / 下载分类。
- 既有列表摘要 `warnings` 恒为空，`GET /api/mods/{id}` 只有单个模组的已装依赖与 dependents，不含规则 / 冲突 / 跨模组信息；批量取详情含预览图 base64，不能作为全量检查数据源。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 排序警告的活动范围 | `Sorter::sort()` 只用激活集合内的模组执行 `compile_rules` 与 tier 推导；缺失依赖、不兼容对、被忽略推断边、重复 packageId 警告都只覆盖激活模组。活动模组的依赖按激活集合判定：已安装但未激活计入 `missing_dependencies`；未活动模组的问题不进入排序警告。排序顺序本身不变（既有实现本就只在激活子图上拓扑 / 分层）。 | 符合用户口径与原版 Active 列表检查口径；排序是针对激活列表的操作，未活动模组的问题应在显式「检查」里看；只按激活集合判定才能发现「活动模组依赖未激活模组」。 | 只在 `crates/server` 过滤警告（core 契约仍自相矛盾，且 CLI / 其他调用方继续报告未活动问题）；继续用全部已安装集合判依赖（漏报已安装未激活的依赖缺失）；把未活动问题降级成低优先级警告（用户明确要求排序不提示）。 | `crates/core/src/sort/mod.rs`、`crates/server/src/sort_detail.rs` |
| D2 | 「检查」的 HTTP 契约 | 新增只读同步端点 `GET /api/check`，直接返回脱敏 `CheckReport`；不新建任务、不写任何状态，设置只读时仍可调用；显式检查不受 `check_dependencies_on_sort` 影响。 | 检查是全内存分析（规则合并 + 环检测），毫秒级，不需要 SSE 进度；只读 GET 与 `/api/logs/player`、`/api/mods/export` 风格一致；设置只读不应禁用问题诊断。 | 复用 `POST /api/sort` 任务通道加 `check_only` 字段（污染排序契约且仍依赖任务生命周期）；把检查结果塞进 `GET /api/mods` 的 `warnings` 字段（每次列表请求都重算跨模组检查，且列表按页拉取无法给出全局分组）；只做前端本地分析（前端拿不到不兼容 / 加载顺序规则，且逐个拉详情过重）。 | `crates/server/src/api.rs`、`crates/server/src/check_view.rs`、`crates/server/src/lib.rs` |
| D3 | 检查范围与分层 | 新增 `rimsort_core::check::check()`：覆盖无效模组（缺 About / XML 损坏 / 缺 packageId / 缺名称）、重复 packageId、依赖问题（活动模组：未安装 / 已安装未激活；未活动模组：完全未安装）、不兼容（活动-活动与含未活动的潜在冲突，对称去重）、活动列表显式加载顺序违规（合并 About → Community → User 规则）、循环依赖（复用 `Sorter`）与未知激活路径计数。规则合并复用排序层 `merged_rules`。 | 用户要求「依赖等各方面问题」；复用同一套规则合并与环检测避免检查结果与排序结论不一致；领域逻辑留 core（H5 / I5），server 只映射 `path_hash` 脱敏视图（I4）。 | 在 server 复制规则合并与图算法（两套口径会漂移）；首版加版本不匹配检查（当前扫描上下文没有游戏版本输入，容易误报，留待后续接入版本来源）；顺带做自动修复（超出诊断范围，且写操作需备份与确认）。 | `crates/core/src/check.rs`、`crates/core/src/sort/mod.rs`、`crates/server/src/check_view.rs` |
| D4 | 前端入口与展示 | 模组页操作栏新增「检查」按钮，打开 `CheckDialog` 自动请求 `GET /api/check`：顶部显示活动 / 未活动 / 问题数统计，按分组列出问题并按活动优先排序，点击模组名打开详情；支持重新检查与错误重试；zh / en 文案，`?mock=1` 同步提供 mock 报告。 | 与现有 `SortWarningsDialog` / `RentryDialog` 视觉语言一致；一次弹窗内展示全部问题，避免列表每行常驻噪声；可点击跳转便于定位。 | 每个问题弹 toast（信息展示不全）；直接把问题徽标塞回左右列表（列表请求不含跨模组检查，且排序口径不应提示未活动问题）；新增一级页面（ADR 0010 仅五页）。 | `apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/components/CheckDialog.svelte`、`apps/desktop/src/app.css` |

门禁：`Proposed` → `Accepted` 前本表不得有「待定」。

## 不变量

- **I1 排序警告仅活动模组**：`POST /api/sort` 的 `Task.detail` 中任何条目（含缺失依赖、不兼容、无效模组、重复 packageId、被忽略推断边）都只源于激活路径 / 激活 packageId；未活动模组的规则与问题不改变排序 warnings；活动模组依赖已安装但未活动的模组计为缺失依赖。
- **I2 检查结果不泄露真实路径**：`GET /api/check` 的 JSON 只出现 `path_hash`、模组名称、packageId 与数量，不出现 `PathBuf`、绝对路径或目录名；未知激活路径只回数量。
- **I3 检查只读且独立**：`GET /api/check` 不写 `ModsConfig.xml`、`aux.db`、`settings.json`、规则库或备份；设置只读时仍返回 200；是否上报缺失依赖与 `check_dependencies_on_sort` 无关。
- **I4 规则与环判定口径唯一**：检查的显式规则合并复用排序层 `merged_rules`（About → Community → User），循环依赖复用 `Sorter`，不得在 server 或前端复制第二套判定。

## 方案

### 数据模型与接口

- core `crates/core/src/check.rs` 输出带路径的 `CheckReport { active_mods, inactive_mods, invalid_mods, duplicate_packages, missing_dependencies, incompatibilities, load_order_violations, cycles, unknown_active_paths }`；活动判定用激活顺序集合，活动模组依赖未启用时记录实际命中的本地 packageId（含备选 packageId，受 `use_alternative_package_ids` 开关控制）。
- server `check_view::CheckReportView::from_report` 将路径映射为既有 `path_hash` 与名称，按活动优先排序并计算 `total_issues`；`GET /api/check` 在 `spawn_blocking` 中读取规则库并调用 core，规则文件缺失按空库处理，读取失败回 `500`。
- 前端 `ApiClient.checkMods()` → `GET /api/check`；`CheckDialog.svelte` 使用共享 `Modal wide` 展示统计与分组卡片。

### 兼容与迁移

- 新增端点与响应为增量契约，旧客户端不受影响；`GET /api/check` 无需迁移数据。
- 排序警告语义变化：原先包含未活动模组问题的 `Task.detail` 现在只含活动模组警告，活动模组依赖已安装未激活模组时会新增缺失依赖条目；规格书 S0003 / S0006 同轮更新，前端 `SortWarningsDialog` 结构不变。

### 边界与例外

- 版本不匹配（`supportedVersions` 对当前游戏版本）不在本期检查范围：当前 server 状态未携带权威游戏版本输入，避免误报；后续接入版本来源时可在 `check` 模块新增分组。
- 模组依赖的在线 / 下载链接解析不做，只做本地可判定项。
- `load_order_violations` 只针对活动列表的显式加载顺序规则（`loadBefore` / `loadAfter` 合并结果），不把 `modDependencies` 推断边当作必须满足的当前顺序；是否把依赖转成排序边仍由 `use_moddependencies_as_load_these_before` 控制（影响环检测）。

## 测试清单

- **领域单测（core）**：`crates/core/tests/check.rs` 覆盖活动 / 未活动依赖分类、备选 packageId 开关、活动与潜在不兼容、加载顺序违规、活动环与未活动环、无效条目 / 重复 packageId / 未知路径；`crates/core/tests/sort_topo.rs` 覆盖未活动模组不产生排序警告、活动模组依赖未活动已安装模组计为缺失。
- **HTTP E2E（server）**：`crates/server/tests/api_e2e.rs` 覆盖 `GET /api/check` 全部分组且不泄露路径、排序任务警告仅覆盖活动模组；`check_view` 单测覆盖 id 映射与脱敏。
- **前端**：`api.test.ts` 覆盖 `GET /api/check` 契约；`npm run check`（svelte-check）与 `npm test` 通过；`make ui` 检查 760 / 1024 / 1440 无横向溢出；用 `?mock=1` 无头浏览器验证检查弹窗各分组。
- **门禁**：`make check-fast`、`make check`、`make ui`。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | core 排序警告活动化 + `rimsort_core::check` + `GET /api/check` + `CheckDialog` 与操作栏入口 + 规格书更新 | 低 |

## 后果

- **正向**：排序警告聚焦活动列表，不再被未活动模组的噪声淹没；活动依赖未启用模组会被明确提示；用户可一键总览活动 + 未活动模组的依赖、冲突、顺序、无效条目与重复包名问题并跳转详情。
- **负向**：新增一个只读端点与一个检查模块；检查需要合并规则与跑环检测，耗时随模组数增长（微秒到毫秒级，在阻塞线程执行，不影响任务与 SSE）。
- **风险与缓解**：活动模组依赖未激活模组现在计入排序缺失依赖，可能与旧用户预期不同（符合原版 local 缺失口径，规格书已回填）；检查只读不修改数据，误判风险仅限于提示展示。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/check.rs`、`crates/core/src/sort/mod.rs`、`crates/server/src/check_view.rs`、`crates/server/src/api.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/CheckDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/app.css`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` | `crates/core/tests/check.rs`、`crates/core/tests/sort_topo.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts` | d4d036f |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：P0 已落地
- 已完成：core check 模块、排序警告活动化、server `/api/check` 与 E2E、前端 CheckDialog / 入口 / i18n / mock、规格书更新；`make check-fast` / `make check` / `make ui` 与无头浏览器验证均通过
- 下一步：无（后续若接入游戏版本来源，可在 `check` 模块新增版本不匹配分组）
- 已知坑：无