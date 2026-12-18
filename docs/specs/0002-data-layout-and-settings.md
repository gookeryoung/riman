# S0002 数据目录、配置与环境变量

规格编号：S0002
来源代码：`crates/core/src/paths.rs`、`crates/core/src/migration.rs`、`crates/core/src/settings/`、`crates/core/src/instances/mod.rs`（已落地）；对照 Python 版 `app/utils/app_info.py`、`app/models/settings.py`、`app/models/instance.py`
最后核对：2026-12-18（更名见 ADR 0033；实例见 S0015）
相关 ADR：ADR 0014、ADR 0033、ADR 0008、0004、0005、0030
相关约束：H10、H9、H13

## 1. 目录

默认数据根统一为 `<用户主目录>/.riman`（ADR 0014 / 0033）：

| 平台 | 默认路径 |
|---|---|
| Windows | `%USERPROFILE%\.riman` |
| Linux / macOS | `~/.riman` |

解析优先级：`RIMAN_HOME`（非空）> `RIMAN_DEV=1`（`<cwd>/data`）> 默认根；子命令已有的
`--data-dir`（如 `riman build-db`）最高优先。主目录无法确定时告警并回退 `<cwd>/data`。
`Paths::resolve()` 的 `root_source()` 返回 `env` / `dev` / `default` / `fallback`。

旧目录只作首次启动**只读迁移来源**（ADR 0014 D3、ADR 0033）：旧 Rust 根
`~/.rimsort-rs` 与旧版平台目录——Windows `%LOCALAPPDATA%\RimSort`；Linux
`$XDG_DATA_HOME/RimSort` 与 `~/.local/share/RimSort`；macOS
`~/Library/Application Support/RimSort`。只在默认根且新根未初始化时探测；新根已有
`settings.json` 时正常启动、忽略旧根。显式 `RIMAN_HOME` / `RIMAN_DEV=1` / `--data-dir`
不做探测与迁移；首次迁移向导或 `riman data migrate` 复制（不移动、不改写、不删除旧根），
详见 §6；不再共享 `settings.json`（ADR 0014 D7 取代 0008 D1/D7）。

NSIS 安装包装到 `%ProgramFiles%\riman`；便携 zip 解压到任意目录，数据仍在 `%USERPROFILE%\.riman`。旧目录仅作迁移来源。

| 相对路径 | 内容 | 由谁写 |
|---|---|---|
| `settings.json` | 全局设置 | 设置模块 |
| `ui-prefs.json` | Rust 独有界面偏好：`theme`（`dark` / `light`，默认 `light`）、`show_tags`（bool，默认 `false`）；Python 版不读写（ADR 0008 D10） | 设置 PATCH |
| `migration.json` | 仅显式迁移后存在：来源、模式、清单与路径改写记录（ADR 0014） | 迁移库 |
| `dbs/steamDB.json` | Steam Workshop 库 | DB Builder / 库更新 |
| `dbs/communityRules.json` | 社区规则库 | 库更新 |
| `dbs/userRules.json` | 用户规则 | 规则编辑器 |
| `dbs/ignore.json` | 忽略列表 | 用户操作 |
| `dbs/ModIdsToFix.xml` | 免版本警告名单 | 库更新 |
| `dbs/UseThisInstead/replacements.json.gz` | 替换建议 | 库更新 |
| `dbs/rimworld-versions/rimworld_versions.json` | 游戏版本清单 | 库更新 |
| `dbs/aux.db` | 辅助 SQLite（含 `load_time_history`，见 S0024） | 颜色 / 标签 / 备注 / 加载耗时 |
| `sessions/` | 临时态：`bisect.json`（仅 `path_hash`；full / config 迁移不复制；ADR 0042 / S0024） | 二分排查 |
| `modlists/` | 保存的模组列表（用户文件） | 用户操作 |
| `themes/` | 用户主题 | 用户操作 |
| `backups/settings/` | 设置备份（保留 10 份） | 迁移与备份 |
| `backups/saves/` | 启动前存档备份（`<UTC 时间戳>/`，按 `auto_backup_retention_count` 清理） | 启动功能 |
| `backups/rimsort_installation/` | 安装目录备份（旧版目录名） | 更新前备份 |
| `backups/instances/` | 实例 ZIP 与恢复预备份（S0015） | 实例生命周期 |
| `backups/textures/` | 纹理转换清单与覆盖备份（`<manifest_id>/manifest.json` + `prior-*.bin`；full 随根复制，config 不复制；ADR 0041 / S0010） | 图片转 DDS / 回滚 |
| `instances/<名字>/` | 实例工作区（结构见 S0015） | 实例管理 |
| `instances.lock` | 单实例锁（操作系统文件锁，不是「文件存在即锁定」） | 启动时 |
| `cache/steam/` | WebAPI 缓存 | 集成层 |
| `cache/todds.txt` | TODDS 运行前重写的路径列表（每行一个目录，作为位置参数传给 todds） | server |
| `todds/` | 托管 TODDS 目录（`POST /api/todds/install` 写 `todds(.exe)` 与 `.riman-version`，兼容旧 `.rimsort-version`；ADR 0024 / 0033） | 外部集成 |
| `todds-converted.json` | TODDS 已转换状态（`schema_version`、`mods` 按 `path_hash` 记 packageId / 指纹 / 时间；full 随根复制，config 不复制；ADR 0025） | 转换 / clean / 删除 / 更新 / 安装 / Steam |
| `availability.json` | 设置页可用性快照（`schema_version`、`paths` / `sources` 仅存配置指纹、状态码、原因码、`checked_at`；full 随根复制，config 不复制；ADR 0026 / S0012） | `POST /api/settings/availability/check` |
| `logs/` | 运行日志，按天滚动；不迁移、不备份（ADR 0014） | 运行时 |

