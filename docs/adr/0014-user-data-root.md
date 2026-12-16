# ADR 0014: 用户数据根目录迁移到 `~/.rimsort-rs`

Status: Implemented（2026-12-16 人工评审确认，P0–P2 已落地；工作区有他人在途改动，按 AGENTS §6.2 停在提交前，提交列待回填 commit sha）
Date: 2026-12-16
Related: `docs/specs/0002-data-layout-and-settings.md`、`docs/specs/0001-architecture.md`、`docs/development.md`、`packaging/README.md`、ADR 0008、ADR 0004、ADR 0009；`crates/core/src/paths.rs`、`crates/core/src/instances/mod.rs`

## 背景

现状：

- `Paths::resolve()`（`crates/core/src/paths.rs:20-29`）的解析顺序是 `RIMSORT_HOME` > `RIMSORT_DEV=1`（`<cwd>/data`）> 平台默认目录。
- 平台默认目录（`crates/core/src/paths.rs:153-186`）：Windows `%LOCALAPPDATA%\RimSort`；Linux `$XDG_DATA_HOME/RimSort`（有则用）或 `~/.local/share/RimSort`；macOS `~/Library/Application Support/RimSort`。
- ADR 0008 D1 为兼容 Python 版沿用 `RimSort` 目录名，D7 允许两版交替运行（读同一份 `settings.json`）。S0002 §1 的现有布局：`settings.json`、`ui-prefs.json`、`dbs/`、`modlists/`、`themes/`、`backups/`、`instances/`、`cache/`、`instances.lock`，日志走平台日志目录。
- 本机（2026-12-16）`%LOCALAPPDATA%\RimSort` 有真实数据（`settings.json` 7 KB、`ui-prefs.json`、`dbs/`、`instances/`、`modlists/`、`themes/`、`backups/`、`cache/`、`Logs/`、`instances.lock`），`~/.rimsort-rs` 尚不存在。

为什么改：

1. 需要一个跨平台统一、用户一眼找得到、可整体备份或删除的根目录：设置、MOD 列表、数据库、备份、实例工作空间都在 `~/.rimsort-rs` 下。
2. 三平台三套路径让文档、排障、打包说明都要分别维护；Windows 上 `%LOCALAPPDATA%\RimSort` 还与 Tauri 默认 `currentUser` 安装目录同名，被迫改用 `perMachine`（`docs/development.md` §8）。
3. 与 Python 版共用目录限制了 Rust 版的演进（ADR 0008 D10 为此把界面偏好拆到 `ui-prefs.json`）。独立根目录后两版数据分叉，Rust 版可按自己的节奏演进 schema。

