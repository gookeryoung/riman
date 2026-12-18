# ADR 0042: 二分排查与加载耗时历史

Status: Implemented
Date: 2026-12-18
Related: `docs/roadmap.md` F8 / F9、`crates/core/src/bisect.rs`、`crates/core/src/load_time.rs`、`crates/core/src/logs.rs`、`crates/core/src/crash_report.rs`、`crates/core/src/aux_db/mod.rs`、`crates/core/src/paths.rs`、`crates/server/src/bisect.rs`、`crates/server/src/load_history.rs`、`crates/server/src/api.rs`、`apps/desktop/src/components/tools/BisectDialog.svelte`、`apps/desktop/src/components/tools/LoadTimeTab.svelte`、ADR 0038、S0002、S0004、S0006、S0007、S0024

## 背景

- F8 要提供交互式二分排查：记录原激活列表快照、按依赖闭包切半分批、逐轮让用户手动启动游戏并回报结果，定位到单个模组或一对模组，结束 / 取消 / 重启后恢复原列表。当前 `crates/core/src/crash_report.rs:1` 只做日志归因（ADR 0038），没有会话状态机；`crates/server/src/api.rs:330` 的 `POST /api/mods/active` 只改内存且无会话互斥；`crates/core/src/mods/model.rs:65` 的 `ModDependency` / `Rules.dependencies` 已含依赖与 `alternativePackageIds`，`crates/core/src/textures/mod.rs:238` 的 `is_official_mod` 可复用。
- F9 要从 Player.log 时间戳与启动界标估算每次启动耗时，结合当时激活模组数和相邻两次增减，写入辅助库并给出趋势与「新增加载开销最大的模组」估算。当前 `crates/core/src/logs.rs:305` 只做尾部读取与分类，`crates/core/src/crash_report.rs:21` 只扫 8 MiB 错误窗口；`crates/core/src/aux_db/mod.rs:68` 的 `SCHEMA` 没有加载耗时表；`Player.log` 每次启动会被覆盖，普通行不保证带时间戳，无时间戳 / 无启动完成界标时必须跳过而非编造。
- 约束：`Player.log` 只读，不依赖伴随模组或注入游戏；状态与辅助库写入必须原子（H9）；旧 `aux.db` 必须新旧互读（H10）；接口与会话文件不落绝对路径或模组正文（H12）；测试隔离 `RIMAN_HOME` 与日志路径（H14）；公共契约同步规格（H18）；全程离线（H19）。
- 两个需求都引入持久化格式与 HTTP 契约，定级 S2；F8 / F9 相互独立，可在同一 ADR 下分模块实施。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 整体拆分与任务模型 | F8、F9 各自独立模块与端点，不新增后台任务类型（不进入 `TaskBar`）；F8 是单例交互会话，F9 是一次有界解析 + 单事务写库；前端各新增独立面板 | 生命周期、失败重试与测试隔离不同；同步解析远小于任务阈值；避免挤占 tasks 互斥表与任务栏 | 合成「诊断任务」（状态耦合、无法分别取消）；F9 定时后台任务（常驻轮询复杂度不值得） | `crates/core/src/bisect.rs`、`crates/core/src/load_time.rs`、`crates/server/src/bisect.rs`、`crates/server/src/load_history.rs` |
| D2 | F8 会话文件位置与格式 | 单例保存在 `<root>/sessions/bisect.json`（新增 `Paths::sessions_dir()`），`schema_version: 1`；只含 `session_id`、`instance_name`、`original_active`、`remaining`、`test_active`、`history`、`updated_at`，全部用 `path_hash`，不落绝对路径；写盘走 `crate::fs::atomic_write`；结束 / 取消 / 启动恢复成功后删除；损坏或未知版本视为无会话并保持原样 | H12 与 S0001 §9 的 `path_hash`；`atomic_write` 覆盖 H9；单例只恢复一个快照；放数据根满足 F8 验收；原列表包含官方 / DLC / 无效条目以便完整还原 | 放 `aux.db`（临时状态无需 SQL，仍增旧库风险）；放 `backups/`（混淆保留清理）；存绝对路径（违反 H12）；多会话（需求只要单例） | `crates/core/src/paths.rs`、`crates/core/src/bisect.rs`、`crates/server/src/bisect.rs` |
| D3 | F8 候选与禁止禁用集合 | 初始候选 = 当前激活列表中 `valid == true` 且非 `is_official_mod` 的模组；Core / DLC 及官方 `ludeon.rimworld*` 永不进入候选、永不从测试列表移除；无效条目也不禁用；候选 0 返回 `400 no_candidates`，候选 1 直接 `result.kind=single` 且不改内存 | 复用 ADR 0025 D3 官方口径，避免误禁本体 / DLC；无效条目本就不加载；单候选无需提问 | 只看 `ModType`（漏掉 Local 下官方 id）；把无效模组当候选；允许手动移除官方（破坏可启动性） | `crates/core/src/bisect.rs`、`crates/core/src/textures/mod.rs`、`crates/server/src/bisect.rs` |
| D4 | F8 切分与依赖闭包 | 纯函数状态机：把 `dependencies`（含 `alternativePackageIds`，任一活跃 provider 即可满足）映射为依赖组；`disable_closure(seed)` 迭代替换加入「某依赖组的全部活跃 provider 都已被禁」的模组，得到向上闭合禁用集 D；按原激活顺序在 `remaining` 试后缀切点，选 `1 <= size(D ∩ remaining) < size(remaining)` 且最接近一半者；`test_active` = 原顺序去掉 D 的子序列；`persists` 时 `remaining -= D`，`gone` 时 `remaining = remaining ∩ D`；`size(remaining)==1` 为 `single`，`==2` 为 `pair`；无可行切点（循环依赖簇）返回 `inconclusive` 并列出剩余簇 | 保证依赖闭合、不重排唯一顺序、不引入未激活模组；`gone` 交集 / `persists` 差集符合单坏模组假设；后缀切分减少闭包膨胀；纯函数易穷举 | 均匀硬切（破坏依赖，游戏报缺依赖）；忽略闭包只禁单个（假阳性 / 假阴性）；每轮重排（违反 R3）；强拆循环依赖（生成不可加载组合） | `crates/core/src/bisect.rs` |
| D5 | F8 内存切换、保存与恢复 | 会话只改 `AppState` 内存激活列表，不改 `ModsConfig.xml` / `aux.db`、不启动游戏；每轮前端提示用户自行点「保存」写盘后手动启动游戏；结束 / 取消时恢复 `original_active` 内存顺序并删除会话文件，若用户会话期间保存过测试列表则提示磁盘仍是测试列表、需再点「保存」恢复；服务启动时在对外监听前读取会话文件，按当前扫描把仍存在的 `path_hash` 覆盖回内存并删除文件，缺失项丢弃并记脱敏日志；只读设置下 start / answer / cancel 409，GET 可用；会话期间允许 `/api/sort/apply`（用户显式保存），禁止 `/api/mods/active`、排序、清空 / 导入 / 从存档启用 / 修复应用 / 恢复备份 / 切换或修改实例等修改端点（409 `bisect_active`），启动游戏端点不拦截 | R3 要求不写 `ModsConfig.xml`、不自动启动；`/api/sort/apply` 是显式保存，正好让游戏读取测试列表；禁止其他编辑保证快照一致；启动恢复满足「重启后恢复」 | 自动写 `ModsConfig.xml`（违反 R3）；会话只留界面不落数据根（崩溃无法恢复）；在 `set_active_order` 内部全拒绝（误伤启动恢复与排序）；拦截保存（无法测试） | `crates/server/src/state.rs`、`crates/server/src/api.rs`、`crates/server/src/bisect.rs` |
| D6 | F8 HTTP 契约 | `GET /api/bisect` → `{ active, session }`（无会话 `active=false, session=null`）；`POST /api/bisect/start` body `{}` → `session`（含 `round`、`disabled`、`remaining`、`test_active`、总候选数、结果等，名称由当前 mods 解析，只回 `id/name/package_id`）；`POST /api/bisect/answer` body `{ answer: "gone" / "persists" }`；`POST /api/bisect/cancel` body `{}` 幂等返回 `{ active:false, restored }`；answer 非法值 400，无会话 409；只读 / 存在未终态任务 / 已有会话 start 均 409；状态变化广播 `ModsChanged { lists:["active"] }`；响应与错误不含绝对路径 | 与现有 JSON 风格、`ApiError` 400 / 409 一致；GET 只读可轮询；cancel 幂等；统一返回完整视图减少二次请求 | 用任务端点轮询（交互等待不是后台任务）；answer 用 GET（有副作用）；拆多个细粒度端点（落盘需原子，单端点简单）；返回路径（H12） | `crates/server/src/api.rs`、`crates/server/src/lib.rs`、`crates/server/src/bisect.rs` |
| D7 | F8 前端交互 | 新增 `BisectDialog.svelte`，入口在模组页「更多 → 二分排查」，打开时 `GET /api/bisect` 展示已有会话；开始前展示候选数与官方不被禁用说明；每轮展示已临时禁用数（可展开名单）、剩余候选数、提示（先点「保存」再手动启动游戏）、两个回报按钮与取消 / 恢复；`single` / `pair` / `inconclusive` 展示结果并可关闭；关闭弹窗不取消会话，模组页顶部显示进行中提示条可再次打开；i18n `zh` / `en` 与 mock 同形，不新增设置项 | 与 `TextureManagerDialog` 模式一致；关闭不等于取消避免误丢；三态避免把不可拆簇硬报单个 | 每轮自动保存并启动（违反 R3）；关闭即取消（误触恢复）；只报「找到一个」（掩盖依赖簇边界） | `apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/components/tools/BisectDialog.svelte`、`apps/desktop/src/lib/{api,mockApi,types}.ts`、`apps/desktop/src/lib/i18n/{zh,en}.ts` |
| D8 | F9 落盘 schema 与保留 | 写入现有 `dbs/aux.db`，只新增表 `CREATE TABLE IF NOT EXISTS load_time_history (id INTEGER PRIMARY KEY AUTOINCREMENT, launch_id TEXT NOT NULL UNIQUE, captured_at INTEGER NOT NULL, duration_ms INTEGER NOT NULL, mod_count INTEGER NOT NULL, mod_ids_json TEXT NOT NULL)`；`mod_ids_json` 是当时激活模组 `package_id` 按加载顺序的 JSON 数组（仅 id，不含名称 / 描述 / 路径）；每次采集单事务 `INSERT OR IGNORE` 并删除 `id < max(id) - 199` 的旧行（保留 200 条），提交即原子（H9）；旧表旧列不变，只读缺表按空历史；`launch_id` = 日志开头至启动完成界标字节（有绝对起始时间则并入）+ 文件创建时间（可用时）的 SHA-256，重复 sync 幂等 | 辅助库为 roadmap 指定；复用 WAL / 事务与锁；只增表兼容旧库（H10）；只存 `package_id` 满足 H12；200 条够看趋势且限体积；幂等 | 单独 JSON 文件（roadmap 指定辅助库且要自建锁）；存整份 About（体积与 H12）；绝对路径（H12）；删表重建（破坏 H10）；不设上限；塞进 `auxiliary_metadata` 键值（难分页） | `crates/core/src/aux_db/mod.rs`、`crates/core/src/load_time.rs`、`crates/server/src/load_history.rs` |
| D9 | F9 解析口径与容错 | 只读流式扫描日志前 16 MiB（`LOAD_SCAN_WINDOW`），单行超 64 KiB 截断继续，窗口内未齐界返回 `truncated` 并跳过；支持行首可选空白 / `[` 后的绝对时间 `YYYY-MM-DD HH:MM:SS[.fff]` 与相对时间 `HH:MM:SS[.fff]`；启动界标取首个带时间戳的 `Initialize engine version:` 或 `RimWorld <版本> rev<数字>` 行；完成界标取其后首个带时间戳且不区分大小写包含 `Main menu loaded` / `Loading finished` / `Startup complete` 的行（常量随新规格固化，新增短语须补 fixture）；耗时 = 两界标之差，相对时间跨午夜加 24h，须在 `(0, 30 min]`，否则跳过；无时间戳 / 缺界标 / 超长 / 倒挂不写库并返回稳定 `reason` | 启动信息集中在日志头部，16 MiB 有界避免整读 100 MB；固定短语 + fixture 可测，不猜最后一行；跳过而非编造；过滤异常时长 | 读完整日志（内存耗时不可控）；用文件 mtime / 退出时间反推（把整局当时长）；行号插值（伪精确）；依赖 HugsLib 等模组计时（违反验收）；把版本行后任意间隔当界标 | `crates/core/src/load_time.rs`、`crates/core/src/logs.rs`、`crates/server/src/load_history.rs` |
| D10 | F9 采集触发与去重 | 唯一采集入口 `POST /api/load-history/sync`（只读 409，成功或跳过均 200 返回 `{recorded, reason?, entry?}`，写库失败 500）；触发：前端应用启动后静默调用一次；Player.log 轮询检测到 `modified_at` 或 `size` 变化且已出现完成界标时防抖调用；打开「加载耗时」标签点「同步」；无日志返回 `log_unavailable`，已有 `launch_id` 返回 `duplicate`；响应不含日志路径与模组名称 | 启动捕获最近一次、常驻捕获后续每次；只读日志；显式写入便于权限与测试；幂等防误点 | 后台定时轮询（常驻 I/O 与节流复杂）；GET 隐式写库（破坏只读语义）；只手动同步（历史断档）；写失败静默吞 | `crates/server/src/load_history.rs`、`crates/server/src/api.rs`、`apps/desktop/src/App.svelte`、`apps/desktop/src/components/tools/LogTab.svelte` |
| D11 | F9 查询与新增模组估算 | `GET /api/load-history?limit=50`（只读可用，limit 1..200 默认 50）返回 `available`、`total`、`entries`（按 `id` 升序，含 `id/captured_at/duration_ms/mod_count/added_count/removed_count` 与 `added/removed` 前 20 个 `package_id + name`）与 `mod_estimates`；相邻记录按 `mod_ids_json` 集合求差，仅 `added.len()==1 && removed.is_empty()` 时把 `duration_ms` 差值记为该新增模组样本；同模组多样本取中位数，按中位数降序取前 10（同值按 `package_id` 升序），返回 `sample_count` / `median_delta_ms`（可为负）；官方 `ludeon.rimworld*` 不参与归因；多增 / 多删 / 仅换序不产生样本 | 中位数抗噪；只归因干净单增避免摊分误导；多增仍显示计数但不臆测；只含 id 与显示名；排序稳定可断言 | 线性回归（样本少过拟合、不直观）；多增平均分摊（误导）；平均值（易被冷启动拉偏）；只显示总耗时（无法回答新增谁最贵）；含路径或描述（H12） | `crates/core/src/load_time.rs`、`crates/server/src/load_history.rs`、`crates/server/src/api.rs` |
| D12 | F9 界面与文档 | 日志页二级标签新增「加载耗时」（`LoadTimeTab.svelte`，`LogPage.svelte` 加 `load` tab）：同步按钮、口径说明、无第三方依赖的轻量 SVG / CSS 趋势、最近记录列表（时间 / 耗时 / 模组数 / 相对上次增减）、「新增模组加载开销」前 10（样本数与估算 ms，标明估算 / 无信号）、空态与只读态；新增一份规格记录 F8 / F9 契约，同步 S0002（`sessions/` 与 aux 新表）、S0006（端点）、S0007（前端）、用户指南、roadmap；不新增设置项 | 与日志页标签结构一致；不引入图表包守 H1；口径文案避免把估算当精确；新规格避免继续挤压 S0002 / S0006 / S0007 的 32 KB 上限 | 塞进 Player.log 页（列表已很重）；引入图表库（体积）；新增开关设置（无必要）；只改代码不更新规格（违反 H18） | `apps/desktop/src/components/pages/LogPage.svelte`、`apps/desktop/src/components/tools/LoadTimeTab.svelte`、`docs/specs/`、`docs/specs/{0002,0006,0007}-*.md` |

