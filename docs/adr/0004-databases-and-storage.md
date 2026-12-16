# ADR 0004: 元数据库与本地存储——保持文件格式兼容，辅助数据留在 SQLite

Status: Implemented（2026-12-15，P0–P2 已落地）
Date: 2026-12-15
Related: `docs/specs/0004-database-formats.md`、ADR 0008；Python 原版 `app/models/metadata/metadata_structure.py`、`app/utils/db_builder_core.py`、`app/models/metadata/metadata_db.py`、`app/utils/json_utils.py`

## 背景

RimSort 的数据分成两类：**社区协作的 JSON 库**与**本机辅助数据**。

- Steam Workshop 库（`steamDB.json`）：`{version, database: {<pfid>: SteamDbEntry}}`，条目字段见 `metadata_structure.py:702`；
- 社区规则库（`communityRules.json`）与用户规则库（`userRules.json`）：`{timestamp, rules: {<packageId>: {loadAfter, loadBefore, loadTop, loadBottom}}`；
- No Version Warning（`ModIdsToFix.xml`）：`<modIds><li>...</li></modIds>`；
- Use This Instead（`replacements.json.gz`）：按 pfid 索引的替换建议；
- 辅助库（`aux.db`，SQLite）：`auxiliary_metadata` / `mod_tags` / `tags_table` 三张表，存颜色、标签、备注、ACF 时间（`metadata_db.py:26`）。

这些文件会被用户通过 Git / PR 直接编辑，也会被社区工具读取。
把它们换成自定义二进制或改字段名，等于切断社区协作链路。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 库格式 | 完全沿用现有 JSON / XML / gzip 结构与 camelCase 键名，文件路径不变 | 社区库、PR 流程、第三方工具都依赖它（H10） | 统一进 SQLite：社区无法 review diff | `crates/core/src/db/` |
| D2 | 反序列化 | 强类型 struct + `#[serde(flatten)] extra` 保留未知字段；缺失字段取默认值 | 社区库会先于本仓新增字段 | 严格 `deny_unknown_fields`：一次库升级就让旧版本崩 | `crates/core/src/db/model.rs` |
| D3 | 序列化稳定 | 已知字段按 schema 顺序、未知字段按读入顺序追加；不按字母重排；缩进 4 空格；末尾换行 | 与 Python 版 `indent=4` 一致，减少无意义 diff，便于 review | 按字母排序输出：会把整份库重排成一次巨型 diff | `crates/core/src/db/write.rs` |
| D4 | 原子写 | 写同目录临时文件 → flush + fsync → 原子 rename；失败保留原文件 | H9；断电/崩溃不得损坏库 | 直接覆盖写：中断即丢库 | `crates/core/src/fs.rs`（复用 ADR 0001 的原子写） |
| D5 | 大库更新 | 流式读取 + 递归合并（prune / recurse 例外与 Python 版一致），合并后再落盘 | `db_builder_core.py:63` 的 update 语义 | 全量重建：会丢掉社区手工补充的字段 | `crates/core/src/db/merge.rs` |
| D6 | 辅助 SQLite | `rusqlite`（bundled），表名 / 列名 / 类型与现有 `aux.db` 完全一致，直接打开旧文件 | 用户已有颜色与标签数据（ADR 0008） | 换成 sled / 自研 KV：旧数据无法迁移，收益为零 | `crates/core/src/aux_db/mod.rs` |
| D7 | SQLite 并发 | 单写者：进程内 `Mutex<Connection>` + WAL；不做连接池 | 辅助数据写入频次低，WAL 足够 | 连接池 + 多线程写：SQLite 写锁竞争会带来 `SQLITE_BUSY` | `crates/core/src/aux_db/mod.rs` |
| D8 | gzip | `flate2` 读取 `replacements.json.gz`，按魔数自动判断是否压缩 | 文件扩展名可能被改名 | 只看扩展名：社区包偶尔去掉 `.gz` | `crates/core/src/db/io.rs` |
| D9 | 校验入口 | `rimsort db verify <name>` 输出条目数、重复键、空 packageId、失效 URL；不改文件 | 用户与 CI 都需要一个只读体检 | 自动修复：会把用户的库改成我们以为的样子 | `crates/cli/src/cmd/db.rs` |

## 不变量

- **I1 原子性**：任何库文件写入失败后，磁盘上仍是旧文件或完整的新文件，不存在半写状态。
- **I2 未知字段不丢**：读入时未知的键在写回后仍存在且值不变。
- **I3 路径不变**：文件名与目录布局与 Python 版一致（`dbs/`、`dbs/UseThisInstead/`）。
- **I4 解析失败可定位**：错误包含文件路径与行号 / 字节偏移，不 panic、不静默返回空库。

## 方案

### 文件清单

| 文件 | 结构 | 写入者 |
|---|---|---|
| `dbs/steamDB.json` | `{version, database}` | DB Builder、库更新 |
| `dbs/communityRules.json` | `{timestamp, rules}` | 库更新、Git 同步 |
| `dbs/userRules.json` | 同上 | 规则编辑器 |
| `dbs/ignore.json` | 忽略列表 | 用户操作 |
| `dbs/ModIdsToFix.xml` | `<modIds><li>` | 库更新 |
| `dbs/UseThisInstead/replacements.json.gz` | pfid → 替换建议 | 库更新 |
| `dbs/rimworld-versions/rimworld_versions.json` | 版本清单 | 库更新 |
| `dbs/aux.db` | 3 张表（见下） | 颜色 / 标签 / 备注 / ACF 时间 |

### aux.db 表结构（必须逐列一致）