定级：S2（改变用户可见默认路径、持久化布局与数据迁移），按仓库规则先出 ADR 待人工评审，再实施。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 默认数据根 | 默认根统一为 `<用户主目录>/.rimsort-rs`：Windows `%USERPROFILE%\.rimsort-rs`，Linux / macOS `~/.rimsort-rs`。解析顺序保持 `RIMSORT_HOME`（非空）> `RIMSORT_DEV=1`（`<cwd>/data`）> 默认根，子命令已有的 `--data-dir`（如 `rimsort build-db`）仍最高优先。主目录 Windows 读 `USERPROFILE`、Unix 读 `HOME`，缺失时回退 `std::env::home_dir()`；仍无法确定时告警并回退 `<cwd>/data`（与现状一致）。不再读写 `%LOCALAPPDATA%`、`XDG_DATA_HOME`、`~/Library/Application Support` 下的默认根（仅作为迁移的旧数据来源） | 用户明确要求；单一路径便于文档、备份、排障与测试；H14 测试仍以 `RIMSORT_HOME` 隔离 | 保持平台目录（现状）：三套路径继续分裂；改用 XDG / macOS Application Support：平台惯例更正统，但与用户指定目录不符，文档与排障仍要维护三套；放 `%APPDATA%` 等漫游目录：`dbs/` 与 `instances/`（SteamCMD 内容）可达数百 MB 至 GB，漫游同步会拖慢登录并占配额 | `crates/core/src/paths.rs`（`Paths::resolve`、`default_root`） |
| D2 | 根内布局 | 沿用现有相对路径与文件名（只换根）：`settings.json`、`ui-prefs.json`、`dbs/`、`modlists/`、`themes/`、`backups/`、`instances/`、`cache/`、`instances.lock`；日志统一到 `<root>/logs/`；新增根文件 `migration.json`（仅迁移后存在）。不拆 `config/`、`data/`、`cache/` 子目录 | `Paths` 现有 10 个方法与大量测试都按 `<root>/<相对路径>` 断言，不重命名可把改动限制在路径解析与迁移；`dbs/` 路径被 S0004 与社区工具引用 | 按 XDG 拆 `config/`、`data/`、`cache/`、`state/`：破坏现有相对路径，迁移与代码改动大，用户无收益；把数据库或实例数据并入其他子目录：与 S0004 路径约定冲突 | `crates/core/src/paths.rs`（`ensure_layout`） |
| D3 | 旧目录探测与首次启动 | 只有走默认根时探测旧根，三态：① 新根已有 `settings.json` = 已初始化，正常启动、忽略旧根、不自动合并；② 新根未初始化且旧根有 `settings.json` = `migration_required`，不写任何文件（不建目录、不写默认设置、不取目标根锁），桌面壳与 `rimsort serve` 进入迁移模式并展示向导，其余 CLI 子命令以退出码 4 退出并提示迁移命令；③ 都无 = 全新安装，按默认值创建新根。显式 `RIMSORT_HOME` / `RIMSORT_DEV=1` / `--data-dir` 时不做探测与迁移。迁移必须显式确认（向导按钮或 CLI 确认），不静默迁移、不静默重置 | H10；用户不应在不知情时丢配置，也不应被自动复制大目录拖慢启动 | 首次启动静默复制：大目录耗时且不可预期，失败时用户不知发生了什么；自动把旧根改名并接管：修改了旧目录（违反 H10）且 Python 版无法再用；直接当全新安装：用户以为设置丢失 | `crates/core/src/paths.rs`、`crates/core/src/migration.rs`、`crates/server/src/state.rs`、`crates/cli/src/main.rs` |
| D4 | 迁移语义 | 复制（copy），绝不移动、改写、删除旧根，旧根即天然备份。先在同文件系统兄弟目录 `<home>/.rimsort-rs.migrating/` 暂存，校验通过后原子 rename 为新根；失败只清理暂存。支持 `full`（默认，除易失项外全部复制）与 `config`（仅设置、偏好、`dbs/`、`modlists/`、`themes/`、`backups/settings/`）两种模式。成功后写 `migration.json` 清单 | H10、H9；staging + rename 保证新根要么完整要么不存在 | 直接写目标根：中途失败留半成品且无法区分是否已迁移；移动旧目录：无法回退且破坏 Python 版；硬链接或符号链接旧文件：后续写入会穿透改到旧根 | `crates/core/src/migration.rs`、`crates/cli/src/cmd/data.rs` |
| D5 | 迁移时的路径字段 | staging 中的 `settings.json` 只改写「值位于旧根之下」的路径字段：`current_instance_path`、各实例 `steamcmd_install_path` 与 `instance_folder_override`、`_metadata_source` 为 `Configured file path` 时指向旧根的 `external_*_file_path`。外部游戏目录字段（`game_folder`、`config_folder`、`local_folder`、`workshop_folder`）一律不动。`config` 模式虽不复制 `instances/`，也把工作空间路径改到新根，避免迁移后再向旧根写入 | 实例工作区默认以绝对路径字符串保存（`instances/mod.rs:112-130`、`settings/mod.rs:285`），不改写会继续指向旧根；H10 要求旧根只读 | 迁移时清空这些字段让它自动补默认：丢失用户自定义的 `instance_folder_override` 与已有 SteamCMD 路径语义；保留旧根路径：新版会往旧根写下载内容 | `crates/core/src/migration.rs` |
| D6 | 迁移安全护栏 | 迁移与初始化期间持独立 OS 文件锁 `<home>/.rimsort-rs.migrate.lock`（进程退出自动释放，锁文件不删）；目标根已初始化（非空）时拒绝；目标为空目录时在锁内删除空目录再 rename；不跟随旧根里的符号链接或目录联接（跳过并记入 manifest `warnings`）。不引入新依赖做剩余空间探测：复制前统计待复制字节，失败信息给出该大小并建议 `--mode config`。Unix 上新建根目录权限 `0700` | 并发启动不会产生两份迁移；符号链接可能指向根外大目录或形成环；`settings.json` 含 `steam_apikey`、`rentry_auth_code` 明文字段（S0002 §3.5），H12 要求目录只对本人可读 | 引入 `fs2` / `sysinfo` 等新依赖：只为一次空间提示，不划算（AGENTS §7 新增依赖须先问）；用旧根的锁文件做互斥：旧根只读（I2），不能打开写句柄 | `crates/core/src/paths.rs`、`crates/core/src/migration.rs` |
| D7 | 与 Python 版 / 旧目录的关系 | 本 ADR 取代 ADR 0008 的 D1（沿用 `RimSort` 目录名）与 D7（两版共用目录交替运行）；ADR 0008 其余决策（D2–D6、D8–D10，含 `settings.json` 字段与 schema 迁移）继续有效。迁移后两版数据分叉：Python 版继续读写旧根，Rust 版只读写新根，不双向同步。回退 Python 版无需操作（旧根原样）；让 Rust 版临时用旧根可设 `RIMSORT_HOME=<旧根>`。Windows NSIS 的 `perMachine` 安装模式保持不变 | 独立根目录是本需求的前提；旧根仍可能被 Python 版使用，不能动；`%LOCALAPPDATA%\RimSort` 仍可能是旧数据目录，安装器不能改回 `currentUser` | 迁移后继续双向同步或写回旧根：两端 schema 与字段会互相覆盖；迁移时删除旧根：不可回滚且破坏 Python 版 | `docs/adr/0008-data-and-config-migration.md`（实施时改写 D1/D7）、`crates/core/src/paths.rs` |