## 2. 环境变量

| 变量 | 作用 | 优先级 |
|---|---|---|
| `RIMAN_HOME` | 覆盖数据根目录（显式根，不做旧根探测与迁移） | 最高 |
| `RIMAN_DEV` | `1` 时使用 `./data` 作为数据根，隔离开发数据（不做旧根探测与迁移） | 高于默认目录 |
| `RIMAN_PORT` | 仅 `riman serve` 生效，指定端口（默认 0） | 高于配置 |
| `RIMAN_STEAM_API_KEY` | 仅 `riman build-db` 生效：Steam WebAPI key，`--api-key` 的下一级回退（S0004 §1.2） | 低于 `--api-key`、高于 `settings.json` 的 `steam_apikey` |
| `RIMAN_STEAMCMD` | SteamCMD 可执行文件或含 `steamcmd.exe`（Windows）/ `steamcmd.sh`（Linux）的安装目录；`riman serve` 与桌面壳读取，`--steamcmd` 优先。为空 / 文件不存在时下载能力关闭，其余功能不受影响 | 低于 `--steamcmd`、高于默认（无） |
| `RIMAN_TODDS` | TODDS 可执行文件或含 `todds.exe` / `todds` 的目录；`riman serve` 与桌面壳读取，`--todds` 优先；桌面壳另外回退到可执行文件旁的 `todds/` 或 `resources/todds/`。未配置 / 文件不存在时纹理优化能力关闭，其余功能不受影响 | 低于 `--todds`、高于随包目录 |
| `RIMAN_GITHUB_TOKEN` | GitHub token（CI / 高级用户） | 兜底：低于 keyring 与 `settings.json`（ADR 0006 D3） |
| `RUST_LOG` | 日志过滤（`tracing` 语法） | 运行时 |

优先级总则：CLI 参数 > 环境变量 > `settings.json` > 内置默认。GitHub token 是例外：按
ADR 0006 D3，**keyring > `settings.json` > `RIMAN_GITHUB_TOKEN`**，避免环境里一把旧 token
盖掉用户刚在凭据库确认的那把。

## 3. settings.json 字段（首版保留全部旧字段）

本文件只放与 Python 版逐字同名的字段；`theme` / `show_tags` 等 Rust 独有界面偏好写在 `ui-prefs.json`（§1，ADR 0008 D10）。

### 3.1 顶层与版本

| 字段 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `schema_version` | int | 1 | 新增；迁移依据 |
| `current_instance` | string | `"Default"` | 当前实例名 |
| `current_instance_path` | string | `<home>/instances/Default` | 当前实例目录 |
| `instances` | map | `{"Default": {...}}` | 实例字典 |

### 3.2 数据库来源（每组四字段）

| 前缀 | 文件 | 默认 URL 来源 |
|---|---|---|
| `external_steam_metadata_` | `dbs/steamDB.json` | RimSort/Steam-Workshop-Database |
| `external_community_rules_` | `dbs/communityRules.json` | RimSort/Community-Rules-Database |
| `external_no_version_warning_` | `dbs/ModIdsToFix.xml` | emipa606/NoVersionWarning |
| `external_use_this_instead_` | `dbs/UseThisInstead/replacements.json.gz` | emipa606/UseThisInstead |
| `external_rimworld_versions_` | `dbs/rimworld-versions/rimworld_versions.json` | bukforks/rimworld-versions |

