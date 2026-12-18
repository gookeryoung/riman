# ADR 0038: 崩溃排查与日志归因

Status: Implemented
Date: 2026-12-18
Related: `crates/core/src/logs.rs`、`crates/server/src/api.rs`、`crates/server/src/lib.rs`、`crates/core/src/mods/mods_config.rs`、`apps/desktop/src/lib/stores/logs.svelte.ts`、`apps/desktop/src/components/tools/LogTab.svelte`、`docs/specs/0006-http-api.md`、ADR 0001、ADR 0019、ADR 0036

## 背景

现有日志能力只有「尾部查看 + 行分类 + 路径脱敏」：`/api/logs/player?tail=5000` 返回最近若干行与统计（`crates/server/src/api.rs:3143`、`crates/server/src/lib.rs:169`），分类与脱敏在 `crates/core/src/logs.rs`（`classify_line` 在 `:87`，`scrub_paths` 在 `:135`）。它会整文件读入内存（`crates/core/src/logs.rs:193`，`:198` 的 `std::fs::read`），也不把错误关联到具体模组；用户看到 `NullReferenceException` 后仍不知道是哪个模组，只能整列表逐个试。

同类工具已经能给出「可能出错的模组 + 证据行 + 最近变更」，并提供二分定位坏模组的流程。路线图 0.2 的 F3 要求先做只读的日志归因与变更对比，并与同阶段的「Player.log 分块读取」性能项共用流式实现；二分排查属于 0.4，不在本 ADR 内。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 整体方案与接口 | 新增领域模块 `crash_report` 与只读端点 `GET /api/logs/crash-report`；返回结构化报告 `{ available, status, size, modified_at, truncated, scanned_bytes, error_lines, candidates[], recent_changes }` | 归因是纯计算，放领域层便于单测；端点只读、无请求体、无参数，沿用 `/api/logs/player` 的鉴权与路径解析；结构化数据由前端负责中英文文案与复制格式 | 在 `GET /api/logs/player` 上追加归因结果（每次看日志都承担归因与目录扫描开销，且 tail 窗口可能截掉证据）；服务端生成中文 `report_text`（绕开 i18n，且报告格式改一次要改两层）；上传日志到远端分析（违反 H13 与离线原则） | 新模块 `crates/core/src/crash_report.rs`、`crates/server/src/api.rs`、`crates/server/src/lib.rs` |
| D2 | 日志读取窗口与内存 | 从文件末尾最多读取 `8 MiB`（`SCAN_WINDOW`）并按 64 KiB 块流式扫描；窗口前部不足一行则丢弃，窗口前字节只用来累计换行数以保证行号为全文件绝对行号；命中上限或文件更大时 `truncated = true` 并回报 `scanned_bytes` | 修复大日志整文件读入的问题（`crates/core/src/logs.rs:198`）；只保留候选证据行，不构建全量 `Vec<LogLine>`；0.2 的性能目标为 100 MB 级日志额外内存 ≤ 16 MiB | 全文件读入后分析（内存随日志线性增长，几十 MB 日志直接撑爆）；只读固定尾部行数（大日志里错误可能在第 5000 行之前，证据被截断）；用 `tail` 行数而非字节窗口（单行很长时内存不可控） | `crates/core/src/crash_report.rs`、`crates/core/src/logs.rs`（共享分块读取辅助） |
| D3 | 错误分段与候选信号 | 用 `classify_line` 判为 `error` / `exception` 的行起段，后续 `exception` 栈帧（`at ...`）并入同段，每段最多 20 行；信号与权重：packageId 命中 5、模组 `Assemblies/*.dll` 主干命中 4、About 名称 / 目录名命中 2。ASCII 信号长度 < 4 或属于通用停用词（core、mod、mods、framework、harmony、hugslib、rimworld、ludeon、library、api、patch、patches、utility、utils、game、test 等）忽略；非 ASCII 名称长度 ≥ 2 即可。每个分段内同一信号只计一次 | 完全本地、无新依赖；packageId 与 DLL 名误报最低，名称用于兜底；停用词与最小长度避免「Core / Mod」这类命中把全列表打成候选 | 解析 DLL 元数据拿命名空间 / 类型名（需要 PE/CLI 元数据解析、大依赖、体积与 H1 冲突，本阶段不做）；把 `Assembly-CSharp.dll` 之类的游戏自身帧当模组信号（必然误报，排除）；用正则自由匹配（无正则依赖是现有约束，子串 + 边界即可） | `crates/core/src/crash_report.rs`（复用 `logs.rs` 的 `classify_line` / `scrub_paths`） |
| D4 | 置信度、排序与证据 | 任一候选命中 packageId 或 DLL 主干 → `high`；否则命中 ≥ 2 个不同分段（或 ≥ 2 个不同信号）→ `medium`；其余 → `low`。候选按 `score` 降序、packageId 升序，最多 10 个；每个候选最多 3 条证据行，优先放命中信号的行，其次放同段栈帧。`status` 取 `ok`（有错误且有候选）、`no_errors`、`unattributed`（有错误无候选）、`unavailable`（日志缺失） | 置信度口径可被单测断言；先给信号行再给上下文行，便于用户核对；无候选时明确说无法归因，不制造假候选 | 把名称单独命中直接标成高置信度（误报代价高）；返回全部匹配行（响应过大，且暴露无关日志文本）；返回相对分数而不给等级（前端无法稳定展示） | `crates/core/src/crash_report.rs` |
| D5 | 证据脱敏与截断 | 证据行文本先经现有 `scrub_paths`，去尾部 `\r`，单行超过 400 字符截断并追加 `…`；响应不出现文件绝对路径、模组描述正文或凭据 | 复用已有日志脱敏口径（H12），限制单条与总量；日志行本身可能含用户路径 | 原样返回日志行（违反 H12）；由前端二次脱敏（两套规则易漏，且网络面已经泄露） | `crates/core/src/crash_report.rs`、`crates/core/src/logs.rs` |
| D6 | 最近变更口径 | 读取 `backups/mods_config/` 中最新一份可解析且 `activeMods` 非空的备份（排序与 ADR 0036 D3 一致），把它的 packageId 集合与当前内存激活列表比较：`added` = 当前有而备份没有，`removed` = 备份有而当前没有；分组各最多列 50 条、另给总数；无备份时 `backup_available = false` 且列表为空 | 复用即将存在的备份目录，不新增文件；这是「与上次保存前相比」的事实，不冒充「上次正常启动」；包 ID 比较按 `PackageId::key()` 大小写不敏感 | 把备份命名为「上次正常」或读取全部 30 份做趋势（没有健康信号，会误导）；新建 `last_good.json` 状态文件（新增持久化与脏状态，本阶段不需要） | `crates/core/src/crash_report.rs`、`crates/core/src/backups.rs` |
| D7 | 前端交互 | `LogTab.svelte` 工具栏新增「崩溃排查」按钮：点击后加载 `crash-report`，在日志列表上方展示状态、候选模组（名称、packageId、置信度徽标、证据行，点击候选打开模组详情）、最近变更（新增 / 移除清单）与「复制报告」「重新分析」；`logs.svelte.ts` 增加 `crashReport` / `crashLoading` 状态与 `loadCrashReport()`；报告文本由前端按当前语言拼装 | 与现有日志 store、Toast、模组详情选择入口一致；服务端结构化数据 + 前端本地化是既有分工；只读，不自动改任何模组 | 由服务端返回拼好的中文报告（en 界面无法复用）；自动在每次定时刷新时重算（目录扫描与日志读取开销高，改按钮按需触发）；候选旁直接放「停用」按钮（高风险，诊断与操作应分开） | `apps/desktop/src/components/tools/LogTab.svelte`、`apps/desktop/src/lib/stores/logs.svelte.ts`、`apps/desktop/src/lib/api.ts` |
| D8 | 边界与只读 | 日志不存在 → `200 { available: false, status: "unavailable", ... }`；当前实例没有已安装模组时仍分析错误行，候选为空 → `unattributed`；读取 IO 错误 → `500`；设置只读模式不影响本端点；文件路径仍取 `state.player_log()` 的现有来源（含 `RIMAN_PLAYER_LOG` 测试注入） | 与 `/api/logs/player` 的「缺日志不报错」一致；端点无写副作用，不应被只读模式拦截；测试沿用现有路径注入（H14） | 缺日志返回 404（前端要额外分支）；读不到模组列表就直接失败（仍应展示错误行与 `unattributed`） | `crates/server/src/api.rs`、`crates/server/src/state.rs` |

