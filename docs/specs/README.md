# 规格书目录（specs）

> 规格书描述**当前系统的形状**：格式、矩阵、字段、阈值、目录布局。
> 它不是决策记录（那是 `docs/adr/`），也不是教程（那是 `docs/*.md`）。

## 为什么需要这一层

三件不同的事混在一起时，文档必然失真：

| 类型 | 回答的问题 | 生命周期 | 存放位置 | 编号 |
| --- | --- | --- | --- | --- |
| **ADR** | 「为什么选 A 不选 B」 | 决策被推翻时替代或删除 | `docs/adr/` | `NNNN` |
| **规格书** | 「现在的格式/矩阵/阈值是什么」 | 随实现演进，**以代码为准** | `docs/specs/` | `S` + `NNNN` |
| **指南** | 「怎么用 / 怎么构建」 | 随用法演进 | `docs/*.md` | 无 |

早期把三类都堆在一份实施方案里，结果是读的人无法判断哪一段可信：字段已经和代码不一致，
表结构写了八张而一张都没实现。本仓从第一天就分开：决策进 ADR、现状进规格、用法进指南。

## 编号规则

- 格式 `S` + 四位数字：`S0001`、`S0002`……
- **编号是主键，文件名与标题都可以改，编号不能改。** 引用一律写编号（`见 S0001`）。
- 编号不复用。规格书作废时**直接删除**文件与索引行，追溯走 `git log -- docs/specs/`。
- 新建规格书取「当前最大编号 + 1」，不要填空号。

## 与代码的关系

**规格书不是真相来源，代码才是。** 规格书是代码的快照 + 可读说明。

- 规格书里的 schema / 字段 / 路径必须能在代码里找到对应位置，并标注来源文件；
- 代码改了而规格书没改 → 这是缺陷，不是「文档滞后」；
- `make doc-lint` 校验规格书里引用的路径存在（现阶段只校验路径，不校验字段）。

## 现有规格