## 不变量

- **I1 默认根单一**：未显式覆盖时，Rust 版只读写 `<用户主目录>/.rimsort-rs`；平台目录只作为迁移的只读来源。
- **I2 旧根只读**：迁移全过程对旧根只读，不创建（含锁文件）、不改写、不删除任何条目。
- **I3 显式覆盖优先**：`RIMSORT_HOME`、`RIMSORT_DEV=1`、`--data-dir` 任一给出时不探测旧根、不自动迁移。
- **I4 迁移原子且幂等**：迁移成功时新根完整、含 `migration.json`；失败不留半成品目标根；目标已初始化时拒绝迁移。
- **I5 缓存可删**：删除 `<root>/cache/` 与 `<root>/logs/` 不影响设置、列表、数据库与实例恢复。
- **I6 相对布局不变**：`Paths` 各方法仍返回 `<root>/<原相对路径>`（`settings.json`、`ui-prefs.json`、`dbs/`、`instances/`、`modlists/`、`themes/`、`backups/`、`cache/`、`instances.lock`）。

## 方案

### 根目录解析

```text
RIMSORT_HOME（非空）        -> 显式根（source = env）
RIMSORT_DEV=1              -> <cwd>/data（source = dev）
默认                        -> <home>/.rimsort-rs（source = default）
<home> 无法确定             -> <cwd>/data（source = fallback，告警）
```

- 把 `default_root_for(home: &Path) -> PathBuf` 与 `legacy_roots_for(home, xdg_data_home, local_appdata) -> Vec<PathBuf>` 做成纯函数，单测不依赖进程环境变量（避免并行测试竞态，H14）。
- 旧根候选只包含平台旧默认根（不含用户自定义的 `RIMSORT_HOME`）：Windows `%LOCALAPPDATA%\RimSort`；Linux `$XDG_DATA_HOME/RimSort`（若设置）与 `~/.local/share/RimSort`；macOS `~/Library/Application Support/RimSort`。多候选同时存在时，按 `settings.json` 修改时间取最新者为默认旧根，其余在向导中列出。
- `Paths` 增加 `root_source()`；`ensure_layout` 增加 `logs/` 目录，Unix 创建根目录用 `0700`；`rimsort version` 与 `rimsort data status` 输出根路径与来源。

### 目录结构

