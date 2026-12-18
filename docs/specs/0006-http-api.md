# S0006 HTTP 接口契约（核心）

规格编号：S0006
来源代码：`crates/server/src/lib.rs`、`crates/server/src/api.rs`、`crates/server/src/launch.rs`、`crates/server/src/mods_io.rs`、`crates/server/src/sort_detail.rs`、`crates/server/src/check_view.rs`、`crates/server/src/log_tools.rs`、`crates/server/src/task.rs`、`crates/server/src/state.rs`、`crates/server/src/settings.rs`、`crates/server/src/instance.rs`
最后核对：2026-12-18
相关 ADR：ADR 0001、ADR 0009、ADR 0011、ADR 0012、ADR 0013、ADR 0014、ADR 0019、ADR 0020、ADR 0021、ADR 0022、ADR 0036、ADR 0037、ADR 0038、ADR 0039
相关约束：H11、H12、H18、H19

所有端点前缀 `/api`，除 `/api/health` 外要求 `X-Riman-Token`；F8/F9 见 S0024。

| 方法 | 路径 | 用途 |
|---|---|---|
| GET | `/api/health` | 存活与版本（无鉴权） |
| GET | `/api/bootstrap` | 启动摘要（设置/实例/计数/库） |
| GET | `/api/mods` | 模组列表（支持过滤/排序/分页参数） |
| GET | `/api/mods/{path_hash}` | 单个模组详情 |
| GET | `/api/mods/diagnostics` | 诊断标记 |
| GET | `/api/mods/relations` | 关系集合 |
| PATCH | `/api/mods/{path_hash}/aux` | 编辑模组辅助元数据（颜色/标签/备注/忽略警告） |
| POST | `/api/mods/delete` | 批量删除（S0009） |
| POST | `/api/mods/install-zip` | ZIP 下载安装（ADR 0022） |
| POST | `/api/mods/install-zip/upload` | ZIP 上传安装（ADR 0022） |
| POST | `/api/mods/active` | 启用/禁用/重排（批量） |
| GET/POST | `/api/mods/config-backups`、`/api/mods/config-restore` | 加载顺序历史与恢复（S0018） |
| POST | `/api/mods/import`、`/api/mods/import/upload` | 从 ModsConfig/`.rws`/分享清单导入，可替换或追加（S0021） |
| GET | `/api/mods/export` | 导出 ModsConfig.xml 或分享清单（S0021） |
| GET | `/api/saves`、`/api/saves/detail` | 只读存档列表与详情（S0022） |
| POST | `/api/launch` | 启动游戏（可选备份/TODDS） |
| POST | `/api/sort` | 触发排序（任务） |
| POST | `/api/sort/apply` | 写回 `ModsConfig.xml` |
| GET | `/api/check` | 检查模组问题（版本/依赖/冲突/顺序/配置，只读） |
| POST | `/api/check/fix-plan` | 检查一键修复计划（S0019） |
| GET | `/api/dbs` | 数据库（版本/条目/备份） |
| POST | `/api/dbs/update` | 更新指定库（任务） |
| POST | `/api/dbs/build` | 构建 Steam 库（覆盖/合并，ADR 0016） |
| POST | `/api/dbs/compare` | 比较当前库与备份（只读） |
| POST | `/api/dbs/merge` | 合并 Steam 库并写回（自动备份） |
| GET | `/api/rules/{source}` | 读取社区 / 用户规则库 |
| PUT | `/api/rules/{source}` | 整份写回规则库 |
| GET | `/api/logs/player` | 读取 Player.log 尾部并分类 |
| GET | `/api/logs/crash-report` | 崩溃排查 S0020 |
| GET/POST | `/api/bisect*`、`/api/load-history*` | 二分排查与加载耗时历史（S0024） |
| GET | `/api/logs/acf` | 合并 SteamCMD / Steam ACF 条目 |
| POST | `/api/search/files` | 文本搜索（只读，ADR 0019 D3） |
| POST | `/api/files/open` | 按 token 打开文件/目录（ADR 0019 D5） |
| GET | `/api/troubleshoot/audit` | 只读排查审计（ADR 0019 D7） |
| POST | `/api/troubleshoot/apply` | 确认备份后执行排查动作（ADR 0019 D7） |
| GET | `/api/steam/status` | Steam 能力探测（`metadata` / `download`） |
| GET | `/api/steam/workshop/updates` | Workshop 可更新列表（只读，ADR 0021） |
| POST | `/api/steam/download` | SteamCMD 下载 Workshop 条目（任务） |
| POST | `/api/steam/collections/import` | 展开合集并追加已装成员 |
| GET | `/api/github/status` | GitHub 凭据/更新探测（只回掩码） |
| POST | `/api/github/update/check` | 检查 riman 最新 release |
| POST | `/api/github/pull-request` | 建分支并创建 PR（需要 token） |
| POST | `/api/git/install` | 从 Git 安装模组（任务） |
| POST | `/api/git/check` | 检查 Git 模组远端更新（任务，ADR 0022） |
| POST | `/api/git/update` | fast-forward 更新所选 Git 模组（任务，ADR 0022） |
| POST | `/api/rentry/import` | 按 Rentry 替换激活列表 |
| POST | `/api/rentry/upload` | 生成当前激活列表报告并上传 Rentry.co |
| GET | `/api/todds/status` | TODDS 可用性探测 |
| POST | `/api/todds/run` | 运行 TODDS（任务） |
| GET | `/api/textures/estimate`、`/api/textures/manifests`、`/api/textures/manifests/{id}` | 显存估算与转换清单（S0010） |
| POST | `/api/textures/rollback` | 按清单回滚纹理（任务，S0010） |
| GET | `/api/settings` | 读取设置（凭据掩码） |
| PATCH | `/api/settings` | 修改设置（白名单字段） |
| GET | `/api/settings/health` | 设置健康与迁移状态（ADR 0014） |
| GET | `/api/settings/availability` | 可用性快照 |
| POST | `/api/settings/availability/check` | 重检并落盘 |
| POST | `/api/data/migrate` | 迁移旧数据目录到当前根（迁移态） |
| POST | `/api/data/initialize` | 跳过旧数据新建空根（迁移态） |
| GET | `/api/tasks` | 任务列表 |
| POST | `/api/tasks/{id}/cancel` | 取消任务 |
| GET | `/api/events` | SSE：任务进度、库变更、错误 |