## 不变量

- **I1 只读**：`GET /api/logs/crash-report` 不写任何文件、不修改激活列表、不触发模组扫描之外的副作用、不发起网络请求。
- **I2 脱敏**：响应中所有来自日志的文本都经过 `scrub_paths` 且去掉尾部 `\r`；单条证据最多 400 字符（超出以 `…` 结尾）；整个响应不包含绝对路径（H12）。
- **I3 有界内存**：读取日志的额外内存与文件大小无关，峰值不超过扫描窗口（8 MiB）加常量级缓冲；`truncated` 仅在文件大于 8 MiB 时为真，`scanned_bytes <= 8 MiB`。
- **I4 行号真实**：证据行号是从文件头开始的绝对行号（1 起），即使只扫描了尾部窗口也不重排为窗口内相对行号。
- **I5 不虚构候选**：候选只来自当前实例扫描到的有效模组；无任何信号命中时 `candidates` 为空且 `status = "unattributed"`，不输出随机/兜底模组。
- **I6 确定性**：相同日志文件与模组集合下，`candidates` 的分值、排序与证据行完全一致（按 score 降序、packageId 升序，证据按行号升序）。
- **I7 不自动操作**：报告与前端面板都不自动启用、停用或保存任何模组；诊断与修复动作分离。