## 不变量

- **I1 官方永不禁用**：F8 任意会话的任意 `disabled`、`test_active` 与最终结果都不含 `is_official_mod` 为真的模组；原始激活列表中的官方条目始终原样保留。
- **I2 测试列表依赖闭合**：F8 每轮 `test_active` 是 `original_active` 的子序列（相对顺序不变、无新增模组），且任一保留模组的依赖组不会全部被移除。
- **I3 会话可完整恢复**：F8 取消、正常结束、启动时发现残留会话三条路径下，恢复后的内存激活列表等于 `original_active` 中仍存在于当前扫描结果的子序列；恢复后会话文件不存在；会话代码不改 `ModsConfig.xml`。
- **I4 会话文件不含绝对路径**：`<root>/sessions/bisect.json` 与 `/api/bisect*` 响应不出现绝对路径或模组描述正文；会话只存 `path_hash`、名称与 `package_id`。
- **I5 耗时记录原子且幂等**：同一次启动的重复 `sync` 最多一行 `load_time_history`；写失败不留下半条记录也不影响旧表；`GET /api/load-history` 在只读模式可用。
- **I6 耗时记录不造数据**：缺时间戳、缺启动 / 完成界标、起止倒挂或时长超过 30 分钟的日志不产生记录；`load_time_history` 不含绝对路径与模组名称 / 描述。
- **I7 估算可溯源**：`mod_estimates` 每项只由相邻历史中「仅新增该一个模组且未移除模组」的样本计算，且返回 `sample_count`；多增 / 多删不贡献样本。

