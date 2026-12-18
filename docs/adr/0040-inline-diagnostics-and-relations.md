# ADR 0040: 列表内诊断与关系高亮

Status: Implemented
Date: 2026-12-18
Related: `crates/core/src/mods/relations.rs`、`crates/server/src/check_view.rs`、`crates/server/src/mod_diagnostics.rs`、`crates/server/src/mod_relations.rs`、`apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/lib/list/diagnostics.ts`、`apps/desktop/src/lib/checkFilter.ts`、`apps/desktop/src/components/CheckDialog.svelte`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`docs/specs/0006-http-api.md`、`docs/specs/0007-http-api-integrations.md`、ADR 0012、ADR 0029、ADR 0032、ADR 0035、ADR 0037

## 背景

路线图 0.3 的 F6 要求把诊断与关系直接带进模组列表：活动 / 未活动行内显示缺失依赖、顺序违规、重复副本、版本不匹配徽标；选中一行高亮其依赖、被依赖、同联动集与翻译；检查弹窗可按严重度 / 类别筛选并定位行。当前状态：

- 问题检查只在 `CheckDialog` 打开时调用 `GET /api/check` 并整块渲染七类问题卡片；关掉弹窗后列表行没有任何问题提示，用户必须逐个点开检查弹窗里的模组名跳转。
- `ModDetail` 已带单模组的 `dependencies` / `dependents`（`crates/server/src/mods_view.rs:1032`），`ModSummary` 已带 `link_id` / `translation_missing`（`crates/server/src/mods_view.rs:547`）。但列表一次最多展示 2000+ 行，不可能为每行拉一次详情；也没有按选中行汇总「依赖 / 被依赖 / 同联动集 / 翻译」的只读数据源。
- `ModRow` 是固定行高（`--row-height: 30px`）虚拟列表行，`ModList` 用 `DEFAULT_ROW_HEIGHT` 计算窗口与点击命中（`apps/desktop/src/lib/list/windowing.ts`）；新增行内标记不能改变行高或命中假设。
- ADR 0037 P1 里的「列表行内问题徽标复用同一 `after` 数据」只覆盖了修复后的徽标，没有定义关系高亮、检查筛选与列表定位；且它依赖修复计划流程，不适合作为常驻诊断的契约。本 ADR 承接 F6，ADR 0037 P1 收敛为「动作可勾选 / 按类别开关自动修复范围」。