## 方案

### 数据模型与接口

`GET /api/logs/crash-report` 响应（示例，字段完整定义以后续 S0006 更新为准）：

```json
{
  "available": true,
  "status": "ok",
  "size": 10485760,
  "modified_at": 1766000000,
  "truncated": false,
  "scanned_bytes": 10485760,
  "error_lines": 17,
  "candidates": [
    {
      "id": "a1b2c3d4e5f6a7b8",
      "package_id": "author.mod",
      "name": "Some Mod",
      "score": 9,
      "confidence": "high",
      "evidence": [
        { "line": 1234, "text": "[Some Mod] Exception in ... (Filename: <path>/SomeMod.dll)" }
      ]
    }
  ],
  "recent_changes": {
    "backup_available": true,
    "backup_id": "ModsConfig-1766000000.xml",
    "backup_created_at": 1766000000,
    "added_count": 2,
    "removed_count": 1,
    "added": [
      { "id": "b2c3d4e5f6a7b8c9", "package_id": "author.new", "name": "New Mod", "installed": true }
    ],
    "removed": [
      { "package_id": "author.old", "name": "Old Mod" }
    ]
  }
}
```

- `status`：`ok` / `no_errors` / `unattributed` / `unavailable`。
- `error_lines`：统计为 `error` 或 `exception` 的行数；`candidates` / `recent_changes.added` / `removed` 均有上限（10 / 50 / 50），计数另给 `*_count`（候选数量用数组长度即可）。
- `added[].installed` 恒为 `true`（来自当前扫描），字段保留是为了与 `removed` 对齐；`removed` 的 `name` 在未安装时省略或回落为 packageId。
- 缺少的 `id` / 字段（如 `backup_id`）用 `null` 表示；前端按 `status` 与 `backup_available` 分支。

### 算法