| 编号 | 规格 | 内容 | 主要来源 |
| --- | --- | --- | --- |
| [S0001](0001-architecture.md) | 架构总览 | crate 分层、依赖方向、启动时序、CORS / 静态托管、错误码 | `crates/core/src/lib.rs`、`crates/server/src/lib.rs` |
| [S0002](0002-data-layout-and-settings.md) | 数据目录与配置 | 目录树、环境变量、`settings.json` 字段、实例字段、来源优先级 | `crates/core/src/paths.rs`、`crates/core/src/settings/` |
| [S0003](0003-sorting-contract.md) | 排序契约 | 规则合并、tier 定义、两种算法、错误、golden 语料 | `crates/core/src/sort/` |
| [S0004](0004-database-formats.md) | 数据库文件格式 | steamDB / 规则库 / 名单 / 替换库 / aux.db 表结构 | `crates/core/src/db/`、`crates/core/src/aux_db/` |
| [S0005](0005-migration-roadmap.md) | 迁移路线与验收 | 阶段、工作流、验收矩阵、基准方法、风险登记 | `docs/adr/`、`docs/specs/` |
| [S0006](0006-http-api.md) | HTTP 接口契约（核心） | 端点表、任务 / 事件、模组与 aux、启动与导入导出、设置、实例、日志 | `crates/server/src/lib.rs`、`crates/server/src/api.rs` |
| [S0007](0007-http-api-integrations.md) | HTTP 接口契约（外部集成与前端 / CLI） | 数据库更新、Steam / GitHub / Git / TODDS / Rentry、启动直启、前端契约、`serve` | `crates/server/src/api.rs`、`apps/desktop/src/lib/types.ts` |
| [S0008](0008-builtin-dlc.md) | 内置 DLC 与依赖判定 | `Data` 目录扫描、活动列表映射与显示、DLC 依赖判定 | `crates/server/src/instance.rs`、`crates/core/src/mods/about.rs`、`crates/core/src/db/builder.rs` |
| [S0009](0009-mod-delete.md) | 模组删除契约 | `POST /api/mods/delete` 五个动作、路径白名单、aux / Steam 联动、前端下拉与订阅入口收口 | `crates/core/src/mods/delete.rs`、`crates/server/src/mods_delete.rs`、`apps/desktop/src/lib/modDelete.ts` |
| [S0010](0010-image-to-dds.md) | 图片转 DDS 契约 | 选中模组 `Textures/` PNG 批量转 DDS、选项与覆盖策略、任务明细、前端入口与弹窗（ADR 0023） | `crates/core/src/textures/mod.rs`、`crates/server/src/textures.rs`、`apps/desktop/src/components/tools/TextureConvertDialog.svelte` |
| [S0011](0011-steamcmd-tools-status.md) | SteamCMD 外部集成与工具状态 | SteamCMD 安装 / 托管目录、`steamcmd_path` 设置、`GET /api/tools/status`、Steamworks 自动探测与订阅门控、状态栏与集成面板（ADR 0024） | `crates/integrations/src/steam/install.rs`、`crates/server/src/steamcmd.rs`、`crates/server/src/tools.rs`、`apps/desktop/src/components/StatusBar.svelte` |
| [S0012](0012-settings-availability.md) | 设置页路径与数据库来源可用性 | `availability.json` 快照、`GET/POST /api/settings/availability[/check]`、状态与原因码、探测限速、设置页标签与下拉框内边距（ADR 0026） | `crates/core/src/availability.rs`、`crates/integrations/src/availability.rs`、`crates/server/src/settings_availability.rs`、`apps/desktop/src/components/pages/SettingsPage.svelte` |
| [S0013](0013-app-update.md) | 应用更新下载与安装交接 | `POST /api/github/update/download`、`app-update` 任务、`cache/updates/`、desktop 壳 `install_app_update`、集成面板下载安装流程（ADR 0027） | `crates/integrations/src/update.rs`、`crates/server/src/app_update.rs`、`apps/desktop/src-tauri/src/app_update.rs`、`apps/desktop/src/components/IntegrationsPanel.svelte` |
| [S0014](0014-github-release-mods.md) | GitHub Release 模组生命周期 | `aux.db` `github_mods` 表、仓库 / Release / 资产解析、5 个 `/api/github/mods*` 端点、`github-mod` 任务、删除联动、`GitHubModsDialog`（ADR 0028） | `crates/core/src/aux_db/mod.rs`、`crates/integrations/src/github/mods.rs`、`crates/server/src/github_mods.rs`、`apps/desktop/src/components/tools/GitHubModsDialog.svelte` |
| [S0015](0015-instance-lifecycle.md) | 实例生命周期与受管归档 | 4 个实例生命周期端点、`instance` 任务与互斥、受管工作区 / ZIP 归档格式与安全上限、保护规则、设置页实例管理分组（ADR 0030 P0） | `crates/server/src/instance_lifecycle.rs`、`apps/desktop/src/components/InstancesSettingsSection.svelte`、`apps/desktop/src/lib/api.ts` |
| [S0016](0016-mod-groups-and-links.md) | 模组分组与联动 | `aux.db` 三张新表、9 个分组 / 联动 / 标签端点、`ModSummary.group_id/link_id`、`ModQuery.group` 与 `sort=group`、前端分组 / 联动 / 折叠 / 撤销重做入口（ADR 0031 / ADR 0032） | `crates/core/src/aux_db/mod.rs`、`crates/server/src/mods_groups.rs`、`apps/desktop/src/lib/stores/groups.svelte.ts` |
| [S0017](0017-p5-settings-dividers-insights.md) | P5 设置扩面、分隔线与只读体验提示 | 4 个摘要字段与九组设置页、`GET/PUT /api/mods/dividers` 与活动列表交互、翻译缺失徽标、最新存档对比（ADR 0030 P1） | `crates/server/src/mods_dividers.rs`、`crates/server/src/mods_compare.rs`、`crates/server/src/mods_view.rs`、`apps/desktop/src/lib/list/ModList.svelte` |
| [S0018](0018-load-order-history.md) | 加载顺序历史与一键回滚 | `backups/mods_config/` 备份命名与保留、`max_backups` 1..=100 默认 30、`GET /api/mods/config-backups` 与 `POST /api/mods/config-restore`、`LoadOrderHistoryDialog`（ADR 0036） | `crates/core/src/backups.rs`、`crates/server/src/api.rs`、`apps/desktop/src/components/LoadOrderHistoryDialog.svelte` |
| [S0019](0019-check-fix-plan.md) | 检查结果一键修复计划 | `POST /api/check/fix-plan`、四类修复动作（`enable` / `disable` / `replace` / `reorder`）、依赖闭包与官方内容保护、`CheckDialog` 预览 / 应用 / 复查（ADR 0037） | `crates/core/src/fix_plan.rs`、`crates/server/src/api.rs`、`crates/server/src/check_view.rs`、`apps/desktop/src/components/CheckDialog.svelte` |
| [S0020](0020-crash-report.md) | 崩溃排查与日志归因 | `GET /api/logs/crash-report`、8 MiB 窗口扫描、信号权重与置信度、证据脱敏、最近变更、`LogTab` 崩溃排查面板（ADR 0038） | `crates/core/src/crash_report.rs`、`crates/core/src/logs.rs`、`crates/server/src/api.rs`、`apps/desktop/src/components/tools/LogTab.svelte` |
| [S0021](0021-mod-list-share.md) | 模组列表追加与分享清单 | 导入 `mode=replace/append`、分享清单文本格式与转义、导出 `format=share`、缺失项元数据与订阅 / SteamCMD 入口、`ModListIoDialog`（ADR 0039 P0） | `crates/core/src/mods/share_list.rs`、`crates/core/src/mods/import.rs`、`crates/server/src/mods_io.rs`、`apps/desktop/src/components/ModListIoDialog.svelte` |
| [S0022](0022-save-view.md) | 存档视图 | `parse_save_meta` 前缀解析、`GET /api/saves` 与 `/api/saves/detail`、四组分类与 `active_order`、`SavesDialog` 与 `ModsStore.applySaveOrder`（ADR 0039 P1） | `crates/core/src/mods/save_meta.rs`、`crates/server/src/saves.rs`、`apps/desktop/src/lib/saveView.ts`、`apps/desktop/src/components/SavesDialog.svelte` |
| [S0023](0023-inline-diagnostics-relations.md) | 行内诊断、关系高亮与检查定位 | `GET /api/mods/diagnostics` 与 `/api/mods/relations`、四类徽标与固定行高、关系优先级与翻译启发式、检查筛选与 `revealMod` 定位（ADR 0040） | `crates/core/src/mods/relations.rs`、`crates/server/src/mod_diagnostics.rs`、`crates/server/src/mod_relations.rs`、`apps/desktop/src/lib/list/diagnostics.ts`、`apps/desktop/src/lib/checkFilter.ts` |
| [S0024](0024-bisect-and-load-time.md) | 二分排查与加载耗时历史 | `sessions/bisect.json` 状态机与恢复、4 个 `/api/bisect*` 端点、`load_time_history` 表与解析口径、`/api/load-history*`、`BisectDialog` / `LoadTimeTab`（ADR 0042） | `crates/core/src/bisect.rs`、`crates/core/src/load_time.rs`、`crates/server/src/bisect.rs`、`crates/server/src/load_history.rs`、`apps/desktop/src/components/tools/BisectDialog.svelte` |

## 什么时候写规格书

- 出现**对外格式**（配置文件、数据库、协议字段）时；
- 出现**矩阵或阈值**（支持平台、体积、耗时、显存/内存）时；
- 某份文档里有会被反复引用的**表格**时。

不写规格书的情况：一次性方案、已废弃的规划、纯决策取舍（写 ADR）。
唯一例外是 S0005——它明确记录**路线与未达成的目标**，供排期与发布使用。

## 维护约定

- 单份 ≤ 16 KB；超限先拆文件（`make doc-lint` 会卡）。
- 每份规格书顶部标注 `规格编号` / 来源代码 / 最后核对日期 / 相关 ADR / 相关 `H#`。
- 规格书之间不互相复制字段定义，用编号 + 链接。
- 改了对外格式、端点、目录布局或阈值 → **同一轮**更新对应规格书（`AGENTS.md` §3.1）。