# ADR 0017: 模组问题分类与检查扩展

Status: Accepted
Date: 2026-12-16
Related: ADR 0003、ADR 0012、ADR 0013、ADR 0016；`crates/core/src/check.rs`、`crates/server/src/check_view.rs`、`crates/server/src/api.rs`、`crates/server/src/mods_view.rs`、`crates/server/src/instance.rs`、`crates/server/src/state.rs`、`apps/desktop/src/components/CheckDialog.svelte`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/i18n/{zh,en}.ts`、`docs/specs/0006-http-api.md`、`docs/specs/0007-http-api-integrations.md`

## 背景

ADR 0013 落地了只读的 `GET /api/check` 与 `CheckDialog`，目前按检测模块平铺 6 组结果：依赖、不兼容、加载顺序、无效模组、重复 packageId、循环依赖，外加一个「其他问题」（未知激活路径计数）。ADR 0016 D4 已在模组列表 / 详情补了 `ModSummary.warnings` 的 `version_mismatch` 与 `use_this_instead` 提示，但检查弹窗仍不包含版本与配置类问题。用户要求按「版本、依赖、配置等」对模组存在的各方面问题分类，便于识别与进一步排查。

现状证据：

- `crates/core/src/check.rs` 的 `CheckReport` 只有 `invalid_mods`、`duplicate_packages`、`missing_dependencies`、`incompatibilities`、`load_order_violations`、`cycles` 与 `unknown_active_paths`；没有版本兼容、配置异常的领域判定。ADR 0013 D3 明确把版本不匹配留到「后续接入版本来源」。
- `crates/server/src/check_view.rs:16-28` 的 `CheckReportView` 只有各分组数组与 `total_issues`，没有分类、严重度、提示码或游戏版本字段；`total_issues` 只是各分组条目数之和。
- `apps/desktop/src/components/CheckDialog.svelte:106-334` 按数组顺序平铺 section，只有分组标题，没有严重度汇总，也没有每类问题的排查建议。
- `crates/server/src/mods_view.rs`（ADR 0016 P0，`HintView`）已能按 `ModsConfig.xml` 的 `<version>` 与 `ModIdsToFix.xml`、`replacements.json.gz` 计算单模组 `version_mismatch` / `use_this_instead`，但版本只取 `ModsConfig.xml`，判定逻辑尚未与检查模块共用；Python 原版从 `<game_folder>/Version.txt` 取游戏版本（`RimSort-OLD/app/models/metadata/metadata_mediator.py:274-300`），`is_version_mismatch` 取前两段 `主.次`（`RimSort-OLD/app/controllers/metadata_controller.py:460-476`）。
- `crates/server/src/instance.rs:256-267` 在启动时读 `ModsConfig.xml`，读取失败只写日志警告并把激活列表置空；`active_order_from_config`（`instance.rs:373`）按 packageId 映射到已安装模组时直接丢弃未知条目，界面上看不到「配置里启用了但没安装」的条目，也不会提示重复的激活条目。
- `crates/server/src/instance.rs:110-118` 的扫描选项仍沿用 `AboutOptions::default().target_version = "1.5"`（`crates/core/src/mods/about.rs:25`）；这是 ByVersion 扫描口径问题，与诊断分类无关，本 ADR 不改扫描行为。
- 硬约束：领域判定只在 core（H5），响应不泄露真实路径（ADR 0013 I2 / H12），测试离线（H14）。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 分类骨架与稳定码 | 固定 7 个一级分类，按检查弹窗顺序排列：`version` 版本兼容 → `dependency` 依赖关系 → `compatibility` 冲突不兼容 → `load_order` 加载顺序 → `integrity` 模组完整性 → `duplicate` 重复与多副本 → `configuration` 配置与环境。每个问题使用稳定问题码（见方案分类表），并带 `severity`（`error / warning / info`，界面显示 错误 / 警告 / 提示）与范围（活动 / 未活动 / 实例）；只渲染非空分类，类内活动优先。既有分组响应形状保持不变，由字段 / `kind` 映射到分类表的码；新增的 `version_issues`、`config_issues` 直接带 `code` | 用户按「版本、依赖、配置」识别问题，按排查动作分类比按检测模块平铺更直观；全部既有分组可无损映射进 7 类，不丢已有检查能力；稳定码是 i18n 与排查提示的索引，不随文案变化 | 按检测模块平铺（现状：用户无法判断优先级与归属）；只写分类文档而不进接口（分类无法和结果绑定，文案与码会漂移）；把严重度当一级分类（同一问题跨类别，定位困难） | `crates/core/src/check.rs`、`crates/server/src/check_view.rs`、`apps/desktop/src/components/CheckDialog.svelte`、`apps/desktop/src/lib/i18n/{zh,en}.ts` |
| D2 | 版本判定的来源与口径 | 新增 `version_issues`，覆盖 `version_mismatch`（警告）与 `use_this_instead`（警告），与 ADR 0016 D4 的 `ModSummary.warnings` 同码、同判定。游戏版本解析优先级：当前实例 `<game_folder>/Version.txt` → `ModsConfig.xml` 的 `<version>`，只取 `主.次`；两者都拿不到视为版本未知，**不报 `version_mismatch`**，改报 `config_issues` 的 `game_version_unknown`（提示）。`supportedVersions` 为空不判定、不上报；`ModIdsToFix.xml` 命中、辅助库来源 `Disabled` 或 `ignore_warnings=true` 时抑制相应警告；辅助库缺失 / 损坏按空降级。判定收敛为 core 共享函数，`mods_view` 列表提示与 `/api/check` 共用 | `Version.txt` 是已安装游戏版本的权威来源（Python 同源）；回退 `ModsConfig.xml` 兼容未配置 `game_folder` 的实例与离线 fixture，且延续 ADR 0016 P0 已经实现的输入；版本未知时不判可避免「按 1.5 默认值误报」（ADR 0013 D3）；列表与检查不能各算一套 | 只用 `ModsConfig.xml` `<version>`（游戏升级后尚未启动 / 未保存配置时会拿到过期版本）；只用 `Version.txt`（未配置游戏目录或测试 fixture 直接无法判定）；版本未知时按 core 默认 `1.5` 判定（误报且与 ADR 0013 冲突）；把 `version_mismatch` 升级为错误（RimWorld 仍可加载，只影响稳定性预期） | `crates/core/src/check.rs`、`crates/server/src/mods_view.rs`、`crates/server/src/api.rs` |
| D3 | 配置与环境诊断 | 新增 `config_issues`，覆盖 `mods_config_unreadable`、`unknown_active_package`、`duplicate_active_entry`、`game_version_unknown` 与 `path_missing`（均为实例级）；`unknown_active_paths` 字段保留，界面归入 `configuration` 分类（码 `unknown_active_path`）。`/api/check` 在 `spawn_blocking` 中只读当前实例 `config_folder/ModsConfig.xml` 做诊断，不新增持久化状态；未知 / 重复激活条目以**已保存的** `ModsConfig.xml` 为准，packageId 大小写不敏感比对；`unknown_active_path` 继续来自当前内存激活路径（只回数量）；`path_missing` 只回字段角色（`game_folder / config_folder / local_folder / workshop_folder`）。配置类别只覆盖管理器可静态观测的激活配置与实例环境，不含模组在游戏内的 Mod Settings / 存档设置 | 启动阶段的读取失败与未知激活条目只进日志 / 被丢弃，用户在界面无处可见；保存的 ModsConfig 是游戏实际会读取的配置，与未保存的内存编辑区分开可避免把正常编辑状态当问题；配置目录缺失只报 `path_missing` 避免与 `mods_config_unreadable` 重复；不回真实路径满足 ADR 0013 I2 / H12 | 回传启动 `warnings` 原文（含真实路径，违反 ADR 0013 I2）；前端自己读 ModsConfig（前端无文件访问，违反 H5 与 ADR 0012 I4）；把内存激活列表与已保存配置不一致当问题（未保存编辑是正常 UI 状态，已有保存提示）；检查游戏内 Mod Settings（无可靠静态数据源，易误报） | `crates/core/src/check.rs`、`crates/server/src/api.rs`、`crates/server/src/check_view.rs` |
| D4 | `/api/check` 增量契约与计数 | `CheckReport` 增加 `error_count`、`warning_count`、`info_count`、`game_version`（`主.次` 或 `null`）、`version_issues[]`、`config_issues[]`；既有字段与条目形状不变；`unknown_active_paths` 保留。`total_issues = error_count + warning_count + info_count`（每条数组条目计 1，`unknown_active_paths` 按数量计，延续现有口径）。`version_issues` 条目：`{ id, name, package_id, active, code, supported_versions, replacement? }`，其中 `code` 取 `version_mismatch` 或 `use_this_instead`，`replacement` 形状同 `ModDetail.replacement`；`config_issues` 条目：`{ code, severity, package_id?, count?, field? }`，排序固定（严重度降序、code、package_id、field）。所有条目只含 `path_hash` / 名称 / packageId / 数量 / 版本字符串 / 字段角色，不含真实路径或原始错误文本；规则库读取失败仍 500，设置只读仍 200 | 加法变更不破坏旧前端与现有 E2E；严重度计数让用户先看「错误 / 警告 / 提示」再看分类；`total_issues` 继续等于所有条目数之和，避免「跳过版本检查」被当成完全无问题；复用 `ReplacementHint` 形状减少前端字段分叉 | 新建独立 `/api/check/issues` 统一数组（破坏现有 `/api/check` 契约与前端测试）；把严重度只放前端推导（后端无法统一计数，CLI / 其它调用方拿不到）；`total_issues` 只计错误（提示被忽略，无法解释为何没版本问题）；在 `config_issues` 中回传配置文件内容或异常原文（泄露路径） | `crates/server/src/check_view.rs`、`crates/server/src/api.rs`、`apps/desktop/src/lib/types.ts`、`docs/specs/0006-http-api.md` |
| D5 | 前端展示与排查提示 | `CheckDialog` 按 7 个分类渲染卡片（空类不显示），顺序按 D1；顶部保留活动 / 未活动 / 问题统计，增加错误 / 警告 / 提示计数；每个条目显示严重度 chip、范围标签、模组链接、关键事实与 `check.code.<code>.hint` 一句话排查建议；点击模组名仍打开详情；i18n 使用 `check.category.<category>`、`check.code.<code>.title` / `.hint`；mockApi 同步新字段与样例（复用 `fixtures.ts` 既有版本 / 替换数据）；不新增页面或弹窗，保留重新检查与错误重试 | 现有 `CheckDialog` 已是单个 `Modal wide` 内的分组卡片，改分类展示无需新交互框架；用户目标是「识别 + 进一步排查」，每个码给一句可执行建议比只给分类标题更有用；稳定码映射 i18n 避免中文硬编码与英文缺文案 | 每个问题弹 toast / 通知（噪声大）；只改分组标题不提供排查建议（用户仍需自己猜）；新增诊断页（ADR 0010 仅五页）；前端用中文文案字符串做分支（无法切换语言且易与后端漂移） | `apps/desktop/src/components/CheckDialog.svelte`、`apps/desktop/src/app.css`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/{zh,en}.ts` |
| D6 | 分期与边界 | 单期 P0：分类表落地、core 版本 / 配置判定、server 契约与脱敏映射、`CheckDialog` 分类展示与 i18n、mock / fixture、规格书更新。非目标：自动修复；依赖在线下载链接解析；把游戏版本接入扫描 `target_version` / ByVersion（会改变扫描结果与 golden，另立变更）；模组游戏内 Mod Settings 与存档配置；外部规则 `incompatibleWith` 参与检查（维持 ADR 0016 D2）；Steam 更新检测 | 分类与诊断扩展已能独立验收；自动修复涉及写盘 / 备份 / 二次确认，属于独立能力；`target_version` 接入影响扫描 golden 与既有行为（H7 / ADR 0012 I2），需要单独评审；游戏内设置与存档离线无法可靠判定 | 同一期顺带接 ByVersion 扫描版本（改变扫描行为，回归面大）；做自动修复按钮（超出只读检查与诊断范围）；接入 Steam 更新检查（已有独立面板，且需要网络，偏离离线检查口径） | `docs/adr/0017-mod-issue-classification.md`、`docs/specs/0006-http-api.md`、`docs/specs/0007-http-api-integrations.md` |

