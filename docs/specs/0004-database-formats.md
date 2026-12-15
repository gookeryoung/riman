# S0004 数据库文件格式

规格编号：S0004
来源代码：`crates/core/src/db/model.rs`、`crates/core/src/aux/mod.rs`（规划中）；对照 Python 版 `app/models/metadata/metadata_structure.py`、`app/models/metadata/metadata_db.py`、`app/utils/db_builder_core.py`
最后核对：2026-12-15（规划态）
相关 ADR：ADR 0004、ADR 0005
相关约束：H9、H10、H18

## 1. steamDB.json

顶层：

| 字段 | 类型 | 说明 |
|---|---|---|
| `version` | int | 库版本号（当前 0） |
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
| `authors` | list / string / null | `""` | 作者，兼容两种写法 |
| `dependencies` | map | `{}` | 值可以是 packageId 数组或 `{name, url}` |
| `blacklist` | object | `{value:false, comment:""}` | 黑名单标记 |
| `tags` | list | `[]` | `[{tag: "..."}]` |
| `appid` | bool | 无 | 仅 DLC 条目出现；表示这是游戏本体 / DLC |

DLC 条目由建库初始化时写入（键为 AppID，如 `294100`），字段为 `appid` / `url` / `packageid` / `name`。

## 2. communityRules.json / userRules.json

```json
{
  "timestamp": 0,
  "rules": {
    "<packageId>": {
      "loadAfter": { "<depId>": { "name": "显示名", "comment": "说明" } },
      "loadBefore": { "<depId>": { "name": "显示名", "comment": "说明" } },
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
| `name` / `comment` | string 或 string[] | 社区库存在两种写法，读取时统一为数组 |
| `loadTop.value` / `loadBottom.value` | bool | `true` 表示置顶 / 置底 |

`userRules.json` 首启时以 `{"timestamp": 0, "rules": {}}` 创建。

## 3. ModIdsToFix.xml

```xml
<modIds>
  <li>author.mod</li>
  <li>another.mod</li>
</modIds>
```

读取：取 `<modIds>` 下全部 `<li>` 文本，去空白、转小写；
写入：保持单层结构，UTF-8（无 BOM），两空格缩进。

## 4. replacements.json.gz

gzip 压缩的 JSON；解压后为 `{ "<旧 pfid>": entry }`。

| 字段 | 类型 | 说明 |
|---|---|---|
| `newName` | string | 替代模组名称 |
| `newAuthor` | string | 作者 |
| `newPackageId` | string | packageId |
| `newWorkshopId` | string | 新 Workshop id |
| `newVersions` | list | 支持版本 |

读取按魔数判断是否 gzip；扩展名不参与判断。

## 5. aux.db（SQLite）

| 表 | 列 | 说明 |
|---|---|---|
| `auxiliary_metadata` | `path`(PK) `type` `published_file_id` `acf_time_touched` `acf_time_updated` `external_time_created` `external_time_updated` `user_notes` `color_hex` `ignore_warnings` `outdated` `db_time_touched` | 每个模组路径一行 |
| `mod_tags` | `id`(PK) `tag`(unique) | 标签字典 |
| `tags_table` | `left_id` `right_id` | 模组与标签的多对多 |

读取约定：

- 布尔列按 0/1 解释，容忍 `true/false` 文本。
- 时间列可能是整数或 ISO 文本（SQLAlchemy 默认），解析失败按 `-1` 处理，不报错。
- 缺列时 `ALTER TABLE ADD COLUMN` 补齐，不重建表。

## 6. 忽略列表 ignore.json

```json
{ "ignored_mods": ["author.mod", "another.mod"] }
```

- 写入：`ignored_mods` 按键名排序，`indent=4`，原子写；
- 读取：兼容两种历史写法——裸数组，或带 `ignored_mods` 键的对象；
- 文件不存在视为空列表。

## 7. 写入通用规则

| 规则 | 口径 |
|---|---|
| 原子性 | 同目录临时文件 → fsync → rename；失败保留原文件 |
| 编码 | JSON 与 XML 一律 UTF-8；XML 无 BOM |
| 缩进 | JSON 四空格（与 Python 版 `indent=4` 一致）；XML 两空格 |
| 键序 | 保持读入顺序（`preserve_order`），新键追加 |
| 未知字段 | 原样保留，不排序、不删键 |
| 并发 | 单写者：进程内写锁 + 文件级 rename |

## 8. 校验

`rimsort db verify <steam|community|user|all>` 输出：

| 指标 | 含义 |
|---|---|
| `entries` | 条目数 |
| `duplicate_keys` | 规范化后重复的键（大小写不同） |
| `empty_package_id` | packageId 为空的条目数 |
| `invalid_url` | 非 http(s) 的 URL 数 |
| `unknown_fields` | 各条目出现但模型未识别的字段名（去重） |

退出码：0 无问题；1 有可修复问题；2 文件不可解析。