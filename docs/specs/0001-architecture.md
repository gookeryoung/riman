# S0001 架构总览

规格编号：S0001
来源代码：`crates/core/src/lib.rs`、`crates/server/src/lib.rs`、`crates/server/src/static_files.rs`、`crates/integrations/src/rentry.rs`、`crates/server/src/rentry.rs`、`crates/cli/src/main.rs`、`apps/desktop/src-tauri/src/main.rs`
最后核对：2026-12-16（P0–P2 已落地；P3 已接规则库、日志、本地元数据、Steam 公开详情 / 全量发现与 SteamCMD、Git / GitHub 状态 / 更新检查 / PR、TODDS、CLI `serve --instance --open --static-dir` 与静态资源托管、rentry 导入 / 上传）
相关 ADR：ADR 0001、ADR 0007、ADR 0009
相关约束：H4、H5、H11

## 1. 形态

RimSort（Rust 版）是一个桌面应用：Tauri 2 窗口承载 Svelte 5 界面，进程内嵌一个只监听回环的 axum 服务，
领域逻辑在 `rimsort-core`，外部世界（Steam / GitHub / git / SteamCMD / TODDS / rentry）在 `rimsort-integrations`。

| 进程 | 职责 | 生命周期 |
|---|---|---|
| 桌面主进程 | 窗口 + 内嵌 server + 领域调用 | 用户启动到关闭 |
| `rimsort serve` | 独立 server（无窗口），供浏览器 / 自动化；`--open` 同时托管并打开前端页面 | 命令行控制 |
| SteamCMD | 子进程，按需拉起 | 单次下载任务 |
| 游戏进程 | 由 `steam://` 协议拉起 | 游戏自身 |

## 2. crate 与依赖方向

```text
apps/desktop (Svelte + TS)
      |  HTTP / SSE (127.0.0.1, token)
apps/desktop/src-tauri  -->  crates/server  -->  crates/integrations
                                   |                    |
                                   +----> crates/core <--+
crates/cli -----------------------------------------+
```

| crate | 依赖允许 | 依赖禁止 |
|---|---|---|
| `rimsort-core` | serde、quick-xml、rusqlite、rayon、thiserror、tracing | tauri、axum、reqwest、tokio 运行时 |
| `rimsort-integrations` | core、reqwest、git2、tokio、tracing | tauri、axum |
| `rimsort-server` | core、integrations、axum、tokio、tower | tauri |
| `rimsort-cli` | core、integrations、server、clap、tokio | tauri |
| `apps/desktop/src-tauri` | tauri、server | 领域逻辑 |

H4 的可判定口径：`cargo tree -p rimsort-core` 的输出里不出现上表「禁止」列的任何 crate。

## 3. 模块划分（core）

| 模块 | 职责 | 主要类型 |
|---|---|---|
| `mods` | 模组模型、About.xml、ModsConfig、扫描 | `ListedMod`、`AboutXml`、`ModsConfig` |
| `rules` | About / Community / User 规则合并 | `Rules`、`RuleSource` |
| `sort` | tier 划分、两种算法、环检测 | `Sorter`、`SortError` |
| `db` | steamDB / communityRules / userRules / ModIdsToFix / replacements | `SteamDb`、`ExternalRules` |
| `aux` | 辅助 SQLite（颜色 / 标签 / 备注 / ACF 时间） | `AuxStore` |
| `settings` | 设置读写、迁移、备份 | `Settings`、`SettingsHealth` |
| `instances` | 实例生命周期（克隆 / 备份 / 恢复） | `Instance` |
| `paths` | 目录解析、单实例锁 | `Paths` |
| `fs` | 原子写、临时目录、zip | `atomic_write` |

## 4. HTTP 面（草案）

所有端点前缀 `/api`，除 `/api/health` 外都要求 `X-RimSort-Token`。

CORS（`crates/server/src/cors.rs`）：webview 文档页（`http://tauri.localhost` / `https://tauri.localhost` / `tauri://localhost`）
与 `tauri dev` 的 `http://localhost:1420`、`http://127.0.0.1:1420` 是白名单 Origin。带 `Origin` 且带
`Access-Control-Request-Method` 的 `OPTIONS` 预检在 token 中间件之前直接回 `204`（`Allow-Methods: GET, POST,
PUT, PATCH, DELETE, OPTIONS`，`Allow-Headers` 只回 `content-type` / `accept` / `x-rimsort-token` 的交集，
`Max-Age: 600`）；实际响应补 `Access-Control-Allow-Origin` 与 `Vary: Origin`。非白名单 Origin 不加任何 CORS 头（预检落到
token 检查得 `401`）。SSE 的 `GET /api/events` 同样带 `Access-Control-Allow-Origin`。