门禁：`Proposed` → `Accepted` 前本表不得有「待定」。

## 不变量

- **I1 分类码与展示稳定**：分类顺序固定为 `version → dependency → compatibility → load_order → integrity → duplicate → configuration`；问题码是稳定标识，新增问题只加码不回改既有码语义；类内活动优先，分类为空不渲染。
- **I2 判定唯一且在 core**：规则合并与环检测继续复用排序层（`merged_rules` / `Sorter`）；版本兼容判定与配置诊断放在 `crates/core/src/check.rs` 的纯函数中，`mods_view` 列表 `warnings` 与 `/api/check` 共用同一实现，不在 server 或前端复制第二套口径（H5）。
- **I3 检查只读且脱敏**：`GET /api/check` 不写 `ModsConfig.xml`、`aux.db`、`settings.json`、规则库或备份；设置只读时仍返回 200；响应只出现 `path_hash`、模组名称、packageId、数量、版本字符串 `主.次` 与目录字段角色，不出现真实路径、目录名或原始错误文本（ADR 0013 I2 / H12）。
- **I4 无误报与正确抑制**：游戏版本未知时不报 `version_mismatch`；`supportedVersions` 为空不报版本不匹配；辅助库缺失 / 损坏 / 来源 `Disabled` 时对应提示为空；`ModIdsToFix.xml` 命中抑制 `version_mismatch`；`ignore_warnings=true` 只抑制该模组作为主体的警告 / 提示级条目，不抑制错误级条目与其它模组的条目。
- **I5 既有契约只加不改**：既有 `/api/check` 字段与条目形状保持不变；新增字段为加法；`unknown_active_paths` 保留原语义并归入 `configuration` 分类展示。

