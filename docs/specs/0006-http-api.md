# S0006 HTTP 接口契约（核心）

规格编号：S0006
来源代码：`crates/server/src/lib.rs`、`crates/server/src/api.rs`、`crates/server/src/launch.rs`、`crates/server/src/mods_io.rs`、`crates/server/src/sort_detail.rs`、`crates/server/src/check_view.rs`、`crates/server/src/task.rs`、`crates/server/src/state.rs`、`crates/server/src/settings.rs`、`crates/server/src/instance.rs`
最后核对：2026-12-16（含 ADR 0012 P0 / P1 与 ADR 0013：排序警告仅活动模组、`GET /api/check`）
相关 ADR：ADR 0001、ADR 0009、ADR 0011、ADR 0012、ADR 0013
相关约束：H11、H12、H18、H19

所有端点前缀 `/api`，除 `/api/health` 外都要求 `X-RimSort-Token`。

| 方法 | 路径 | 用途 |
|---|---|---|
| GET | `/api/health` | 存活与版本（无鉴权，仅回环） |
| GET | `/api/bootstrap` | 设置摘要、实例、模组计数、库状态 |
| GET | `/api/mods` | 模组列表（支持 `?filter=&sort=&limit=&offset=`） |
| GET | `/api/mods/{path_hash}` | 单个模组详情 |
| PATCH | `/api/mods/{path_hash}/aux` | 编辑模组辅助元数据（颜色 / 标签 / 备注 / 忽略警告） |
| POST | `/api/mods/active` | 启用 / 禁用 / 重排（批量） |
| POST | `/api/mods/import` | 从 ModsConfig / `.rws` 文本替换内存激活列表 |
| GET | `/api/mods/export` | 生成当前激活顺序的 ModsConfig.xml 文本 |
| POST | `/api/launch` | 启动游戏任务（Steam 协议 / 直启，可选备份与 TODDS） |
| POST | `/api/sort` | 触发排序（返回任务 id） |
| POST | `/api/sort/apply` | 写回 `ModsConfig.xml` |
| GET | `/api/check` | 检查活动 + 未活动模组的依赖、冲突、加载顺序、无效条目与重复 packageId（只读） |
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