静态资源托管（`crates/server/src/static_files.rs`）：`rimsort serve` 可用 `--static-dir <DIR>` 指定前端构建产物目录（缺省自动在可执行文件旁的 `dist` / `static` / `ui`、当前目录及上级的 `apps/desktop/dist` 查找含 `index.html` 的目录；仅 `--open` 要求必须找到）。托管不要求 token，只接受 `GET` / `HEAD`（其他方法 `405`，`Allow: GET, HEAD`）；`/` 回 `index.html`，资源按扩展名给 `Content-Type`（`index.html` / 无扩展名 `no-cache`，`assets/**` 长缓存 `immutable`，响应带 `X-Content-Type-Options: nosniff`）。未知路径与 `/api/**` 未匹配路径都是 `404`，不做 SPA 回退；路径百分号解码后拒绝空段、`.` / `..`、反斜杠、控制字符、`:` 与盘符，并用 canonicalize 确认文件仍在静态根目录内。`--open` 用默认浏览器打开 `http://<addr>/?api=<api>&token=<token>`（走前端已有的查询参数注入），API 仍强制 `X-RimSort-Token`。

| 方法 | 路径 | 用途 |
|---|---|---|
| GET | `/api/health` | 存活与版本（无鉴权，仅回环） |
| GET | `/api/bootstrap` | 设置摘要、实例、模组计数、库状态 |
| GET | `/api/mods` | 模组列表（支持 `?filter=&sort=&limit=&offset=`） |
| GET | `/api/mods/{path_hash}` | 单个模组详情 |
| POST | `/api/mods/active` | 启用 / 禁用 / 重排（批量） |
| POST | `/api/sort` | 触发排序（返回任务 id） |
| POST | `/api/sort/apply` | 写回 `ModsConfig.xml` |
| GET | `/api/dbs` | 数据库状态（版本、条目数、更新时间） |
| POST | `/api/dbs/update` | 更新指定库（任务） |
| GET | `/api/rules/{source}` | 读取社区 / 用户规则库 |
| PUT | `/api/rules/{source}` | 整份写回规则库 |
| GET | `/api/logs/player` | 读取 Player.log 尾部并分类 |
| GET | `/api/steam/status` | Steam 能力探测（`metadata` / `download`） |
| POST | `/api/steam/download` | SteamCMD 下载 Workshop 条目（任务） |
| POST | `/api/steam/collections/import` | 展开合集并把已装成员追加到激活列表 |
| GET | `/api/github/status` | GitHub 凭据 / 更新检查能力探测（只回掩码） |
| POST | `/api/github/update/check` | 检查 RimSort 最新 release |
| POST | `/api/github/pull-request` | 建分支、写文件并创建 PR（需要 token） |
| POST | `/api/git/install` | 从 Git 仓库安装模组到本地模组目录（任务） |
| POST | `/api/rentry/import` | 按 Rentry 页面内容替换激活列表 |
| POST | `/api/rentry/upload` | 生成当前激活列表报告并上传 Rentry.co |
| GET | `/api/todds/status` | TODDS 可用性探测 |
| POST | `/api/todds/run` | 运行 TODDS 纹理优化 / 清理（任务） |
| GET | `/api/settings` | 读取设置（凭据掩码） |
| PATCH | `/api/settings` | 修改设置（白名单字段） |
| GET | `/api/tasks` | 任务列表 |
| POST | `/api/tasks/{id}/cancel` | 取消任务 |
| GET | `/api/events` | SSE：任务进度、库变更、错误 |

约定：写操作返回 `202 + task_id` 或 `200 + 结果`；错误体统一为 `{code, message, details}`。

已落地的任务与事件（2026-12-15，ADR 0001 P1）：