每组含 `_metadata_source`、`_file_path`、`_repo` 或 `_repo_path`、`_url`。
`_metadata_source` 的取值沿用 Python 版原字符串：`Configured URL` / `Configured file path` /
`Configured git repository` / `Disabled`。Steam 与社区规则两组用 `_repo`，其余三组用
`_repo_path`——这是 Python 版的真实拼写，不要统一。

外部库来源路径解析与 Python 版 `_resolve_db_path` 同口径：`Disabled` 表示禁用；
`Configured file path` 使用 `_file_path`（Rust 兼容历史写法 `Configured Path`）；
`Configured URL` / `Configured git repository` 使用 `dbs/<仓库名>/<文件名>`，仓库名取
`_repo`（或 `_repo_path`）地址末段并去掉 `.git`，只接受字母 / 数字 / `.` / `_` / `-`。
服务启动时若规范路径 `dbs/communityRules.json` 不存在、而社区规则来源解析出的文件存在
（例如 Python 版的 `dbs/Community-Rules-Database/communityRules.json`），会解析并导入
一份到规范路径，保留原 `timestamp` 且不改写来源文件。
`community_rules` / `no_version_warning` / `use_this_instead` / `rimworld_versions`
四个外部库的 `Configured URL` 更新走在线 ZIP 下载（ADR 0015 P0 / P1）：校验对应
`external_*_url` 非空且为 `http(s)`，从 `dbs/<仓库名>/.http_cache.json`
读取 `etag` / `last_modified` 发条件请求；`304` 视为已是最新不写盘；`200` 流式下载
（单包上限 128 MiB，超限中止并清理临时文件）到 `dbs/` 临时文件，严格解压（越界路径 /
符号链接 / 设备文件 / 超条目或解压总大小上限 256 MiB 整包拒绝），拆掉单层顶层目录后
校验目标文件可解析，再以 `.bak` 回滚保护替换 `dbs/<仓库名>/`（同时写入
新的 `.http_cache.json`），备份 `backups/db/`、按库映射写规范库：
`community_rules` 盖服务端 `timestamp` 写 `dbs/communityRules.json`；
`no_version_warning` 优先根目录、否则取最高 `<主>.<次>/ModIdsToFix.xml` 规范化写
`dbs/ModIdsToFix.xml`（仓库内的版本子目录保留给 Python 互读）；
`use_this_instead` 与 `rimworld_versions` 的规范文件即 `dbs/UseThisInstead/replacements.json.gz`、
`dbs/rimworld-versions/rimworld_versions.json`（仓库名与规范目录不同时原子复制过去）。
任一步失败或取消都保持旧规范库 / 旧仓库目录 / 旧缓存逐字节不变。
四个外部库的 `Configured git repository` 更新走 Git 同步（ADR 0015 P1）：
缺失目录先浅克隆到 `dbs/` 下的临时目录再移入 `dbs/<仓库名>/`，已有仓库用
`sync_repository` 仅 fast-forward；`UpToDate` / `Ahead` 且规范库存在时报「已是最新」，
有更新或首次克隆后校验目标文件并导入规范库（失败不改规范库，克隆临时目录会清理）。
`Configured file path` 四个外部库都按各自文件格式校验后备份并写规范库（`use_this_instead` /
`rimworld_versions` 保留来源原字节）。`GET /api/dbs` 增加 `no_version_warning` 状态项（六库）。

这 20 个 `external_*` 字段通过 `GET / PATCH /api/settings` 以同名扁平字符串读写（摘要中对 `Configured Path`
历史值归一显示为 `Configured file path`，摘要不暴露 `steam_apikey`）；`PATCH` 可接收任意子集，按最终组合校验
（ADR 0016 D7）：来源只接受 `Configured URL` / `Configured git repository` / `Configured file path` / `Disabled`，
单个字段 ≤ 2048 字符且拒绝 NUL / CR / LF；`Configured URL` 要求对应 `_url` 非空且为 `http(s)`，`Configured git repository`
要求 `_repo` / `_repo_path` 非空且通过 `validate_git_repo_url`，`Configured file path` 要求 `_file_path` 非空，
`Disabled` 不校验其它字段（保留原值）。校验只做形状检查，不联网、不检查文件存在；只读设置返回 `409`，失败消息带字段名且不回显 URL 凭据。
任意外部字段变化落盘后触发 `mods_changed`（`active` / `inactive`），刷新列表提示。

**可用性快照**（ADR 0026 / S0012）：`<root>/availability.json` 保存最近一次路径与来源检测结果（`schema_version: 1`，`paths` / `sources` 条目仅含配置指纹、`state`、`reason?`、`checked_at` Unix 秒，不存路径 / URL / 仓库地址）；`state` 取 `available` / `unavailable` / `disabled` / `unset` / `unknown`（`unknown` 不落盘），超过 60 秒 TTL 标 `stale`，指纹失配或坏文件降级为 `unknown`；`GET /api/settings/availability` 只读不联网，`POST /api/settings/availability/check` 重检并原子写回。

