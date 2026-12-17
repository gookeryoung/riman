# ADR 0012: RimSort 功能对齐总纲与第 1 批

Status: Accepted
Date: 2026-12-16
Related: ADR 0001、ADR 0005、ADR 0007、ADR 0010、ADR 0011、`docs/specs/0005-migration-roadmap.md`；`crates/server/src/api.rs`、`crates/server/src/settings.rs`、`crates/core/src/aux_db/mod.rs`、`crates/integrations/src/steam/launch.rs`、`crates/core/src/sort/compile.rs`

## 背景

rimsort-rs 的 P0–P3 已落地：扫描、排序、`ModsConfig.xml` 写回、规则读写、五个库的状态展示、Rentry / SteamCMD / Git 安装、TODDS 手动运行与五页界面均可用（`docs/specs/0005-migration-roadmap.md` 交付物清单）。但与原版 RimSort（`F:\StudyCodes\RimSort`，`feat-opt` 分支，v1.10.1 基线 + 性能补丁）相比，当前差距主要不在领域算法，而在「底层已有、端点或界面未接」以及外围工具页缺失：

- 列表：`crates/server/src/mods_view.rs:330` 的 `warnings` 恒为空；`crates/core/src/aux_db/mod.rs:282,286,290,391` 已能写颜色 / 备注 / 忽略警告 / 标签，但 server 没有写入端点，界面只能读 `aux.db`。
- 排序：`crates/server/src/api.rs:494` 调 `Sorter::new(...).with_algorithm(...).with_community_rules(...).with_user_rules()` 时未传 `SortOptions`，`crates/server/src/instance.rs:295` 扫描用 `ScanOptions::default()`，设置里的 5 个排序 / 扫描开关只在 schema 中存在；`crates/server/src/api.rs:506,529` 只把警告数量写进任务文案，前端拿不到明细。
- 设置：`crates/server/src/settings.rs:25,32` 的 `SettingsSummary` 只有 6 个摘要字段，`settings.json` 其余字段没有编辑入口。
- 启动：`crates/integrations/src/steam/launch.rs:14,24` 已有 Steam 协议启动，`crates/core/src/instances/executable.rs` 已有游戏目录校验，但 `crates/server/src/lib.rs:55-109` 的路由表里没有 launch 端点，界面没有 Run 按钮。
- 规则与数据库：`crates/server/src/api.rs:937` 的 `parse_db_key` 只认 steam / community / user；`use_this_instead`、`no_version_warning`、`rimworld_versions` 在 `collect_db_statuses`（`api.rs:785`）里只统计条目数，规则编辑器未编辑 `incompatibleWith` 与 comment，DB Builder / Compare / Merge 只在 CLI。
- 外围工具：原版 `app/views/acf_log_reader.py`、`file_search_dialog.py`、`troubleshooting_dialog.py`、`settings_dialog.py` 的多数能力尚未进入 Rust 版；实例只支持列表与切换（ADR 0011），创建 / 克隆 / 备份 / 恢复 / 删除仍缺。