- `POST /api/sort` → `202 { task_id }`。任务 `kind = sort`，跑完把顺序写进「激活顺序」并推 `mods_changed`；有环时任务 `failed`，同时推 `error`（`code = sort_cycle`）。算法取设置快照的 `sorting_algorithm`（`PATCH /api/settings` 可改，越界值回落 `Topological`），请求体忽略。外置规则每次排序现读 `dbs/communityRules.json` 与 `dbs/userRules.json`，按 About → Community → User 合并（S0003 §2）；文件不存在视为空库，文件存在但读取或解析失败时任务 `failed` 且 `message` 以「读取社区规则库失败 / 读取用户规则库失败」开头。
- `POST /api/sort/apply` → `202 { task_id }`（`kind = apply`）。把激活顺序按 packageId 写回实例的 `ModsConfig.xml`：先备份到 `backups/mods_config/`，再原子写；无 packageId 的项跳过并在消息里报数。没有实例上下文时 `400 invalid_request`，`ModsConfig.xml` 不存在或解析失败时任务 `failed`。
- `GET /api/tasks` → `{ items: Task[] }`，最新在前。`Task = { id, kind, status, progress, message, started_at, finished_at }`，时间为 unix 秒，`progress` 0–100 或 `null`。
- `POST /api/tasks/{id}/cancel` → `200 + Task`；未知 id 是 `404 not_found`，已结束的任务原样返回（幂等）。取消是协作式的：排序毫秒级，取消只在落状态前生效。
- `GET /api/events` → SSE，`event:` 名与 `data.type` 一致（`task` / `mods_changed` / `dbs_changed` / `error`），`data:` 是 JSON；落后超过 64 条时丢事件并告警，客户端以 `/api/tasks` 对齐。
- `POST /api/mods/active` → `200 { active: path_hash[] }`，body `{ "active": string[] }` 是完整的启用顺序；未知 `path_hash` 一律 `400 invalid_request`（不静默丢弃），只改内存并推 `mods_changed`，写盘仍走 `/api/sort/apply`。
- `GET /api/mods?list=active|inactive`：`active` 按加载顺序返回，`inactive` 是「未激活」（含无效模组），其他取值 `400 invalid_request`。
- `GET /api/dbs` → `{ items: DbStatus[] }`，按 `steam` / `community_rules` / `user_rules` / `use_this_instead` / `rimworld_versions` 顺序报五库：`DbStatus = { key, label, version, entries, updated_at, exists, error? }`；前三个库报版本号（steam 的 `version`、规则库的 `timestamp`），后两个只报条目数（`replacements.json.gz` 与 `rimworld-versions/rimworld_versions.json` 没有版本字段）。文件不存在时 `exists = false`、其余为零值，单库解析失败只填 `error`，不拖垮整页。
- `GET /api/rules/{source}` → `RulesDocument = { timestamp, rules }`，`source` 只收 `community` / `user`（其他值 `400 invalid_request`）；文件不存在时返回空文档（`timestamp = 0`）。`PUT /api/rules/{source}` 接收同形文档：server 把 `timestamp` 换成当前时间、原文件先备份到 `backups/rules/`、再原子写，未知字段原样保留，成功后推 `dbs_changed`；规则库整份写回上限 64 MB。
- `GET /api/dbs/{key}/verify` → `{ key, label, exists, report?, error? }`，`key` 收 `steam` / `community` / `user`（也收界面口径的 `community_rules` / `user_rules`），其他值 `400 invalid_request`；`report = { entries, duplicate_keys, unknown_fields, empty_package_id, invalid_url, has_issues }`，与 `rimsort db verify` 同源（`rimsort_core::db::verify`）。只读，文件不存在时 `exists = false` 且不带 `error`。
- 桌面壳（Tauri 2）：`setup` 里解析 `Paths`、取单实例锁、读 `settings.json` 的 active instance；实例有空路径字段（`game_folder` / `config_folder` / `local_folder` / `workshop_folder`）且设置不是只读模式时，按平台自动探测 RimWorld 路径并写回（只填空、不覆盖已有值，写前备份；探测规则见 S0002 §4），随后扫描 `local_folder`（本地模组）与 `workshop_folder`（创意工坊），再按实例的 `ModsConfig.xml` 还原激活顺序；之后 `bind_local(0)`，用 `initialization_script` 注入 `window.__RIMSORT__ = { baseUrl, token }`；关窗先拦下，等 server 收尾（≤ 5 s）再退出。坏目录 / 缺 `ModsConfig.xml` 只记警告，不拦启动。
- `GET /api/bootstrap` → `{ version, instance, counts, dbs, read_only, read_only_reason, settings }`（前端 `Bootstrap`）。`instance = { name, path_hash }` 来自启动时解析的实例（`path_hash` 是实例 `config_folder` 的稳定哈希；没解析到实例时两者都是空串）；`counts = { active, inactive, total, warnings, errors }`，`inactive = total - active`，`warnings` 暂恒为 0（服务端还没有警告来源），`errors` 是无效模组数；`dbs` 与 `/api/dbs` 的 `items` 同形；`read_only` / `read_only_reason` 取自设置健康状态；`settings` 与 `GET /api/settings` 同形。
- `GET /api/settings` → `SettingsSummary = { theme, locale, mod_type_filter, show_tags, show_startup_impact, sorting_algorithm }`（内存快照，启动读一次，不返回凭据字段）。字段映射：`theme`（`dark` / `light`）与 `show_tags` 存 `ui-prefs.json`（ADR 0008 D10）；`locale`（`en` / `zh`）↔ `settings.json` 的 `language`（`en_US` / `zh_CN`，其他语言读作 `en`）；`show_startup_impact` ↔ `mod_list_startup_impact`；`mod_type_filter` / `sorting_algorithm` 同名。
- `PATCH /api/settings`：body 是白名单字段的任意子集；未知键、类型不符、枚举越界 `400 invalid_request`，设置处于只读模式 `409 conflict`；未出现的字段保持当前值。`theme` / `show_tags` 写 `ui-prefs.json`，其余字段读改写 `settings.json`（写前经 `SettingsStore::save_with_backup` 备份到 `backups/settings/`，未知字段与键序不变）。成功返回落盘后的完整 `SettingsSummary`。
- `GET /api/instance` → `InstancePaths = { name, game_folder, config_folder, local_folder, workshop_folder }`（当前实例的 4 个路径字段，与 `settings.json` 的 `instances[名字]` 同名；没有当前实例 `404 not_found`）。
- `PATCH /api/instance`：只改当前实例的 4 个路径字段（白名单任意子集，未出现的字段不变；未知键 / 非字符串 `400 invalid_request`）。校验对照 Python 版设置页：非空路径必须是绝对路径、`game_folder` 要含当前平台的 RimWorld 可执行文件（core `has_rimworld_executable`：Windows `RimWorldWin64.exe` / `RimWorldWin.exe`，Linux `RimWorldLinux` 需可执行位或 Windows 可执行文件），`config_folder` 要含 `ModsConfig.xml`、`local_folder` 必须是 `<game_folder>/Mods` 且目录存在（`workshop_folder` 与 Python 版一致不校验存在性），不满足 `400 invalid_request`；设置只读 `409 conflict`。有变化时经 `SettingsStore::save_with_backup` 写盘，随后按新路径重新扫描模组与 `ModsConfig.xml`、替换内存列表与实例并广播 `mods_changed`（无需重启）。成功返回落盘后的 `InstancePaths`。
- `POST /api/instance/autodetect` → `{ game_folder, config_folder, local_folder, workshop_folder }`（各为字符串或 `null`）：按当前平台探测候选路径，只返回真实存在的目录，不改任何状态（设置页「自动探测」按钮用，前端只填空字段）。
- `GET /api/instances` / `POST /api/instances/switch`：列表 `InstanceList = { current, items: [{ name, current }] }`；切换 body `{ name }`（400/404/409，见 ADR 0011），写前备份重扫并推 `mods_changed`；不写 `ModsConfig.xml`。
- `GET /api/mods`：查询参数 `list`（`active` / `inactive`，缺省为全部）、`query`（旧参数名 `filter` 仍收）、`field`（`name` / `notes` / `tags` / `package_id` / `authors` / `published_file_id` / `version`，缺省 `name`）、`sources`（逗号分隔；不传 = 不限来源，**空串 = 一个都不选**）、`type`（`all` / `csharp` / `xml`）、`tags` + `tag_mode`（`any` / `all`）+ `include_no_tags`、`sort`（`name` / `author` / `modified_time` / `folder_size` / `version` / `package_id` / `color` / `tags` / `updated`）、`desc`、`offset`、`limit`（缺省 200，收敛到 1–2000）；非法枚举 `400 invalid_request`。响应 `{ total, offset, limit, items }`，`items` 为前端 `ModSummary`（`id` 即 `path_hash`）。`list=active` 保持加载顺序并忽略 `sort` / `desc`；`list=inactive` 含无效模组（与 `counts.inactive = total - active` 对账）。`source` 由 core `ModType` 映射（`workshop` / `local` / `expansion` / `steamcmd` / `git` / `unknown`）；`kind` 按 `rimsort_core::is_csharp_mod`（`Assemblies` 下递归含 `.dll` 即 `csharp`，否则 `xml`）；颜色 / 标签 / 备注 / ACF 时间来自 `dbs/aux.db` 只读连接（文件不存在时回落 `null` / `[]`）；`warnings` 暂恒为 `[]`，`errors` 是无效原因码数组（如 `missing.about`）；`updated_at` 取 aux 的 ACF 更新时间；`sort=folder_size` 时才递归统计目录大小。
- `GET /api/mods/{path_hash}` → 前端 `ModDetail`：在 `ModSummary` 上增加 `description`、`folder`（仅目录名，不下发绝对路径）、`steam_url`（优先按 `published_file_id` 拼，否则 About 的 `url`）、`published_file_id`、`folder_size`、`last_touched`、`filesystem_modified`、`workshop_updated`、`notes`、`dependencies`、`dependents`、`preview_url`（按大小写不敏感查找 `About/Preview.png`，文件 ≤ 4 MiB 时内嵌为 `data:<mime>;base64,...`——按文件头识别 png / jpeg / gif / webp，缺省 `image/png`；不存在 / 不可读 / 过大为 `null`，不新增媒体端点、不削弱 token 鉴权面）。`dependencies` 来自 About 的 `modDependencies`（`id` 已安装时给 `path_hash`，`present` 标记是否装了）；`dependents` 是依赖了本模组的已装模组。
- `GET /api/logs/player?tail=5000` → `PlayerLogReport = { available, name, size, modified_at, lines, stats }`；`tail` 收敛到 100–20000，`lines[].number` 按整个文件计，`lines[].level` 为 `info / warning / error / exception / keybind / mod_issue / other`，行文本里的绝对路径换成 `<path>`；找不到日志（或没配置路径）时 `available = false` 并返回空 `lines`。分类与脱敏在 `rimsort_core::logs`，判定顺序与前端 `logs.ts` 一致。
- `POST /api/dbs/update`：body `{ key }`，当前接 `steam` / `community_rules`。`steam` 按 `external_steam_metadata_source` 分流：`Configured Path` 读 `external_steam_metadata_file_path`；其余值配置了非空 `steam_apikey` 时走全量发现（`IPublishedFileService/QueryFiles` 分页去重 → `GetDetails` 每批 200 → 缺失子项补拉并重放 → 可选 Steamworks DLC 依赖），再与现有库用 `update_steam_db` 流式合并，`packageId` 等本地字段与旧条目保留，写前备份到 `backups/db/`，构建 / 拉取失败不动旧库，成功消息含「全量更新」与条目统计；`steam_apikey` 非空但格式非法在起任务前 `400`（消息不回显 key）。没配 key 时降级为无需 API key 的 `ISteamRemoteStorage/GetPublishedFileDetails`，只刷新已知 pfid（现有库 + 已装模组的 `published_file_id`），补丁只写 `steamName / url / tags / dependencies / unpublished`。`community_rules` 只读 `external_community_rules_file_path`，整份覆盖并盖服务端 `timestamp`。写库前都备份到 `backups/db/`；配置缺失 / 文件不存在 / 没有已知 pfid 直接 `400`；其余 key 暂不支持。返回 `202 { task_id }`，任务 `kind = db`，完成后推 `dbs_changed`。CLI `rimsort build-db` 与全量发现共用 `rimsort_server::db_build`（S0004 §1.2）。
- `GET /api/steam/status` → `SteamStatus = { metadata, download }`：`metadata` 表示 `settings.json` 的 `steam_apikey` 非空且格式合法；`download` 表示注入的 SteamCMD 可执行文件存在。只返回布尔值，不回显 key / 路径；设置读取失败按 `false` 降级（H19）。SteamCMD 路径来自 `rimsort serve --steamcmd <路径>` 或环境变量 `RIMSORT_STEAMCMD`（桌面壳读同一变量），可传可执行文件或安装目录（见 S0002 §2 / §4）。
- `POST /api/steam/download`：body `{ pfids: string[] }`。校验每个 id 为数字并去重保序；空列表 / 非法 id、SteamCMD 未配置或文件不存在均 `400 invalid_request`（不起任务），已有未终态 `kind = download` 任务时 `409 conflict`。下载目录取当前实例的 `steamcmd_install_path`（空值回落 `<root>/instances/<name>`，必须为绝对路径），参数取 `steamcmd_validate_downloads` / `steamcmd_delete_before_update`；先落 `.steamcmd-staging` 再移入 `steamapps/workshop/content/294100/<pfid>`。返回 `202 { task_id }`，任务 `kind = download`，进度经任务 SSE（`/api/tasks` 同源）推送；全部成功为 `succeeded / progress = 100`、消息 `下载完成：N 个条目`，部分或全部失败为 `failed` 并列出失败 id 与「可在 Steam 客户端订阅后重试」提示；取消走协作式杀 SteamCMD 子进程。
- `POST /api/steam/collections/import`：body `{ input }`，接受数字 id 或带 `?id=` 的创意工坊链接。`steam_apikey` 缺失 / 非法（消息只提示设置项，不回显 key）、空输入或无法提取 id `400 invalid_request`，Steam 返回非合集 / 不可访问 `400 invalid_request`，网络、401 / 403 / 429、上游错误与响应解析失败 `502 upstream_error`。通过 `ISteamRemoteStorage/GetCollectionDetails` 递归展开嵌套合集（防环、按合集顺序去重），返回 `SteamCollectionImportResult = { collections, members, missing, appended, already_active, not_installed, skipped_invalid }`：按 `published_file_id` 匹配当前已扫模组，有效且未激活的成员按合集顺序追加到激活列表末尾（`appended` 为 `path_hash`，有追加时推 `mods_changed`），无效模组进 `skipped_invalid`，未安装 pfid 进 `not_installed`（可交给下载端点）。
- `GET /api/github/status` → `GitHubStatus = { token_configured, token_source, token_masked, update_check_enabled }`。token 按 keyring → `settings.json` 的 `github_token` → `RIMSORT_GITHUB_TOKEN`（启动快照）解析，`token_source` 为 `keyring` / `settings` / `environment` / `none`；`token_masked` 只给掩码（如 `****cdef`，无 token 为 `null`），绝不回显明文（H12）。没有 token 仍可调用公开只读接口（H19）；设置读取失败按无 token、更新检查开启降级。
- `POST /api/github/update/check`：无 body。按 `github_update_check_enabled`（关闭时 `400 invalid_request`）查 `RimSort/RimSort` 最新稳定 release，只有 tag 比当前版本新才返回 `UpdateCheckResult = { available, current_version, latest_version, name, published_at, notes }`；无更新 / 无 release / 只有预发布时 `available = false` 且 latest 相关字段为 `null`。`notes` 按 Python 版截断到 200 字符；GitHub 网络、认证、限流、5xx 与响应解析失败 `502 upstream_error`。
- `POST /api/github/pull-request`：body `{ owner, repo, base?, head, title, body?, files: [{ path, content }] }`，`content` 是 UTF-8 文本（例如规则库 JSON）；`head` 支持 `branch` 或 `owner:branch`（fork），`base` 缺省用仓库默认分支。未配置 token（keyring → `settings.json.github_token` → `RIMSORT_GITHUB_TOKEN` 启动快照）`400 invalid_request`；`owner` / `repo` 非法字符、`head` / `base` 不是合法 Git 分支名、`title` 为空或超过 256 字符、`files` 为空 / 超过 100 个 / 路径非仓库内相对路径（拒绝绝对路径、反斜杠、`.` / `..` 段）或路径重复均 `400 invalid_request`，都在发网络请求前拒绝。按「查仓库默认分支与分支列表 → 建分支（已存在则继续）→ 逐文件查 sha 并 `PUT /contents/{path}` → `POST /pulls`」执行；成功 `200 + GitHubPullRequestResult = { number, html_url, state, title }`。GitHub 401 / 403 / 404 / 429 / 5xx / 网络 / 解析失败 `502 upstream_error`（422 等校验拒绝映射 `400 invalid_request`）；token 只进内存请求头，不回显、不写入请求体或错误消息（H12）。
- `POST /api/git/install`：body `{ url, branch? }`。`url` 支持 `http(s)`、`ssh://`、`git@host:path`、`file://`，GitHub 浏览链接的 `/tree/<branch>` 会提取分支并被显式 `branch` 覆盖；地址内嵌用户名 / 密码或非法仓库名（含路径分隔符 / Windows 保留名）`400 invalid_request`。当前实例的 `local_folder` 为空、不是绝对路径或目录不存在 `400 invalid_request`；目标目录 `local_folder/<repo>` 已存在且非空、或已有未终态 `git-install` 任务 `409 conflict`。返回 `202 { task_id }`，任务 `kind = git-install`：在目标父目录的临时目录浅克隆（`depth = 1`，超时 300 s，可取消）、校验 `About/About.xml` 后移入目标；失败 / 取消不留下目标目录。token 只作为内存凭据用于 `https://github.com`，不拼进 URL、不落盘。成功重新扫描实例、替换内存模组列表并推 `mods_changed`（`active` / `inactive`），任务 `succeeded / progress = 100`，消息 `已安装模组 <目录名>`。
- `GET /api/todds/status` → `ToddsStatus = { available }`：注入的 TODDS 可执行文件存在时为 `true`，只回布尔值，不回显路径（H12 / H19）。路径来自 `rimsort serve --todds <路径>`、环境变量 `RIMSORT_TODDS`，或可执行文件旁的 `todds/todds(.exe)` / `resources/todds/todds(.exe)`；可传可执行文件或含 todds 的目录。
- `POST /api/todds/run`：body `{ action? }`，`action` 为 `optimize`（缺省，按设置 `todds_preset` / `todds_custom_command` / `todds_dry_run` / `todds_overwrite`）或 `clean`（强制 clean 预设，仍受 `todds_dry_run` 控制）。参与目录按 `todds_active_mods_target`：`true` 取当前激活列表里存在的目录，`false` 取当前实例的 `local_folder` 与 `workshop_folder`；目录去重后写到 `<root>/cache/todds.txt`（每行一个绝对路径），最后作为位置参数传给 TODDS。未配置 / 可执行文件不存在、未知 `action`、自定义命令引号不配对、没有可处理目录均 `400 invalid_request`（不起任务）；已有未终态 `kind = todds` 任务 `409 conflict`。返回 `202 { task_id }`；任务 `succeeded / progress = 100` 消息为 `TODDS 优化完成（N 个目录）` / `TODDS 清理完成（N 个目录）`，`todds_dry_run` 时为 `TODDS 试运行完成（N 个目录）`；退出码非 0 任务 `failed`，消息带退出码与输出尾部；取消走协作式杀子进程。
- `POST /api/rentry/import`：body `{ link }`，只接受 `https://rentry.co/<名称>`（可带 `/raw` 或 `/edit` 后缀；非 https、其他主机、查询参数 / 锚点、非法路径均 `400 invalid_request`，且在校验前不发网络请求）。设置 `rentry_auth_code` 非空时凭 `rentry-auth` 头拉 `/raw`（并带 `Referer`），为空时拉 `/edit` 且不带该头；按 Python 版口径从正文保序提取 `packageid: <id>`（大小写不敏感，允许 `{...}` 包裹）与 `?id=<数字>`（重复保留）。空页面 / 无 packageId `400 invalid_request`；Rentry 网络、非 200、响应解析失败 `502 upstream_error`。返回 `RentryImportResult = { package_ids, published_file_ids, active, inactive, missing, not_installed, skipped_invalid }`：按 packageId 不区分大小写匹配已扫有效模组并**替换**内存激活列表（`active` 为 `path_hash`，按导入顺序去重；`_steam` 后缀优先 `SteamWorkshop`，裸 id 按 Ludeon → Local → SteamCmd → Git → SteamWorkshop 优先级选取重复模组），其余模组进 `inactive`（扫描顺序），未匹配 packageId 进 `missing`，仅有无效模组的进 `skipped_invalid`，页面里存在但当前未安装的 pfid 进 `not_installed`（可交给 `/api/steam/download`）；激活顺序有变化时推 `mods_changed`（`active` / `inactive`），不直接写 `ModsConfig.xml`。`rentry_auth_code` 只进内存请求头，不回显、不写入错误消息。
- `POST /api/rentry/upload`：body `{ truncate? }`（缺省 `false`）。取当前激活列表里带 packageId 的模组，按 Python 版模板生成 Rentry 报告（头部含 RimSort 版本与游戏版本；游戏版本取当前实例 `ModsConfig.xml` 的 `<version>`，无实例 / 读取失败回落 `Unknown`；Steam 模组先经公开详情端点取 `preview_url`，失败只告警并用默认图标；本地模组输出 `!!! warning` 黄色标签）。报告超过 200,000 字符时：未传 `truncate: true` 返回 `400 invalid_request`（不联网）；传 `true` 时按同一模板从最多模组数截断并标注 `(truncated)`，首条即超限 `400`。激活列表为空 `400`。上传先 GET 根页取 `csrftoken` cookie，再 POST `/api/new` 表单（`csrfmiddlewaretoken`、`text`）并带 cookie、`Referer` 与 `rentry-auth`（若配置）；成功 `200 + RentryUploadResult = { url, mod_count, truncated }`，响应不带 Rentry `edit_code`；Rentry 网络 / 拒绝 / 响应解析 / 返回链接非法 `502 upstream_error`。
- 前端契约以 `apps/desktop/src/lib/types.ts` 为唯一类型源（字段 snake_case）：`/api/bootstrap`、`/api/settings`、`/api/instance`、`/api/mods`、`/api/mods/{id}`、`/api/logs/player` 已按契约落地（见上）；Steam 新增 `SteamStatus` / `SteamDownloadRequest` / `SteamCollectionImportRequest` / `SteamCollectionImportResult` 类型，GitHub / Git 新增 `GitHubStatus` / `UpdateCheckResult` / `GitInstallRequest` / `GitHubPullRequestFile` / `GitHubPullRequestRequest` / `GitHubPullRequestResult` 类型，Rentry 新增 `RentryImportRequest` / `RentryImportResult` / `RentryUploadRequest` / `RentryUploadResult` 类型，TODDS 新增 `ToddsStatus` / `ToddsAction` / `ToddsRunRequest` 类型；`/api/dbs` 与 `/api/rules` 为超集（多 `exists` / `error` 字段，前端忽略）。桌面界面默认走真 server，`?mock=1` 只用于无 server 的纯前端调试。模组页的 Rentry 入口（`RentryDialog`）调用上述导入 / 上传端点：导入后刷新两个列表并把内存改动标为未保存，超限时提示并显式二次确认截断。设置页「外部集成」卡片（`IntegrationsPanel.svelte`）调用 Steam / Git / GitHub / TODDS 端点（状态 / 只读限制）；实例切换用 `InstanceSummary` / `InstanceList` / `InstanceSwitchRequest`，页头实例下拉、未保存拦截、切换后重拉 bootstrap。
- CLI `rimsort serve`：`--mods <DIR>`（可重复，直接扫描本地模组，与 `--instance` 互斥）或 `--instance <NAME>`（读 `settings.json` 里同名实例，扫其 `local_folder` / `workshop_folder` 并按 `ModsConfig.xml` 还原激活顺序；不自动探测、不写 `settings.json`，名字不存在报错退出）；`--static-dir <DIR>` 显式指定前端构建产物目录（缺少 `index.html` 时启动前报错）；`--open` 要求找到构建产物并打开默认浏览器（Windows `rundll32 url.dll,FileProtocolHandler` / macOS `open` / Linux `xdg-open`），启动失败只告警不拦服务。`--steamcmd` / `--todds` 仍分别注入外部工具。