H4（领域逻辑在 core 可单测）、H10（只读旧数据）、H12（响应与错误不含绝对路径 / 模组正文 / 凭据）、H18（契约与规格同步）、H19（无网络 / 无 Steam 降级可用）和 P3 的派生缓存要求都是硬约束。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 与 ADR 0037 的边界 | F6 独立为 ADR 0040：四项行内徽标、只读诊断与关系端点、选中行关系高亮、检查弹窗筛选与定位都在本 ADR 落地。ADR 0037 P1 只保留「修复动作可勾选」与「按类别开关自动修复范围」；本 ADR 不改修复计划算法与 `/api/check/fix-plan` 契约 | 常驻徽标与关系高亮不依赖用户先生成修复方案；检查筛选是只读诊断行为，与写内存的修复解耦 | 把 F6 硬塞进 ADR 0037 P1（契约混杂，P1 长期不能收口）；前端自己重算依赖 / 检查（与 Rust 规则漂移，违反 H5） | `docs/adr/0037-check-fix-plan.md`、本 ADR |
| D2 | 行内诊断数据源与端点 | 新增只读 `GET /api/mods/diagnostics`（沿用 `/api/mods` 的 token 与迁移门禁，只读模式可用）。响应 `{ items: [{ id, kinds }] }`：`id` 为 `path_hash`，`kinds` 是去重且固定顺序的数组，取值 `missing_dependency` / `load_order` / `duplicate` / `version_mismatch`；只列至少命中一项的模组，按 `id` 升序。服务端复用 `/api/check` 同一条 `check_with_context` 与视图映射（抽取共享辅助，不复制检查规则）：① `missing_dependencies` 的 `owner_id` → `missing_dependency`；② `load_order_violations` 的 `owner_id` → `load_order`；③ `duplicate_packages` 的 `kept_id` 与 `duplicate_id` → `duplicate`；④ `version_issues` 中 `code == "version_mismatch"` 的 `id` → `version_mismatch`（`use_this_instead` 不算）。空库 / 无问题返回 `{ items: [] }`；响应不含名称、路径或问题正文 | 与检查弹窗共用一份规则和视图数据，徽标与弹窗不会出现「列表说有、弹窗说无」；载荷只含 id 与枚举码；只读端点不写任何文件、不改内存 | 让前端直接调用 `GET /api/check` 再自行归并（载荷包含完整问题文本且未来字段变化会影响行内逻辑）；每个列表请求都附带诊断字段（用户没开徽标也承担检查开销）；给 `ModSummary` 加可变问题字段（刷新与问题变化不同步，契约膨胀） | `crates/server/src/mod_diagnostics.rs`、`crates/server/src/lib.rs`、`crates/server/src/check_view.rs`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts` |
| D3 | 行内徽标布局与虚拟列表 | `ModRow` 在现有版本 / 联动 / TODDS / 翻译 / 标签 / 警告 / 错误徽标之后追加最多四个紧凑诊断徽标，固定顺序 `missing_dependency → load_order → duplicate → version_mismatch`：分别用现有内联 `Icon`（`layers` / `sort` / `copy` / `refresh`）+ 短样式，带 `title` 与 `aria-label`（文案走 i18n `list.issue.*`），根节点带 `data-issue-kind`。`.row-badges` 保持单行、允许在空间不足时裁剪（`min-width: 0` / `overflow: hidden`），徽标不得换行或增加行高；`ModRow` 根节点维持 `height: var(--row-height)`，`windowing.ts` 的 `DEFAULT_ROW_HEIGHT` 与命中映射不改。诊断状态存放在 `ModsStore.diagnostics`（`Record<string, ModIssueFlags>`），`ModsPage` 挂载与 `loadAll` / `refreshAll` 后静默加载；失败保留旧值或空对象、不弹错误 toast，由检查弹窗承担显式错误展示 | 行高与虚拟窗口是 2000+ 模组滚动的硬前提，只加内部徽标不改布局常量；图标与 tooltip 无需新资源（守住 H1 / H2）；诊断是增强信息，失败不能阻塞列表（H19） | 新增一行摘要栏或改变行高（破坏虚拟列表命中与滚动位置）；每行独立请求详情（N+1，2000 行不可接受）；诊断失败弹 toast 阻断列表操作（把辅助信息变成主流程故障） | `apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/lib/list/diagnostics.ts`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` |
| D4 | 关系端点与领域口径 | 新增只读 `GET /api/mods/relations?id=<path_hash>`（同一门禁，只读模式可用）。缺 `id` / 空 / 含非法字符返回 `400 invalid_request`；未知 `id` 返回 `404 not_found`。响应 `{ id, dependencies, dependents, linked, translations }`，四个数组均为已安装模组的 `path_hash`、去重、不含 `id` 本身、按 `path_hash` 升序。口径：① `dependencies`：选中模组在 `About.xml` 声明的 `dependencies` 中，按**主 packageId**（不区分大小写，忽略大小写差异）在已安装模组里找到的模组；不解析替代 id、不含缺失依赖；② `dependents`：其他已安装模组的 `dependencies` 主 packageId 或 `alternativePackageIds` 命中选中模组主 packageId 的模组；③ `linked`：与选中模组共享同一个非空 `link_id` 的其他已安装模组（来自 aux 联动归属）；④ `translations`：仅按现有元数据的保守启发式——候选须为有效的非官方模组，名称或 packageId 含翻译线索词（`translation` / `translate` / `localization` / `localisation` / `language pack` / `languagepack` / `zh-cn` / `zh_cn` / `simplified chinese` / `汉化` / `翻译` / `翻譯` / `简中` / `簡中` / `简体中文` / `簡體中文` / `中文化`），且满足以下任一：声明依赖选中模组（主或备选 packageId）、规范化后名称包含选中模组规范化名称（选中名长度至少 2 个字符）、packageId 以「选中主 packageId + `.`」开头。启发式只作高亮提示，不判断实际翻译覆盖，不读 `Languages/` 正文、不联网；不保证能找到所有翻译模组。领域计算放 `crates/core/src/mods/relations.rs` 纯函数，server 只做状态装配与视图序列化 | 依赖 / 被依赖与现有详情抽屉 `dependencies` / `dependents` 口径一致，用户看到的解释不会冲突；关系图 O(N) 内存计算，无需逐行拉详情；翻译模组没有跨模组标准元数据关联，宁可保守命中并标明「参考」也不假装精确；纯函数可在 core 单测覆盖 | 为每行详情下发依赖（N+1 请求与载荷）；把传递闭包全展开（高亮大半列表，失去定位意义）；用 `Languages/` 文件内容推断翻译归属（需要扫描解包目录且仍无法可靠对应源模组）；把翻译启发式写成确定事实或自动订阅（误导且可能误写外部状态） | `crates/core/src/mods/relations.rs`、`crates/core/src/mods/mod.rs`、`crates/core/src/lib.rs`、`crates/server/src/mod_relations.rs`、`crates/server/src/lib.rs` |
| D5 | 选中行关系高亮交互 | 列表的「当前行」沿用现有 `mods.selectedId`（单击 / 键盘选择触发）。`ModsStore` 在 `select(id)` 成功设置 `selectedId` 后异步调用 `loadRelations(id)`，切到空或另一个 id 时以请求序号丢弃过期响应；加载失败静默清空 / 保持空关系。`ModList` 通过纯函数 `relationRoleFor(id, selectedId, relations)` 给 `ModRow` 传 `relation`（单值，优先级 `dependency` > `dependent` > `translation` > `linked`；自身不标关系）。`ModRow` 增加 `relation-dependency` / `relation-dependent` / `relation-translation` / `relation-linked` 外观类，只用不占高度的背景色 / `box-shadow: inset` 强调，不改变 `height`、padding 或 `box-sizing`；选中样式优先，`title` / `aria-label` 附带关系说明。关系高亮同时作用于活动与未活动列表，选中行所在列表之外的列表也高亮已安装的相关模组 | 复用现有单选状态，无新增交互模式；单值优先级让视觉不叠加成无法分辨的混色；inset 阴影不引发布局位移；两侧列表都高亮才能看到「活动依赖未活动」这种情况 | 允许多重关系同时叠加多种边框（颜色混淆且 CSS 优先级脆弱）；只在当前列表高亮（跨列表依赖看不见）；为关系高亮改动行高或插入额外行（破坏虚拟列表）；关系失败时提示错误（辅助信息，不应打断选择） | `apps/desktop/src/lib/list/relations.ts`、`apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/app.css` |
| D6 | 检查弹窗筛选与定位行 | 新增纯模块 `checkFilter.ts` 定义 `CheckSeverityFilter`（`all` / `error` / `warning` / `info`）、`CheckCategory`（`version` / `dependency` / `compatibility` / `load_order` / `integrity` / `duplicate` / `configuration`）与 `filterCheckReport(report, filter)`；严重度沿用现有卡片逐项口径（版本 warning；缺失依赖 `not_active` 或 `owner_active` 为 error、否则 warning；环 error；不兼容成对活动 error、否则 warning；顺序违规 warning；无效模组 error；重复 warning；配置取 `issue.severity`，`unknown_active_paths` 视为 warning）。`CheckDialog` 顶部增加严重度与类别两个 `<select>`（默认全部），按过滤后的报告渲染卡片与计数，并显示「显示 N / 共 M 项」与过滤无结果提示 / 重置按钮；修复计划按钮与修复流程仍基于完整报告，不受过滤影响；完整性清理的勾选集合保持现有行为。所有模组名按钮（含重复项、环节点、依赖 resolved）从 `openMod` 改为关闭弹窗后调用 `mods.revealMod(id)`：按当前列表与全量快照定位所在列表，必要时重置该列表筛选 / 展开折叠分组并加载，随后选中该行、滚动到视口并闪一下定位动画；找不到模组时给出现有 toast 提示。新增 `ModsStore.revealRequest` 与 `ModList` 的消费 effect；定位只改界面选择与滚动，不改激活列表 / 不写盘 | 过滤只影响展示，避免用户以为修复计划只修筛选后的项；严重度口径与现有 UI 逐项标注保持一致并由单测锁定；定位复用现有 `scrollRowIntoView`，不引入新滚动实现 | 让筛选影响 `fix-plan`（会修出用户看不到的动作）；把筛选逻辑散落在模板里（无法单测且容易与徽标口径漂移）；定位只调用 `mods.select`（行被筛选 / 折叠 / 滚动到屏外时看不到）；为了定位自动清空全部用户筛选（只重置目标列表且仅在必要时）；自动打开详情抽屉（超出定位预期） | `apps/desktop/src/lib/checkFilter.ts`、`apps/desktop/src/components/CheckDialog.svelte`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/lib/list/ModList.svelte` |
| D7 | 离线、只读与隐私 | 两个新端点都是纯只读 GET：不改 `ModsConfig.xml`、aux 数据库、模组目录或 `Saves/`，不联网、不调用 Steam / GitHub / SteamCMD；只读模式与实例未就绪时按既有 mods 端点门禁降级（诊断返回空或沿用既有错误，关系对未知 / 不可用返回 404），不得崩溃（H19）。响应与错误只含 `path_hash`、枚举码与固定错误消息，不含绝对路径、模组名以外的正文或凭据（H12）；前端诊断 / 关系失败不阻塞列表与检查弹窗 | 与现有只读检查 / 列表口径一致；诊断是本地计算，不引入新的外部依赖或安全面 | 在诊断请求里顺带修复或保存（越权写盘）；把模组绝对路径或 About 正文带入响应（违反 H12）；诊断失败让整个模组页进入错误态（违反 H19） | `crates/server/src/mod_diagnostics.rs`、`crates/server/src/mod_relations.rs`、`crates/server/tests/api_e2e.rs` |
| D8 | 规格、测试与文档同步 | 新增 `docs/specs/0023-inline-diagnostics-relations.md` 记录两新端点、徽标映射、关系口径、筛选与定位行为；同步 `docs/specs/README.md`、`0006-http-api.md`、`0007-http-api-integrations.md`（注意当前已接近 32 KB 上限，新增内容须同文件压缩旧表述）、`docs/user-guide.md` 与 `docs/roadmap.md` §6（ADR 0040 行）。测试覆盖：core 关系单测、server 诊断映射单测与 `api_e2e.rs` 端点 / 只读 / 无路径 / 404 / 400 契约、前端 `diagnostics.test.ts` / `relations.test.ts` / `checkFilter.test.ts`、`mods.test.ts` 诊断失败静默 / 关系竞态 / revealMod 定位、`api.test.ts`、`mockApi.test.ts`（`?mock=1` 能走通徽标、关系与筛选定位数据）、i18n zh / en key 完整与行高 / windowing 既有测试保持全绿 | 契约变更必须同轮更新规格与测试（H18）；mock 与真实 server 同形是路线图验收条件；文档上限门禁已在 S0006 / S0007 上逼近，必须同轮压缩 | 只改代码不更新规格 / 指南；mock 只造空诊断导致 `?mock=1` 走不通；放宽文档上限或删减校验绕过门禁（违反 H15） | `docs/specs/0023-inline-diagnostics-relations.md`、`docs/specs/README.md`、`docs/specs/0006-http-api.md`、`docs/specs/0007-http-api-integrations.md`、`docs/user-guide.md`、`docs/roadmap.md` |

## 不变量

- **I1 诊断与检查同源**：`GET /api/mods/diagnostics` 的每个 `kinds` 都由与 `GET /api/check` 相同的 `check_with_context` 报告与视图映射产生；`use_this_instead` 不产生 `version_mismatch` 徽标；响应不含名称 / 路径 / 正文。
- **I2 固定行高与窗口不变**：行内徽标与关系高亮不修改 `--row-height`、`DEFAULT_ROW_HEIGHT`、行内 padding 与 `computeWindow` / 命中映射；徽标只做横向裁剪，不换行。
- **I3 关系只读且一致**：关系端点不写盘、不联网；四个集合互不包含自身、无重复、按 `path_hash` 升序；`dependencies` / `dependents` 与详情抽屉同口径；`translations` 仅为参考性启发式；未知 id 404、缺 / 非法 id 400。
- **I4 选择高亮确定性**：单值优先级固定为 `dependency` > `dependent` > `translation` > `linked`；`selectedId` 变了之后过期关系响应不得覆盖当前行；关系失败时无高亮且不报错。
- **I5 过滤不改修复**：检查弹窗的严重度 / 类别筛选只改变展示与可见计数，不改变 `fix-plan` 请求、应用流程或完整性勾选集合；清除筛选后恢复完整列表。
- **I6 定位必可见**：`revealMod` 成功时目标行处于正确列表、目标列表筛选已按需重置 / 折叠组已展开、行被选中并滚动进视口；定位不改激活列表、不写盘；目标不存在时只提示不抛错。
- **I7 离线与只读降级**：无网络 / 无 Steam / 只读模式 / 诊断或关系接口失败时，列表、选择、检查弹窗、徽标缺失状态与筛选定位仍可用，不崩溃。

## 方案

### 接口形状

```json
// GET /api/mods/diagnostics
{
  "items": [
    { "id": "hash-a", "kinds": ["missing_dependency", "load_order"] },
    { "id": "hash-b", "kinds": ["duplicate", "version_mismatch"] }
  ]
}