## 方案

### 分类总表

严重度：`error` 错误（大概率导致加载失败、冲突或数据不可用，优先处理）、`warning` 警告（大概率异常或需确认）、`info` 提示（信息不完整或建议，不阻塞）。

| 分类 | 问题码 | 名称 | 严重度 | 范围 | 判定与数据源 | 排查建议（界面文案要点） |
|---|---|---|---|---|---|---|
| 版本兼容（`version`） | `version_mismatch` | 游戏版本不匹配 | 警告 | 活动 / 未活动 | About `supportedVersions` 非空且不含当前游戏版本 `主.次`；游戏版本按 D2 解析，未知时不报；`ModIdsToFix.xml` 命中、库来源 Disabled 或 `ignore_warnings` 抑制 | 更新模组，或换用支持当前版本的版本 / 替代模组；确认无碍可在详情勾选忽略警告 |
| 版本兼容（`version`） | `use_this_instead` | 推荐替代模组 | 警告 | 活动 / 未活动 | `use_this_instead` 库启用且按 `published_file_id` 命中 `replacements.json.gz`；`ignore_warnings` 抑制 | 打开详情查看替代模组的名称、工坊链接与支持版本，评估替换 |
| 依赖关系（`dependency`） | `not_installed` | 缺少依赖 | 错误（活动）/ 警告（未活动） | 活动 / 未活动 | 合并规则（About → Community → User）的依赖在对应集合无匹配：活动模组看激活集合，未活动模组看已安装集合；备选 packageId 受 `use_alternative_package_ids_as_satisfying_dependencies` 控制 | 安装并启用该依赖；核对 packageId 是否改名或已有替代模组 |
| 依赖关系（`dependency`） | `not_active` | 依赖已安装未启用 | 错误 | 活动 | 活动模组依赖命中已安装但不在激活集合；给出实际命中的 `resolved_*`（可能是备选 packageId） | 把「实际依赖」加入活动列表，并排在依赖它的模组之前 |
| 依赖关系（`dependency`） | `cycle` | 循环依赖 | 错误 | 活动 | 复用 `Sorter` 环检测（依赖边 + 显式规则 + 选项推断边） | 按环路径检查双方依赖或规则，停用或调整其中一个；检查是否用户规则过时 |
| 冲突不兼容（`compatibility`） | `incompatible_active` | 已启用模组冲突 | 错误 | 活动 | 已安装模组对称去重对且双方都在活动列表（About 合并规则 `incompatibleWith`） | 停用其中一个；更新模组或用户规则后重新检查 |
| 冲突不兼容（`compatibility`） | `incompatible_potential` | 潜在冲突 | 警告 | 至少一方未活动 | 同上，但至少一方未活动 | 避免同时启用；确认可共存时可忽略 |
| 加载顺序（`load_order`） | `load_before` | 违反 loadBefore | 警告 | 活动 | 当前激活顺序中 owner 索引不小于 target 索引（合并规则） | 点击排序或手动拖动，使 owner 排在 target 之前 |
| 加载顺序（`load_order`） | `load_after` | 违反 loadAfter | 警告 | 活动 | 当前激活顺序中 owner 索引不大于 target 索引（合并规则） | 排序或手动调整，使 owner 排在 target 之后 |
| 模组完整性（`integrity`） | `missing.about` | 缺少 About.xml | 错误 | 活动 / 未活动 | 扫描 `invalid_reason` | 重新订阅或校验游戏文件；检查模组目录是否多套了一层文件夹 |
| 模组完整性（`integrity`） | `broken.xml` | About.xml 无法解析 | 错误 | 活动 / 未活动 | 扫描 `invalid_reason`（XML 语法或读取失败） | 检查 About.xml 语法与编码，重新下载修正版 |
| 模组完整性（`integrity`） | `missing.packageid` | 缺少 packageId | 错误 | 活动 / 未活动 | 扫描 `invalid_reason` | 联系作者修复 About.xml；无法修复则移除，不参与排序 |
| 模组完整性（`integrity`） | `missing.name` | 缺少名称 | 错误 | 活动 / 未活动 | 扫描 `invalid_reason` | 检查 About 或场景定义，重装对应模组 |
| 重复与多副本（`duplicate`） | `duplicate_package` | 同一 packageId 多份副本 | 警告 | 活动 / 未活动 | 扫描按 packageId 分组，路径排序第一份保留，其余列重复；活动列表启用该 id 时实际生效的是「保留」副本 | 删除或移走多余副本，保留想用的来源，再保存激活列表 |
| 配置与环境（`configuration`） | `mods_config_unreadable` | ModsConfig.xml 不可读 | 错误 | 实例 | 当前实例 `config_folder/ModsConfig.xml` 缺失、解析失败或读取失败（配置目录不存在归 `path_missing`，不重复报）；启动时已回落空激活列表 | 检查实例配置目录，让游戏重新生成配置或从备份恢复，然后重新扫描 |
| 配置与环境（`configuration`） | `unknown_active_package` | 激活列表含未安装条目 | 警告 | 实例 | 已保存 `ModsConfig.xml` 的 `activeMods` 中 packageId 不在已安装集合（大小写不敏感），回 packageId 与出现次数 | 在激活列表移除该条目，或安装对应模组后保存 |
| 配置与环境（`configuration`） | `duplicate_active_entry` | 激活列表重复条目 | 警告 | 实例 | 已保存 `ModsConfig.xml` 的 `activeMods` 中同一 packageId（大小写不敏感）出现多次 | 保存一次规范化激活列表，或手动清理重复条目 |
| 配置与环境（`configuration`） | `unknown_active_path` | 未知激活路径 | 警告 | 实例 | 当前内存激活列表中无法对应任何已扫描模组的路径，只回数量（沿用 `unknown_active_paths` 字段） | 重新扫描或重新加载实例，确认模组目录未变动 |
| 配置与环境（`configuration`） | `game_version_unknown` | 游戏版本未知 | 提示 | 实例 | `<game_folder>/Version.txt` 与 `ModsConfig.xml` 的 `<version>` 都读不出 `主.次`；版本不匹配检查被跳过 | 到设置页补全游戏目录并启动一次游戏生成版本号；不阻塞其它检查 |
| 配置与环境（`configuration`） | `path_missing` | 实例目录未配置或不存在 | 提示 | 实例 | 实例的 `game_folder` / `config_folder` / `local_folder` / `workshop_folder` 为空或不是目录；只回字段角色名 | 到设置页补全实例路径后重新扫描；不影响其它检查项 |