## 5. 启动与关闭

| 阶段 | 动作 | 失败处理 |
|---|---|---|
| 1 | 解析 `RIMSORT_HOME` / 平台目录 | 回退到当前目录并告警 |
| 2 | 取单实例锁 | 已有实例：提示并退出（退出码 3） |
| 3 | 读设置 + 迁移 | 失败：只读模式启动（ADR 0008） |
| 4 | 起 tokio runtime 与 axum（端口 0） | 端口不可用：重试 3 次，失败则退出 |
| 5 | 打开窗口并注入 `baseUrl` + `token` | 前端加载失败：显示内置错误页 |
| 6 | 后台预扫描（可取消） | 扫描失败：列表为空 + 错误横幅 |

关闭：窗口关闭事件 → 通知 server → 等待写任务（≤ 5 s）→ 释放锁 → 退出。

## 6. 错误码

| code | 含义 | HTTP |
|---|---|---|
| `invalid_request` | 参数不合法 | 400 |
| `unauthorized` | token 缺失或错误 | 401 |
| `not_found` | 资源不存在 | 404 |
| `conflict` | 状态冲突（如实例被占用） | 409 |
| `sort_cycle` | 存在循环依赖（含路径） | 422 |
| `parse_error` | XML / JSON 解析失败（含位置） | 422 |
| `upstream_error` | Steam / GitHub / Rentry 失败 | 502 |
| `internal` | 未分类（不含敏感信息） | 500 |