```text
~/.rimsort-rs/                 # Windows: C:\Users\<name>\.rimsort-rs
├── settings.json              # 全局设置（含 instances 字典）
├── ui-prefs.json              # Rust 独有界面偏好
├── migration.json             # 仅迁移后存在：来源、模式、清单与改写记录
├── dbs/
│   ├── steamDB.json
│   ├── communityRules.json
│   ├── userRules.json
│   ├── ignore.json
│   ├── ModIdsToFix.xml
│   ├── UseThisInstead/replacements.json.gz
│   ├── rimworld-versions/rimworld_versions.json
│   └── aux.db
├── modlists/
├── themes/
├── instances/
│   └── <名字>/                # 实例工作空间（SteamCMD 内容、实例私有文件）
├── backups/
│   ├── settings/
│   ├── saves/
│   ├── mods_config/
│   ├── rules/
│   ├── db/
│   └── rimsort_installation/
├── cache/
│   ├── steam/
│   └── todds.txt
├── logs/                      # 运行日志，按天滚动
└── instances.lock             # 单实例锁（OS 文件锁）
```

| 路径 | 内容 | 备份与清理口径 |
|---|---|---|
| `settings.json` | 全局设置（含 `instances`） | 持久；改前备份到 `backups/settings/`（10 份） |
| `ui-prefs.json` | Rust 独有界面偏好 | 持久 |
| `migration.json` | 迁移来源、模式、清单与改写记录 | 只读留痕，备份时带上 |
| `dbs/` | 社区库（可重建）+ `userRules.json`、`ignore.json`、`aux.db`（用户数据） | 后三者必须备份 |
| `modlists/` | 保存的 MOD 列表 | 必须备份 |
| `themes/` | 用户主题 | 建议备份 |
| `instances/<名字>/` | 实例工作空间 | 可重建但下载贵；默认不进整包备份 |
| `backups/` | `settings/`、`saves/`、`mods_config/`、`rules/`、`db/`、`rimsort_installation/` | 按各自策略轮转 |
| `cache/` | WebAPI 缓存、`todds.txt` | 可删除；不迁移、不备份 |
| `logs/` | 运行日志 | 可删除；不迁移、不备份 |
| `instances.lock` | 单实例锁 | 运行时；不迁移、不备份 |

### 迁移流程

1. 解析根：仅 `source = default` 且新根未初始化时进入迁移判定；`migration_required` 时不写盘。
2. 取 `<home>/.rimsort-rs.migrate.lock` 的 OS 排他锁；持锁后清理上次崩溃遗留的 `<home>/.rimsort-rs.migrating/`。
3. 再次确认目标根不存在（或为空目录）且旧根仍含 `settings.json`，否则拒绝（HTTP `409 conflict` / CLI 非零退出）。
4. 在 `<home>/.rimsort-rs.migrating/` 内按模式复制并逐项计数；跳过 `cache/`、`logs/`（旧根里可能是 `Logs/`）、`instances.lock`、`browser/`、`*.tmp` 与符号链接（记入 `warnings`）。
5. 按 D5 改写 staging 内 `settings.json` 的旧根路径字段，保留未知字段与键序；`settings.json` 解析失败则中止迁移（旧根配置损坏不在迁移里「修复」，交回既有只读降级流程）。
6. 校验：复制项的文件数与总字节数与源一致（排除项与改写文件除外）；staging 内 `settings.json` 可解析。
7. 在 staging 内写 `migration.json`：`schema_version`、`migrated_at`（UTC RFC 3339）、`source_root`、`target_root`、`mode`（`full` / `config`）、`files`、`bytes`、`rewritten`（字段旧值 → 新值）、`warnings`。
8. 原子提交：`rename(staging, <home>/.rimsort-rs)`；失败清理 staging 并保留旧根。成功只打印或展示旧根位置，不删除、不改名旧根。
9. 回滚：停止 RimSort → 删除或改名 `~/.rimsort-rs`（或直接设 `RIMSORT_HOME=<旧根>` 启动）→ 旧版或新版立即使用旧根；旧根未被修改，回滚无数据损失。

路径改写规则（比较前对旧根与新根父目录做规范化；Windows 前缀比较忽略 ASCII 大小写；不在旧根下的值原样保留）：