1. 先打开日志文件取得大小与修改时间；不存在返回 `unavailable`。若 `size > 8 MiB`，从 `size - 8 MiB` 定位并按块跳到下一个换行后开始解析；同时从文件头流式计数换行得到起始绝对行号。
2. 逐块读取窗口，按行处理：维护当前错误段（最多 20 行）。对每段内的行做信号匹配；信号源包括有效模组的 `packageId`、`about.name`、目录名、以及其对 `Assemblies/` 下一层 `*.dll` 的主干名（只在存在错误行时才读取这些目录，读失败忽略；不去重递归）。匹配前对日志行与信号都转小写，按非字母数字边界匹配；停用词与最短长度按 D3 过滤。
3. 累加候选分值、命中信号集合、涉及分段数，记录最多 3 条证据行（先信号命中行，后栈帧行，行文本按 I2 处理），并按 D4 计算等级与排序。
4. 读取最新备份并与当前内存激活列表求差，得到 `recent_changes`（D6）。
5. 聚合 `available`、`status`、`error_lines`、`truncated`、`scanned_bytes` 返回。

### 兼容与迁移

无破坏性变更：`GET /api/logs/player` 的请求与响应保持不变（P1 性能项只替换其读取实现，输出口径不变）；没有新磁盘文件、没有数据库或设置字段变化；新增端点与模块需要补 S0001 / S0006 文档。

### 边界与例外

- `truncated = true` 时只分析最后 8 MiB；报告在界面明确提示「仅分析日志末尾 8 MiB」，不暗示覆盖了更早的错误。
- 模组名称为空、过短或属于停用词不参与名称信号；一个模组同时命中名称与目录名仍按同一信号（权重 2）计。
- 同一 DLL 主干被多个模组安装（例如都打包了同名库）时，每个模组都获得该信号，靠排序与证据并列展示，不擅自只选一个。
- 错误行位于一个超长行（无换行）时，单行仍按 I2 截断；窗口边界丢弃半行，不产生半截证据。
- `Assemblies` 目录不存在（纯 XML 模组）不参与 DLL 信号，不影响其他信号；该目录读取失败不使整个端点失败。
- 没有备份（新用户或 `max_backups` 设为 0 以外的清理情况）时 `recent_changes.backup_available = false`，界面不显示「最近变更」区块而不是显示「无变化」。

## 测试清单

- 领域单测（`crates/core/src/crash_report.rs`、`crates/core/src/logs.rs`）：分段（错误行 + 栈帧，最多 20 行）；packageId / DLL 主干 / 名称与目录名信号及权重；停用词与长度过滤；名称边界（`Mod` 不命中 `Modular` 的停用词或子串）；置信度阈值；证据行数上限与截断；排序确定性；无错误 / 无候选 / 无日志 / 文件截断；窗口边界半行丢弃与绝对行号；脱敏后不含用户路径；`recent_changes` 增删与 50 条上限。
- HTTP E2E（`crates/server/tests/api_e2e.rs`）：`GET /api/logs/crash-report` 在注入临时日志与模组列表下返回预期候选与证据；缺日志返回 `available = false` 且 200；响应不含绝对路径；调用前后 `ModsConfig.xml` 与内存激活列表不变；设置只读模式下可访问；已有 `/api/logs/player` 响应口径不变。
- 前端单测 / 组件测试（`apps/desktop`）：`logs.svelte.ts` 的 `loadCrashReport` 状态与错误处理；`LogTab` 面板渲染四种 `status`、候选 / 证据 / 最近变更、点击候选选中模组、复制报告文本；中英文 i18n key 齐全；`mockApi.ts` 提供对应 mock。
- 手动验证：用一份包含模组异常的 Player.log 副本（临时 `RIMAN_HOME`）验证真实 server；确认不写任何文件、不自动改激活列表。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | `crash_report` 领域模块（含 8 MiB 流式窗口与 `logs.rs` 共享读取辅助）、`GET /api/logs/crash-report`、`LogTab` 崩溃排查面板、复制报告、i18n 与规格同步 | 中：信号匹配规则与流式读取边界需要细测 |
| **P1** | 证据行点击定位到日志（在已加载 tail 内跳转并高亮）；与最新存档的模组列表对照；基于异常命名空间 / 类型名匹配的可行性评估（需 PE 元数据，另行决策） | 中：PE 元数据会引入新依赖与体积，评估不通过不做 |

## 后果