## 方案

### 数据模型

- F8 core（`crates/core/src/bisect.rs`）：`BisectSession { schema_version, session_id, instance_name, started_at, updated_at, original_active, remaining, test_active, disabled, history, status }`，磁盘只持久化进行中会话（`status=active`）；`BisectRound { number, disabled, answer }`；`Answer = ProblemPersists / ProblemGone`；正常结束返回 `BisectOutcome = Single(id) / Pair(a,b) / Inconclusive(Vec<String>)` 后立即恢复并删文件。纯函数输入 `BisectContext { mods: Vec<Candidate { path_hash, package_id, official, dependencies: Vec<Vec<PackageId>> }>, active_order }`，输出下一轮 `RoundPlan` 或 `Outcome`，不读写文件、不取时间。视图 `ModRef { id, name, package_id }` 由当前 `ListedMod` 解析。
- F8 server（`crates/server/src/bisect.rs`）：从 `AppState` 读激活列表与依赖构造上下文，读写 `<root>/sessions/bisect.json`，应用 `state.set_active_order` 并广播；提供 `reject_if_bisect_active` 守卫；`crates/server/src/lib.rs` 注册路由。启动恢复挂在 bootstrap 完成后、开始监听前，失败记 `tracing::warn!` 并清无效会话文件。
- F9 core（`crates/core/src/load_time.rs`）：`parse_load_time(path)` 流式 64 KiB `BufRead`、最多扫描 16 MiB，不整读；`estimate_mod_costs(entries)` 纯函数；模型 `LoadTimeSample { duration_ms, mod_count }`、`LoadTimeEntry { id, captured_at, duration_ms, mod_count, mod_ids, added, removed }`、`ModCostEstimate { package_id, sample_count, median_delta_ms }`。时间解析手写，不引入新 crate。
- F9 存储（`crates/core/src/aux_db/mod.rs`）：`SCHEMA` 追加 `load_time_history` 建表；新增 `insert_load_time(&LoadTimeInsert) -> DbResult<bool>`（事务内 `INSERT OR IGNORE` + 保留最近 200 行，重复返回 `false`）与 `load_time_history(limit) -> DbResult<Vec<LoadTimeEntry>>`（缺表返回空，坏 `mod_ids_json` 行跳过）；只读打开缺表只对该表回落空，其他错误仍上抛。
- F9 server（`crates/server/src/load_history.rs`）：复用 `state.player_log()` / `player_log::default_path` 与 `RIMAN_PLAYER_LOG`；捕获时用 `state.active_order()` 解析出激活 `package_id` 列表；`sync` 解析后写库，`GET` 读库并合并当前 `ListedMod` 名称；只读判断沿用 `state.settings_health().read_only`。