| 字段 | 改写条件 |
|---|---|
| `current_instance_path` | 值是旧根下的绝对路径 |
| `instances.<名字>.steamcmd_install_path` | 非空、绝对路径且在旧根下 |
| `instances.<名字>.instance_folder_override` | 同上 |
| 5 组 `external_*_file_path` | 对应 `_metadata_source` 为 `Configured file path` 且路径在旧根下 |
| `game_folder`、`config_folder`、`local_folder`、`workshop_folder` | 不改（游戏 / Steam 目录，不在旧根） |

### 启动状态机

| 状态 | 判定 | 桌面壳 / `rimsort serve` | 其他 CLI |
|---|---|---|---|
| fresh | 新根无 `settings.json` 且无旧根 | 正常初始化新根 | 正常（首次写默认设置） |
| ready | 新根有 `settings.json` | 正常启动 | 正常 |
| migration_required | 新根无 `settings.json` 且旧根有 `settings.json` | 迁移模式：不写盘，只提供健康、迁移、初始化端点，前端全屏向导 | 退出码 4，stderr 打印旧根与 `rimsort data migrate --from "<旧根>"` |
| explicit | `RIMSORT_HOME` / `RIMSORT_DEV=1` / `--data-dir` | 不做旧根探测，按显式路径运行 | 同左 |

迁移模式不取 `instances.lock`（不创建目标根）；迁移与初始化操作都在 D6 的迁移锁下执行并再次校验状态。

### HTTP 与 CLI

HTTP（P1，均需 token，沿用现有错误结构）：

- `GET /api/settings/health` 只增不改：增加 `data_root`、`root_source`（`env` / `dev` / `default` / `fallback`）、`migration_required`（bool）、`legacy_roots`（字符串数组）；`status` 增加取值 `migration_required`。
- `POST /api/data/migrate`：body 为 `{ "mode": "full" }` 或 `{ "mode": "config" }`；执行 D4 迁移，成功返回与 `migration.json` 同构的载荷并重新装配常规状态（重读设置、扫描、广播 `mods_changed`）；状态冲突 `409 conflict`，非法 mode `400 invalid_request`。迁移耗时较长时按现有 SSE 总线推送 `migration_progress`（阶段、已复制字节、总字节），结束推一次终止事件。
- `POST /api/data/initialize`：新建空根并写默认设置，进入常规模式（对应向导「全新开始」；旧根不动）。

CLI：

- `rimsort data migrate --from <DIR> [--mode full|config] [--dry-run] [--yes]`：`--from` 缺省取探测到的旧根；`--dry-run` 只打印计划、待复制字节数与路径改写项，不写盘。
- `rimsort data status`：显示当前根、来源、是否已初始化、探测到的旧根与上次 `migration.json` 摘要。
- 其余子命令在 `migration_required` 时退出码 4（在 `crates/cli/src/main.rs` 顶部常量区与 `EXIT_LOCKED = 3` 并列）。

前端（P1）：启动读 `/api/settings/health`，`status = "migration_required"` 时显示全屏向导：旧根路径、文件数与大小、模式选择（完整迁移 / 仅迁移配置与列表）、全新开始（保留旧目录不动），以及「继续使用旧目录：设置 `RIMSORT_HOME`」的说明；迁移中显示进度，成功后重新拉取 `/api/bootstrap`；失败显示原因与旧根位置并允许重试。文案进 `zh.ts` / `en.ts`，mock 增加迁移态。

### 兼容与迁移

- 受影响用户：已有 Python 版数据或 0.1.0 Rust 版数据的用户（都在旧默认根）。首次用新默认根启动时进入 `migration_required`，确认后复制；不确认可用 `RIMSORT_HOME=<旧根>` 保持现状。
- 破坏性变更：默认路径改变；与 Python 版交替运行不再共享数据（D7）。发布说明需写明迁移步骤与回滚方法。
- 实施时同轮更新：`docs/specs/0002-data-layout-and-settings.md` §1/§2/§6、`docs/specs/0001-architecture.md` §5 第 1 步、`docs/development.md` §5/§6/§8、`packaging/README.md`、`packaging/windows/portable/README.txt`；`docs/releases/v0.1.0.md` 与冒烟记录是历史快照不改；ADR 0008 的 D1/D7 改写为指向本 ADR。
- `docs/CONSTRAINTS.md`：H10 口径兼容（旧根只读、迁移前旧根即完整备份、失败可回滚、不静默重置）；I2 / I4 若需长期硬约束，在 `Accepted` 前登记新 H 条目。