// GET /api/mods/relations?id=hash-a
{
  "id": "hash-a",
  "dependencies": ["hash-c"],
  "dependents": ["hash-d"],
  "linked": ["hash-e"],
  "translations": ["hash-f"]
}
```

- `diagnostics`：至少命中一项的模组才出现；`kinds` 按 `missing_dependency → load_order → duplicate → version_mismatch` 固定顺序；按 `id` 升序；无问题为 `{ items: [] }`。
- `relations`：四个数组均为已安装 `path_hash`、去重、排除自身、按 `path_hash` 升序；`id` 缺失 / 空 / 长度 > 256 / 含非安全字符（空白、`/`、`\`、控制字符等）返回 `400 invalid_request`；不存在返回 `404 not_found`。

### 领域与 server 实现

- 新增 `crates/core/src/mods/relations.rs`：`RelationEntry`（`path_hash`、`name`、`package_id`、`package_id_alternatives`、`dependency_ids`、`link_id`、`official`）与 `compute_relations(entries, selected_id) -> Option<ModRelations>`；纯函数、不依赖文件系统 / 网络，包含依赖 / 被依赖 / 联动 / 翻译启发式四组计算与去重排序。单测覆盖：主 / 备选依赖、缺失依赖不出现、自引用排除、无联动 / 共享联动、翻译线索正反例（官方 / 无翻译词 / 名称过短 / packageId 前缀）、未知选中返回 `None`。
- 新增 `crates/server/src/mod_diagnostics.rs`：从 `CheckReportView` 归并 `DiagnosticItem`，与 `/api/check` 共享 `load_check_inputs` + `check_with_context` + `CheckReportView::from_report`（抽共享函数或调用现有逻辑，避免两份规则）；序列化仅 `id` / `kinds`。
- 新增 `crates/server/src/mod_relations.rs`：读取 `state.mods()`、`state.active_order()` 与 aux 联动归属（复用 `AuxView` / `AuxMembership` 的只读装配路径），构造 `RelationEntry` 列表并调用 core `compute_relations`；未知 id 固定返回 `404 not_found`；`lib.rs` 注册 `GET /api/mods/diagnostics` 与 `GET /api/mods/relations`，沿用现有 mods 端点 token / 迁移门禁。
- 不改动 `FixPlan`、`/api/check`、`/api/check/fix-plan` 的既有字段与行为。

### 前端实现

- 类型与 API：`types.ts` 新增 `ModIssueKind`、`ModIssueFlags`、`ModDiagnosticsResponse`、`ModRelations`；`api.ts` 新增 `getModDiagnostics()` 与 `getModRelations(id)`（`id` 用 `encodeURIComponent`）；`mockApi.ts` 按 mock 模组 / 检查数据生成同形诊断与关系（至少让一个活动和一个未活动模组命中徽标、让选中模组能看到四类关系中的多数，并支持关系 404）。
- `diagnostics.ts`：`DIAGNOSTIC_KINDS`、`issueFlagsFromItems(items)`、`issueFlagsToList(flags)`（固定顺序输出徽标）、`issueLabelKey(kind)`；`relations.ts`：`relationRoleFor(id, selectedId, relations)`（优先级与自身排除）与 `RELATION_ROLE_LABEL_KEY`。
- `ModsStore`：`diagnostics` / `diagnosticsLoaded`、`loadDiagnostics()`（静默错误）、`relations` / `loadRelations(id)`（请求序号防竞态，`select` 时触发、清空时复位）、`revealRequest` / `revealMod(id)` / `consumeReveal(nonce)`。`revealMod`：先查当前两列表，未命中则用默认查询拉全量快照确认所属列表；若目标不在过滤后的 `items` 或所属组被折叠，则重置该列表筛选并展开折叠组后 `await load()`；设置 `revealRequest`，由 `ModList` 的 effect 选中、滚动并闪现定位。错误只 toast，不改激活顺序。
- `ModRow.svelte` / `ModList.svelte` / `app.css`：四个诊断徽标与关系高亮类，保持固定行高与 `displayRows` / `visible` 窗口逻辑不变；`ModList` 消费 `revealRequest` 并给目标行加临时 `reveal-flash` 类（定时器清理）。
- `CheckDialog.svelte`：筛选控件 + 使用 `filterCheckReport` 渲染；`openMod(id)` 改为 `onclose(); void mods.revealMod(id)`；筛选无结果提示与重置；保留全部修复计划流程与完整性清理逻辑。
- i18n `zh.ts` / `en.ts`：新增 `list.issue.*`、`list.relation.*`、`check.filter.*`、`check.filter.empty`、`check.filter.reset`、`toast.mod_not_found` 等 key，保证两语言齐全。

### 规格与文档

- 新增 `docs/specs/0023-inline-diagnostics-relations.md`，并更新 `docs/specs/README.md` 索引、`0006-http-api.md` 两新端点、`0007-http-api-integrations.md` 列表行内标记与关系高亮、`docs/user-guide.md` 用户可见说明、`docs/roadmap.md` §6 ADR 0040 行与 `docs/adr/0037-check-fix-plan.md` P1 边界。
- 两个规格文件已接近 32 KB 上限：新增条目同时压缩旧句中冗余表述，保持文件大小不越限且不改语义。

### 边界与例外

- 诊断端点遇到无实例 / 空模组列表：返回 `200 { items: [] }`；检查计算失败沿用既有 `/api/check` 错误口径，不泄漏路径。
- 关系端点：`id` 为空 / 非预期字符 → `400`；模组不存在 / 无实例 → `404`；候选模组无 `About.xml` 或无 packageId 时跳过；翻译启发式宁缺毋滥，最多返回全部命中（不设人为截断）。
- `load_order` 徽标只标 `owner_id`（违规声明的拥有者），不标目标模组；`duplicate` 同时标 `kept_id` 与 `duplicate_id`。
- 选中行被筛选隐藏 / 列表刷新删除：关系清空且无高亮；`revealMod` 目标已不存在时提示 `toast.mod_not_found`，不抛异常。
- 只读模式：诊断、关系、筛选、定位都可用；与写操作相关的入口继续沿用现有禁用。
- 过滤后的检查弹窗若没有任何可见项：显示「当前筛选没有匹配问题」与重置按钮，不显示「全部通过」。
- 诊断 / 关系接口不可用（网络或旧 server 无端点）：徽标与高亮静默缺失，检查弹窗仍通过 `/api/check` 正常工作，页面不崩。

## 测试清单

- **core 单测**（`crates/core/src/mods/relations.rs`）：主 / 备选依赖与大小写、缺失依赖不出现、自引用排除、联动共享与无联动、翻译启发式正反例、未知 id、排序去重。
- **server 单测 / E2E**（`crates/server/src/mod_diagnostics.rs`、`crates/server/tests/api_e2e.rs`）：诊断映射四类及 `use_this_instead` 排除、`duplicate` 双边、`load_order` 仅 owner；E2E 用临时实例构造缺失依赖 / 顺序违规 / 重复 / 版本不匹配，断言两端点形状、排序、404 / 400、响应不含绝对路径、只读模式可用、调用前后 `ModsConfig.xml` 与 aux / 模组文件不变。
- **前端单测**（`apps/desktop`）：`diagnostics.test.ts`、`relations.test.ts`、`checkFilter.test.ts`；`mods.test.ts` 诊断失败静默、关系请求竞态丢弃旧响应、`revealMod` 重置筛选 / 展开折叠组 / 不存在提示；`api.test.ts` URL 与参数编码；`mockApi.test.ts` 同形响应与 404；i18n key 完整性检查；既有 `windowing.test.ts` 与行高相关测试保持通过。
- **手动验证**：`?mock=1` 与真实 server：列表看到四类徽标后选中模组看关系高亮；打开检查弹窗按严重度 / 类别筛选并点击模组名定位到行；确认修改窄视口（760 / 1024 / 1440）无横向溢出、行高与滚动命中正常。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | F6 列表内诊断与关系高亮：诊断 / 关系只读端点与 core 关系模块、行内四类徽标、选中关系高亮、检查弹窗严重度 / 类别筛选与定位行、前端类型 / API / mock / i18n、测试与新规格同步（并同步 S0006 / S0007 / 用户指南 / roadmap） | 中：同时新增两个只读契约并改列表渲染与检查弹窗；靠共享检查视图、纯函数单测、E2E 与行高 / 窗口回归约束收敛 |

## 后果

- **正向**：用户不用打开检查弹窗也能在一行里看到四类关键问题；选中模组即可看到与它相关的依赖、被依赖、联动与参考翻译模组；检查弹窗可按严重度和类别聚焦并一键定位回列表行，诊断与修复流程共用同一套检查规则。
- **负向**：诊断端点按请求实时重跑检查（不新增缓存），大库下调用频率受列表刷新次数约束；关系与翻译启发式只依据元数据，翻译命中可能遗漏或误标，界面需明确其为参考提示；行内徽标在窄行会横向裁剪，完整信息依赖 tooltip。
- **风险与缓解**：共享检查结果漂移——抽公共辅助并用单测锁定四类映射；徽标挤压行高——固定行高 / 换行禁止 / 窄视口截图与 windowing 测试；关系请求过期覆盖——请求序号丢弃；定位看不见——必要时只重置目标列表并展开折叠组、滚动加闪动；端点失败——静默降级不阻断列表与弹窗。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/mods/relations.rs`、`crates/server/src/mod_diagnostics.rs`、`crates/server/src/mod_relations.rs`、`crates/server/src/api.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/lib/list/diagnostics.ts`、`apps/desktop/src/lib/list/relations.ts`、`apps/desktop/src/lib/checkFilter.ts`、`apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/components/CheckDialog.svelte`、`apps/desktop/src/lib/stores/mods.svelte.ts` | `crates/core/src/mods/relations.rs`、`crates/server/src/mod_diagnostics.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/list/diagnostics.test.ts`、`apps/desktop/src/lib/list/relations.test.ts`、`apps/desktop/src/lib/checkFilter.test.ts`、`apps/desktop/src/lib/stores/mods.test.ts`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | `a67be8b` |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented（P0 已落地，`a67be8b`）
- 已完成：ADR 0040 P0 全部内容——core 关系纯函数与单测、server 诊断 / 关系只读端点与 E2E、前端诊断徽标 / 选中关系高亮 / 检查弹窗严重度与类别筛选 / `revealMod` 定位行、mock 与 i18n，以及 S0023、S0006 / S0007 / 用户指南 / roadmap 同步；`make check`、`make ui`、`make doc-lint`、`make constraint-check`、`make adr-check` 全通过
- 下一步：0.3 剩余项按 roadmap §6 推进 F7 纹理优化增强与显存估算（先起草对应 ADR 草案评审）
- 已知坑：诊断必须复用 `/api/check` 同一检查管线且不含路径 / 正文（H12）；行内徽标与关系高亮不得改变行高与 virtual window 命中；`relations` 的翻译项只是保守启发式且不联网；未知关系 id 404、非法 id 400；检查筛选不得影响修复计划；`revealMod` 只重置目标列表且不写盘；S0006 / S0007 新增内容需同轮压缩保持大小上限（当前 32658 / 32764 字节）