### 接口

| 方法 | 路径 | 请求 | 响应与状态 |
|---|---|---|---|
| GET | `/api/bisect` | 无 | `200 { active, session }`；无会话 `active=false`；只读可用 |
| POST | `/api/bisect/start` | `{}` | `200 session`；只读 / 已有会话 / 未终态任务 409；候选为 0 400 `no_candidates` |
| POST | `/api/bisect/answer` | `{ "answer": "gone" / "persists" }` | `200 { active, session?, result? }`；非法 answer 400、无会话 409、只读 409 |
| POST | `/api/bisect/cancel` | `{}` | `200 { active:false, restored }`；幂等；只读 409 |
| POST | `/api/load-history/sync` | `{}` | `200 { recorded, reason?, entry? }`；只读 409；写库失败 500 |
| GET | `/api/load-history` | `?limit=50` | `200 { available, total, entries, mod_estimates }`；只读可用；limit 1..200 |

- `session` 字段：`{ id, instance_name, started_at, round_number, total_candidates, remaining_count, disabled, remaining, test_active, result }`，`result` 为 `null` 或 `{ kind: "single" / "pair" / "inconclusive", mods: ModRef[] }`；`result` 返回时服务端已恢复原列表并删除会话文件。
- `entries` 每项：`{ id, captured_at, duration_ms, mod_count, added_count, removed_count, added, removed }`（`added` / `removed` 最多前 20 个 `ModRef`）；`mod_estimates` 每项：`{ package_id, name, installed, sample_count, median_delta_ms }`，按 D11 排序前 10；`available` 仅表示 aux 库可读，空历史用 `entries.length == 0` 区分。

