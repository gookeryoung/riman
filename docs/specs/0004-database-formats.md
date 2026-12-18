# S0004 数据库文件格式

规格编号：S0004
来源代码：`crates/core/src/db/model.rs`、`crates/core/src/db/io.rs`、`crates/core/src/db/write.rs`、`crates/core/src/db/merge.rs`、`crates/core/src/db/stream.rs`、`crates/core/src/db/verify.rs`、`crates/core/src/db/builder.rs`、`crates/core/src/aux_db/mod.rs`、`crates/server/src/db_build.rs`、`crates/cli/src/cmd/db.rs`、`crates/cli/src/cmd/build_db.rs`
最后核对：2026-12-16（P0–P2 已实现；P3 的 `riman build-db` 与 Steam 全量发现已接）
相关 ADR：ADR 0004、ADR 0005
相关约束：H9、H10、H18

## 1. steamDB.json

顶层：

| 字段 | 类型 | 说明 |
|---|---|---|
| `version` | int | 库版本号（unix 秒；建库 / 在线更新时写 `当前时间 + database_expiry`，旧静态样本可为 0） |
| `database` | map | 键为 pfid 或 Steam AppID（DLC 条目） |

条目（`SteamDbEntry`）：

| 字段 | 类型 | 缺省 | 说明 |
|---|---|---|---|
| `unpublished` | bool | false | 作者已下架 |
| `url` | string | `""` | Workshop 或商店链接 |
| `packageId` | string | `""` | About.xml 的 packageId |
| `gameVersions` | list / string / null | `[]` | 支持的版本，兼容三种写法 |
| `steamName` | string | `""` | Steam 上的标题 |
| `name` | string | `""` | 模组自报名称 |
| `authors` | list / string / null | `""` | 作者，兼容三种写法 |
| `dependencies` | map | `{}` | 值可以是 packageId 数组或 `{name, url}` |
| `blacklist` | object | `{value:false, comment:""}` | 黑名单标记 |
| `tags` | list | `[]` | `[{tag: "..."}]` |
| `appid` | bool | 无 | 仅 DLC 条目出现；表示这是游戏本体 / DLC |
| `packageid` | string | 无 | 仅 DLC 条目出现的小写字段，与 `packageId` 并存 |

DLC 条目由建库初始化时写入（键为 AppID，如 `294100`），字段为 `appid` / `url` / `packageid` / `name`。

### 1.1 读写口径

- **未知字段**：条目、依赖详情、标签对象、规则对象与顶层都带 `extra`，原样保留并追加在已知字段之后；写回不排序。
- **缺省值不落盘**：`false`、空串、空数组、空对象、默认 `blacklist` 不写回（与 Python 版 `omit_defaults=True` 一致），避免每次读写把整份库撑大。
- **`null` 与缺失不等价**：`gameVersions` / `authors` 读入 `null` 时保留 `null`，不改成 `[]` 或 `""`。
- **键序**：已知字段按上表顺序输出；`database` 条目按读入顺序（`IndexMap`），新增条目追加在末尾。
- **依赖写法**：`["a.b", "https://..."]` 与 `{"name": "...", "url": "..."}` 都按原样写回，不统一成同一种形态。

### 1.2 建库（`riman build-db` / Steam 全量发现）

代码：纯数据变换在 `riman_core::db::builder`，网络编排在 `riman_server::db_build`，
CLI 与 `POST /api/dbs/update` 共用同一流程（Python 版 `init_empty_db_from_publishedfileids` /
`_process_mod_details` / `_merge_app_deps` 口径）。

1. **发现**：`IPublishedFileService/QueryFiles` 按 cursor 分页，pfid 去重保序；`--limit N` 只截取前 N 个。
2. **骨架**：先写 6 个官方条目（`294100` 本体 + `1149640` Royalty + `1392840` Ideology +
   `1826140` Biotech + `2380740` Anomaly + `3022790` Odyssey，字段 `appid` / `url` / `packageid` / `name`），
   再按发现顺序补 Workshop 条目（`url` 为 Workshop 链接）；`version = 当前 unix 秒 + expiry`
   （CLI 的 expiry 为 0，server 取设置 `database_expiry`）。