`docs/specs/0005-migration-roadmap.md` 的 P4「扩展能力」把上述内容压在一个阶段里，粒度过粗，无法逐项验收。用户已在 2026-12-16 的方案讨论中确认按「日常主链路 → 规则与数据库 → 日志与排查 → 外部集成 → 实例与设置收口」分五批对齐；本 ADR 记录总纲、边界、第 1 批契约与全部批次的验收标准。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 对齐基准与完成定义 | 以 `F:\StudyCodes\RimSort` 当前 `feat-opt` 分支为行为基线；对齐指相同输入下数据结果一致（排序顺序、`ModsConfig.xml`、`aux.db`、规则 / 数据库文件）且用户能在 Rust 版完成同样的操作，不逐像素、逐窗口复刻 Qt；原版界面作为功能清单来源，交互形态按 ADR 0010 的单窗五页壳重排 | Python 版既是对齐目标也是 golden 语料来源（ADR 0003 / ADR 0004 的既有做法）；rimsort-rs 的 UI 已确定不复制 Qt 多窗口结构 | 逐像素复刻 Qt 界面（要维护两套窗口 / 信号槽结构，违背 ADR 0010）；只对齐排序核心、不补齐日常功能（用户仍需回到 Python 版才能完成导出、排查等操作） | `docs/adr/0010-sidebar-main-layout.md`、`docs/specs/0005-migration-roadmap.md` |
| D2 | 分批方式与决策流程 | 分 5 批、6 期（P0–P5）：第 1 批日常闭环拆成 P0（排序 / 扫描选项与警告回传、aux 编辑）与 P1（启动、备份、导入导出、设置扩面）；第 2 批规则与数据库（P2）；第 3 批日志 / 搜索 / 排查（P3）；第 4 批 Steam / Git / GitHub / TODDS（P4）；第 5 批实例、设置与发布收口（P5）。P2–P5 若新增对外 HTTP 面、配置字段或持久化格式，动工前另开编号递增的子 ADR；本 ADR 只锁第 1 批的对外契约 | S0005 的 P4 粒度过粗；先做高频闭环且底层已备的能力，投入产出比最高；S2 规则要求 API / 配置变更先评审 | 按原版模块逐文件平铺移植（并行面大、每项都是半成品）；先做 ACF / 文件搜索 / 排查等外围工具（用户仍不能完成「排序 → 写回 → 启动」） | 本文件、`docs/specs/0005-migration-roadmap.md` |
| D3 | 页面归属与导航 | 保持 ADR 0010 的五个一级页（模组 / 规则 / 数据库 / 日志 / 设置），不新增一级导航：ACF Log Reader、File Search、Troubleshooting 作为「日志」页内的二级标签；DB Builder / Compare / Merge 作为「数据库」页内的子视图；规则与设置类操作留在各自页面；确实拥挤时另提 ADR 评审第六页 | ADR 0010 的侧栏 + 五页布局已经落地；二级标签复用现有页壳与状态栏，不挤压 760 宽度下的导航 | 新增「工具」一级页（改动 ADR 0010、导航变 6 项、窄屏更挤）；照搬原版 5 个独立顶层 tab（与现有信息架构重复，且规则编辑器 / 设置已在独立页） | `apps/desktop/src/components/NavRail.svelte`、`apps/desktop/src/components/pages/LogPage.svelte`、`apps/desktop/src/components/pages/DatabasePage.svelte` |
| D4 | 复用边界 | 优先给既有模块接线，不重写领域逻辑：aux 编辑调 `core::aux_db`；启动调 `integrations::steam::launch` 与 `core::instances::executable`；排序 / 扫描选项用 `core::sort::SortOptions` / `mods::ScanOptions`；DB Builder / Compare / Merge 用 `core::db::{builder,merge,verify}`；Git 拉取用 `integrations::git::sync_repository`；ACF 用 `integrations::steam::acf`；应用更新用 `integrations::update`。缺口只补领域层方法，server 仅做协议与装配 | 这些模块已有实现与测试（如 `crates/core/src/aux_db/mod.rs` 的写入方法、`crates/integrations/src/steam/launch.rs` 的 `launch_game`、`crates/core/src/db/` 的构建 / 合并 / 校验）；H4 / H5 要求领域规则不落到 server 或前端 | 为每个功能在 `crates/server` 重写业务逻辑（破坏分层与可单测性）；前端直接读文件 / 调外部程序（绕过路径隔离与只读护栏） | `crates/core/src/aux_db/mod.rs`、`crates/core/src/sort/compile.rs`、`crates/core/src/mods/scan.rs`、`crates/integrations/src/steam/launch.rs`、`crates/core/src/instances/executable.rs`、`crates/core/src/db/` |
| D5 | 平台、语言与可选能力 | 默认以 Windows 作为首发对齐平台，Linux 维持 CI 与桌面壳验证，macOS 不列为验收前置；界面语言 zh / en 先行，其余语言按现有 fallback 兜底；Steamworks 订阅 / DLC 能力保持 `steamworks` 可选 feature，不进入默认发行包；破坏性排查与实例操作一律二次确认并先备份 | ADR 0005 P2 已记录 `steam_api64.dll` 的体积与许可约束；现有 i18n 只有 zh / en；H1 要求安装包 ≤ 25 MB | 首个对齐版本默认启用 Steamworks（增加 DLL、许可声明与打包分支）；同时补齐原版全部语言包（翻译维护成本高，先保证 zh / en 的完成度） | `apps/desktop/src/lib/i18n/`、`crates/integrations/src/steam/steamworks.rs`、`scripts/package.mjs` |
| D6 | 第 1 批（P0）的排序与 aux 契约 | ① `settings.json` 的 `use_moddependencies_as_loadTheseBefore`、`use_alternative_package_ids_as_satisfying_dependencies`、`prefer_versioned_about_tags`、`case_insensitive_about_xml_lookup`、`check_dependencies_on_sort` 接入 `SortOptions` / `ScanOptions`；`Task` 增加可选 `detail`（JSON，空则省略），排序任务成功时写入脱敏后的 `SortWarnings` 视图（缺失依赖、不兼容对、无效模组按 `path_hash`、未知路径只回数量、被忽略推断边数量），前端据此弹警告面板。② 新增 `PATCH /api/mods/{id}/aux`：body 可含 `color`（`#rrggbb` 或 `null`）、`tags`（字符串数组，去重去空白）、`notes`（字符串）、`ignore_warnings`（布尔），成功返回 200 与更新后的 `ModDetail`，未知 id 404、非法值 400、设置只读 409 | 5 个选项的语义已在 `crates/core/src/sort/compile.rs` 与 `crates/core/src/mods/scan.rs` 实现并有单测；`Task` 目前只有 `message` 字符串，扩一个可选 `detail` 比新增轮询端点更贴近任务模型；aux 写入方法齐备，单独 PATCH 比多个按字段端点更少请求与竞态 | 新增独立 `/api/sort/warnings` 端点（多一次轮询且与任务状态割裂）；按字段拆 `/api/mods/{id}/color`、`/tags` 等端点（端点膨胀、部分更新易不一致）；前端直接改 `settings.json` 或 `aux.db`（绕过备份、只读降级与校验） | `crates/server/src/settings.rs`、`crates/server/src/api.rs`、`crates/server/src/task.rs`、`crates/server/src/state.rs`、`crates/core/src/sort/compile.rs`、`crates/core/src/mods/scan.rs`、`crates/core/src/aux_db/mod.rs`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/components/DetailDrawer.svelte` |
| D7 | 第 1 批（P1）的启动、导入导出与设置契约 | ① 新增 `POST /api/launch`（无 body，返回 202 + `TaskRef`，任务类型 `launch`）：按当前实例的 `launch_via_steam_protocol` 选择 Steam 协议或直启游戏目录可执行文件，透传 `run_args`；启动前按设置执行 TODDS（`auto_run_todds_before_launch`）与存档备份（`backup_saves_on_launch` / `auto_backup_retention_count`）；设置只读时 409；顶栏增加 Run。② 新增 `POST /api/mods/import`（body `{ format: "modsconfig" 或 "save", content: string }`）与 `GET /api/mods/export`（返回当前激活顺序的 ModsConfig XML 文本）；导入只替换内存激活列表与顺序、不写盘，仍需用户点保存；剪贴板导出复用 export 文本。③ `SettingsSummary` 保留现有 6 个字段，新增与 `settings.json` 同名且经白名单校验的常用字段：上述 5 个排序 / 扫描开关加上 `run_args`、`launch_via_steam_protocol`、`auto_run_todds_before_launch`、`backup_saves_on_launch`、`auto_backup_retention_count`、`max_backups`、`clear_moves_dlc`；设置页按「排序 / 启动 / 备份」分组展示 | 启动模块、实例可执行文件校验、`ModsConfig` 读写、`Settings` 字段与 TODDS runner 均已存在；导入沿用 Rentry 导入「只改内存、保存才写盘」的语义；保持现有 6 个字段不破坏前端契约与 mock | 把启动写成前端 `window.open(steam://…)` 或前端直接 exec 游戏（绕过 server 的任务状态、只读护栏与 TODDS / 备份顺序）；导入接口直接写 `ModsConfig.xml`（用户无法先检查导入结果）；把 `/api/settings` 整体改成分域嵌套对象（破坏现有 6 字段契约与前端测试） | `crates/integrations/src/steam/launch.rs`、`crates/core/src/instances/executable.rs`、`crates/core/src/mods/mods_config.rs`、`crates/server/src/api.rs`、`crates/server/src/settings.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/ShellHeader.svelte`、`apps/desktop/src/components/pages/SettingsPage.svelte` |

门禁：`Proposed` → `Accepted` 前本表不得有「待定」。

## 不变量

- **I1 行为对齐以 Python 原版为裁判**：每批涉及的数据输出（排序顺序、`ModsConfig.xml`、`aux.db`、规则与数据库文件）在相同输入上与 `F:\StudyCodes\RimSort`（`feat-opt`）一致；任何有意差异必须写入对应 ADR 的「边界与例外」并附测试，不允许静默偏差。
- **I2 新开关默认不改变既有结果**：未改动设置时，现有排序、扫描、数据库与写回行为保持不变；新增设置项的默认值与 `crates/core/src/settings/mod.rs` 及 Python `Settings` 的默认值逐项一致（如 `use_moddependencies_as_loadTheseBefore=false`、`use_alternative_package_ids_as_satisfying_dependencies=true`、`prefer_versioned_about_tags=true`、`check_dependencies_on_sort=true`）。
- **I3 写前有备份、破坏性操作可回退**：凡修改 `ModsConfig.xml`、`settings.json`、规则库、数据库文件或实例目录的操作，写前按既有目录备份到 `backups/`，失败不得留下半写文件；破坏性操作（重置配置、清理缓存、删除实例等）必须二次确认。
- **I4 前端不接触模组真实路径**：模组列表、排序警告、文件搜索结果只使用 `path_hash` 或不透明 token；打开目录 / 文件由 server 代调；`Task.detail` 中的无效模组、未知激活路径等条目也必须先映射为 `path_hash` 或只回数量，不得回传绝对路径。
- **I5 分层不破**：领域规则只在 `crates/core`，网络与子进程只在 `crates/integrations`，`crates/server` 只做协议与装配；不得为对齐功能在 server 或前端复制领域逻辑。

## 方案

### 对齐范围、批次与验收标准

五批对应 P0–P5 期；每批完成后更新本 ADR 的「落地状态」表并附测试命令与提交。后续批次若引入新端点或新配置字段，按 D2 另开子 ADR，不在本文件中预锁未定契约。

| 批次 / 期 | 范围 | 退出 / 验收标准 |
|---|---|---|
| 第 1 批（P0） | 排序 / 扫描 5 个选项接线；`Task.detail` 回传脱敏后的 `SortWarnings`；前端警告面板；`PATCH /api/mods/{id}/aux` 与详情抽屉编辑 | 5 个开关两态与 Python golden 对照一致；缺失依赖 / 不兼容 / 无效模组 / 未知路径 / 被忽略推断边与 Python 结果一致；`make check` 绿 |
| 第 1 批（P1） | `POST /api/launch`（协议 / 直启、`run_args`、启动前 TODDS、存档备份）；`max_backups` 轮转与 `clear_moves_dlc`；XML / 剪贴板 / `.rws` 导入导出；常用设置摘要字段扩面 | 不依赖 CLI 或 Python 完成「扫描 → 编辑 → 排序 → 警告 → 写回 → 启动」；Rust 写 aux 后 Python 可读；ModsConfig XML round-trip 与 `.rws` 样本通过；`make check`、`make ui`、`npm test` 绿 |
| 第 2 批（P2） | 规则编辑器补 `incompatibleWith` 与 comment；三个辅助库加载 / 更新 / 校验并参与列表提示；DB Builder / Compare / Merge 接入数据库页；元数据源设置 | 规则 round-trip 保留未知字段；五个库可更新 / 校验并与 Python 版互读；DB Builder 在 fixture / mock server 上成功，有进度与取消；`make check` 绿 |
| 第 3 批（P3） | ACF Log Reader、File Search、Player.log 监视 / 书签 / 模组过滤、Troubleshooting（均置于日志页二级标签） | ACF 解析与 Python 对同一样本一致；文件搜索有结果上限、跳过二进制、用 token 打开；Player.log 新能力可用；排查动作有确认与备份；`make check`、`make ui` 绿 |
| 第 4 批（P4） | Workshop 更新检查与更新面板、Steam 其余（浏览器最小版、验证文件、订阅界面）、Git / GitHub 生命周期、zip 安装、TODDS 全量、应用更新 | 外部在线冒烟通过（Steam API key、SteamCMD、GitHub token）；离线 / 限流可降级不崩；`steamworks` 仍不默认打包；`make check` 绿 |
| 第 5 批（P5） | 实例创建 / 克隆 / 备份 / 恢复 / 删除；九组设置页完整化；分隔线、翻译状态、存档对比等长尾；发布收口 | S0005 验收矩阵 #17 手工清单通过；2000+ 真实模组「排序 → 保存 → 进游戏」验证；NSIS / 便携 zip / deb 产物冒烟；README 与 S0005 状态同步 |

### 第 1 批接口与数据流

1. **排序 / 扫描选项与警告回传（P0）**
   - `SettingsSummary` / `SettingsPatch` 增加 5 个与 `settings.json` 同名的布尔字段；`AppState` 保存排序设置快照，`run_sort` 构造 `SortOptions { use_moddependencies_as_load_these_before, use_alternative_package_ids_as_satisfying_dependencies }` 并调用已有的 `.with_options(...)`；`instance.rs` 扫描时用 `ScanOptions { about: AboutOptions { prefer_versioned: prefer_versioned_about_tags }, case_insensitive_about: case_insensitive_about_xml_lookup }` 替代 `ScanOptions::default()`。
   - `crates/server/src/task.rs` 的 `Task` 增加 `#[serde(skip_serializing_if = "Option::is_none")] pub detail: Option<serde_json::Value>`；`run_sort` 成功时把 `SortWarnings` 转成只含 packageId / name / path_hash / 数量的 `detail`，任务文案仍为人类可读摘要；前端订阅任务完成事件后展示警告对话框（缺失依赖、不兼容对、无效模组、未知路径数量、被忽略推断边数量）。
   - `check_dependencies_on_sort=false` 时仍完成排序，但不弹缺失依赖警告（与 Python 行为一致）。
2. **aux 元数据编辑（P0）**
   - `PATCH /api/mods/{id}/aux` 先按 `path_hash` 查 `ListedMod`，通过 `paths_for` / 既有映射找到模组路径后调用 `AuxStore::open` 的 `set_color` / `set_notes` / `replace_tags` / `set_ignore_warnings`；`AuxStore` 路径沿用 `dbs/aux.db`。
   - 校验：颜色只接受 `#rrggbb` 或 `null`；标签去首尾空白、去空、去重；未知字段 400；设置只读 409；写入成功后 invalidate 列表缓存并返回 `ModDetail`（同 `/api/mods/{path_hash}` 的响应结构），前端详情抽屉更新本地状态与列表行。
3. **启动游戏（P1）**
   - `POST /api/launch` 创建 `launch` 任务：读当前实例与设置 → 若 `backup_saves_on_launch`，把存档目录复制到 `backups/saves/<timestamp>/` 并按 `auto_backup_retention_count` 清理旧备份 → 若 `auto_run_todds_before_launch`，调用既有 TODDS runner（失败不阻断启动，任务 detail 记录失败原因）→ `launch_via_steam_protocol` 为真时调 `integrations::steam::launch::launch_game(294100, run_args)`，否则在 integrations 补一个直启函数（校验 `has_rimworld_executable` 后启动平台可执行文件并传入 `run_args`）。任务失败时 `message` 给用户可读原因；不记录任何路径到日志。
   - 顶栏 Run 按钮放在「保存」旁，任务运行中禁用，完成 / 失败弹 toast；`?mock=1` 提供对应 mock 行为。
4. **导入导出（P1）**
   - `POST /api/mods/import`：`format="modsconfig"` 走 `ModsConfig::from_str`（或现有解析入口），`format="save"` 走新增的 `.rws` 模组列表解析（core 新增 parser + fixture 测试）；按 packageId 匹配当前扫描结果，产出 `active / inactive / missing / skipped` 摘要并替换内存激活顺序，不写 `ModsConfig.xml`。
   - `GET /api/mods/export`：按当前激活顺序生成 `ModsConfig.xml` 文本（复用 `ModsConfig` 序列化，不改写文件）；前端提供复制到剪贴板与下载 `.xml` 两个动作。工坊合集导入入口从设置页的整合卡片复制到模组页导入菜单，后端接口不变。
5. **保存 / 清除语义与设置页（P1）**
   - `apply_sort` 写回时按 `max_backups` 保留最近 N 份备份（沿用 `backups/mods_config`，超出删除最旧）；「清除」在 `clear_moves_dlc=true` 时只保留本体（DLC 也移出活动列表），`false` 时保留本体与已安装 DLC，和 Python 的 `package_ids_to_keep_active` 口径一致（Python `main_content_panel.py:960`）。
   - 设置页新增「排序 / 启动 / 备份」分组：`use_moddependencies_as_loadTheseBefore`、`use_alternative_package_ids_as_satisfying_dependencies`、`prefer_versioned_about_tags`、`case_insensitive_about_xml_lookup`、`check_dependencies_on_sort`、`run_args`、`launch_via_steam_protocol`、`auto_run_todds_before_launch`、`backup_saves_on_launch`、`auto_backup_retention_count`、`max_backups`、`clear_moves_dlc`；全部走 `PATCH /api/settings` 白名单与类型校验。
   - `SettingsSummary` 新增字段后同步更新 `apps/desktop/src/lib/types.ts`、`mockApi.ts` 与 `api.test.ts` 契约测试。

### 兼容与迁移

- `settings.json` 不新增必填字段：全部新字段在 `Settings` 中已有默认值，旧配置读入后按默认补齐；`GET / PATCH /api/settings` 新增字段均可选，旧前端忽略即可。
- `Task.detail` 为可选字段；不消费它的客户端行为不变。数据库、`ModsConfig.xml`、`aux.db` 格式不变；新增的 `.rws` 解析只读用户选择的文件，不迁移、不改写原存档。
- 若后续发现 Python 与 Rust 在某个排序开关上的默认值或输出不一致，以 Python 为准修正 Rust 并补 golden 用例。

### 边界与例外

- 原版「翻译状态 / 自动添加翻译」属于 P5 长尾；P1 不实现。
- 原版「分隔线」依赖 `active_mods_dividers` 与分隔线 UUID 语义，P5 再按 `crates/core` 模型补充，P0 / P1 不改 `ModsConfig.xml` 的分隔线条目格式。
- 原版 Player.log 的 URL 加载、实时监视为 P3；P0 / P1 保持当前分析与导出。
- 启动游戏的直启分支在 Linux / macOS 仅做单元测试与平台命令构造校验，不做真机启动验收（D5 的 Windows 优先）。

## 测试清单

- **领域单测（core）**：5 个排序 / 扫描开关两态与 Python golden 对照；`SortWarnings` 到 `Task.detail` 的脱敏映射（无效模组映射为 `path_hash`，未知路径只回数量）；`AuxStore` 颜色 / 标签 / 备注 / 忽略警告写入与 `aux.db` 回读；`ModsConfig` 导出文本 round-trip；`.rws` 模组列表解析 fixture；`max_backups` 轮转保留最近 N 份。
- **HTTP E2E（server）**：`PATCH /api/mods/{id}/aux` 正常写入、非法颜色 / 未知 id / 只读模式；`POST /api/launch` 任务状态与失败原因（用可注入的 launcher / 临时目录，不真启动游戏）；`POST /api/mods/import` 的 ModsConfig 与 `.rws` 两种格式、只改内存不写盘；`GET /api/mods/export` 文本与激活顺序一致；`GET / PATCH /api/settings` 新字段校验；`POST /api/sort` 的 `Task.detail` 内容。
- **CLI E2E**：不新增命令；现有 `rimsort sort` 行为不变（排序选项通过设置文件读取时补一条 CLI 用例）。
- **前端**：`api.test.ts` 端点契约与类型检查；详情抽屉编辑交互与警告面板组件测试（vitest）；`svelte-check`；`make ui` 检查 760 / 1024 / 1440 无横向溢出。
- **手动验证**：真实 Windows 环境用临时 `RIMSORT_HOME` 与真实游戏目录完成「扫描 → 编辑标签 / 颜色 / 备注 → 排序 → 查看警告 → 保存 → Run 启动」；Python 版读取 Rust 写入后的 `aux.db` 与 `ModsConfig.xml` 确认互读；真实 Steam 环境验证协议启动（直启分支用独立命令检查）。
- **门禁**：本 ADR 为 L0 文档改动，合并前跑 `make doc-lint`、`make constraint-check`、`make adr-check`；实现阶段按 L1 / L2 跑 `make check-fast` / `make check`，动前端加 `make ui`。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 排序 / 扫描 5 个选项接线、`Task.detail` 与警告面板、aux 编辑端点与详情抽屉 | 低 |
| **P1** | `POST /api/launch`、保存 / 清除长尾、XML / 剪贴板 / `.rws` 导入导出、设置页扩面 | 中 |
| **P2** | 规则编辑器补齐、三个辅助库接入、DB Builder / Compare / Merge、元数据源设置 | 中高 |
| **P3** | ACF Reader、File Search、Player.log 补齐、Troubleshooting | 中 |
| **P4** | Workshop 更新、Steam 其余、Git / GitHub 生命周期、zip 安装、TODDS 全量、应用更新 | 中高 |
| **P5** | 实例增删改查与备份恢复、设置页完整化、体验长尾、发布收口 | 中 |

## 后果

- **正向**：用一份 ADR 锁定五批对齐范围、验收标准与第 1 批对外契约，避免「功能对齐」变成无边界的顺手移植；优先接通已有底层模块，能以较小 diff 补齐高频日常闭环；每批有可自动验证的退出标准与独立提交。
- **负向**：第 1 批新增三个 HTTP 契约（aux PATCH、launch、import/export）并扩展 `Task` 与 `SettingsSummary`，需要同步维护 Rust 测试、前端 mock 与类型；五批跨多个 crate 与前端页面，周期长；部分原版行为（翻译、分隔线、Player.log URL）明确延后到后续批次。
- **风险与缓解**：排序 / 扫描选项接线后可能改变现有默认输出——用 Python golden 对照与「未改设置时结果不变」测试兜底（I2）；启动与 `.rws` 解析涉及平台命令与未知存档结构——用可注入命令 / fixture 测试并维持失败不写盘；发布前再做真实在线冒烟与 2000+ 模组进游戏验证（P5）。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/server/src/api.rs`、`crates/server/src/settings.rs`、`crates/server/src/task.rs`、`crates/server/src/state.rs`、`crates/server/src/sort_detail.rs`、`crates/server/src/instance.rs`、`crates/server/src/mods_view.rs`、`crates/core/src/aux_db/mod.rs`、`crates/core/src/sort/compile.rs`、`crates/core/src/mods/scan.rs`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/components/DetailDrawer.svelte`、`apps/desktop/src/components/SortWarningsDialog.svelte`、`apps/desktop/src/App.svelte`、`apps/desktop/src/lib/modaux.ts`、`apps/desktop/src/lib/types.ts` | `crates/server/tests/api_e2e.rs`、`crates/server/src/sort_detail.rs`、`crates/server/src/instance.rs`、`crates/server/src/settings.rs`、`crates/core/tests/`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/modaux.test.ts`；`make check`、`make ui`、`npm test -- --run` 全绿 | `a502fd4` |
| P1 | 已落地 | `crates/core/src/backups.rs`、`crates/core/src/mods/save_list.rs`、`crates/core/src/mods/import.rs`、`crates/core/src/instances/executable.rs`、`crates/integrations/src/launch.rs`、`crates/server/src/launch.rs`、`crates/server/src/mods_io.rs`、`crates/server/src/settings.rs`、`crates/server/src/todds.rs`、`crates/server/src/api.rs`、`crates/server/src/state.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/App.svelte`、`apps/desktop/src/components/ModListIoDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/components/IntegrationsPanel.svelte`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/clear.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` | `crates/server/tests/api_e2e.rs`、`crates/core/tests/save_list.rs`、`crates/core/src/backups.rs`、`crates/integrations/src/launch.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/clear.test.ts`；`make check`、`make ui`、`npm test -- --run`（91 passed）全绿 | `7cfa064` |
| P2 | 已落地 | 子 ADR 0016：`crates/core/src/db/`（`model.rs` / `verify.rs` / `compare.rs` / `io.rs`）、`crates/server/src/api.rs`、`crates/server/src/mods_view.rs`、`crates/server/src/settings.rs`、`crates/cli/src/cmd/db.rs`、`apps/desktop/src/components/tools/DbBuilderTab.svelte`、`apps/desktop/src/components/pages/DatabasePage.svelte`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/components/tools/RuleEditorTab.svelte` | `crates/server/tests/api_e2e.rs`、`crates/cli/tests/db_verify_e2e.rs`、`crates/core/tests/db_roundtrip.rs`、`apps/desktop/src/lib/rules.test.ts`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | `3df0a9b` |
| P3 | 已落地 | `crates/core/src/search.rs`、`crates/core/src/settings/mod.rs`、`crates/integrations/src/shell.rs`、`crates/server/src/log_tools.rs`、`crates/server/src/troubleshoot.rs`、`crates/server/src/state.rs`、`apps/desktop/src/components/pages/LogPage.svelte`、`apps/desktop/src/components/tools/AcfReaderTab.svelte`、`apps/desktop/src/components/tools/FileSearchTab.svelte`、`apps/desktop/src/components/tools/TroubleshootTab.svelte` | `crates/core/src/search.rs`、`crates/core/tests/settings_io.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/logs.test.ts` | `aa3953c` |
| P4 | 进行中 | `crates/integrations/src/steam/`、`crates/integrations/src/git/`、`crates/integrations/src/todds.rs`、`crates/integrations/src/update.rs`、`crates/server/src/app_update.rs`、`crates/server/src/github_mods.rs`、`apps/desktop/src-tauri/src/app_update.rs`、`apps/desktop/src/components/tools/GitHubModsDialog.svelte` | `crates/server/tests/api_e2e.rs`、`apps/desktop/src-tauri/src/app_update.rs`、真实在线冒烟（本机验证 GitHub API 查询 / mock UI 通过，真实资产下载受本机直连 `github.com:443` 超时限制） | 99ecac0、bf4e7d6 |
| P5 | 未开始 | `crates/server/src/instance.rs`、`crates/server/src/api.rs`、`apps/desktop/src/components/pages/SettingsPage.svelte` | `crates/server/tests/api_e2e.rs`、S0005 #17 手工清单 | — |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Accepted，P0（`a502fd4`）、P1（`7cfa064`）、P2（ADR 0016，`3df0a9b`）与 P3（ADR 0019，`b2096b3` / `c4023d2` / `aa3953c`）已落地；P4 进行中（应用更新子项由 ADR 0027 `fdf3dee` 落地，其余代码子项由 ADR 0028 等落地；本机已验证 GitHub Release 模组弹窗的真实 API 查询、mock 全流程与样式修复 `bf4e7d6`，但真实资产下载受本机直连 `github.com:443` 超时限制未完成，Steam API key / SteamCMD / GitHub token 外部在线冒烟仍待）；P5 未开始。
- 已完成：差距盘点与本 ADR；P0 接入 5 个排序 / 扫描设置开关（`SortOptions` / `ScanOptions`，扫描开关变化自动重扫并保留激活顺序）、排序成功写脱敏 `Task.detail`（`SortWarningsDetail`）、`PATCH /api/mods/{id}/aux`、前端设置开关 / 排序警告面板 / 详情抽屉 aux 编辑；P1 新增 `POST /api/launch`（Steam 协议 / 直启、`run_args`、启动前 TODDS 与存档备份轮转）、`POST /api/mods/import` / `GET /api/mods/export`（ModsConfig / `.rws` 解析、只改内存 / 导出不改盘）、`max_backups` 轮转与空激活列表不回落、`clear_moves_dlc` 清除语义（`true` 仅保留本体，`false` 保留本体 + DLC）、设置摘要 7 字段扩面，以及前端 Run / 导入导出弹窗 / 设置启动与备份分组 / Steam 合集入口迁移。P2 落地规则编辑器 `incompatibleWith` 与 comment 无损 round-trip、三辅助库 verify / CLI / 列表与详情提示、DB Builder / Compare / Merge 端点与数据库页子视图、设置页五组数据库来源字段与校验（详见 ADR 0016）。P4 应用更新子项由 ADR 0027 落地：`POST /api/github/update/download` 下载校验任务、`cache/updates/` 与内存 prepared、桌面壳 `install_app_update`（Windows 安装器 / Linux AppImage 替换）与集成面板下载安装流程；GitHub Release 模组生命周期由 ADR 0028 落地（`github_mods` 表、5 个端点、`github-mod` 任务与 `GitHubModsDialog`，S0014）。P4 代码子项已齐，待外部在线冒烟（Steam API key、SteamCMD、GitHub token）后改为「已落地」。
- 下一步：完成 P4 在线冒烟后改「已落地」；推进 P5 子 ADR（新增 HTTP / 配置 / 持久化前先评审）；ADR 0028 P1 按需排期。
- 已知坑：`settings.json` 的排序 / 扫描字段名保留 Python 原始拼写（含大小写混合字段 `use_moddependencies_as_loadTheseBefore`）；`Task` 序列化同时服务于 SSE 与列表接口，新增 `detail` 时必须 `skip_serializing_if` 保持旧客户端兼容；前端不能回传绝对路径（I4），排序警告中的路径条目须先在 server 映射为 `path_hash` 或只回数量；扫描开关触发重扫只保留仍有效的旧激活路径，重扫失败不回滚已落盘设置；`settings.json` 的 `local_folder` 校验要求位于 `game_folder/Mods` 下（E2E fixture 需提供假游戏目录）；`clear_moves_dlc=true` 只保留本体（与选项名一致，已对照 Python `_do_clear`）；`ModsConfig::parse` 要求 `<knownExpansions/>` 存在，`.rws` 解析只读 `savegame/meta/modIds/li`；`PATCH /api/settings` 无活动实例时仅允许实例字段取默认值，切换实例后必须重新读取摘要。