### 数据模型与接口

- `crates/core/src/check.rs` 增加：
  - `VersionIssue { path, package_id, name, code: VersionIssueKind, supported_versions, replacement: Option<Replacement> }` 与 `VersionIssueKind::{VersionMismatch, UseThisInstead}`；
  - `ConfigIssue { code: ConfigIssueKind, severity: Severity, package_id: Option<PackageId>, count: usize, field: Option<InstanceDirectory> }`，`InstanceDirectory::{GameFolder, ConfigFolder, LocalFolder, WorkshopFolder}`；
  - `check_with_context()` 接收 `CheckContext`（游戏版本 `Option<String>` 的 `主.次`、`ModIdsToFix` 集合、替换表、`ignore_warnings` 路径集合、`ModsConfig` 读取结果与 `mods_config_unreadable`、目录缺失字段名单）；`check()` 保留为默认上下文包装；输出追加 `version_issues`、`config_issues`、`game_version` 与按分类表计算的严重度计数。既有分组逻辑保持原样。
  - `resolve_game_version_major_minor(version_txt: Option<&str>, mods_config_version: Option<&str>) -> Option<String>` 作为共享纯函数：先取 `Version.txt`，缺失 / 非数字前缀时回退 `ModsConfig.xml` 的 `<version>`，两段数字解析方式与原 `mods_view::game_major_minor` 一致；`is_version_mismatch()` 与 `replacement_for()` 也下沉到 core 供列表提示与检查共用。