3. **详情**：`IPublishedFileService/GetDetails` 每批 200；`result != 1` 只写 `unpublished = true`；
   正常条目写 `steamName` / `url` / 按 `tag` 排序的 `tags`，子项解析进
   `dependencies[child] = [显示名, url]`（显示名取 `name` > `steamName` > `UNKNOWN`，已下架子项跳过）。
   第一轮查不到的子项去重收集后补拉一轮，并重放全部缓存详情；补拉失败保留已有结果记 warning。
4. **DLC 软依赖**（`--dlc-data`，默认开）：Steamworks 可用时查询未齐备条目的 `GetAppDependencies`，
   只合并 6 个官方 AppID 且不覆盖已有依赖；默认构建未编译 Steamworks 时跳过并记 warning。
5. **写盘**：默认整份覆盖（`save_steam_db`）；`--update` 要求目标已存在并走 `update_steam_db`
   流式合并（保留 `packageId` 等本地字段与旧条目）。`POST /api/dbs/update` 配了 `steam_apikey`
   时走全量发现并与现有库合并，写前备份到 `backups/db/`，失败不动旧库。

CLI 参数：`--api-key <KEY>`（缺省依次回退 `RIMAN_STEAM_API_KEY`、`settings.json` 的 `steam_apikey`）、
`--output <FILE>`（缺省 `<数据根>/dbs/steamDB.json`，父目录须已存在）、`--data-dir <DIR>`、
`--limit N`、`--update` / `--overwrite`（默认覆盖）、`--dlc-data` / `--no-dlc-data`、
`--api-base <URL>`（测试 / 代理）、`--quiet`。

## 2. communityRules.json / userRules.json

```json
{
  "timestamp": 0,
  "rules": {
    "<packageId>": {
      "loadAfter": { "<depId>": { "name": "显示名", "comment": "说明" } },
      "loadBefore": { "<depId>": { "name": "显示名", "comment": "说明" } },
      "incompatibleWith": { "<depId>": { "name": "显示名", "comment": "说明" } },
      "loadTop": { "value": true, "comment": "" },
      "loadBottom": { "value": false, "comment": "" }
    }
  }
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `timestamp` | int | 库生成时间（Unix 秒）；用户库默认 0 |
| `rules` | map | 键为 packageId（比较时不区分大小写） |
| `name` / `comment` | string 或 string[] | 社区库存在两种写法，读取时按原形状保留（`TextOrList`）以便 round-trip；编辑 comment 写回字符串，清空删除 `comment` 键但保留同条目未知字段，显示数组时取第一个非空项 |
| `loadTop.value` / `loadBottom.value` | bool | `true` 表示置顶 / 置底 |
| `incompatibleWith` | map | 仅存储与编辑不兼容列表（可含 `name` / `comment` 等子字段），不参与排序或 `/api/check`；空 Map 时不写出 |

`userRules.json` 首启时以 `{"timestamp": 0, "rules": {}}` 创建；这两个顶层键**总是写出**，不做缺省省略。

规则对象的 `loadAfter` / `loadBefore` / `incompatibleWith` 为空 Map 时不写出；`loadTop` / `loadBottom` 等于默认值（`value=false`、空 `comment`）时不写出。这是 Python 版 `omit_defaults` 的实际落盘形态；其它未知字段与未知顶层键原样保留。

## 3. ModIdsToFix.xml

```xml
<modIds>
  <li>author.mod</li>
  <li>another.mod</li>
</modIds>
```

读取：取 `<modIds>` 下全部 `<li>` 文本，去空白、转小写；自闭合 `<li/>` 忽略；
写入：保持单层结构，UTF-8（无 BOM），两空格缩进，`& < > " '` 转义，末尾换行。

## 4. replacements.json.gz

