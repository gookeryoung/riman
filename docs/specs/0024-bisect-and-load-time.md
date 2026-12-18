# S0024 二分排查与加载耗时历史

规格编号：S0024
来源代码：`crates/core/src/bisect.rs`、`crates/core/src/load_time.rs`、`crates/core/src/paths.rs`、`crates/core/src/aux_db/mod.rs`、`crates/server/src/bisect.rs`、`crates/server/src/load_history.rs`、`crates/server/src/state.rs`、`crates/server/src/lib.rs`、`crates/cli/src/main.rs`、`apps/desktop/src-tauri/src/main.rs`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/client.ts`、`apps/desktop/src/lib/loadHistory.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/stores/logs.svelte.ts`、`apps/desktop/src/components/tools/BisectDialog.svelte`、`apps/desktop/src/components/tools/LoadTimeTab.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/components/pages/LogPage.svelte`
最后核对：2026-12-18
相关 ADR：ADR 0042
相关约束：H9、H10、H12、H14、H18、H19

本规格补充 S0002 的目录、S0004 的 `aux.db` 表、S0006 的 HTTP 端点与 S0007 的前端契约；冲突时以本规格为准。

## 1. F8 二分排查会话

### 会话文件与状态机

- 目录：`<root>/sessions/`（`Paths::sessions_dir()`，`ensure_layout` 创建）；活动会话文件固定为 `<root>/sessions/bisect.json`。`full` / `config` 迁移不复制 `sessions/`（临时态）。
- `BisectSession`（JSON）：`schema_version = 1`、`session_id`、`instance_name`、`started_at`、`updated_at`、`original_active`、`remaining`、`test_active`、`disabled`、`history: [{ number, disabled, answer }]`、`status = "active"`。数组内只存 `path_hash`，不含绝对路径、模组描述或时间线历史之外的时间。
- 文件操作：`read_session_file` 缺失 / 损坏 / 未知 `schema_version` / 非 `active` / 空 `session_id` 均返回 `None` 且不改原文件；`save_session_file` 走同目录临时文件 + rename 原子写，失败保留旧文件；`remove_session_file` 文件不存在视为成功。
- 候选：`original_active` 去重保序；参与模组为其中 `valid && !official` 且有 `path_hash` 的条目。官方判定 `is_official_mod`（Core / DLC / 官方模组），官方永不被禁用、不出现在 `disabled` / `test_active` / 结果列表中，但作为依赖 provider 自动满足依赖组。
- 依赖组：每个参与模组的每个 `rules.dependencies` 项，收集活跃候选中 `package_id` 命中主 id 或任一 `alternativePackageIds` 的 provider 集合 `P`；`P` 为空不构成可破坏组。禁用闭包从种子集合开始，迭代把「存在依赖组 `P` 且 `P ⊆ D`」的模组加入 `D` 到不动点；任一 provider 未禁用即满足，不禁用其他 provider。
- 切分：`remaining` 保持原激活顺序；对切点 `k = 1..n-1` 以 `remaining[k..]` 为种子求禁用闭包 `D_k`，接受 `1 <= |D_k ∩ remaining| < n`，选最接近 `n/2` 的切点（同距选较大的切点）。所有切点无解时结束为 `inconclusive`，`mods` 为当前 `remaining`。
- 回答：`gone`（问题消失）=> 新 `remaining = D ∩ remaining`；`persists` => 新 `remaining = remaining \ D`。`remaining` 为 1 结束为 `single`，为 2 结束为 `pair`；`test_active = original_active` 去掉本轮 `disabled` 且保持原相对顺序与依赖闭合。
- 立即结果：开始前候选为 1 直接 `single`；无可行切分直接 `inconclusive`。立即结果不写会话文件、不改内存列表，返回 `id = ""`、`disabled = []`、`round_number = 1`、`result != null` 的会话视图。

### HTTP 端点

| 方法 | 路径 | 请求 | 成功响应 | 错误 |
|---|---|---|---|---|
| GET | `/api/bisect` | 无 | `200 { active, session }`；无会话 `active=false, session=null`；只读可用 | 迁移态 409 |
| POST | `/api/bisect/start` | `{}` | `200 BisectSessionView`（进行中或立即结果） | 只读 409；已有会话 / 未终态任务 409；无实例 400；候选 0 400 `no_candidates` |
| POST | `/api/bisect/answer` | 严格 JSON 对象且只含 `answer`（`gone` 或 `persists`） | 继续 `{ active: true, session }`；结束 `{ active: false, result }`（无 `session` 字段） | 非法请求体 / answer 400；无会话 / 只读 409 |
| POST | `/api/bisect/cancel` | `{}` | `{ active: false, restored }`；无会话幂等返回 `restored=false`，有会话恢复原序并删文件返回 `restored=true` | 只读 409 |

`BisectSessionView`：`{ id, instance_name, started_at, round_number, total_candidates, remaining_count, disabled, remaining, test_active, result }`。`round_number = history.length + 1`；`total_candidates` 为原激活列表中有效非官方候选数。`ModRef = { id, name, package_id }`，`id` 为 `path_hash`。`result = { kind: "single" \| "pair" \| "inconclusive", mods: ModRef[] } | null`。

- `start`：先校验只读、已有会话（409 `bisect_active`）、未终态任务（409）、有活动实例（400）；保存会话文件成功后才改内存激活顺序为 `test_active` 并推 `mods_changed`（`lists: ["active"]`）。写盘失败 500 且内存不变。
- `answer`：`Continue` 先阻塞线程原子写会话文件，成功后改内存并推 `mods_changed`；`Finished` 删除会话文件、恢复 `original_active` 内存顺序（仅保留当前扫描仍存在的 `path_hash`）并推 `mods_changed`。写盘 / 删文件失败 500 且内存不变。`answer` / `cancel` 由会话锁串行化，不产生半写状态。
- 会话期间修改类端点统一经 `ensure_not_active` 返回 `409 bisect_active`（错误码 `bisect_active`，消息提示先结束或取消）：`PATCH /api/instance`、`POST /api/instances/switch`、`POST /api/mods/active`、`POST /api/sort`、`POST /api/mods/config-restore`、`POST /api/mods/import*`、`POST /api/troubleshoot/apply`、`POST /api/rentry/import`、`POST /api/steam/collections/import`、`POST /api/git/install|update`、`POST /api/github/mods/*`、`POST /api/mods/delete`、`POST /api/mods/install-zip*`、实例创建 / 备份 / 恢复 / 删除。`POST /api/sort/apply` 与 `POST /api/launch` 不拦。
- 启动恢复：`riman_server::recover_bisect_on_startup(&state)` 在 CLI 与桌面壳非迁移模式 bootstrap 后、监听前调用；恢复仍存在的 `original_active` 顺序，缺失 `path_hash` 跳过并记脱敏日志，实例名不一致记日志后仍恢复可匹配项；成功后删除会话文件。损坏 / 未知版本文件保持原样。
- 所有响应与会话文件不含绝对路径、模组描述或日志路径（H12）；会话代码不读写 `ModsConfig.xml`。

## 2. F9 加载耗时历史

### 解析口径

- 常量：扫描窗口 `LOAD_SCAN_WINDOW = 16 MiB`（只流式读取头部，不整读）；单行最多保留 `64 KiB`（超出截断但继续消耗文件）；时长上限 `LOAD_TIME_MAX_MS = 30 min`；历史保留 `LOAD_TIME_RETENTION = 200`；估算最多返回 10 项。
- 启动界标（行文本包含）：`Initialize engine version:`，或 `RimWorld <version> rev<数字>`（`rev` 后首字符为数字）。
- 完成界标（大小写不敏感包含任一）：`main menu loaded`、`loading finished`、`startup complete`；取启动界标之后首次出现的完成界标。
- 行首时间戳（允许前导空白与 `[]` 包裹，时间戳后可接空格 / 制表符 / `[`）：绝对 `YYYY-MM-DD HH:MM:SS[.fff]`（日期时间也接受 `T`，毫秒只取前 3 位并右补零）；相对 `HH:MM:SS[.fff]`。起止必须同为绝对或同为相对，否则 `missing_timestamp`。
- 时长：绝对时间要求完成时间严格大于启动时间，否则 `inverted`；相对时间 `delta = end - start`，为负时加 24 小时（跨午夜），加后超过 30 分钟按 `inverted` 跳过（无法区分超长跨午夜与同日倒挂），否则 `delta <= 0` 为 `inverted`；最终 `delta > 30 min` 为 `too_long`。时长 0 ms 不产生记录。
- 跳过原因（稳定字符串）：`log_unavailable`（缺失 / 非文件 / 打不开）、`missing_start`、`missing_end`、`missing_timestamp`（界标存在但缺时间戳，或起止时间戳类型不一致）、`too_long`、`inverted`、`truncated`（扫描到 16 MiB 窗口或文件超过窗口仍未遇到完成界标）。
- `launch_id`：SHA-256 64 位小写 hex；输入包含域分隔 `riman-load-time-v1`、可用时文件创建时间（纳秒）与启动时间戳绑定算子的前缀字节、以及截至完成界标的扫描字节；同一启动重复解析得到相同 id。
- `estimate_mod_costs`：按记录 `id` 升序遍历相邻两条，将 `mod_ids` 按小写 key 归并为集合；仅当「恰好新增 1 个模组且移除 0 个」且该模组非官方（`ludeon.rimworld*`）时记录 `cur.duration_ms - prev.duration_ms` 样本。同一模组样本取中位数（偶数平均，四舍五入整数 ms），按中位数降序、`package_id` 升序取前 10，返回 `{ package_id, sample_count, median_delta_ms }`。

### 存储

- `aux.db` 追加表（只增表，不改旧表）：

```sql
CREATE TABLE IF NOT EXISTS load_time_history (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  launch_id TEXT NOT NULL UNIQUE,
  captured_at INTEGER NOT NULL,
  duration_ms INTEGER NOT NULL,
  mod_count INTEGER NOT NULL,
  mod_ids_json TEXT NOT NULL
);
```

- `AuxStore::insert_load_time(&LoadTimeInsert) -> DbResult<bool>`：事务内 `INSERT OR IGNORE`；插入成功则删除 `id < max(id) - 199` 的行（保留最近 200 条），返回 `true`；`launch_id` 已存在返回 `false`。`mod_ids_json` 为 `package_id` 原大小写字符串数组，不含路径、名称或描述。
- `AuxStore::load_time_history(limit) -> DbResult<Vec<LoadTimeEntry>>`：取最近 `limit` 条后按 `id` 升序返回；只读打开且旧库缺表回落空列表（不建表）；坏 `mod_ids_json` 行跳过，其余行照常返回。

### HTTP 端点

- `POST /api/load-history/sync`：设置只读返回 409。取当前玩家日志路径（`RIMAN_PLAYER_LOG` 优先，否则默认路径）；无路径或不可读返回 `200 { recorded: false, reason: "log_unavailable" }`；解析跳过返回 `200 { recorded: false, reason }`。成功解析后取 `state.mods_in_active_order()` 的 `package_id` 原大小写列表，`captured_at` 为当前 Unix 秒，打开 `<root>/dbs/aux.db` 并 `insert_load_time`；重复 `launch_id` 返回 `{ recorded: false, reason: "duplicate" }`；成功返回 `{ recorded: true, entry: { id, captured_at, duration_ms, mod_count } }`；写库失败 500 且无半条记录。响应不含日志路径或模组名称。
- `GET /api/load-history?limit=50`：只读可用；`limit` clamp 1..200，缺省 50。返回 `{ available, total, entries, mod_estimates }`：
  - `available`：`dbs/aux.db` 不存在或只读打开失败为 `false`；否则 `true`（旧库缺表也为 `true`，此时 `total=0`）。
  - `total`：保留的全部行数（最多 200）；`entries` 取最近 `limit` 条按 `id` 升序，每项 `{ id, captured_at, duration_ms, mod_count, added_count, removed_count, added, removed }`。
  - `added` / `removed`：按小写 packageId 与上一条记录（全量历史中的前一条）做集合差，保留首次出现的原始大小写；`added_count` / `removed_count` 为完整计数，`added` / `removed` 最多前 20 个 `LoadModRef = { id, name, package_id }`（`id` 与 `package_id` 均为 packageId；`name` 取当前已安装模组名，否则回落 packageId）。首条记录无前一条，差集为 0。
  - `mod_estimates`：对全量保留历史运行 `estimate_mod_costs`，再按当前 `ListedMod` 合并 `name` 与 `installed`（均按小写 packageId 匹配），未安装时 `name = package_id`。

## 3. 前端契约与交互

- `types.ts`：`BisectModRef`、`BisectAnswer`、`BisectOutcomeKind`、`BisectResultView`、`BisectSessionView`、`BisectGetResponse`、`BisectAnswerResponse`、`BisectCancelResponse`、`LoadHistoryModRef`、`LoadHistoryEntry`、`LoadModEstimate`、`LoadHistoryResponse`、`LoadHistorySyncEntry`、`LoadHistorySyncResponse`。
- `api.ts` 六方法：`getBisect()`；`startBisect()`（POST `{}`）；`answerBisect(answer)`（POST `{ answer }`）；`cancelBisect()`（POST `{}`）；`getLoadHistory(limit=50)`（GET，limit clamp 1..200）；`syncLoadHistory()`（POST `{}`）。`mockApi.ts` 提供同形内存实现：F8 维护会话 / 原激活顺序 / 防重复开始 / 取消幂等与立即 single；F9 提供 4 条合成历史、相邻增减、单模组估算与 `missing_end` 跳过。
- 模组页「更多 → 二分排查坏模组」打开 `BisectDialog.svelte`；会话进行中页面顶部显示常驻提示条与「继续排查」入口；Esc 可关闭弹窗（关闭不取消会话）。弹窗包含：候选数说明与只读 / 任务中 / 零候选禁用；轮次、剩余候选、当前测试列表数量、本轮禁用名单（可展开）；「问题已消失」/「问题仍存在」两个回报按钮；取消需二次确认并说明磁盘保存提示；三态结果页展示模组列表；任何成功开始 / 回报 / 取消 / 结束都刷新双列表与计数。只读下可查看会话但禁用开始 / 回报 / 取消。弹窗全程不自动保存、不自动启动游戏，并提示若曾保存需回模组页再保存恢复。
- 日志页二级标签新增「加载耗时」（`LogPage.svelte`）：`LoadTimeTab.svelte` 调用 `GET /api/load-history`，展示加载耗时趋势（内联 SVG polyline，无图表依赖）、新增模组开销估算列表（未安装标记、样本数）、最近记录表（时间 / 耗时 / 模组数 / 相对上次差值 / 新增移除计数与悬停名单）；提供刷新与「同步当前日志」；只读禁用同步并提示；`available=false` 与空历史分开展示；跳过原因与 duplicate / 成功的 toast 映射到 i18n。
- `App.svelte`：连接就绪后静默调用一次 `syncLoadHistory()`（失败忽略）；`LogsStore` 在 `Player.log` 轮询检测到 `modified_at` / `size` 签名变化且日志含任一完成界标时，以 1200 ms 防抖调用 `syncLoadHistory()`（失败静默），停止轮询时清理计时器。
- `loadHistory.ts`：`LOAD_COMPLETE_MARKERS`、`LOAD_HISTORY_PAGE_SIZE = 50`、`hasLoadCompleteMarker`、`formatDurationMs`、`formatSignedMs`、`trendPoints`。`zh.ts` / `en.ts` 同步全部 `mods.bisect.action`、`bisect.*`、`log.tab.load`、`load_history.*` 文案。

## 4. 测试与降级

- core：`crates/core/src/bisect.rs` 单测覆盖候选、闭包（直连 / 传递 / 多 provider / 备选 id / 缺依赖 / 官方 provider）、切分、分支收敛、`inconclusive`、会话文件 round-trip / 坏文件 / 原子写，以及随机小图穷举 I1/I2 与收敛；`load_time.rs` 单测覆盖时间格式 / 跨午夜 / 两种启动与三种完成界标 / 全部跳过原因 / 64 KiB 与 16 MiB 边界 / `launch_id` 确定性 / 估算奇偶与噪声过滤；`aux_db` 单测覆盖幂等、200 条保留、旧库缺表、坏行容忍。
- server：`crates/server/tests/api_e2e.rs` 覆盖 F8 生命周期、单候选立即结果、启动恢复与坏文件保留、只读、并发 answer/cancel，F9 同步幂等 / 估算 / 跳过 / 只读 GET / 响应脱敏；全部隔离 `RIMAN_HOME` 与 `RIMAN_PLAYER_LOG`（H14）。
- 前端：`api.test.ts` 六个方法与错误响应解析；`dev/mockApi.test.ts` F8 开始 / 冲突 / 取消 / 回报收敛 / 原序恢复与 F9 历史 / 增减 / 估算 / 限条 / 跳过；`loadHistory.test.ts` 界标、格式化与趋势点；`stores/logs.test.ts` 签名变化 + 完成界标防抖同步与不触发分支；`make ui` 类型检查与构建通过。
- 降级与离线：无日志 / 无界标只返回跳过原因不写库；无实例或空候选 400；`aux.db` 缺失不影响 GET 与界面空态；全部解析、估算与界面离线可用（H19）；接口、错误消息与日志不含绝对路径（H12）。