- `crates/server/src/api.rs` 的 `check_mods` 在 `spawn_blocking` 中组装输入：从当前实例 `game_folder` 读 `Version.txt`（缺失 / 失败记 `None`，不写入错误详情）、读取 `config_folder/ModsConfig.xml`、按设置读取辅助库（`Disabled` / 缺失 / 损坏按空处理）、读取 `aux.db` 的 `ignore_warnings`；调用 core 后交 `CheckReportView::from_report` 脱敏映射。配置目录不存在时只生成 `path_missing(config_folder)`，不再尝试读文件生成 `mods_config_unreadable`。
- `crates/server/src/check_view.rs` 的 `CheckReportView` 追加 `error_count`、`warning_count`、`info_count`、`game_version`、`version_issues`、`config_issues`，按 D4 映射并排序；`config_issues` 的 `mods_config_unreadable` 只回码，不带错误文本；`unknown_active_paths` 保持数量。`mods_view` 的单模组 `warnings` 改为复用 core 的版本判定函数与同一版本来源解析（不再只读 `ModsConfig.xml`）。
- 前端 `apps/desktop/src/lib/types.ts` 增补 `CheckSeverity`、`CheckVersionIssue`、`CheckConfigIssue` 与 `CheckReport` 新字段；`CheckDialog.svelte` 按分类渲染卡片与严重度统计；`i18n/zh.ts`、`i18n/en.ts` 增加分类名、码标题、排查建议文案；`dev/mockApi.ts` 提供新字段与配置样例（复用 `dev/fixtures.ts` 既有的版本 / 替换数据）。