## 7. 与 Python 版的对应关系

| Python | Rust | 说明 |
|---|---|---|
| `app/models/metadata/` | `core::mods`、`core::rules` | 模型 + 规则 |
| `app/controllers/sort_controller.py` | `core::sort` | 排序编排 |
| `app/utils/db_builder_core.py` | `core::db` + `integrations::steam` | 建库 |
| `app/utils/steam/` | `integrations::steam` | 三通道 |
| `app/utils/todds/`、`app/controllers/todds_controller.py` | `integrations::todds`、`server::todds` | TODDS 纹理优化 / 清理 |
| `app/utils/rentry/wrapper.py`、`app/services/import_export_service.py` | `integrations::rentry`、`server::rentry` | Rentry 导入 / 上传与报告生成 |
| `app/views/`、`app/windows/` | `apps/desktop` | 界面 |
| `app/cli/` | `crates/cli` | 命令行 |

## 8. 开发命令

| 命令 | 用途 |
|---|---|
| `make preflight` | 开工体检 |
| `make check-fast` | 文档 + fmt + clippy |
| `make check` | 加测试 |
| `make ui` | 前端检查与构建 |
| `make dev` | 桌面开发模式 |
| `make b` | 打包 |

## 9. 已知边界

- 桌面壳与 server 同进程，server 崩溃会带崩窗口；用 `catch_unwind` 包裹请求处理并对 panic 返回 `internal`（P2 验证）。
- 前端不直接读文件；所有路径以 `path_hash`（稳定哈希）暴露，避免把用户路径写进 DOM。
- 不支持多窗口共享同一 server（第二窗口复用同一 token，随主窗口关闭）。