### 算法

- F8 依赖闭包：对每个活跃候选 `Y` 的每个 `ModDependency` 收集活跃 provider 集合 `P = { X ∈ active | X.package_id ∈ {dep.package_id} ∪ dep.alternative_package_ids }`，非空即依赖组；`disable_closure(seed)` 迭代把「存在依赖组 P 且 P ⊆ D」的 `Y` 加入 D 到不动点。官方永不在 D，作为 provider 自动满足依赖；空 P（原本缺依赖）不构成可破坏组。
- F8 切分：`remaining` 保持原激活顺序；对切点 `k=1..n-1` 取 `seed=remaining[k..]` 算 `D_k`，接受 `1 <= |D_k ∩ remaining| < n`，选最接近 `n/2` 的（同距取较晚切点）；回答后按 D4 更新。每轮记录 `history`（禁用集合与回答，不记时间与路径）。所有切点无解返回 `inconclusive`，`mods` 为当前 `remaining`。
- F8 会话操作：`start` 检查无未终态任务与无活跃会话，保存全部激活 `path_hash`；`answer` 在阻塞线程写会话文件成功后再更新内存并广播，写盘失败返回 500 且不改内存；`cancel` 恢复原顺序并删文件。
- F9 `parse_load_time`：逐行识别时间戳并匹配界标常量；绝对时间用来处理跨午夜，相对时间 23:59→00:01 加一天，加后仍超 30 分钟按 `inverted` 跳过；返回 `Ok(LoadTimeSample)` 或 `SkipReason { log_unavailable, missing_start, missing_end, missing_timestamp, too_long, inverted, truncated }`。`launch_id` 对日志前缀字节与可选创建时间做 SHA-256（64 位小写 hex）。
- F9 相邻对比：`entries` 按 `id` 升序，`estimate_mod_costs` 遍历相邻行，把 `mod_ids_json` 解析为 `BTreeSet<PackageId>`，仅单增且非官方时记录 `cur.duration_ms - prev.duration_ms`；同模组样本排序取中位数（偶数平均，四舍五入到整数 ms）。