### 兼容与迁移

- 无破坏性变更：`/api/check` 只新增字段，既有字段与条目形状不变；旧前端忽略新字段仍可工作；`settings.json`、`ModsConfig.xml` 格式与扫描 / 排序行为不变。
- `ModSummary.warnings` 的 `version_mismatch` / `use_this_instead` 沿用 ADR 0016 D4 机器码与响应形状；版本来源新增 `Version.txt` 优先回退后，列表提示与检查结果可能比以前多判定出部分实例的版本不匹配（此前只读 `ModsConfig.xml`，未配置或被清空时拿不到版本）。
- 回滚：本 ADR 只改只读检查与提示展示，不写任何用户数据；回滚代码即可，无数据迁移。

### 边界与例外

- 未声明 `supportedVersions`（空）不报版本不匹配，与 Python `is_version_mismatch` 一致；若后续需要提示元数据缺失，另加问题码。
- 配置类不检查模组在游戏内的 Mod Settings、`Prefs.xml` 或存档内配置；这类问题需要进游戏或看 `Player.log`，不在静态检查范围。
- `unknown_active_package` / `duplicate_active_entry` 基于已保存的 `ModsConfig.xml`；用户在管理器内尚未保存的激活列表修改由现有保存提示负责，不作为问题上报。
- `path_missing` 只给字段角色与建议，不在响应或错误消息里回显真实目录；`game_folder` 未配置时仍可回退 `ModsConfig.xml` 版本并继续其它检查。
- 外部规则里的 `incompatibleWith` 仍只做存储与编辑，不进入检查（维持 ADR 0016 D2）；检查的 `incompatibleWith` 只来自 About 合并规则。
- 扫描 `target_version` 仍沿用 core 默认值（`instance.rs:110-118`），本 ADR 不把游戏版本接入 `ByVersion` 扫描；这属于扫描口径变更，需另立 ADR 并同步排序 / XML golden。