约定：写操作返回 `202 + task_id` 或 `200 + 结果`；错误体统一为 `{code, message, details}`。

已落地的任务与事件（2026-12-15，ADR 0001 P1）：

- `POST /api/sort` → `202 { task_id }`。任务 `kind = sort`，跑完写回「激活顺序」并推 `mods_changed`；有环时任务 `failed`，同时推 `error`（`code = sort_cycle`）。算法取设置快照的 `sorting_algorithm`（`PATCH /api/settings` 可改，越界值回落 `Topological`），请求体忽略；`POST /api/sort` 同时按设置快照构造 `SortOptions`（`use_moddependencies_as_loadTheseBefore` → `use_moddependencies_as_load_these_before`、`use_alternative_package_ids_as_satisfying_dependencies`），`check_dependencies_on_sort=false` 时仍排序但抑制缺失依赖警告。排序警告与排序只覆盖激活集合；活动模组依赖已装未激活模组按缺失依赖处理（ADR 0013 D1）。排序成功任务 `detail` 写入脱敏 `SortWarningsDetail = { missing_dependencies[], incompatibilities[], invalid_mods[], unknown_active_paths, ignored_inferred_edges, total, order_changed }`：缺失依赖为 `{ owner_package_id, owner_name, owner_id?, declared_package_id }`、不兼容对为 `{ left_package_id, left_name, right_package_id, right_name }`、无效模组为 `{ id: path_hash, reason: "missing.about" | "duplicate.packageid" }`，未知路径与忽略推断边只回数量，不含路径；`total` 为分组计数和（不含被抑制项）；`order_changed` 表示顺序是否变化。外置规则每次排序现读 `dbs/communityRules.json` 与 `dbs/userRules.json`（S0003 §2）：缺文件视为空库，读取 / 解析失败任务 `failed`，`message` 以「读取社区规则库失败 / 读取用户规则库失败」开头。
- `GET /api/check` → `200 + CheckReport = { active_mods, inactive_mods, total_issues, error_count, warning_count, info_count, game_version, missing_dependencies[], incompatibilities[], load_order_violations[], invalid_mods[], duplicate_packages[], cycles[], unknown_active_paths, version_issues[], config_issues[] }`（只读可用；不受 `check_dependencies_on_sort` 影响；规则合并、环检测同排序；读库失败 `500 internal_error`）。各分组条目：`missing_dependencies` 为 `{ owner_id, owner_name, owner_package_id, owner_active, declared_package_id, declared_name?, kind: "not_installed" | "not_active", resolved_id?, resolved_name?, resolved_package_id? }`（活动模组：已装未启用为 `not_active` 带 `resolved_*`；未活动模组仅全未安装报 `not_installed`；备选 packageId 受设置控制）；`incompatibilities` 为 `{ left_id, left_name, left_package_id, left_active, right_id, right_name, right_package_id, right_active, both_active }`（对称去重；`both_active=false` 为潜在冲突）；`load_order_violations` 为 `{ owner_id, owner_name, owner_package_id, target_id, target_name, target_package_id, kind: "load_before" | "load_after" }`（仅激活顺序与显式规则冲突）；`invalid_mods` 为 `{ id, name, package_id?, active, reason }`（原因码 `missing.about` / `broken.xml` / `missing.packageid` / `missing.name`）；`duplicate_packages` 为 `{ package_id, kept_id, kept_name, kept_active, duplicate_id, duplicate_name, duplicate_active }`（首份保留）；`cycles` 为 `[{ nodes: [{ package_id, name, id? }] }]`；`unknown_active_paths` 只回数量。`version_issues` 为 `{ id, name, package_id, active, code: "version_mismatch" | "use_this_instead", supported_versions, replacement? }`（`version_mismatch` 要求 `supportedVersions` 非空且不含 `主.次`；游戏版本优先 `<game_folder>/Version.txt`、回退 `ModsConfig.xml` `<version>`，读不出则跳过；`ModIdsToFix.xml` 命中、辅助库 `Disabled` 或 `aux.ignore_warnings=true` 抑制；缺库 / 坏库按空降级；`use_this_instead` 按 `published_file_id` 命中，`replacement` 同 `ModDetail.replacement`；判定与 `ModSummary.warnings` 共用 core）。`config_issues` 为 `{ code, severity: "error"|"warning"|"info", package_id?, count?, field? }`，按严重度降序及 `code`/`package_id`/`field` 排序；`code` 取 `mods_config_unreadable`（错误：`ModsConfig.xml` 缺失 / 解析 / 读取失败，无目录归 `path_missing`）、`unknown_active_package`（警告：`activeMods` 未安装 packageId，大小写不敏感，带 `package_id` / `count`）、`duplicate_active_entry`（警告：`activeMods` 重复 packageId，带 `package_id` / `count`）、`game_version_unknown`（提示：版本读不出 `主.次`）、`path_missing`（提示：实例目录字段为空或非目录，只回 `field`）。`error_count` / `warning_count` / `info_count` 按类汇总（`not_installed` 活动错误 / 非活动警告，`incompatible_*` 双活动错误 / 否警告，加载顺序 / 重复 / 版本警告，无效 / 循环 / `mods_config_unreadable` 错误，未知版本 / 路径提示）；`game_version` 为实例 `主.次` 或 `null`；`total_issues = error_count + warning_count + info_count`（每条计 1，未知激活路径按数量计）。所有条目只含 `path_hash` / 名称 / packageId / 数量 / 版本 / 目录字段，不含真实路径或原始错误文本。
- `POST /api/sort/apply` → `202 { task_id }`（`kind = apply`）：把激活顺序按小写 packageId 写回实例 `ModsConfig.xml`：先备份到 `backups/mods_config/`，成功后按 `max_backups`（1–100，默认 30）剪枝并原子写；无 packageId 项跳过。无实例 `400 invalid_request`，已有未终态 `apply` / `restore` `409 conflict`，激活列表为空 / 无可写 packageId、`ModsConfig.xml` 缺失或解析失败时任务 `failed`（不回落全量）。
- `GET /api/tasks` → `{ items: Task[] }`，最新在前。`Task = { id, kind, status, progress, message, started_at, finished_at, detail? }`，时间为 unix 秒，`progress` 0–100 或 `null`，`detail` 缺省省略（排序成功写入 `SortWarningsDetail`，启动写入 `LaunchTaskDetail`，其余任务无该键）。
- `POST /api/tasks/{id}/cancel` → `200 + Task`；未知 id 是 `404 not_found`，已结束的任务原样返回。取消是协作式的：排序毫秒级，取消只在落状态前生效。
- `GET /api/events` → SSE，`event:` 名与 `data.type` 一致（`task` / `mods_changed` / `dbs_changed` / `error` / `migration_progress`），`data:` 是 JSON；落后超过 64 条时丢事件并告警，客户端以 `/api/tasks` 对齐。server 优雅关闭（`serve_with_shutdown`，桌面关窗 / `riman serve` Ctrl-C）时先结束所有 SSE 流，避免活跃长连接拖住关闭。`migration_progress` 仅迁移期间出现：`{ type, phase, copied_bytes, total_bytes, files_done, files_total, error? }`，`phase` 为 `scanning` / `copying` / `rewriting` / `verifying` / `committing` / `done` / `failed`。
- `POST /api/mods/active` → `200 { active: path_hash[] }`，body `{ "active": string[] }` 是完整的启用顺序；未知 `path_hash` 一律 `400 invalid_request`，只改内存并推 `mods_changed`，写盘仍走 `/api/sort/apply`。
- `GET /api/mods?list=active|inactive`：`active` 按加载顺序返回，`inactive` 是「未激活」（含无效模组），其他取值 `400 invalid_request`。
- `GET /api/dbs` → `{ items: DbStatus[] }`，按 `steam` / `community_rules` / `user_rules` / `use_this_instead` / `rimworld_versions` / `no_version_warning` 顺序报六库：`DbStatus = { key, label, version, entries, updated_at, exists, backups, error? }`；前三个库报版本号（steam 的 `version`、规则库的 `timestamp`），后三个只报条目数（`replacements.json.gz`、`rimworld-versions/rimworld_versions.json` 与 `ModIdsToFix.xml` 没有版本字段）。文件不存在时 `exists = false`、其余为零值，单库解析失败只填 `error`，不拖垮整页。`backups` 总是数组：按该库规范文件名的前缀（如 `steamDB-`）扫描 `backups/db/` 去重后按修改时间倒序最多 50 个，只返回文件名（ADR 0016 D6）。
- `GET /api/rules/{source}` → `RulesDocument = { timestamp, rules }`，`source` 只收 `community` / `user`（其他值 `400 invalid_request`）；文件不存在时返回空文档（`timestamp = 0`）。规则对象支持 `loadAfter` / `loadBefore` / `incompatibleWith` / `loadTop` / `loadBottom`，`comment` 保持 string / string[] 原形状，未知字段与未知顶层键原样保留。`PUT /api/rules/{source}` 接收同形文档：server 把 `timestamp` 换成当前时间、原文件先备份到 `backups/rules/`、再原子写，未知字段原样保留，成功后推 `dbs_changed`；规则库整份写回上限 64 MB。
- `GET /api/dbs/{key}/verify` → `{ key, label, exists, report?, error? }`，`key` 收六库的 snake_case 与 kebab-case 别名（`steam` / `community` / `community_rules` / `user` / `user_rules` / `no_version_warning` / `no-version-warning` / `use_this_instead` / `use-this-instead` / `rimworld_versions` / `rimworld-versions`），其他值 `400 invalid_request` 且消息列出可选库；`label` 与 `/api/dbs` 一致。`report = { entries, duplicate_keys, unknown_fields, empty_package_id, invalid_url, has_issues }`，与 `riman db verify` 同源（`riman_core::db::verify`，辅助库字段口径见 S0004 §8）。只读，文件不存在时 `exists = false` 且不带 `error`。
- `POST /api/dbs/build`：body 可选 `{ "include_dlc_deps": bool=true, "update_existing": bool=false }`，未知字段 / 类型不符 `400 invalid_request`；设置只读 `409 conflict`；`settings.json` 的 `steam_apikey` 缺失 / 空白 / 非法在起任务前 `400 invalid_request`（不回显 key）。成功返回 `202 { task_id }`，任务 `kind = "db"`，进度与阶段文案经任务事件推送，可用 `POST /api/tasks/{id}/cancel` 取消；WebAPI 基址取 `AppState::steam_base()`。成功时先备份现有 `dbs/steamDB.json` 到 `backups/db/`，`update_existing=true` 用 `update_steam_db` 合并（保留旧条目与本地字段），`false` 用 `save_steam_db` 原子覆盖，消息分别 `Steam 库已更新：N 条（新增 x，更新 y）` / `Steam 库已构建：N 条`，成功后推 `dbs_changed`；失败 / 取消不改旧库、不产生半成品。
- `POST /api/dbs/compare`：body 严格 `{ a, b }`（未知字段 `400`），每个 `DbFileRef` 为 `{kind:"current"}` 或 `{kind:"backup", name:"steamDB-*.json"}`；备份名必须无路径分隔符 / 控制字符 / `..` 且以该库前缀 `.json` 结尾（否则 `400 invalid_request`），文件不存在 `404 not_found`，库 JSON 非法 `400 invalid_request`。只读，在 blocking 池调用 `riman_core::db::compare_steam_databases`，返回 `{ total_a, total_b, discrepancies: [{ mod_id, name, deps_a, deps_b }] }`（口径见 S0004 §10）；设置只读仍可用。
- `POST /api/dbs/merge`：body 严格 `{ base, source }`（`DbFileRef` 解析同上），设置只读 `409 conflict`；读两份 Steam 库用 `MergeOptions::db_builder()` 递归合并，写回当前库前先备份到 `backups/db/` 并原子写，成功后推 `dbs_changed`，返回 `{ entries, message: "Steam 库已合并：N 条" }`。
- 桌面壳（Tauri 2）：`setup` 里解析 `Paths`、只读探测旧数据根；处于 `migration_required` 时不取实例锁、不建目录、不写盘、不 bootstrap，由前端向导调迁移接口；已初始化或全新安装时取单实例锁、读 `settings.json` 的 active instance；实例有空路径字段（`game_folder` / `config_folder` / `local_folder` / `workshop_folder`）且设置不是只读模式时，按平台自动探测 RimWorld 路径并写回（只填空、不覆盖已有值，写前备份；探测规则见 S0002 §4），随后扫描 `local_folder`（本地模组）与 `workshop_folder`（创意工坊），再按实例的 `ModsConfig.xml` 还原激活顺序；之后 `bind_local(0)`，用 `initialization_script` 注入 `window.__RIMAN__ = { baseUrl, token }`；关窗先拦下，等 server 收尾（≤ 5 s）再退出。坏目录 / 缺 `ModsConfig.xml` 只记警告，不拦启动。
- `GET /api/bootstrap` → `{ version, instance, counts, dbs, read_only, read_only_reason, settings }`（前端 `Bootstrap`）。`instance = { name, path_hash }` 来自启动时解析的实例（`path_hash` 是实例 `config_folder` 的稳定哈希；没解析到实例时两者都是空串）；`counts = { active, inactive, total, warnings, errors }`，`inactive = total - active`，`warnings` 暂恒为 0（服务端还没有警告来源），`errors` 是无效模组数；`dbs` 与 `/api/dbs` 的 `items` 同形；`read_only` / `read_only_reason` 取自设置健康状态；`settings` 与 `GET /api/settings` 同形。
- `GET /api/settings` → `SettingsSummary = { theme, locale, mod_type_filter, show_tags, show_startup_impact, sorting_algorithm, use_moddependencies_as_loadTheseBefore, use_alternative_package_ids_as_satisfying_dependencies, prefer_versioned_about_tags, case_insensitive_about_xml_lookup, check_dependencies_on_sort, run_args, launch_via_steam_protocol, auto_run_todds_before_launch, backup_saves_on_launch, auto_backup_retention_count, max_backups, clear_moves_dlc }`（启动快照，无凭据），另含 20 个同名扁平字符串 `external_*` 字段（五库来源 / 文件 / URL / 仓库，见 S0002 §3.2；`Configured Path` 归一为 `Configured file path`）。字段映射：`theme`（`dark` / `light`）与 `show_tags` 存 `ui-prefs.json`（ADR 0008 D10）；`locale`（`en` / `zh`）↔ `settings.json` 的 `language`（`en_US` / `zh_CN`，其他语言读作 `en`）；`show_startup_impact` ↔ `mod_list_startup_impact`；`mod_type_filter` / `sorting_algorithm` 与 5 个排序 / 扫描开关均与 `settings.json` 同名（ADR 0012 D6 / P0）；`run_args`（默认空）与 `launch_via_steam_protocol`（默认 false）取当前实例 `instances.<name>` 字段；其余 P1 字段同名，默认 `auto_run_todds_before_launch=false`、`backup_saves_on_launch=false`、`auto_backup_retention_count=10`（-1..=999）、`max_backups=30`（1..=100）、`clear_moves_dlc=false`。
- `PATCH /api/settings`：body 是白名单字段的任意子集；未知键、类型不符、枚举越界 `400 invalid_request`，设置只读 `409 conflict`；缺省字段保持原值。`theme` / `show_tags` 写 `ui-prefs.json`，其余读改写 `settings.json`（写前经 `SettingsStore::save_with_backup` 备份到 `backups/settings/`，未知字段与键序不变）。P1 字段校验：`run_args` 字符串 ≤ 4096 字符且写入当前实例、`launch_via_steam_protocol` 写入当前实例；无活动实例时默认值（空串 / false）跳过，非默认值 `409 conflict`；切换实例后重读设置摘要。`prefer_versioned_about_tags` 或 `case_insensitive_about_xml_lookup` 实际变化时，落盘后用新设置重扫当前实例（不改路径、不写其他设置），成功则替换内存列表、保留有效旧激活顺序并推 `mods_changed`；重扫失败只记告警并保留旧列表，已落盘设置不回滚。`external_*` 按 ADR 0016 D7 校验：来源枚举只接受四个规范值，单字段 ≤ 2048 且拒绝 NUL / CR / LF，`PATCH` 应用后按最终组合检查 URL（非空 `http(s)`）、git 仓库（`validate_git_repo_url`）、文件路径（非空），`Disabled` 不校验其它字段；只做形状校验不联网不查文件存在，错误消息带字段名且不回显 URL 凭据；任意外部字段变化写盘成功后刷新摘要快照并推 `mods_changed`（`active` / `inactive`）。成功返回落盘后的 `SettingsSummary`。
- `GET /api/settings/health` → `SettingsHealth`：`schema_version`、`status`（`created` / `unchanged` / `migrated` / `normalized` / `error` / `migration_required`）、`read_only`、`reason?`、`settings_file`、`backup_dir`、`warnings[]`，以及 `data_root`、`root_source`（`env` / `dev` / `default` / `fallback`）、`migration_required`、`legacy_roots[]`、可选 `pending_legacy` / `legacy_stats { files, bytes }`。迁移态下返回 `status = "migration_required"`、`schema_version = 0`、`read_only = true`，不写盘。
- 迁移态门禁：只有 `/api/settings/health`、`/api/events`、`POST /api/data/migrate`、`POST /api/data/initialize` 放行（`/api/health` 免鉴权），其余受保护端点返回 `409 conflict`（`details = { migration_required, pending_legacy }`）。
- `POST /api/data/migrate`：body 严格为 `{ "mode": "full" | "config" }`（多余字段 / 非字符串 / 其他值 `400 invalid_request`）。迁移态外、已有数据任务运行中、目标已初始化或非空、迁移锁被占 `409 conflict`；旧根缺失 `404 not_found`；旧 `settings.json` 损坏 `422 parse_error`；其他 IO / 校验失败 `500 internal`。成功返回与 `migration.json` 同构的 `MigrationReport = { schema_version, migrated_at, source_root, target_root, mode, files, bytes, rewritten[{field,from,to}], warnings[] }`，并刷新设置健康、重扫模组、推 `mods_changed` / `dbs_changed` 与终止 `migration_progress`（`done`）。
- `POST /api/data/initialize`：仅迁移态可用，写默认设置进入常规模式，返回 `{ initialized: true }`；非迁移态 `409 conflict`。旧根保持原样。
- `GET /api/instance` → `InstancePaths = { name, game_folder, config_folder, local_folder, workshop_folder }`（当前实例的 4 个路径字段，与 `settings.json` 的 `instances[名字]` 同名；没有当前实例 `404 not_found`）。
- `PATCH /api/instance`：只改当前实例的 4 个路径字段（白名单任意子集，未出现的字段不变；未知键 / 非字符串 `400 invalid_request`）。校验对照 Python 版设置页：非空路径必须是绝对路径、`game_folder` 要含当前平台的 RimWorld 可执行文件（core `has_rimworld_executable`：Windows `RimWorldWin64.exe` / `RimWorldWin.exe`，Linux `RimWorldLinux` 需可执行位或 Windows 可执行文件），`config_folder` 要含 `ModsConfig.xml`、`local_folder` 必须是 `<game_folder>/Mods` 且目录存在（`workshop_folder` 与 Python 版一致不校验存在性），不满足 `400 invalid_request`；设置只读 `409 conflict`。有变化时经 `SettingsStore::save_with_backup` 写盘，随后按新路径重新扫描模组与 `ModsConfig.xml`、替换内存列表与实例并广播 `mods_changed`（无需重启）。成功返回落盘后的 `InstancePaths`。
- `POST /api/instance/autodetect` → `{ game_folder, config_folder, local_folder, workshop_folder }`（各为字符串或 `null`）：按当前平台探测候选路径，只返回真实存在的目录，不改任何状态（设置页「自动探测」按钮用；按钮把探测到的非 null 路径写入表单草稿并覆盖草稿已有值，未点「保存」不落盘，探测全为 `null` 时提示手动填写）。
- `GET /api/instances` / `POST /api/instances/switch`：列表 `InstanceList = { current, items: [{ name, current }] }`；切换 body `{ name }`（400/404/409，见 ADR 0011），写前备份重扫并推 `mods_changed`；不写 `ModsConfig.xml`。
- `GET /api/mods`：查询参数 `list`（`active` / `inactive`，缺省为全部）、`query`（旧名 `filter` 仍收）、`field`（`name` / `notes` / `tags` / `package_id` / `authors` / `published_file_id` / `version`，缺省 `name`）、`sources`（逗号分隔；不传 = 不限来源，**空串 = 一个都不选**）、`type`（`all` / `csharp` / `xml`）、`tags` + `tag_mode`（`any` / `all`）+ `include_no_tags`、`todds`（`all` / `converted` / `unconverted`）、`sort`（`name` / `author` / `modified_time` / `folder_size` / `version` / `package_id` / `color` / `tags` / `updated` / `todds_converted`）、`desc`、`offset`、`limit`（缺省 200，收敛到 1–2000）；非法枚举 `400 invalid_request`。响应 `{ total, offset, limit, items }`，`items` 为 `ModSummary`（`id` 即 `path_hash`）。`list=active` 保持加载顺序并忽略 `sort` / `desc`；`list=inactive` 含无效项（对账 `counts.inactive=total-active`）。`source` 由 `ModType` 映射（`workshop` / `local` / `expansion` / `steamcmd` / `git` / `unknown`）；`kind` 按 `riman_core::is_csharp_mod`（`Assemblies` 下递归含 `.dll` 即 `csharp`，否则 `xml`）；颜色 / 标签 / 备注 / ACF 时间来自 `dbs/aux.db` 只读连接（缺失时回落 `null` / `[]`）；`warnings` 为辅助库提示机器码数组（ADR 0016 D4），顺序固定为 `version_mismatch` 在前、`use_this_instead` 在后：`version_mismatch` 要求模组有非空 `supportedVersions`、当前实例 `ModsConfig.xml` 版本可解析 `主.次` 且不在支持列表，packageId 小写命中 `ModIdsToFix.xml` 时抑制；`use_this_instead` 按 `published_file_id` 精确匹配 `replacements.json.gz`。对应来源 `Disabled`、文件缺失或损坏时静默降级为空；`dbs/aux.db` 的 `ignore_warnings=true` 时该模组不下发两类警告。`errors` 是无效原因码数组（如 `missing.about`）；`updated_at` 取 aux 的 ACF 更新时间；`sort=folder_size` 时才递归统计目录大小。`todds_converted` 为布尔值，另带 `todds_converted_at`（Unix 秒）与 `todds_converted_source`（`texture_convert` / `todds_optimize` / `launch_hook`，旧记录 `null`）；来源 `<root>/todds-converted.json`（ADR 0025：命中且 `package_id` / 指纹一致，读取不写盘，损坏降级 `false`；更新 / 重装后失效）。
- `GET /api/mods/{path_hash}` → 前端 `ModDetail`：在 `ModSummary` 上增加 `ignore_warnings`（来自 `dbs/aux.db`，列表摘要不含）、`description`、`folder`（仅目录名）、`steam_url`（优先按 `published_file_id` 拼，否则 About 的 `url`）、`published_file_id`、`folder_size`、`last_touched`、`filesystem_modified`、`workshop_updated`、`notes`、`dependencies`、`dependents`、`preview_url`（不区分大小写匹配 `About/Preview.png`，≤ 4 MiB 内嵌为 `data:<mime>;base64,...`，按文件头识别 png/jpeg/gif/webp，缺省 png；缺失 / 不可读 / 过大为 `null`，不新增媒体端点）。`dependencies` 来自 About `modDependencies`（`id` 已装给 `path_hash`，`present` 标记已安装）；`dependents` 是依赖本模组的已装模组。命中 `use_this_instead`（未被忽略 / Disabled / 损坏库抑制）时返回可选 `replacement = { name, author, package_id, workshop_id, versions }`，未命中时不出现。
- `PATCH /api/mods/{path_hash}/aux`：body 是以下白名单字段的任意子集（JSON 对象）：`color`（`#rrggbb` 十六进制颜色，大小写均可并原样保存，或 `null` 清除）、`tags`（字符串数组，服务端去首尾空白、去空、去重后存为小写排序列表）、`notes`（字符串）、`ignore_warnings`（布尔）；未知字段、类型不符、非法颜色 `400 invalid_request`，设置只读 `409 conflict`，未知 `path_hash` `404 not_found`。依次写入 `dbs/aux.db` 后返回 `200 + ModDetail`（同 `GET /api/mods/{path_hash}`，含更新后的颜色 / 标签 / 备注 / `ignore_warnings`）；错误消息不回显文件系统路径。
- `POST /api/mods/import`（JSON）与 `/api/mods/import/upload`（原始字节）：详见 S0021；返回 `ModListImportResult`，只改内存不写盘；非法参数 / 解析失败 / 空 body / 超限 `400`。
- `GET /api/mods/export?format=modsconfig|share`：缺省 / `modsconfig` 返回 `{ content }` 为 ModsConfig.xml 文本（按激活顺序、忽略无 packageId 项、写小写 packageId；优先保留实例文件其余字段，不可读回落 `ModsConfig::new("1.5")`）；`share` 返回分享清单文本（S0021）；其他 `format` `400`；均不改写磁盘。
- 行内诊断、关系端点见 S0023
- `GET /api/saves` / `/api/saves/detail?id=`：只读扫描 Saves/ 顶层 `.rws` 前缀，返回列表与四组分类 / `active_order`；详见 S0022（H10 / H12）。
- `POST /api/launch`：无 body，返回 `202 { task_id }`，任务 `kind = "launch"`。设置只读 `409 conflict`，无活动实例 `400 invalid_request`，已有未终态 launch 任务 `409 conflict`。按顺序执行：若 `backup_saves_on_launch` 把实例 `config_folder` 同级的 `Saves/` 复制到 `backups/saves/<UTC时间戳>/`（`auto_backup_retention_count` -1 保留全部、0 清空旧备份、其他值保留最近 N 份；缺目录 `skipped`，失败不阻断）；若 `auto_run_todds_before_launch` 运行 TODDS optimize（失败不阻断，原因脱敏）；按 `launch_via_steam_protocol` 调 Steam 协议（AppID 294100）或直启游戏目录可执行文件，透传 `run_args`（支持 `%command%` 前环境变量 / 包装命令与游戏参数，Windows 反斜杠按字面量）。成功任务 `detail = { via_protocol, backup: { status: disabled|created|skipped|failed, files?, removed?, reason? }, todds: { status: disabled|succeeded|failed, reason? } }`，失败另带 `reason`，不含绝对路径。
- `GET /api/logs/player?tail=5000` → `PlayerLogReport = { available, name, size, modified_at, lines, stats }`；`tail` 收敛到 100–20000，`lines[].number` 按整个文件计，`lines[].level` 为 `info / warning / error / exception / keybind / mod_issue / other`，行文本里的绝对路径换成 `<path>`；缺日志时 `available = false` 并返回空 `lines`。
- `GET /api/logs/crash-report`：崩溃归因与最近变更（ADR 0038、S0020）。
- 纹理估算 / 清单 / 回滚（ADR 0041）：见 S0010；任务 `kind = texture_rollback` 与 `todds` / `texture_convert` 互斥。
- `GET /api/logs/acf` → `AcfLogReport = { items, sources }`（ADR 0019 D2）：合并实例 SteamCMD / Steam 客户端 `appworkshop_294100.acf` 条目（按 pfid）；`sources = [{ key, available, count, error }]`（坏文件只回固定 `error`）。`items[]` 含 `pfid / sources / name / authors / package_id / mod_id / folder_token / active / valid / time_updated / size / manifest_id / workshop_url`，按 `published_file_id` 或纯数字目录名匹配已扫模组（未安装 `name=null, active=false`），按 `time_updated` 倒序、pfid 升序。
- `POST /api/search/files`：body 严格 `{ query, scope?, case_sensitive?, use_regex?, xml_only?, skip_translations?, skip_git?, skip_source?, skip_textures?, limit? }`；`scope` 缺省 `all`（active / inactive / configs），`limit` 1–500 缺省 200（越界 400 / 未知字段 422）；空 / 超长 query 或非法正则 400。`configs` 搜 `config_folder`（`root_id="configs"`）；不跟随符号链接，跳过 >2 MiB 或含 NUL 文件，每文件最多 1 命中，按 `(root 顺序, relative_path)` 排序后达 `limit` 停并置 `truncated`；正则与默认值见 ADR 0019 D3/D4。返回 `{ results, scanned_files, skipped_files, truncated, took_ms }`，命中 `{ root_id, root_name, relative_path, file_name, line_number, preview, file_token, folder_token }`，`preview` 经 `scrub_paths` 脱敏截断 400 字符。
- `POST /api/files/open`：body 严格 `{ token, reveal? }`；未知 / 失效 token `404`；token 映射在重扫 / 切实例 / 激活变化后清空；`reveal=true` 定位文件，目录直接打开，文件用默认程序打开。返回 `{ opened: true }`，失败 `500`（不含路径）。
- 问题排查（ADR 0019 D7）：`GET /api/troubleshoot/audit` 返回 `{ checks: [{ key, status, count?, detail? }] }`（5 项只读脱敏审计）；`POST /api/troubleshoot/apply` 严格 `{ action, confirm: true }`（否则 `400`），只读 `409`，先写 `backups/troubleshoot/` 再执行，返回 `{ action, message, detail? }`，动作与前端确认见 S0007。