- **正向**：用户从「看异常不知道找谁」变为「候选模组 + 证据 + 置信度」；大日志不再整文件进内存，响应内存有界；只读、本地、无新依赖；`recent_changes` 让「刚加了什么模组」一眼可见，并可自然衔接后续的二分排查。
- **负向**：归因是启发式，可能漏报或并列误报（靠置信度与证据行让用户判断，不自动操作）；每次分析需要读取错误模组附近 `Assemblies/` 目录，模组特别多时会有一次目录枚举开销（P0 先实测，若超过预算再考虑不落盘的内存缓存）；只扫描末尾 8 MiB，早期错误需要靠 `/api/logs/player` 或完整日志查看。
- **风险与缓解**：误报导致用户错怪模组——展示证据行与等级、不自动处理；日志含敏感文本——沿用 `scrub_paths` 并限制证据长度，不新增任何上传；流式读取行号错位——专门用窗口边界与多字节字符用例覆盖。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/crash_report.rs`、`crates/core/src/logs.rs`、`crates/server/src/api.rs`、`apps/desktop/src/components/tools/LogTab.svelte` | `crates/core/src/crash_report.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/stores/logs.test.ts` | `0f5865d` |
| P1 | 已落地 | `crates/core/src/crash_report.rs`（`LatestSave` 最新存档对照与单测）、`crates/server/src/api.rs`（handler 传入 `Saves` 目录）、`crates/server/src/saves.rs`（`saves_dir` 复用）、`apps/desktop/src/components/tools/LogTab.svelte`（证据行点击定位高亮、最新存档区块）、`apps/desktop/src/lib/crashReport.ts`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/app.css`、`docs/specs/0020-crash-report.md`、`docs/user-guide.md` | `crates/core/src/crash_report.rs` 单测、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/crashReport.test.ts`、`apps/desktop/src/lib/stores/logs.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | 878add1 |

## 交接（会话结束更新）

- 当前阶段：0.2 阶段 F3 P0 与 P1 已落地（Status: Implemented；S0020 已更新，S0006 / S0001 与用户指南已同步）
- 已完成：`crash_report` 领域模块（8 MiB 流式窗口、信号权重与置信度、证据脱敏截断、最近变更）与单测、`logs.rs` 窗口扫描辅助、`GET /api/logs/crash-report` 与 HTTP E2E、`LogTab` 崩溃排查面板（候选 / 证据 / 最近变更 / 复制报告 / 重新分析 / 点击候选打开模组详情）、`logs` store 与 i18n / mock；P1 的证据行点击定位（清空筛选、把目标行移入 2000 行渲染窗口、滚动居中并高亮，超出已加载 tail 时 toast 提示）、最新存档对照（读取 `Saves/` 最新 `.rws` 前 8 MiB 的 `<meta>`，按 packageId 比较新增 / 移除 / 共有顺序，界面与复制报告同步展示）、mock 与 S0020 同步
- PE 元数据评估结论（不采用）：基于异常命名空间 / 类型名匹配需要解析 .NET 程序集的 PE/CLI 元数据表（ECMA-335 `#Strings` / `#TypeDef` 等），要么引入第三方解析依赖、要么自研解析器，与零新增依赖及 H1 安装包体积预算冲突，收益也不确定（混淆 / 裁剪 / 类型名与错误行排版不完全一致）；继续沿用 D3 的 packageId + `Assemblies/*.dll` 主干 + About 名称信号。若未来确实需要，另行立 ADR 评估依赖与体积
- 下一步：按路线图推进 0.2 性能项（Player.log 分块读取、`/api/dbs` 缓存、字母排序去 O(n²)、5000 模组 bench、首屏 RSS 测量）；本 ADR 无剩余待办
- 已知坑：`scan_window_lines` 从窗口起点跳到下一换行开始解析，窗口小于首行时整行丢弃并由单测覆盖；`S0006` 体积 32765 字节贴近 32 KB，后续端点细节优先写入独立规格；跨页打开模组详情走 `navigation.svelte.ts` 的待选 id，在 `ModsPage` 挂载时消费；最新存档对照只读 `<meta>` 前缀，找不到目录 / 存档或解析失败时返回 `available=false` 不报错；证据行定位仅覆盖已加载的 5000 行日志 tail，超出范围时提示用户重新加载或查看原文件