## 测试清单

- **领域单测（core，`crates/core/tests/check.rs`）**：版本来源优先级（`Version.txt` 覆盖 `ModsConfig.xml`、缺失回退、都缺失时不报 `version_mismatch` 而报 `game_version_unknown`）；`supportedVersions` 为空不判定；`ModIdsToFix.xml` 命中与 `ignore_warnings` 抑制；`use_this_instead` 按 `published_file_id` 命中与未命中；配置诊断（ModsConfig 读取失败、未知 activeMods packageId 大小写变体、重复 active 条目、目录字段缺失、配置目录缺失不重复报）；分类严重度计数与排序。
- **HTTP E2E（`crates/server/tests/api_e2e.rs`，H14 离线）**：`GET /api/check` 返回新增字段与计数；`game_version` 与两路来源回退；`version_issues` / `config_issues` 条目形状与排序；`unknown_active_paths` 保留；所有响应不含真实路径或目录名；设置只读时仍 200；`ModSummary.warnings` 与 `version_issues` 判定一致。
- **前端**：`apps/desktop/src/lib/api.test.ts` 补 `/api/check` 新字段契约；`npm run check`（svelte-check）通过；`make ui` 检查 760 / 1024 / 1440 无横向溢出；`?mock=1` 手动验证分类卡片、严重度计数与排查建议展示。
- **门禁**：文档阶段 `make doc-lint`、`make constraint-check`、`make adr-check`；实现阶段 `make check`、`make ui`。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 分类表落地；core 版本 / 配置判定与共享版本解析；`/api/check` 增量字段与脱敏映射；`CheckDialog` 分类展示、严重度统计与排查提示；mock / fixture / i18n 同步；规格书回填 | 中 |