gzip 压缩的 JSON；解压后为 `{ "<旧 pfid>": entry }`。读取同时兼容 Python 版上游文件
`{ "version": "...", "rules": [{ "oldWorkshopId": ... }] }`：按 `oldWorkshopId` 建索引，
缺该字段的条目忽略，未知字段随条目保留。

| 字段 | 类型 | 说明 |
|---|---|---|
| `newName` | string | 替代模组名称 |
| `newAuthor` | string | 作者 |
| `newPackageId` | string | packageId |
| `newWorkshopId` | string | 新 Workshop id |
| `newVersions` | list | 支持版本 |

读取按魔数（`1f 8b`）判断是否 gzip；扩展名不参与判断。写入可选 gzip，供社区包自行改名。
校验（`verify`）从原始 `rules` 数组统计重复的 `oldWorkshopId`（`duplicate_keys`），`newPackageId` 为空的条目计入 `empty_package_id`；加载结果按 `oldWorkshopId` 建索引（后值覆盖前值），校验口径不改变加载行为。

## 5. aux.db（SQLite）

| 表 | 列 | 说明 |
|---|---|---|
| `auxiliary_metadata` | `path`(PK) `type` `published_file_id` `acf_time_touched` `acf_time_updated` `external_time_created` `external_time_updated` `user_notes` `color_hex` `ignore_warnings` `outdated` `db_time_touched` | 每个模组路径一行 |
| `mod_tags` | `id`(PK) `tag`(unique) | 标签字典 |
| `tags_table` | `left_id` `right_id` | 模组与标签的多对多 |
| `github_mods` | 见 S0014 | Rust 附加表（ADR 0028） |
| `mod_groups` `mod_group_members` `mod_links` | 见 S0016 | Rust 附加表：分组与联动（ADR 0031），Python 版不读写 |
| `load_time_history` | 见 S0024 | Rust 附加表：加载耗时历史（ADR 0042） |

建表 DDL 与 SQLAlchemy 生成的结果逐列一致（列顺序、`NOT NULL`、类型名都不改）。读取约定：

- 布尔列按 0/1 解释，容忍 `true/false` / `1` 文本；写入一律 0/1，避免 Python 侧 `Boolean` 读不回。
- 时间列可以是整数秒或 ISO 文本（SQLAlchemy `DateTime` 默认写文本，如 `2024-05-15 20:36:41.000000`）；ISO 文本转 Unix 秒，解析失败按 `-1` 处理，不报错。
- 缺列时 `ALTER TABLE ADD COLUMN` 补齐，不重建表。补列带常量默认值（时间 `-1`、备注 `''`、布尔 `0`），因为 SQLite 不允许给已有表加无默认值的 `NOT NULL` 列。
- 打开连接设 `busy_timeout=5s`；可写打开时切 WAL 并启用外键；只读打开不建表、不切 journal。
- `published_file_id` / `color_hex` 为 `NULL` 是合法值：前者表示非 Workshop 来源，后者表示用主题默认色。
- 标签写入前规范化：去空白、转小写、排序去重；`replace` 先清空该模组的关联再插入。

## 6. 忽略列表 ignore.json

```json
{ "ignored_mods": ["author.mod", "another.mod"] }
```

- 写入：`ignored_mods` 按键名排序、去重，`indent=4`，原子写；
- 读取：兼容两种历史写法——裸数组，或带 `ignored_mods` 键的对象；
- 文件不存在视为空列表。

## 7. 写入通用规则

| 规则 | 口径 |
|---|---|
| 原子性 | 同目录临时文件（`.<name>.<pid>.tmp`）→ 写入并 `fsync` → `rename` 覆盖；失败删除临时文件，旧文件保持完整 |
| 编码 | JSON 与 XML 一律 UTF-8；XML 无 BOM；读取时容忍 UTF-8 BOM |
| 缩进 | JSON 四空格（与 Python 版 `indent=4` 一致）；XML 两空格 |
| 键序 | 已知字段按 schema 顺序；未知字段按读入顺序追加；不按字母重排 |
| 未知字段 | 原样保留，不排序、不删键 |
| 并发 | 单写者：`aux.db` 用进程内 `Mutex<Connection>` + WAL；文件库靠同目录 rename 保证读者只看到完整文件 |

