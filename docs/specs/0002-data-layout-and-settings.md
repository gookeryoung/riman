# S0002 数据目录、配置与环境变量

规格编号：S0002
来源代码：`crates/core/src/paths.rs`、`crates/core/src/settings/mod.rs`、`crates/core/src/instances/mod.rs`（规划中）；对照 Python 版 `app/utils/app_info.py`、`app/models/settings.py`、`app/models/instance.py`
最后核对：2026-12-15（规划态）
相关 ADR：ADR 0008、ADR 0004、ADR 0005
相关约束：H10、H9、H13

## 1. 目录

数据根目录（`RIMSORT_HOME` 可覆盖）：

| 平台 | 默认路径 |
|---|---|
| Windows | `%APPDATA%\RimSort` |
| Linux | `~/.local/share/RimSort` |
| macOS | `~/Library/Application Support/RimSort` |

| 相对路径 | 内容 | 由谁写 |
|---|---|---|
| `settings.json` | 全局设置 | 设置模块 |
| `dbs/steamDB.json` | Steam Workshop 库 | DB Builder / 库更新 |
| `dbs/communityRules.json` | 社区规则库 | 库更新 |
| `dbs/userRules.json` | 用户规则 | 规则编辑器 |
| `dbs/ignore.json` | 忽略列表 | 用户操作 |
| `dbs/ModIdsToFix.xml` | 免版本警告名单 | 库更新 |
| `dbs/UseThisInstead/replacements.json.gz` | 替换建议 | 库更新 |
| `dbs/rimworld-versions/rimworld_versions.json` | 游戏版本清单 | 库更新 |
| `dbs/aux.db` | 辅助 SQLite | 颜色 / 标签 / 备注 |
| `modlists/` | 保存的模组列表（`*.json` / `*.rkw` 等用户文件） | 用户操作 |
| `themes/` | 用户主题 | 用户操作 |
| `backups/settings/` | 设置备份（保留 10 份） | 迁移与备份 |
| `backups/saves/` | 存档备份 | 备份功能 |
| `backups/rimsort_installation/` | 安装目录备份 | 更新前备份 |
| `instances/<名字>/` | 实例工作区 | 实例管理 |
| `cache/steam/` | WebAPI 缓存 | 集成层 |
| `<platform-log-dir>/` | 日志：Windows 在 `%LOCALAPPDATA%\RimSort\Logs`，Linux / macOS 走平台日志目录 | 运行时 |

## 2. 环境变量

| 变量 | 作用 | 优先级 |
|---|---|---|
| `RIMSORT_HOME` | 覆盖数据根目录 | 最高 |
| `RIMSORT_DEV` | `1` 时使用 `./data` 作为数据根，隔离开发数据 | 高于默认目录 |
| `RIMSORT_PORT` | 仅 `rimsort serve` 生效，指定端口（默认 0） | 高于配置 |
| `RIMSORT_GITHUB_TOKEN` | GitHub token（CI / 高级用户） | 高于 keyring |
| `RUST_LOG` | 日志过滤（`tracing` 语法） | 运行时 |

优先级总则：CLI 参数 > 环境变量 > `settings.json` > 内置默认。

## 3. settings.json 字段（首版保留全部旧字段）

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

每组含 `_metadata_source`（`Configured URL` / `Configured Path` / `Git Repository`）、`_file_path`、`_repo`、`_url`。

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
| `steam_apikey` | string | `""` | 32 位十六进制；UI 掩码 |
| `steamcmd_validate_downloads` | bool | true | 下载后校验 |
| `steamcmd_delete_before_update` | bool | false | 更新前删除旧内容 |
| `github_username` | string | `""` | PR 用 |
| `github_token` | string | `""` | 迁移到 keyring 后置空 |
| `github_update_check_enabled` | bool | true | 应用更新检查 |
| `github_update_check_interval_hours` | int | 24 | 检查间隔 |
| `text_editor_location` | string | `""` | 外部编辑器 |
| `text_editor_folder_arg` | string | `""` | 编辑器目录参数 |
| `text_editor_file_arg` | string | `""` | 编辑器文件参数 |
| `todds_preset` | string | `"optimized"` | TODDS 预设 |
| `todds_custom_command` | string | `""` | 自定义命令 |
| `auto_run_todds_before_launch` | bool | false | 启动前跑 TODDS |
| `auto_delete_orphaned_dds` | bool | false | 清理孤立 DDS |

### 3.6 外观与窗口

| 字段 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `enable_themes` | bool | true | 启用主题 |
| `theme_name` | string | `"RimPy"` | 当前主题 |
| `font_family` | string | 系统 | 字体 |
| `font_size` | int | 12 | 字号 |
| `main_window_launch_state` | string | `"maximized"` | 窗口状态 |
| `main_window_custom_width` / `_height` | int | 900 / 600 | 自定义尺寸（400–1600） |
| `settings_window_custom_width` / `_height` | int | 900 / 600 | 设置窗口尺寸 |

### 3.7 备份与更新

| 字段 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `backup_saves_on_launch` | bool | false | 启动时备份存档 |
| `last_backup_date` | string | `""` | 上次备份 |
| `auto_backup_retention_count` | int | 10 | 保留份数 |
| `auto_backup_compression_count` | int | 10 | 压缩份数 |
| `steam_mods_update_check` | bool | false | 检查 workshop 更新 |
| `update_databases_on_startup` | bool | true | 启动时更新库 |
| `enable_backup_before_update` | bool | true | 更新前备份 |
| `max_backups` | int | 3 | 应用备份上限 |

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
| `clear_moves_dlc` | bool | false | 清空时移动 DLC |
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
| `steamcmd_install_path` | string | `<home>/instances/Default` | SteamCMD 内容目录 |
| `steamcmd_auto_clear_depot_cache` | bool | true | 自动清理 depot 缓存 |
| `steamcmd_ignore` | bool | false | 忽略 SteamCMD |
| `steam_client_integration` | bool | false | Steam 客户端集成 |
| `launch_via_steam_protocol` | bool | false | 用 `steam://` 启动 |
| `instance_folder_override` | string | `""` | 实例目录覆盖 |
| `initial_setup` | bool | true | 首次设置标记 |

## 5. 模组来源与优先级

`ModType`：`Local`、`SteamWorkshop`、`SteamCmd`、`Ludeon`、`Git`、`Unknown`。
同一 packageId 出现多份时按顺序取第一个匹配来源：

| 场景 | 优先级（高 → 低） |
|---|---|
| 裸 packageId | `Ludeon` → `Local` → `SteamCmd` → `Git` → `SteamWorkshop` |
| 带 `_steam` 后缀 | `SteamWorkshop` → `Local` → `SteamCmd` → `Git` |

`ModsConfig.xml` 只记录 packageId，因此同一 id 的多份副本必须在列表构建阶段解析为唯一路径。

## 6. 边界

- `settings.json` 中未知字段原样保留；删除字段必须走 ADR。
- 路径一律 `PathBuf`，不做字符串拼接；Windows 反斜杠在 JSON 中逐字保留。
- `RIMSORT_DEV=1` 时数据根为仓库下 `./data`，已被 `.gitignore` 忽略。