### 兼容与迁移

- 无破坏性变更、无迁移脚本：`<root>/sessions/` 为新目录，旧版忽略；`aux.db` 只追加新表，旧表旧列不变，旧版忽略 `load_time_history`；`backups/` / `dbs/` 流程不变；`schema_version` 不支持的文件按无会话处理（不删，直到 `start` 原子覆盖）。`full` / `config` 实例迁移不复制 `sessions/`（临时态），S0002 注明；`aux.db` 随常规数据库备份复制。
- 回退：移除路由与前端入口即停用；已有表不影响旧功能；彻底清除由用户手动删表或恢复 `aux.db` 备份，不自动删表。

### 边界与例外

- F8：候选 1 时 `start` 直接返回 `single` 且不建文件、不改内存；无实例 / 0 候选 400；会话期间编辑端点 409 并提示先结束或取消；外部手工改 `ModsConfig.xml` 不阻止，仅影响用户点保存，故每轮提示确认保存；启动恢复时缺失的 `path_hash` 跳过、其余按原序恢复；恢复只覆盖内存，若磁盘因上次保存是测试列表，按「未保存」提示用户再保存；直接关闭应用下次启动自动恢复并删文件；`instance_name` 不匹配仍按当前实例恢复可匹配项并记 `instance_mismatch` 日志；`loadAfter` / `loadBefore` / `incompatibleWith` 不参与禁用闭包；`alternativePackageIds` 任一活跃 provider 未禁即满足；循环依赖由不动点处理；`answer` / `cancel` 并发由会话锁与原子替换串行化。
- F9：无时间戳 / 缺完成界标 / 只有错误段均跳过不写库；`Player.log` 被覆盖导致 riman 未运行期间多次启动只看到最近一次（UI 说明）；日志未写完时 `missing_end`，后续签名变化再同步；`mod_ids_json` 含官方，差集显示时官方增删计入计数但不生成估算样本；重复 `launch_id` 返回 `duplicate`；`limit` clamp 1..200；aux 只读 / 权限错误按既有映射，GET 缺表回落空；所有接口不返回日志路径。
- 前端：`?mock=1` 时 F8 用内存 mock 模拟相同状态机与恢复提示，不访问文件；F9 mock 提供合成历史与估算验证趋势 / 空态；`zh` / `en` 同步。