- `POST /api/sort` → `202 { task_id }`。任务 `kind = sort`，跑完把顺序写进「激活顺序」并推 `mods_changed`；有环时任务 `failed`，同时推 `error`（`code = sort_cycle`）。算法取设置快照的 `sorting_algorithm`（`PATCH /api/settings` 可改，越界值回落 `Topological`），请求体忽略；同时按设置快照构造 `SortOptions`（`use_moddependencies_as_loadTheseBefore` → `use_moddependencies_as_load_these_before`、`use_alternative_package_ids_as_satisfying_dependencies`），`check_dependencies_on_sort=false` 时仍完成排序但抑制缺失依赖警告。排序警告与排序本身都只覆盖激活集合：未活动模组的无效条目、重复 packageId、缺失依赖、不兼容与推断边均不出现；活动模组依赖已安装但未激活的模组按激活集合判定为缺失依赖（ADR 0013 D1）。排序成功时任务 `detail` 写入脱敏后的 `SortWarningsDetail = { missing_dependencies[], incompatibilities[], invalid_mods[], unknown_active_paths, ignored_inferred_edges, total }`：缺失依赖项为 `{ owner_package_id, owner_name, owner_id?, declared_package_id }`、不兼容对为 `{ left_package_id, left_name, right_package_id, right_name }`、无效模组为 `{ id: path_hash, reason: "missing.about" | "duplicate.packageid" }`，未知激活路径只回数量、被忽略的推断边只回数量，不含任何文件系统路径；`total` 为各分组计数之和（被抑制的缺失依赖不计）。外置规则每次排序现读 `dbs/communityRules.json` 与 `dbs/userRules.json`，按 About → Community → User 合并（S0003 §2）；文件不存在视为空库，文件存在但读取或解析失败时任务 `failed` 且 `message` 以「读取社区规则库失败 / 读取用户规则库失败」开头。
- `GET /api/check` → `200 + CheckReport = { active_mods, inactive_mods, total_issues, missing_dependencies[], incompatibilities[], load_order_violations[], invalid_mods[], duplicate_packages[], cycles[], unknown_active_paths }`（只读，不加任务、不写任何文件，设置只读仍可用）。显式检查不受 `check_dependencies_on_sort` 影响，规则合一口径与排序相同（About → Community → User），环检测复用 `Sorter`；读取规则库失败返回 `500 internal_error`。各分组条目：`missing_dependencies` 为 `{ owner_id, owner_name, owner_package_id, owner_active, declared_package_id, declared_name?, kind: "not_installed" | "not_active", resolved_id?, resolved_name?, resolved_package_id? }`（活动模组按激活集合判定，已安装但未启用为 `not_active` 并给出实际命中的 `resolved_*`，未活动模组只在依赖完全未安装时上报 `not_installed`；备选 packageId 仍受 `use_alternative_package_ids_as_satisfying_dependencies` 控制）；`incompatibilities` 为 `{ left_id, left_name, left_package_id, left_active, right_id, right_name, right_package_id, right_active, both_active }`（已安装模组间的对称去重对，`both_active=false` 表示潜在冲突）；`load_order_violations` 为 `{ owner_id, owner_name, owner_package_id, target_id, target_name, target_package_id, kind: "load_before" | "load_after" }`（仅当前激活顺序与显式加载顺序规则冲突）；`invalid_mods` 为 `{ id, name, package_id?, active, reason }`（原因码 `missing.about` / `broken.xml` / `missing.packageid` / `missing.name`）；`duplicate_packages` 为 `{ package_id, kept_id, kept_name, kept_active, duplicate_id, duplicate_name, duplicate_active }`（按路径排序第一份保留）；`cycles` 为 `[{ nodes: [{ package_id, name, id? }] }]`；`unknown_active_paths` 只回数量。所有条目只含 `path_hash` / 名称 / packageId，不含真实路径；`total_issues` 为各分组条目数、循环数与 `unknown_active_paths` 之和。
- `POST /api/sort/apply` → `202 { task_id }`（`kind = apply`）。把激活顺序按 packageId 写回实例的 `ModsConfig.xml`：先备份到 `backups/mods_config/`，成功写回后按设置 `max_backups`（1–10，默认 3）清理最旧备份，再原子写；无 packageId 的项跳过并在消息里报数。没有实例上下文时 `400 invalid_request`，激活列表为空或没有任何可写 packageId 时任务 `failed`（不回落为全部模组），`ModsConfig.xml` 不存在或解析失败时任务 `failed`。
- `GET /api/tasks` → `{ items: Task[] }`，最新在前。`Task = { id, kind, status, progress, message, started_at, finished_at, detail? }`，时间为 unix 秒，`progress` 0–100 或 `null`，`detail` 缺省省略（排序成功任务写入上述 `SortWarningsDetail`，启动任务写入 `LaunchTaskDetail`，其余任务不带该键）。
- `POST /api/tasks/{id}/cancel` → `200 + Task`；未知 id 是 `404 not_found`，已结束的任务原样返回（幂等）。取消是协作式的：排序毫秒级，取消只在落状态前生效。
- `GET /api/events` → SSE，`event:` 名与 `data.type` 一致（`task` / `mods_changed` / `dbs_changed` / `error`），`data:` 是 JSON；落后超过 64 条时丢事件并告警，客户端以 `/api/tasks` 对齐。server 优雅关闭（`serve_with_shutdown`，桌面关窗 / `rimsort serve` Ctrl-C）时先结束所有 SSE 流，避免活跃长连接拖住关闭。
- `POST /api/mods/active` → `200 { active: path_hash[] }`，body `{ "active": string[] }` 是完整的启用顺序；未知 `path_hash` 一律 `400 invalid_request`（不静默丢弃），只改内存并推 `mods_changed`，写盘仍走 `/api/sort/apply`。
- `GET /api/mods?list=active|inactive`：`active` 按加载顺序返回，`inactive` 是「未激活」（含无效模组），其他取值 `400 invalid_request`。
- `GET /api/dbs` → `{ items: DbStatus[] }`，按 `steam` / `community_rules` / `user_rules` / `use_this_instead` / `rimworld_versions` 顺序报五库：`DbStatus = { key, label, version, entries, updated_at, exists, error? }`；前三个库报版本号（steam 的 `version`、规则库的 `timestamp`），后两个只报条目数（`replacements.json.gz` 与 `rimworld-versions/rimworld_versions.json` 没有版本字段）。文件不存在时 `exists = false`、其余为零值，单库解析失败只填 `error`，不拖垮整页。
- `GET /api/rules/{source}` → `RulesDocument = { timestamp, rules }`，`source` 只收 `community` / `user`（其他值 `400 invalid_request`）；文件不存在时返回空文档（`timestamp = 0`）。`PUT /api/rules/{source}` 接收同形文档：server 把 `timestamp` 换成当前时间、原文件先备份到 `backups/rules/`、再原子写，未知字段原样保留，成功后推 `dbs_changed`；规则库整份写回上限 64 MB。
- `GET /api/dbs/{key}/verify` → `{ key, label, exists, report?, error? }`，`key` 收 `steam` / `community` / `user`（也收界面口径的 `community_rules` / `user_rules`），其他值 `400 invalid_request`；`report = { entries, duplicate_keys, unknown_fields, empty_package_id, invalid_url, has_issues }`，与 `rimsort db verify` 同源（`rimsort_core::db::verify`）。只读，文件不存在时 `exists = false` 且不带 `error`。
- 桌面壳（Tauri 2）：`setup` 里解析 `Paths`、取单实例锁、读 `settings.json` 的 active instance；实例有空路径字段（`game_folder` / `config_folder` / `local_folder` / `workshop_folder`）且设置不是只读模式时，按平台自动探测 RimWorld 路径并写回（只填空、不覆盖已有值，写前备份；探测规则见 S0002 §4），随后扫描 `local_folder`（本地模组）与 `workshop_folder`（创意工坊），再按实例的 `ModsConfig.xml` 还原激活顺序；之后 `bind_local(0)`，用 `initialization_script` 注入 `window.__RIMSORT__ = { baseUrl, token }`；关窗先拦下，等 server 收尾（≤ 5 s）再退出。坏目录 / 缺 `ModsConfig.xml` 只记警告，不拦启动。
- `GET /api/bootstrap` → `{ version, instance, counts, dbs, read_only, read_only_reason, settings }`（前端 `Bootstrap`）。`instance = { name, path_hash }` 来自启动时解析的实例（`path_hash` 是实例 `config_folder` 的稳定哈希；没解析到实例时两者都是空串）；`counts = { active, inactive, total, warnings, errors }`，`inactive = total - active`，`warnings` 暂恒为 0（服务端还没有警告来源），`errors` 是无效模组数；`dbs` 与 `/api/dbs` 的 `items` 同形；`read_only` / `read_only_reason` 取自设置健康状态；`settings` 与 `GET /api/settings` 同形。
- `GET /api/settings` → `SettingsSummary = { theme, locale, mod_type_filter, show_tags, show_startup_impact, sorting_algorithm, use_moddependencies_as_loadTheseBefore, use_alternative_package_ids_as_satisfying_dependencies, prefer_versioned_about_tags, case_insensitive_about_xml_lookup, check_dependencies_on_sort, run_args, launch_via_steam_protocol, auto_run_todds_before_launch, backup_saves_on_launch, auto_backup_retention_count, max_backups, clear_moves_dlc }`（内存快照，启动读一次，不返回凭据字段）。字段映射：`theme`（`dark` / `light`）与 `show_tags` 存 `ui-prefs.json`（ADR 0008 D10）；`locale`（`en` / `zh`）↔ `settings.json` 的 `language`（`en_US` / `zh_CN`，其他语言读作 `en`）；`show_startup_impact` ↔ `mod_list_startup_impact`；`mod_type_filter` / `sorting_algorithm` 与 5 个排序 / 扫描开关均与 `settings.json` 同名（ADR 0012 D6 / P0）；`run_args`（默认空）与 `launch_via_steam_protocol`（默认 false）取当前实例 `instances.<name>` 字段；其余 P1 字段与 `settings.json` 同名，默认 `auto_run_todds_before_launch=false`、`backup_saves_on_launch=false`、`auto_backup_retention_count=10`（-1..=999）、`max_backups=3`（1..=10）、`clear_moves_dlc=false`。
- `PATCH /api/settings`：body 是白名单字段的任意子集；未知键、类型不符、枚举越界 `400 invalid_request`，设置处于只读模式 `409 conflict`；未出现的字段保持当前值。`theme` / `show_tags` 写 `ui-prefs.json`，其余字段读改写 `settings.json`（写前经 `SettingsStore::save_with_backup` 备份到 `backups/settings/`，未知字段与键序不变）。P1 字段校验：`run_args` 字符串 ≤ 4096 字符且写入当前实例、`launch_via_steam_protocol` 写入当前实例；没有活动实例时默认值（空串 / false）的实例字段跳过，非默认值返回 `409 conflict`；切换实例后重新读取设置摘要。`prefer_versioned_about_tags` 或 `case_insensitive_about_xml_lookup` 实际变化时，落盘后用新设置重扫当前实例（不改路径、不写其他设置），成功则替换内存模组列表、保留仍有效的旧激活顺序并推 `mods_changed`；重扫失败只记告警并保留旧列表，已落盘设置不回滚。成功返回落盘后的完整 `SettingsSummary`。
- `GET /api/instance` → `InstancePaths = { name, game_folder, config_folder, local_folder, workshop_folder }`（当前实例的 4 个路径字段，与 `settings.json` 的 `instances[名字]` 同名；没有当前实例 `404 not_found`）。
- `PATCH /api/instance`：只改当前实例的 4 个路径字段（白名单任意子集，未出现的字段不变；未知键 / 非字符串 `400 invalid_request`）。校验对照 Python 版设置页：非空路径必须是绝对路径、`game_folder` 要含当前平台的 RimWorld 可执行文件（core `has_rimworld_executable`：Windows `RimWorldWin64.exe` / `RimWorldWin.exe`，Linux `RimWorldLinux` 需可执行位或 Windows 可执行文件），`config_folder` 要含 `ModsConfig.xml`、`local_folder` 必须是 `<game_folder>/Mods` 且目录存在（`workshop_folder` 与 Python 版一致不校验存在性），不满足 `400 invalid_request`；设置只读 `409 conflict`。有变化时经 `SettingsStore::save_with_backup` 写盘，随后按新路径重新扫描模组与 `ModsConfig.xml`、替换内存列表与实例并广播 `mods_changed`（无需重启）。成功返回落盘后的 `InstancePaths`。
- `POST /api/instance/autodetect` → `{ game_folder, config_folder, local_folder, workshop_folder }`（各为字符串或 `null`）：按当前平台探测候选路径，只返回真实存在的目录，不改任何状态（设置页「自动探测」按钮用，前端只填空字段）。
- `GET /api/instances` / `POST /api/instances/switch`：列表 `InstanceList = { current, items: [{ name, current }] }`；切换 body `{ name }`（400/404/409，见 ADR 0011），写前备份重扫并推 `mods_changed`；不写 `ModsConfig.xml`。
- `GET /api/mods`：查询参数 `list`（`active` / `inactive`，缺省为全部）、`query`（旧参数名 `filter` 仍收）、`field`（`name` / `notes` / `tags` / `package_id` / `authors` / `published_file_id` / `version`，缺省 `name`）、`sources`（逗号分隔；不传 = 不限来源，**空串 = 一个都不选**）、`type`（`all` / `csharp` / `xml`）、`tags` + `tag_mode`（`any` / `all`）+ `include_no_tags`、`sort`（`name` / `author` / `modified_time` / `folder_size` / `version` / `package_id` / `color` / `tags` / `updated`）、`desc`、`offset`、`limit`（缺省 200，收敛到 1–2000）；非法枚举 `400 invalid_request`。响应 `{ total, offset, limit, items }`，`items` 为前端 `ModSummary`（`id` 即 `path_hash`）。`list=active` 保持加载顺序并忽略 `sort` / `desc`；`list=inactive` 含无效模组（与 `counts.inactive = total - active` 对账）。`source` 由 core `ModType` 映射（`workshop` / `local` / `expansion` / `steamcmd` / `git` / `unknown`）；`kind` 按 `rimsort_core::is_csharp_mod`（`Assemblies` 下递归含 `.dll` 即 `csharp`，否则 `xml`）；颜色 / 标签 / 备注 / ACF 时间来自 `dbs/aux.db` 只读连接（文件不存在时回落 `null` / `[]`）；`warnings` 暂恒为 `[]`，`errors` 是无效原因码数组（如 `missing.about`）；`updated_at` 取 aux 的 ACF 更新时间；`sort=folder_size` 时才递归统计目录大小。
- `GET /api/mods/{path_hash}` → 前端 `ModDetail`：在 `ModSummary` 上增加 `ignore_warnings`（来自 `dbs/aux.db` 的忽略警告标记，列表摘要不含该字段）、`description`、`folder`（仅目录名，不下发绝对路径）、`steam_url`（优先按 `published_file_id` 拼，否则 About 的 `url`）、`published_file_id`、`folder_size`、`last_touched`、`filesystem_modified`、`workshop_updated`、`notes`、`dependencies`、`dependents`、`preview_url`（按大小写不敏感查找 `About/Preview.png`，文件 ≤ 4 MiB 时内嵌为 `data:<mime>;base64,...`——按文件头识别 png / jpeg / gif / webp，缺省 `image/png`；不存在 / 不可读 / 过大为 `null`，不新增媒体端点、不削弱 token 鉴权面）。`dependencies` 来自 About 的 `modDependencies`（`id` 已安装时给 `path_hash`，`present` 标记是否装了）；`dependents` 是依赖了本模组的已装模组。
- `PATCH /api/mods/{path_hash}/aux`：body 是以下白名单字段的任意子集（JSON 对象）：`color`（`#rrggbb` 十六进制颜色，大小写均可并原样保存，或 `null` 清除）、`tags`（字符串数组，服务端去首尾空白、去空、去重后存为小写排序列表）、`notes`（字符串）、`ignore_warnings`（布尔）；未知字段、类型不符、非法颜色 `400 invalid_request`，设置只读 `409 conflict`，未知 `path_hash` `404 not_found`。依次写入 `dbs/aux.db` 后返回 `200 + ModDetail`（同 `GET /api/mods/{path_hash}`，含更新后的颜色 / 标签 / 备注 / `ignore_warnings`）；错误消息不回显文件系统路径。
- `POST /api/mods/import`：body `{ format: "modsconfig" | "save", content: string }`。`modsconfig` 用 `ModsConfig::parse` 取 `activeMods`；`save` 用 `rimsort_core::parse_save_mod_ids` 只读 `savegame/meta/modIds/li`。按 packageId 不区分大小写匹配当前扫描结果（`_steam` 后缀与重复来源优先级同 Rentry 导入），返回 `200 + ModListImportResult = { active, inactive, missing, skipped }`（`active` / `inactive` 为 `path_hash`，`active` 按导入顺序去重；`missing` 为未匹配 packageId，`skipped` 为仅命中无效模组的 packageId）。只替换内存激活顺序，有变化时推 `mods_changed`，不写 `ModsConfig.xml`；非对象 / 缺字段 / 非法 format / 解析失败 `400 invalid_request`。
- `GET /api/mods/export`：返回 `200 + { content }`，按当前激活顺序（忽略无 packageId 项）生成 `ModsConfig.xml` 文本；优先读取当前实例 `ModsConfig.xml` 保留版本 / `knownExpansions` / 其他字段，只替换 `activeMods`，文件不可读时回落 `ModsConfig::new("1.5")`；不改写磁盘文件。
- `POST /api/launch`：无 body，返回 `202 { task_id }`，任务 `kind = "launch"`。设置只读 `409 conflict`，无活动实例 `400 invalid_request`，已有未终态 launch 任务 `409 conflict`。按顺序执行：若 `backup_saves_on_launch` 把实例 `config_folder` 同级的 `Saves/` 复制到 `backups/saves/<UTC时间戳>/`（`auto_backup_retention_count` -1 保留全部、0 清空旧备份、其他值保留最近 N 份；缺目录 `skipped`，失败不阻断）；若 `auto_run_todds_before_launch` 运行 TODDS optimize（失败不阻断，原因脱敏）；按 `launch_via_steam_protocol` 调 Steam 协议（AppID 294100）或直启游戏目录可执行文件，透传 `run_args`（支持 `%command%` 前环境变量 / 包装命令与游戏参数，Windows 反斜杠按字面量）。成功任务 `detail = { via_protocol, backup: { status: disabled|created|skipped|failed, files?, removed?, reason? }, todds: { status: disabled|succeeded|failed, reason? } }`，失败另带 `reason`，不含绝对路径。
- `GET /api/logs/player?tail=5000` → `PlayerLogReport = { available, name, size, modified_at, lines, stats }`；`tail` 收敛到 100–20000，`lines[].number` 按整个文件计，`lines[].level` 为 `info / warning / error / exception / keybind / mod_issue / other`，行文本里的绝对路径换成 `<path>`；找不到日志（或没配置路径）时 `available = false` 并返回空 `lines`。分类与脱敏在 `rimsort_core::logs`，判定顺序与前端 `logs.ts` 一致。