## 后果

- **正向**：检查结果按「版本兼容 / 依赖 / 冲突 / 加载顺序 / 完整性 / 重复 / 配置与环境」7 类呈现，用户可按严重度与分类快速定位；补上版本不匹配、推荐替代、ModsConfig 异常与游戏版本未知等此前看不到的问题；每条问题带稳定码与排查建议，后续加检查项只需加码与文案。
- **负向**：`/api/check` 每次请求需额外读 `Version.txt`、`ModsConfig.xml` 与辅助库（均为小文件，在 blocking 池执行）；`version_issues` / `config_issues` 增加响应体积与前端渲染分支；版本来源新增 `Version.txt` 后，列表提示与检查的版本判定需同步更新测试断言。
- **风险与缓解**：`ModsConfig.xml` 很大或异常时读取失败——按 `mods_config_unreadable` / `game_version_unknown` 降级，不使检查 500；辅助库缺失 / 损坏——按空集降级不误报；路径泄露——response 结构只允许 `path_hash`、packageId、字段角色与计数，并在 `check_view` 单测断言序列化文本不含 `C:/` 或目录名。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 进行中 | `crates/core/src/check.rs`、`crates/core/tests/check.rs`、`crates/server/src/check_view.rs`、`crates/server/src/api.rs`、`crates/server/src/mods_view.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/components/CheckDialog.svelte`、`apps/desktop/src/app.css`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`、`apps/desktop/src/lib/api.test.ts`、`docs/specs/0006-http-api.md`、`docs/specs/0007-http-api-integrations.md` | `crates/core/tests/check.rs`（版本来源、版本问题抑制、配置诊断与计数）、`crates/server/tests/api_e2e.rs`（`check_reports_version_and_config_issues_classified_without_paths` 等）、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | — |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Accepted；P0 代码、测试与规格书已完成且门禁通过，因工作区存在他人在途改动按 AGENTS.md 停在提交前。
- 已完成：core 新增 `Severity` / `VersionIssue` / `ConfigIssue` / `CheckContext` 与 `check_with_context()`，下沉 `resolve_game_version_major_minor`、`is_version_mismatch`、`replacement_for`；`/api/check` 增量返回计数、`game_version`、`version_issues`、`config_issues`，只读当前实例 `Version.txt`、`ModsConfig.xml`、`ModIdsToFix` / 替换库 / `aux.db.ignore_warnings` 并按角色回报缺失目录；`mods_view` 列表提示复用同一版本来源与判定；`CheckDialog` 按 7 类卡片展示严重度、范围、关键事实与排查建议，i18n / mockApi / 前端类型与测试同步；S0006 / S0007 已补契约。
- 下一步：人工确认工作区改动边界并提交本次路径（提交后把 P0 状态改为「已落地」、填 commit sha，Status 改为 Implemented）；如需视觉验收，用 `?mock=1` 查看 7 类卡片与严重度计数。
- 验证：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`npm run check`、`npm test`、`npm run build`、`make check-fast` 与三个文档脚本均通过；`Makefile` 要求 Windows 走 Git Bash 的 `make` 入口。
- 已知坑：工作区有 ADR 0015 / 0016 / 0018 的在途改动，多个本 ADR 目标文件（`api.rs`、`mods_view.rs`、`types.ts`、`i18n`、`CheckDialog.svelte`、S0006 / S0007 / `api_e2e.rs`、`app.css`）同时含他人未提交内容，提交时需按 hunk 核对避免混入；`ModsConfig` 诊断必须读已保存文件，不能从内存激活列表反推；`unknown_active_paths` 仍按数量计入 `total_issues`，界面以单行 `unknown_active_path` 呈现；`Version.txt` 含 `rev` 后缀只取前两段数字；`ModIdsToFix` 按小写 packageId 比较；脱敏测试断言响应不含 `C:/secret` 与 `Version.txt`。