| 表 | 列 |
|---|---|
| `auxiliary_metadata` | `path`(PK) `type` `published_file_id` `acf_time_touched` `acf_time_updated` `external_time_created` `external_time_updated` `user_notes` `color_hex` `ignore_warnings` `outdated` `db_time_touched` |
| `mod_tags` | `id`(PK) `tag`(unique) |
| `tags_table` | `left_id` `right_id` |

### 写入协议

1. 取进程内写锁（单写者）。
2. 序列化到同目录 `.<name>.tmp-<pid>`。
3. `fsync` 文件与父目录，`rename` 覆盖。
4. 失败：删除临时文件，返回带路径的错误。

### 兼容与迁移

- 不新建库文件；首次启动只读打开（ADR 0008）。
- `aux.db` 表结构若与预期不符（缺列），以 `ALTER TABLE ADD COLUMN` 补列，不重建表。
- 库版本号（`steamDB.version`）只增不改语义；升级规则写在 S0004。

### 边界与例外

- JSON 中出现 `null` 与缺失字段等价处理；写回时保留 `null`（不擅自删键）。
- 超大库（> 100 MB）：`db verify` 与合并走流式，UI 只读摘要。
- 文件被其他进程占用（Windows）：重试 3 次（50 ms 间隔），仍失败则报错并提示关闭其他实例（见 ADR 0001 D7）。

## 测试清单

- 单测：未知字段保留、`null` 保留、合并的 prune / recurse 例外、gzip 魔数识别。
- 原子性：注入写入失败（只读目录 / 模拟 rename 失败），断言旧文件完好。
- 兼容：用 Python 版生成的真实 `aux.db` 打开、读写、再由 Python 版读回。
- CLI：`db verify` 对正常库与损坏库的输出。
- 性能：50 MB `steamDB.json` 读取 + 合并 < 3 s。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 模型 + 读取 + 原子写 + aux.db 打开 | 中 |
| **P1** | 合并 / 更新 / gzip / `db verify` | 中 |
| **P2** | 大库流式与性能 | 低 |

## 后果

- **正向**：社区库继续可读可 review；旧颜色/标签数据无缝可用。
- **负向**：`preserve_order` 会增加内存占用；JSON 库仍然不是事务型的，只能靠原子写兜底。
- **风险与缓解**：SQLite 旧文件可能由 SQLAlchemy 建表（布尔/时间以文本存储），读取时按列名而非类型假设，P0 先用真实样本验证。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/db/model.rs`、`crates/core/src/db/io.rs`、`crates/core/src/db/write.rs`、`crates/core/src/aux_db/mod.rs` | `crates/core/tests/db_roundtrip.rs`、`crates/core/tests/db_atomic.rs`、`crates/core/tests/aux_compat.rs` | `e918eaf` |
| P1 | 已落地 | `crates/core/src/db/merge.rs`、`crates/core/src/db/verify.rs`、`crates/cli/src/cmd/db.rs` | `crates/core/tests/db_merge.rs`、`crates/cli/tests/db_verify_e2e.rs` | `e918eaf` |
| P2 | 已落地 | `crates/core/src/db/stream.rs` | `crates/core/tests/db_large.rs` | `e918eaf` |
| 建库接线 | 已落地 | `crates/core/src/db/builder.rs`、`crates/server/src/db_build.rs`、`crates/cli/src/cmd/build_db.rs` | `crates/core/src/db/builder.rs`（单测）、`crates/cli/tests/build_db_e2e.rs`、`crates/server/tests/api_e2e.rs` | `061beb2` |

## 交接（会话结束更新）

- 当前阶段：P0–P2 全部完成；50 MB 库的流式更新与体检实测各约 0.43 s（预算 3 s）；`rimsort build-db` 与 `/api/dbs/update` 的 Steam 全量发现已接（`061beb2`，流程见 S0004 §1.2）
- 已完成：模型（未知字段 / `null` 保留、缺省省略）、gzip 魔数读取、XML 名单、原子写、`aux.db` 打开与补列、递归合并、`db verify` 与三种退出码、大库流式更新与流式体检、Steam 骨架 / 详情回填 / 缺失子项补拉 / DLC 软依赖合并
- 下一步：拿到真实 `aux.db` 样本后跑一次双向互读；启用 Steamworks 时全量 DLC 依赖查询的并行化按需再做
- 已知坑：
  - `aux.db` 的时间列是 SQLAlchemy `DateTime`，SQLite 里是文本；按列名读、按容错解析，不能按整数强解。
  - 旧库可能由更早版本 SQLAlchemy 建表，`ALTER TABLE ADD COLUMN` 必须带常量默认值（SQLite 限制）。
  - `INSERT ... ON CONFLICT` 的列清单里重复写目标列时，SQLite 会把值绑到第一个同名占位符，写入「成功」却不生效；`upsert_value` 已按此修正。
  - DLC 条目用小写 `packageid` 且带 `appid: true`，不能计入「空 packageId」。
  - 模块目录不能叫 `aux`：它是 Windows 保留设备名，`git add` / 检出时会报 `No such file or directory`，已改名 `aux_db`。
  - `serde_json` 的 `IoRead` 不做缓冲，`from_reader` 必须套 `BufReader`；否则按字节读文件，50 MB 库会从 0.4 s 退化到 60 s。
  - 工作区 `[profile.test] opt-level = 2`：性能用例要按产品级 codegen 量，未优化的 test profile 会把同一份 50 MB 库测成 4 s。
  - 详情回填对同一批详情会重放一次：骨架里子条目先只有 url，父条目排在子条目之前时第一遍只能写 `UNKNOWN`，重放后才有标题；补拉到的缺失子项先写库再重放，否则父条目的依赖仍会缺。