## 测试清单

- **core 单测（F8）**：候选排除官方 / 无效；0 / 1 候选；依赖闭包直连 / 传递 / 多 provider / `alternativePackageIds` / 缺依赖不传播 / 官方 provider 不被禁；切分接近一半且禁用集非空非全；`persists` / `gone` 分支缩小 `remaining` 并收敛到 `single` / `pair`；全循环依赖返回 `inconclusive`；`test_active` 始终原序子序列且依赖闭合；随机小图穷举断言 I1 / I2；JSON round-trip、`schema_version`、坏文件降级、无绝对路径、原子写失败保留旧文件。
- **core 单测（F9）**：绝对时间（含毫秒）/ 相对时间 / 跨午夜；两种启动界标与三种完成界标大小写；缺时间戳 / 缺 start / 缺 end / `truncated` / 倒挂 / 0 ms / 超 30 min 均跳过且 reason 稳定；超 64 KiB 单行不 panic；16 MiB 窗口截止；`launch_id` 确定性且同启动幂等；单增归因、多增 / 多删 / 仅换序 / 官方新增不归因；中位数奇偶与负差值；200 条保留与事务回滚；坏 `mod_ids_json` 行忽略。
- **HTTP E2E**（`crates/server/tests/api_e2e.rs`）：用 `RIMAN_HOME` 临时根、临时实例 fixture 与 `RIMAN_PLAYER_LOG` 隔离（H14）。F8：start 约半候选且 official 全程存在；单候选立即 `single` 不落文件不改内存；answer 走到 single / pair；`<root>/sessions/bisect.json` 只含 `path_hash`；cancel 恢复精确原序并删文件；重建 `AppState` 启动恢复并删文件；缺失 mod 恢复跳过；会话期间 `/api/mods/active` / 排序 / 导入 409、`/api/sort/apply` 可用；只读 start / answer / cancel 409、GET 200；并发 answer / cancel 无半写。F9：合成日志 sync 成功、重复 `duplicate`；无界标 / 无时间戳 / 超限不写库；只读 GET 200 / sync 409；预置旧表旧数据的 `aux.db` 升级后旧数据完好；超 200 条截断；库中只有 package_id 无路径 / 名称；响应与错误无绝对路径。
- **前端**：`api.test.ts` 六个新方法与错误路径；`mockApi.test.ts` F8 三轮收敛 / cancel / 重启 mock、F9 历史与估算排序；`BisectDialog` 组件测试（开始 / 回报 / 取消 / 三态结果 / 关闭不取消）；`LoadTimeTab` 空态 / 列表 / 估算 / 只读提示；i18n `zh` / `en` 完整；`make ui` 通过。
- **门禁与手动**：`make check-fast`、`make check`、`make ui`、`make doc-lint`、`make constraint-check`、`make adr-check`；`?mock=1` 走通两个面板；真实临时实例保存测试列表后取消确认提示再保存恢复；Windows / Linux 脱敏与启动恢复手动验证；760 / 1024 / 1440 三档无横向溢出。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 全部 F8 + F9：core `bisect.rs` 状态机与依赖闭包、`load_time.rs` 解析与估算、`aux_db` 新表与读写；server `bisect.rs` / `load_history.rs` 与六端点、启动恢复、互斥守卫、只读边界；前端 `BisectDialog` + 模组页入口、`LoadTimeTab` + 日志页标签、api / mock / i18n；新规格与 S0002 / S0006 / S0007 / 用户指南 / roadmap 同步；四层测试 | 中：F8 会话恢复与并发互斥靠纯状态机穷举 + 重启恢复 E2E 收敛；F9 aux.db 兼容与解析误判靠只增表、固定界标 fixture 与跳过策略收敛；S0002 / S0006 / S0007 接近 32 KB 上限需同轮压缩 |