## 8. 校验

`riman db verify <steam|community|user|no-version-warning|use-this-instead|rimworld-versions|all> [--data-dir <dir>]` 输出：

| 指标 | 含义 |
|---|---|
| `entries` | 条目数 |
| `duplicate_keys` | 规范化（小写）后重复的键 |
| `empty_package_id` | packageId 为空的条目数；带 `appid` 的 DLC 条目不计入 |
| `invalid_url` | 非空且不以 `http://` / `https://` 开头的 URL 数 |
| `unknown_fields` | 各条目出现但模型未识别的字段名（去重、排序） |

规则库的 `entries` 是 packageId 数；`invalid_url` 恒为 0（规则里没有 URL 字段）。
三个辅助库口径（与 `/api/dbs/{key}/verify` 共用 `riman_core::db::verify`）：`no-version-warning`（`dbs/ModIdsToFix.xml`）
`entries` 为去空白后的 `<li>` 数，`duplicate_keys` 为小写归一后的重复 packageId，空 `<li>` 计入 `empty_package_id`；
`use-this-instead`（`dbs/UseThisInstead/replacements.json.gz`）`entries` 为替换条目数，重复 `oldWorkshopId` 进 `duplicate_keys`，
`newPackageId` 为空计 `empty_package_id`；`rimworld-versions`（`dbs/rimworld-versions/rimworld_versions.json`）只要求合法 JSON
且顶层为对象或数组（否则按解析失败退出码 2），`entries` 为顶层对象 / 数组条目数，其余指标为 0。

退出码：0 无问题；1 有可修复问题；2 文件不存在或不可解析。`all` 按 `steam` / `community_rules` / `user_rules` /
`use_this_instead` / `rimworld_versions` / `no_version_warning` 顺序检查六库，跳过不存在的库文件，其余照常检查。

## 9. 大库与流式（P2）

超过 100 MB 的 `steamDB.json` 不整库读成 DOM（ADR 0004「边界与例外」）：

| 操作 | 入口 | 口径 |
|---|---|---|
| 更新 | `db::update_steam_db(path, patch, options)` | 逐条解析 → 与补丁合并 → 写同目录临时文件 → rename；内存只与单条大小相关 |
| 体检 | `riman db verify steam`（`db::verify`） | 逐条扫描累计指标，不保留条目 |

- 合并语义与 `update_json_file` 一致（修剪空对象、recurse 例外、未知字段保留、键序）；`db_large.rs` 用逐字节比对守住这条等价性。
- `database` 不是对象时流式路径直接报 `parse_error`，不猜、不覆盖，旧文件保持原样。

## 10. Steam 库比较与合并（ADR 0016 D6）

- 比较 `compare_steam_databases(a, b)` 对齐 Python `db_builder.py`：只读两份 JSON 的 `database` 对象（缺失 / 非对象按空库），
  `total_a` / `total_b` 为各自 `database` 条目数；逐条遍历 B，跳过 B 缺条目、A 缺条目或 `unpublished=true`、A 依赖集为空的情况，
  `dependencies` 兼容数组与对象键两种写法，仅当 A / B 依赖集合不同时输出 `{ mod_id, name, deps_a, deps_b }`，
  `deps_a` / `deps_b` 排序去重，差异列表按 `mod_id` 排序，`name` 缺省为 `"Unknown"`。只读不写盘。
- 合并使用 `MergeOptions::db_builder()` 的 `merge_value` 递归合并，写回前备份到 `backups/db/` 并原子替换当前 `dbs/steamDB.json`；
  HTTP 入口只接受当前库与 `backups/db/steamDB-*.json` 备份文件名（S0006）。
- 读取同样按魔数解 gzip、去 BOM；`serde_json` 的 `IoRead` 不做缓冲，实现里必须套读缓冲。
- 参考实测（Windows，`[profile.test] opt-level = 2`）：53.8 MB 库更新 0.43 s、体检 0.43 s，预算是 3 s。