### 边界与例外

- 新根路径上已有同名普通文件或非空目录：不覆盖，报错并提示手工处理。
- `RIMSORT_HOME` 指向不存在的目录：保持现状，视为显式根并创建，不探测旧根。
- 旧根 `settings.json` 损坏：迁移中止并提示；用户可选择「全新开始」或先用旧版本修复。
- 旧根读取权限不足或位于只读介质：读取失败即中止，不产生半成品。
- `full` 模式复制大目录：逐文件复制并上报进度，允许取消（终止后清理 staging）。
- 不假设 `%LOCALAPPDATA%` 与用户主目录同盘：staging 固定放在目标根父目录，保证 rename 同文件系统；跨盘只影响复制耗时，不影响原子性。

## 测试清单

- 领域单测（`crates/core/tests/migration.rs` 等）：`default_root_for` 三平台结果；旧根候选与多候选选择；目录过滤（`cache/`、`logs/`、`instances.lock`、`browser/`、符号链接）；路径改写表四类字段与「旧根外路径不动」；`config` 模式不复制 `instances/` 但仍改写工作空间路径；manifest 字段；目标已初始化拒绝；空目录目标可迁移；失败注入（复制中断、`settings.json` 损坏）后目标根不存在且旧根逐字节未变；重复迁移幂等拒绝。
- CLI E2E（`crates/cli/tests/data_e2e.rs`）：`data status` 输出；`data migrate --dry-run` 不写盘；`data migrate --from` 成功后各命令使用新根；`migration_required` 时其他子命令退出码 4；临时 `RIMSORT_HOME` 隔离（H14），不读写真实 `~/.rimsort-rs` 与 `%LOCALAPPDATA%\RimSort`。
- HTTP E2E（`crates/server/tests/api_e2e.rs`）：健康载荷新字段与 `migration_required`；`POST /api/data/migrate` 成功、`409`、`400`；`POST /api/data/initialize`；迁移完成后 `/api/bootstrap` 读到迁移后的实例与路径。
- 前端：`api.test.ts` 契约测试；mock 迁移态下向导状态与按钮；`npm run check`、`npm test`、`make ui`。
- 实机冒烟（P2）：用本机真实 `%LOCALAPPDATA%\RimSort` 迁移到临时目录与真实 `~/.rimsort-rs` 各一次：文件数与字节数一致、`settings.json` 路径改写正确、旧根未被改动（哈希不变）、回滚后 Python 版仍能读旧根。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 根解析与迁移内核：默认根切换、`logs/`、`0700`、旧根候选；迁移库（锁 / staging / 过滤 / 路径改写 / 校验 / manifest / 原子提交）与 CLI `data migrate` / `data status`；启动门禁（`migration_required` 时不写盘，非迁移 CLI 退出码 4）；对应文档回填 | 高 |
| **P1** | 迁移态 HTTP 与桌面向导：health 扩展、`POST /api/data/migrate`、`POST /api/data/initialize`、SSE 进度；前端全屏向导与 i18n / mock；server E2E 与前端测试 | 中 |
| **P2** | 实机验收与收尾：真实旧数据迁移冒烟（迁移、回滚、二次运行拒绝、Python 版仍可读旧根）；文档与打包说明全量回填、ADR 0008 D1/D7 改写 | 低 |

## 后果

- **正向**：三平台只有一个可预测的数据目录，备份、迁移、删除、远程排障都只需指向一个路径；Rust 版不再受「与 Python 版共用 settings.json」的字段兼容束缚；老用户数据可完整带走且随时能退回旧版。
- **负向**：与 Python 版的数据从此分叉，交替运行不再看到同一份设置；多出迁移库、清单文件、迁移锁与首次启动向导需要长期维护；旧用户首次升级多一步确认。
- **风险与缓解**：
  - 用户以为升级后配置丢失：向导与 CLI 明确列出旧根路径与文件规模，并提供「全新开始（保留旧目录不动）」；发布说明写明 `RIMSORT_HOME=<旧根>` 的临时回退方式。
  - `config` 模式不搬 SteamCMD 内容，用户需重新下载：选项中写明「不含 SteamCMD 下载内容，旧目录仍保留」，manifest 记录跳过项。
  - 路径改写的 Windows 大小写 / 短名差异：比较前规范化根路径，忽略 ASCII 大小写；改写结果写入 manifest 便于核查。
  - 迁移中断：固定 staging 名 + 迁移锁，下次运行先清残留；目标根只在原子 rename 后出现；旧根始终未变。