## 后果

- **正向**：交互式二分快速定位坏模组，官方 / DLC 永不禁用，取消 / 重启可靠恢复原列表且不改磁盘配置；加载耗时历史自动积累，趋势与新增模组估算帮助发现变慢来源，不依赖伴随模组 / 注入 / 联网。
- **负向**：新增临时会话目录、aux 新表、六条路由与两个前端视图；F9 仅日志含时间戳与完成界标时记录，无时间戳日志得到空历史；`Player.log` 覆盖使未运行期间多次启动只保留最近一次；200 条上限滚动淘汰旧记录。
- **风险与缓解**：回报噪声或模组对相互作用导致误报——结果区分 `single` / `pair` / `inconclusive` 并提示基于依赖闭包假设；恢复覆盖新改动——会话期间阻止其他编辑并提示再保存；aux 污染旧库——只 `CREATE TABLE IF NOT EXISTS` 并测旧数据；解析误差——固定口径、跳过无依据日志、显示样本数；规格体积——新契约放新规格并同轮压缩旧规格。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/bisect.rs`、`crates/core/src/load_time.rs`、`crates/core/src/paths.rs`、`crates/core/src/aux_db/mod.rs`、`crates/server/src/bisect.rs`、`crates/server/src/load_history.rs`、`crates/server/src/state.rs`、`crates/server/src/lib.rs`、`crates/cli/src/main.rs`、`apps/desktop/src-tauri/src/main.rs`、`apps/desktop/src/components/tools/BisectDialog.svelte`、`apps/desktop/src/components/tools/LoadTimeTab.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/components/pages/LogPage.svelte` | `crates/core/src/bisect.rs`、`crates/core/src/load_time.rs`、`crates/core/src/aux_db/mod.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`、`apps/desktop/src/lib/loadHistory.test.ts`、`apps/desktop/src/lib/stores/logs.test.ts` | `2727fec` |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented（P0 已落地，`2727fec`）
- 已完成：ADR 0042 P0 全部内容——core 二分状态机 / 依赖闭包 / 会话文件与加载耗时解析 / 估算 / `load_time_history` 表；server 六个端点、启动恢复与互斥守卫；前端 `BisectDialog`、模组页入口与进行中提示条、`LoadTimeTab` 与日志页标签、启动静默同步与日志轮询防抖同步、mock / i18n / 辅助逻辑单测；新规格 S0024 与 S0002 / S0004 / S0006 / S0007 / 用户指南 / roadmap 同步；`make check`、`make ui`、`make doc-lint`、`make constraint-check`、`make adr-check` 与桌面壳 `cargo check` 全通过
- 下一步：继续后续 F10 / F11 或按用户指令推进其他 ADR
- 已知坑：`Player.log` 普通行不保证带时间戳，缺时间戳 / 完成界标必须跳过；相对时间倒挂与超长跨午夜无法区分，加 24h 后超 30 分钟按 `inverted` 跳过；F8 只改内存不写 `ModsConfig.xml`，取消 / 结束后若曾保存需提示再保存；`/api/sort/apply` 与 `/api/launch` 必须允许而其他改列表端点 409；启动恢复在监听前且只恢复存在的 `path_hash`，损坏会话文件保持原样；`aux.db` 只增表，旧库缺表读取返回空；仓库尚无 Svelte 组件渲染测试环境，F8 / F9 组件交互由 mock、纯函数、store 同步单测与 `svelte-check` / 构建覆盖；S0002 / S0006 / S0007 已贴近 32768 字节上限，后续契约优先写 S0024 并同轮压缩