### 3.3 排序与规则

| 字段 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `sorting_algorithm` | string | `"Topological"` | 或 `"Alphabetical"` |
| `use_moddependencies_as_loadTheseBefore` | bool | false | 把 `modDependencies` 当 `loadAfter` |
| `use_alternative_package_ids_as_satisfying_dependencies` | bool | true | 备选 packageId 可满足依赖 |
| `check_dependencies_on_sort` | bool | true | 排序时检查缺失依赖 |
| `prefer_versioned_about_tags` | bool | true | ByVersion 覆盖基础字段 |
| `case_insensitive_about_xml_lookup` | bool | Linux 为 true | 文件名大小写回退 |

### 3.4 模组列表与筛选

| 字段 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `duplicate_mods_warning` | bool | true | 重复 packageId 警告 |
| `mod_type_filter` | bool | true | 按来源类型筛选 |
| `hide_invalid_mods_when_filtering` | bool | false | 过滤时隐藏无效 mod |
| `save_inactive_mods_sort_state` | bool | false | 记住未活动列表排序 |
| `inactive_mods_sort_key` | string | `"FILESYSTEM_MODIFIED_TIME"` | 未活动列表排序键 |
| `inactive_mods_sort_descending` | bool | true | 未活动列表方向 |
| `mod_list_updated_indicator` | bool | false | 显示「最近更新」标记 |
| `mod_list_updated_threshold_days` | int | 3 | 标记阈值 |

### 3.5 外部工具与集成

| 字段 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `steam_apikey` | string | `""` | 32 位十六进制；**只写**：`PATCH /api/settings` 可传、`SettingsSummary` / 响应不回显（H12）；trim、≤ 256 字符、禁控制字符、非空恰好 32 字符、空串清除，错误不回显值（ADR 0024） |
| `steamcmd_validate_downloads` | bool | true | 下载后校验（全局） |
| `steamcmd_delete_before_update` | bool | false | 更新前删除旧内容（全局） |
| `steamcmd_path` | string | `""` | SteamCMD 可执行文件或安装目录（ADR 0024）；trim 后非空优先于自动识别且不静默回退；`PATCH` 校验 ≤ 2048 字符且禁 `\0\r\n`；空值走自动识别（实例目录 → 托管目录 `<数据根>/steamcmd/` → 其他实例 → 旧数据根 → PATH → Windows 常见目录） |
| `download_proxy` | string | `""` | 显式下载代理，仅 http(s)，空=系统/环境变量（ADR 0024 P1；校验见 S0011） |
| `steamcmd_download_url` | string | `""` | SteamCMD 压缩包镜像，仅 http(s)，空=平台官方（ADR 0024 P1；校验见 S0011） |
| `github_username` | string | `""` | PR 用 |
| `github_token` | string | `""` | 迁移期兼容；成功写入 keyring 后由设置模块置空。迁移时间字段 `token_migrated_at` 随设置模块接线（ADR 0006 D3） |
| `github_update_check_enabled` | bool | true | 应用更新检查 |
| `github_update_check_interval_hours` | int | 24 | 检查间隔 |
| `text_editor_location` | string | `""` | 外部编辑器 |
| `text_editor_folder_arg` | string | `""` | 编辑器目录参数 |
| `text_editor_file_arg` | string | `""` | 编辑器文件参数 |
| `todds_path` | string | `""` | TODDS 可执行文件或安装目录（ADR 0024）；trim 后非空优先于自动识别且不静默回退；`PATCH` 校验 ≤ 2048 字符且禁 `\0\r\n`；空值走自动识别（随包目录 → 实例 `todds/` → `<数据根>/todds/` → 旧数据根 → Windows 常见安装目录 → PATH） |
| `todds_preset` | string | `"optimized"` | TODDS 预设：`optimized` / `custom`（`PATCH` 只接受这两个值；`clean` 由 `POST /api/todds/run { action: "clean" }` 强制使用） |
| `todds_custom_command` | string | `""` | 自定义命令（shell 风格分词）；`PATCH` trim、≤ 2048 字符、禁 `\0\r\n` |
| `todds_active_mods_target` | bool | true | `true` 只处理激活模组目录；`false` 处理当前实例的 `local_folder` 与 `workshop_folder` |
| `todds_dry_run` | bool | false | 传 `-v -dr` 试运行，不实际写盘 |
| `todds_overwrite` | bool | false | optimized 预设用 `-o` 覆盖已有 DDS，否则 `-on` |
| `auto_run_todds_before_launch` | bool | false | 启动前跑 TODDS |
| `auto_delete_orphaned_dds` | bool | false | 清理孤立 DDS |