## 落地状态

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/paths.rs`、`crates/core/src/migration.rs`、`crates/cli/src/cmd/data.rs`、`crates/cli/src/main.rs`、`apps/desktop/src-tauri/src/main.rs` | `crates/core/tests/migration.rs`、`crates/cli/tests/data_e2e.rs` | 待提交 |
| P1 | 已落地 | `crates/server/src/state.rs`、`crates/server/src/data.rs`、`crates/server/src/lib.rs`、`crates/server/src/event.rs`、`crates/server/src/error.rs`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/stores/app.svelte.ts`、`apps/desktop/src/components/MigrationWizard.svelte`、`apps/desktop/src/App.svelte` | `crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts` | 待提交 |
| P2 | 已落地 | `docs/specs/0002-data-layout-and-settings.md`、`docs/specs/0001-architecture.md`、`docs/specs/0006-http-api.md`、`docs/development.md`、`packaging/README.md`、`packaging/windows/portable/README.txt` | `docs/releases/smoke-2026-12-16-user-data-root.md` | 待提交 |

## 交接（会话结束更新）

- 当前阶段：P0 / P1 / P2 已落地并通过对应测试；因工作区同时存在他人在途改动（已暂存与未暂存），按 `AGENTS.md` §6.2 例外停在提交前，未执行 `git commit`，落地状态表「提交」列待回填 commit sha
- 已完成：
  - P0：默认根 `~/.rimsort-rs` 与三平台旧根候选、`logs/`、Unix `0700`；迁移库（锁 / staging / 过滤 / 路径改写 / 校验 / manifest / 原子提交 / initialize）；CLI `data migrate|status` 与 `migration_required` 退出码 4 门禁、桌面壳启动门禁
  - P1：健康扩展与迁移门禁、`POST /api/data/migrate`、`POST /api/data/initialize`、SSE `migration_progress` 与完成后重装配；桌面全屏迁移向导、i18n、mock 迁移态与契约测试
  - P2：真实旧目录 `%LOCALAPPDATA%\RimSort` 的 `config` 模式实机冒烟（124 文件 / 52988492 B，旧根未变、路径改写正确、二次迁移拒绝、回滚可读；记录见 `docs/releases/smoke-2026-12-16-user-data-root.md`）；S0001 / S0002 / S0006 / 开发指南 / 打包说明回填；ADR 0008 D1/D7 改为指向本 ADR
  - 验证：`cargo test -p rimsort-core --test migration`（11 passed）、`cargo test -p rimsort-core --lib paths`（9 passed）、`cargo test -p rimsort-cli --test data_e2e`（7 passed）、`cargo test -p rimsort-cli --test cli_e2e`（5 passed）、`cargo test -p rimsort-server --test api_e2e`（119 passed）、`cargo check`（`apps/desktop/src-tauri`）、`make ui`（通过，含 `npm run check` 与 `vitest` 109 passed）
- 下一步：他人在途改动提交或清理后，按本次路径拆分提交并把状态表「提交」列回填为 commit sha、Status 改为 Implemented；提交后跑一次全量 `make check` + `make ui` 复核
- 已知坑：本机真实旧根 `%LOCALAPPDATA%\RimSort` 的 `backups/saves` 约 22.5 GB、`instances` 约 1.6 GB；实机冒烟用 `config` 模式，`full` 模式仅由测试夹具覆盖、24 GB 实机耗时未测；桌面端视觉仅通过 `svelte-check` 与构建，未做浏览器人工点检；`RIMSORT_HOME` 显式覆盖时不做旧根探测；ADR 0008 D1/D7 已改写指向本 ADR