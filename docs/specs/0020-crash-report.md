# S0020 崩溃排查与日志归因

规格编号：S0020
来源代码：`crates/core/src/crash_report.rs`、`crates/core/src/logs.rs`、`crates/server/src/api.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/lib/stores/logs.svelte.ts`、`apps/desktop/src/lib/crashReport.ts`、`apps/desktop/src/components/tools/LogTab.svelte`
最后核对：2026-12-18
相关 ADR：ADR 0038、ADR 0019
相关约束：H1、H3、H12、H18

本规格补充 S0006 的日志端点；与既有规格冲突时以本规格为准。

## 1. 端点

### 1.1 `GET /api/logs/crash-report`

- 要求 `X-Riman-Token`；纯只读，不写任何文件、不改激活列表与 `ModsConfig.xml`，不受设置只读模式限制。
- 日志路径沿用 `state.player_log()`（含 `RIMAN_PLAYER_LOG` 的测试注入来源）。
- 响应 `200 CrashReport`：
  - `available`: bool；`status`: `ok` / `no_errors` / `unattributed` / `unavailable`。
  - `size`: 日志总字节数；`modified_at`: Unix 秒或 `null`；`truncated`: 是否只扫描末尾窗口；`scanned_bytes`: 实际扫描字节数。
  - `error_lines`: 窗口内统计为 `error` 或 `exception` 的行数。
  - `candidates`: 最多 10 项，按 `score` 降序、`package_id` 升序。
  - `recent_changes`: 与最新可解析且 `activeMods` 非空的 `backups/mods_config/` 备份比较。
- `latest_save`: 与 `Saves/` 目录中修改时间最新的 `.rws` 的 `<meta><modIds>` 比较（ADR 0038 P1）。
- 缺日志（未配置路径、文件不存在或不是普通文件）返回 `200`，`available=false`、`status=unavailable`，其余计数字段为 0 / 空，仍带 `recent_changes` 与 `latest_save`。
- 读取日志发生 IO 错误返回 `500 internal_error`。
- 响应不包含绝对路径、不包含模组描述正文（H12）。

### 1.2 数据字段

- `CrashCandidate = { id, package_id, name, score, confidence, evidence }`：
  - `id` 为模组 `path_hash`，用于前端打开详情。
  - `confidence`: `high` / `medium` / `low`。
  - `evidence`: 最多 3 条 `{ line, text }`，优先信号命中行，其次栈帧行，按 `line` 升序。
- `RecentChanges = { backup_available, backup_id, backup_created_at, added_count, removed_count, added, removed }`：
  - `added[] = { id, package_id, name, installed }`（`installed` 恒为 `true`，上限 50）。
  - `removed[] = { package_id, name }`（上限 50；未安装时 `name` 回落为 packageId）。
  - `backup_available=false` 时前端不展示最近变更区块。
- `LatestSave = { available, save_id, modified_at, mod_count, added_count, removed_count, order_changed, added, removed }`：
  - `available=false` 时其余字段为空 / 0（无实例、无 `Saves` 目录、无 `.rws` 或最新存档前缀解析失败均不报错）。
  - `save_id` 为纯文件名（不含目录）；`modified_at` 为 Unix 秒；`mod_count` 为去重后的 modIds 条数。
  - `added[]` / `removed[]` 结构与 `RecentChanges` 相同（上限 50）；`added` 为当前激活有而存档没有（存档后启用），`removed` 为存档有而当前激活没有（已停用或已卸载，已安装但未激活时给出名称）。
  - `order_changed` 表示两边共有模组的相对顺序是否不同。

## 2. 扫描与归因口径

- 扫描窗口上限 8 MiB（`SCAN_WINDOW`），按 64 KiB 块从文件尾部读取；文件大于窗口时 `truncated=true`，从窗口起点跳到下一换行后开始解析，并从文件头流式统计换行得到绝对行号；窗口首部分行丢弃。
- 错误段：由 `error` / `exception` 行起段，连续的错误/异常行（含栈帧）计入同段，最多 20 行；非错误/异常行结束当前段。
- 信号源（仅有效模组）：规范小写 `packageId`（权重 5）、`Assemblies/` 下一层 `*.dll` 主干名（权重 4）、About 名称或目录名（权重 2，同段同名只计一次）。匹配转小写并按非字母数字边界；ASCII 信号短于 4 字符或停用词忽略，非 ASCII 短于 2 字符忽略；同段同一信号只计一次。
- 置信度：命中 packageId 或 DLL 主干为 `high`；否则命中 ≥ 2 个错误段或 ≥ 2 个不同信号为 `medium`；其余 `low`。
- 证据行先 `scrub_paths` 脱敏、去 `\r`，超过 400 字符截断并附 `…`。
- 状态：无日志 → `unavailable`；无错误/异常行 → `no_errors`；有错误但无候选 → `unattributed`；其余 → `ok`。
- 最近变更：取 `backups/mods_config/` 最新一份可解析且 `activeMods` 非空的备份，与当前内存激活列表按规范 packageId 求差；无可用备份时 `backup_available=false`。
- 最新存档对照：`Saves/` 目录（实例 `config_folder` 的父目录下）中按修改时间取最新的 `.rws`（同时间按文件名升序取第一个），只读取文件前 8 MiB 并用 `parse_save_meta` 解析 `<meta>` 前缀；`modIds` 按规范小写去重保序，与当前有效激活列表按 packageId 求差并比较共有模组顺序；找不到目录 / 存档或解析失败时返回 `available=false`，不报错、不回显路径。

## 3. 前端交互

- `LogTab` 工具栏「崩溃排查」按钮按需调用 `logs.loadCrashReport()`；不随 2 秒自动刷新重算。
- 状态：`logs.crashReport`、`logs.crashLoading`、`logs.crashError`（错误只影响面板，不覆盖日志列表）。
- 面板展示状态徽标、错误行数与扫描字节、截断提示、候选模组（名称、packageId、置信度、评分、脱敏证据行）、最近变更（新增 / 移除清单）以及最新存档对照（存档名、时间、模组数、顺序差异、新增 / 移除清单）。
- 点击候选模组的证据行定位到日志列表对应行：清空级别筛选 / 搜索 / 模组筛选 / 书签过滤，把目标行放入 2000 行渲染窗口并滚动居中高亮；行号不在已加载的日志末尾窗口内时以 toast 提示而不改动列表。
- 点击候选模组名称跳转到模组页并打开该模组详情（导航 store 传递待选 `id`）。
- 「复制报告」按当前界面语言（`crashReportToText`）拼装纯文本并写入剪贴板（含最新存档对照区块）；「重新分析」重新请求端点。
- 中英文 i18n 键位于 `log.crash.*`。

## 4. 测试落点

- 领域：`crates/core/src/crash_report.rs`、`crates/core/src/logs.rs` 单测覆盖窗口截断、绝对行号、信号与权重、停用词、置信度、证据截断与排序、脱敏、确定性、最近变更上限与最新存档对照（新增 / 移除 / 顺序 / 缺失与损坏存档）。
- HTTP：`crates/server/tests/api_e2e.rs` 覆盖缺日志 `unavailable`、候选归因、证据脱敏、最近变更与最新存档对照。
- 前端：`apps/desktop/src/lib/crashReport.test.ts`、`apps/desktop/src/lib/stores/logs.test.ts`、`api.test.ts`、`dev/mockApi.test.ts`。