### 3.6 外观与窗口

| 字段 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `enable_themes` | bool | true | 启用主题 |
| `theme_name` | string | `"RimPy"` | 当前主题 |
| `font_family` | string | `""`（跟随系统） | 字体 |
| `font_size` | int | 12 | 字号 |
| `main_window_launch_state` | string | `"maximized"` | 窗口状态 |
| `main_window_custom_width` / `_height` | int | 900 / 600 | 自定义尺寸（400–1600） |
| `settings_window_custom_width` / `_height` | int | 900 / 600 | 设置窗口尺寸 |

### 3.7 备份与更新

| 字段 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `backup_saves_on_launch` | bool | false | 启动时备份存档 |
| `last_backup_date` | string | `""` | 上次备份 |
| `auto_backup_retention_count` | int | 10 | 启动前存档备份保留份数（`-1` 全留、`0` 清空旧备份，校验范围 -1..=999） |
| `auto_backup_compression_count` | int | 10 | 压缩份数 |
| `steam_mods_update_check` | bool | false | 列表刷新后自动检查 Workshop 更新（ADR 0018）：写 `aux.db` 的 `external_time_created` / `external_time_updated`，需要合法 `steam_apikey` |
| `update_databases_on_startup` | bool | true | 启动时更新库 |
| `enable_backup_before_update` | bool | true | 更新前备份 |
| `max_backups` | int | 30 | 写入前备份保留上限（`backups/mods_config/` 按此轮转，1..=100；旧值不迁移，见 S0018） |

### 3.8 其他

| 字段 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `check_for_update_startup` | bool | true | 启动检查更新 |
| `debug_logging_enabled` | bool | false | 调试日志 |
| `watchdog_toggle` | bool | true | 文件监听 |
| `render_unity_rich_text` | bool | true | 富文本渲染 |
| `color_background_instead_of_text_toggle` | bool | true | 用背景色标记 |
| `include_mod_notes_in_mod_name_filter` | bool | false | 搜索含备注 |
| `show_save_comparison_indicators` | bool | true | 存档对比标记 |
| `clear_moves_dlc` | bool | false | 清除时同时停用 DLC：`true` 仅保留本体，`false` 保留本体 + 已安装 DLC（Python `_do_clear` 口径） |
| `auto_load_player_log_on_startup` | bool | false | 启动加载日志 |
| `enable_aux_db_behavior_editing` | bool | false | 允许编辑辅助库 |
| `aux_db_time_limit` | int | -1 | 辅助库清理阈值 |
| `rentry_auth_code` | string | `""` | rentry 上传 |

## 4. 实例字段

| 字段 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `name` | string | `"Default"` | 实例名 |
| `game_folder` | string | `""` | RimWorld 安装目录 |
| `config_folder` | string | `""` | 配置目录（含 `ModsConfig.xml`） |
| `local_folder` | string | `""` | 本地模组目录 |
| `workshop_folder` | string | `""` | Workshop 内容目录 |
| `run_args` | string | `""` | 启动参数 |
| `steamcmd_install_path` | string | `<home>/instances/Default` | SteamCMD 内容根目录（下载落盘到 `<它>/steamapps/workshop/content/294100/<pfid>`；必须为绝对路径，空值回落默认实例目录） |
| `steamcmd_auto_clear_depot_cache` | bool | true | 删除 SteamCMD 模组时清理 ACF 条目与 depotcache（ADR 0018 已接线） |
| `steamcmd_ignore` | bool | false | 忽略 SteamCMD（暂未接线） |
| `steam_client_integration` | bool | false | Steam 客户端集成：直启前写入 / 移除 `steam_appid.txt`（内容 `294100`，macOS 在 `.app` 上一级目录），并启用 Workshop 订阅 / 取消订阅 / 重新订阅门控；协议启动要求它与 `launch_via_steam_protocol` 同时为真 |
| `launch_via_steam_protocol` | bool | false | 用 `steam://` 启动 |
| `instance_folder_override` | string | `""` | 实例目录覆盖 |
| `initial_setup` | bool | true | 首次设置标记 |

**SteamCMD / TODDS 可执行文件**解析优先级（ADR 0024，见 S0011）：`riman serve --steamcmd <路径>` / `--todds <路径>`
或环境变量 `RIMAN_STEAMCMD` / `RIMAN_TODDS`（桌面壳读同一变量）注入 `AppState` > `settings.json` 的
`steamcmd_path` / `todds_path`（非空即用，不回退自动识别）> 自动识别。
SteamCMD 自动识别顺序：当前实例 `<实例目录>/steamcmd/` 与 `steamcmd_install_path[/steamcmd]` → 托管目录
`<数据根>/steamcmd/`（`Paths::steamcmd_dir()`）→ `<数据根>/instances/*/steamcmd/` → 旧版数据根实例 / 根 →
PATH → Windows 常见 Steam / SteamCMD 目录。TODDS 自动识别顺序：随包 `todds/` / `resources/todds/` → 当前实例
`todds/` 与 `steamcmd_install_path/todds/` → `<数据根>/todds/` → 旧版数据根实例 / 根 → Windows 常见 riman
与旧版安装目录 → PATH。每次解析现读当前 `settings.json`（读取失败退回默认设置继续探测；H12：状态端点不回显路径）。
托管安装走 `POST /api/steamcmd/install`，只写托管目录；未检测到 SteamCMD 时
`GET /api/steam/status` 的 `download = false`，下载入口禁用（ADR 0005 I1 / H19）；下载参数只用
`steamcmd_validate_downloads` / `steamcmd_delete_before_update`。TODDS 托管安装 / 更新走 `POST /api/todds/install`，只写 `<数据根>/todds/`（见 S0011），不修改 `todds_path`。

**启动自动填充**（`crates/server/src/instance.rs::bootstrap`，探测实现在 `crates/integrations/src/autodetect.rs`）：
当前实例的 4 个路径字段有空值且设置不是只读模式时，按平台探测 RimWorld 路径并写回 `settings.json`
（有改才写，写前备份；只读模式不写），**只填「字段为空且探测目录真实存在」的项**，不覆盖已有值：

- Windows：Steam 根取注册表 `HKLM\SOFTWARE\WOW6432Node\Valve\Steam`、`HKLM\SOFTWARE\Valve\Steam`
  的 `InstallPath`（`REG_SZ` / `REG_EXPAND_SZ`，后者展开环境变量），再兜底 `HKCU\Software\Valve\Steam`
  的 `SteamPath`（均要求 `<路径>\steam.exe` 存在；用 `reg query` 子进程读，不引入第三方 crate），
  回落 `C:\Program Files (x86)\Steam`、`C:\Program Files\Steam`，且候选根要含 `steamapps/` 或
  `config/libraryfolders.vdf`。读 `<Steam>/config/libraryfolders.vdf`（其次 `steamapps/libraryfolders.vdf`）
  找 `apps` 里有 `294100` 的库：游戏目录 `<库>/steamapps/common/RimWorld`（找不到回落
  `<Steam>/steamapps/common/RimWorld`）；创意工坊目录由游戏目录所在的 `steamapps` 推出
  （`<库>/steamapps/workshop/content/294100`，推不出回落 `<Steam>/steamapps/workshop/content/294100`）；
  配置目录 `%USERPROFILE%\AppData\LocalLow\Ludeon Studios\RimWorld by Ludeon Studios\Config`。
- Linux：Steam 根候选 `~/.steam/debian-installation`、`~/.steam/steam`、`~/.local/share/Steam`、
  Flatpak（`~/.var/app/com.valvesoftware.Steam/.local/share/Steam`）、Snap
  （`~/snap/steam/common/.local/share/Steam`），回落 `~/.steam/steam`；配置目录优先 Proton 前缀
  `<Steam>/steamapps/compatdata/294100/pfx/drive_c/users/steamuser/AppData/LocalLow/Ludeon Studios/RimWorld by Ludeon Studios/Config`
  （存在时），否则 `~/.config/unity3d/Ludeon Studios/RimWorld by Ludeon Studios/Config`。
- `local_folder` 一律是 `<game_folder>/Mods`；填入 `workshop_folder` 时与 Python 版一致一并打开
  `steam_client_integration` 与 `launch_via_steam_protocol`。

设置页的路径编辑走独立接口 `GET|PATCH /api/instance` 与 `POST /api/instance/autodetect`（不混进
`PATCH /api/settings`；校验口径与重新扫描行为见 S0006）。设置页「自动探测」按钮把探测到的非 null
路径写入表单草稿：**覆盖草稿已有值**（探测为 `null` 的字段保持原值），只改草稿、点「保存」才经
`PATCH /api/instance` 落盘；启动自动填充仍只填空字段、不覆盖已有值。设置页的自动探测 / 保存结果与操作失败（含「外部集成」分组）统一显示在底部状态栏（不弹浮层 toast）；状态栏成功带绿色对勾、失败带红叉。
`PATCH /api/settings` 的 P0 / P1 白名单字段
（排序 / 扫描 5 开关、`run_args`、`launch_via_steam_protocol`、`auto_run_todds_before_launch`、
`backup_saves_on_launch`、`auto_backup_retention_count`、`max_backups`、`clear_moves_dlc`、
`steamcmd_auto_clear_depot_cache`、`steam_client_integration`、`steam_mods_update_check`、`steamcmd_path` / `download_proxy` / `steamcmd_download_url` / `steamcmd_validate_downloads` / `steamcmd_delete_before_update`、`todds_path` / `todds_preset` / `todds_custom_command` / `todds_active_mods_target` / `todds_dry_run` / `todds_overwrite` / `auto_delete_orphaned_dds`、只写 `steam_apikey`，以及 20 个 `external_*` 字段）的落盘位置与校验
见 S0006；SteamCMD 全局字段、7 个 TODDS 字段与 `steam_apikey` 写顶层全局设置（`SettingsSummary` / `PATCH` 同名字段，校验见 S0011；`steam_apikey` 只写不回显），`run_args` / `launch_via_steam_protocol` / `steam_client_integration` / `steamcmd_auto_clear_depot_cache` 写当前活动实例（无当前实例且值非默认时 `409`），`steam_mods_update_check` 写顶层全局设置。设置页「数据库来源」分组用五张卡编辑 20 个外部字段（来源下拉四选一，按来源显示 URL / Git 仓库 / 本地文件路径输入；`Disabled` 只显示说明），保存走同一 `PATCH /api/settings`。

运行时切换当前实例走 `GET /api/instances` 与 `POST /api/instances/switch`（ADR 0011）：切换只改
`current_instance` / `current_instance_path`（走 `SettingsStore::save_with_backup`，备份落 `backups/settings/`）
并按目标实例重扫模组与 `ModsConfig.xml`；不复制 / 删除实例目录，也不写 `ModsConfig.xml`。

### 4.1 实例生命周期

实例生命周期端点、受管归档格式、保护规则与设置页分组见 S0015。

## 5. 模组来源与优先级

`ModType`：`Local`、`SteamWorkshop`、`SteamCmd`、`Ludeon`、`Git`、`Unknown`。
同一 packageId 出现多份时按顺序取第一个匹配来源：

| 场景 | 优先级（高 → 低） |
|---|---|
| 裸 packageId | `Ludeon` → `Local` → `SteamCmd` → `Git` → `SteamWorkshop` |
| 带 `_steam` 后缀 | `SteamWorkshop` → `Local` → `SteamCmd` → `Git` |

`ModsConfig.xml` 只记录 packageId，因此同一 id 的多份副本必须在列表构建阶段解析为唯一路径。
读取匹配不区分大小写；写回（`apply` / `export`）时 `activeMods` 条目统一写规范小写 packageId
（`PackageId::key()`；RimWorld 自身保存格式如此，混合大小写会被游戏再追加一套本体 / DLC）。

## 6. 设置读写与迁移

**写入管线**（`crates/core/src/settings/mod.rs`）：内存里持有「原始 JSON 映射 + 强类型视图」，
保存时在原始映射上覆写已知字段，未知字段与键序原样保留；输出 4 空格缩进 + 末尾换行，走
`fs::atomic_write`（同目录临时文件 + rename，不留 `.tmp`）。

**加载判定**：

| 磁盘状态 | 行为 | 状态 |
|---|---|---|
| 文件不存在 | 写入默认文档 | `Created` |
| 已是当前版本、语义未变 | 不写盘、不备份（幂等） | `Unchanged` |
| 旧版本且语义未变 | 只改写 `schema_version`，跳过备份 | `Migrated` |
| 旧版本且语义变化 | 先备份再原子写 | `Migrated` |
| 类型不符的字段 | 运行时用默认值，磁盘原值不动 | `Normalized` |
| 备份或写入失败 | 继续用内存值，标记只读 | `Normalized` + `read_only` |
| JSON 损坏 / 未来的 `schema_version` | 报错，绝不改文件 | 加载失败 |

`read_only` 里带 `reason`、`settings_file`、`backup_dir`，供 UI 展示「设置无法保存」的横幅。

**备份**：`backups/settings/settings-<unix 秒>.json`，同秒冲突追加 `-1`、`-2`；只保留最近
10 份，且只清理本前缀，不动 Python 版留下的 `settings.json.backup`。

**数据根与旧数据迁移**（ADR 0014、ADR 0033）：

- 启动三态：新根已初始化 → 正常启动；新根未初始化且旧根（含旧 Rust 根与 Python 目录）有 `settings.json` →
  `migration_required`（不写盘、不建目录、不取实例锁，只读探测）；都无 → 全新安装，按默认值创建新根。
- 迁移采用只读复制：先在同文件系统兄弟目录 `<home>/.riman.migrating/` 暂存，校验文件数与字节数后
  原子 rename；旧根不修改、不删除。迁移锁为 `<home>/.riman.migrate.lock`；Unix 上新根目录权限 `0700`。
- 支持 `full`（默认，除 `cache/`、`logs/`、`browser/`、`instances.lock`、`*.tmp` 与符号链接外全部复制）
  与 `config`（仅 `settings.json`、`ui-prefs.json`、`dbs/`、`modlists/`、`themes/`、`backups/settings/`）。
- 路径改写仅针对「值位于旧根下」的字段：`current_instance_path`、各实例 `steamcmd_install_path` /
  `instance_folder_override`，以及 `_metadata_source` 为 `Configured file path` 时的
  `external_*_file_path`；游戏目录四字段不改。`config` 模式也把工作空间路径改到新根，避免再向旧根写入。
- 成功后写 `<新根>/migration.json`：`schema_version`、`migrated_at`（UTC RFC 3339）、`source_root`、
  `target_root`、`mode`、`files`、`bytes`、`rewritten`、`warnings`。目标根已初始化或非空时拒绝迁移。
- CLI：`riman data migrate --from <DIR> [--mode full|config] [--dry-run] [--yes]`、`riman data status`；
  `migration_required` 时其余子命令退出码 `4` 并提示迁移命令（`riman version` 与 `riman data` 除外）。
- HTTP：迁移态仅开放 `/api/settings/health`、`/api/events`、`POST /api/data/migrate`（严格
  `{ "mode": "full" | "config" }`）与 `POST /api/data/initialize`（跳过旧数据、写默认设置）；其余受保护端点
  返回 `409 conflict`。迁移过程经 SSE 推 `migration_progress`（`scanning` / `copying` / `rewriting` /
  `verifying` / `committing` / `done` / `failed`，含 `copied_bytes` / `total_bytes` / `files_done` /
  `files_total` 与可选 `error`）。桌面端迁移态显示全屏向导。
- 回滚：停用新版 → 删除或改名 `~/.riman`（或设 `RIMAN_HOME=<旧根>` 启动）；旧根始终完整可用。

**迁移**（`settings/migrate.rs`，当前只有 0→1）：

- 旧版扁平字段（顶层 `game_folder` / `config_folder` / `local_folder` / `workshop_folder` /
  `run_args`）生成一个 `Default` 实例；旧字段保留不删，便于回滚。
- 顶层 `steamcmd_install_path` **不**搬进实例：旧版它是父目录（下含 `SteamCMD/`、`steam/`），
  实例的 `steamcmd_install_path` 是具体实例目录，语义不同。
- `run_args` 归一化为字符串：`""`、`[]`、`["-a,-b"]`、`["-a","-b"]` 都接受，按 Python 版
  `_migrate_run_args_value` 的规则合并去重。
- `current_instance_path` 指向不存在的实例时，回落 `Default` 或第一个实例；为空时取
  `instance_folder_override`，否则 `<root>/instances/<name>`。
- 迁移函数是纯函数、可重复执行；每次加载都跑一遍，用来吸收手改坏的配置。

**命令行**：`riman settings export --file <路径>` 导出一份归一化后的完整文档（含
`schema_version`）；`riman settings import --file <路径>` 先备份当前设置再导入，未知字段保留。
两者都尊重 `--data-dir` 与环境变量优先级。`riman build-db` 的输出位置、覆盖 / 合并与 key 回退见 S0004 §1.2。

**HTTP**：`GET /api/settings/health`（需 token）返回 `schema_version`、`status`
（`created` / `unchanged` / `migrated` / `normalized` / `error` / `migration_required`）、`read_only`、`reason`、
`settings_file`、`backup_dir`、`warnings`，以及 ADR 0014 新增的 `data_root`、`root_source`
（`env` / `dev` / `default` / `fallback`）、`migration_required`、`legacy_roots`、可选 `pending_legacy` /
`legacy_stats { files, bytes }`。载荷在启动时读一次，之后不随文件变化（迁移 / 初始化完成后重新装配）；读取失败
也返回 `200`，由 `status = "error"` 与 `reason` 表达，启动不被坏配置阻断。迁移态下该端点仍开放并返回
`status = "migration_required"`、`schema_version = 0`、`read_only = true`。

## 7. 边界

- `settings.json` 中未知字段原样保留；删除字段必须走 ADR。
- 路径一律 `PathBuf`，不做字符串拼接；Windows 反斜杠在 JSON 中逐字保留。
- `RIMAN_DEV=1` 时数据根为仓库下 `./data`，已被 `.gitignore` 忽略。
- 默认根与显式覆盖的解析顺序以 `crates/core/src/paths.rs` 为准；平台旧目录只读探测，不做自动迁移。