# ADR 0016: 规则编辑器、辅助库与数据库工具（ADR 0012 P2）

Status: Implemented
Date: 2026-12-16
Related: ADR 0004、ADR 0007、ADR 0010、ADR 0012（D2 / P2）、ADR 0015；`crates/core/src/db/`、`crates/core/src/mods/`、`crates/server/src/api.rs`、`crates/server/src/mods_view.rs`、`crates/server/src/settings.rs`、`apps/desktop/src/lib/rules.ts`、`apps/desktop/src/components/tools/RuleEditorTab.svelte`、`apps/desktop/src/components/pages/DatabasePage.svelte`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`docs/specs/0002-data-layout-and-settings.md`、`docs/specs/0004-database-formats.md`、`docs/specs/0006-http-api.md`、`docs/specs/0007-http-api-integrations.md`

## 背景

ADR 0012 把第 2 批（P2）定为「规则与数据库」，退出标准是：规则 round-trip 保留未知字段；五个库可更新 / 校验并与 Python 版互读；DB Builder 在 fixture / mock server 上成功，有进度与取消。ADR 0015 已完成外部库的在线更新与六个库的状态展示，但其余缺口仍在：

- **规则编辑**：`GET / PUT /api/rules/{source}` 已读写完整 `ExternalRules`，Rust `ExternalRule` 把未知字段收进 `extra`（`crates/core/src/db/model.rs`），能 round-trip，但前端 `rules.ts` / `RuleEditorTab.svelte` 只认识四个排序表，无法编辑 `incompatibleWith` 与 `comment`。Python `rule_editor_panel.py` 把 `incompatibleWith` 当普通目标表编辑，comment 挂在目标条目或布尔标志上（字符串或数组）；而 `metadata_factory.py:713-722` 的外部规则解析**只消费**排序四字段，`incompatibleWith` 不进入排序器。
- **三个辅助库**：ADR 0015 P1 已接入 `no_version_warning`、`use_this_instead`、`rimworld_versions` 的更新与状态，但 `crates/core/src/db/verify.rs` 的 `DbKind` 只有三个库，HTTP / CLI 校验都不认辅助库；`crates/server/src/mods_view.rs:334` 的 `warnings` 恒为空，列表不显示版本不匹配与替代提示。
- **DB Builder / Compare / Merge**：目前只有 CLI 与 `POST /api/dbs/update {key:"steam"}` 的在线更新，没有覆盖 / 合并语义的独立入口；Python `db_builder.py:292-386` 的比较 / 合并逻辑没有 HTTP 面，数据库页也没有入口。
- **元数据源设置**：`crates/core/src/settings/mod.rs:139-159` 已有五个库的来源 / 路径 / URL / 仓库字段，但 `crates/server/src/settings.rs` 的 `SettingsSummary` / `SettingsPatch` 白名单未暴露，设置页不能改；ADR 0015 D6 把来源编辑控件留到 P2。

ADR 0012 D2 要求 P2 动工前另开子 ADR 锁定新增的 HTTP 端点、配置字段与设置页契约；本 ADR 只覆盖 P2，不改变 ADR 0015 的更新管线。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 分期与范围 | P0 做规则编辑器补齐、三个辅助库的领域加载 / 校验 / 列表提示；P1 做 DB Builder / Compare / Merge 端点与数据库页子视图、五组元数据源设置。外部库下载 / Git 同步沿用 ADR 0015，不重做 | 规则与辅助库读写都在 `core`，先补数据面与列表提示可独立验收；DB 工具与设置面涉及新端点和前端页壳，拆开能减少单次回归面 | 全部塞进一次提交（规则、core 校验、server 端任务、三个新端点、两个页面同时改）；把 DB 工具继续留在 CLI / Python（P2 验收要求接入数据库页） | `crates/core/src/db/`、`crates/core/src/mods/`、`crates/server/src/api.rs`、`apps/desktop/src/` |
| D2 | `incompatibleWith` 与 comment 的语义 | 规则 JSON 里 `incompatibleWith` 作为显式字段读写（`OrderedMap<SubExternalRule>`，空时省略），目标条目与 `loadTop` / `loadBottom` 的 `comment` 保持 `TextOrList`（字符串或字符串数组）原样 round-trip；前端可增删 `incompatibleWith` 目标、编辑目标 comment 与标志 comment。编辑 comment 写回字符串，清空则删除 comment 键但保留同条目其它未知字段；显示数组 comment 时取第一个非空项（与 Python 编辑器一致）。**外部规则的 `incompatibleWith` 不进入排序器**，`load_top` / `load_bottom` 等既有排序口径不变 | Python `create_rules_from_external_rules` 只消费排序四字段，外部 `incompatibleWith` 只存于规则库供编辑器 / 其它工具使用；若把它接入排序会偏离 Python golden（H7 / ADR 0012 I1） | 把外部 `incompatibleWith` 合并进 `SortExternalRule`（改变排序结果与警告，破坏 H7）；只靠 `extra` 透传而不加类型字段（前端只能盲改，模型层无法保证注释 / 目标结构）；把 comment 拆成新字段或要求顶层 `comment`（与社区库格式不兼容） | `crates/core/src/db/model.rs`、`crates/server/src/api.rs`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/rules.ts`、`apps/desktop/src/components/tools/RuleEditorTab.svelte` |
| D3 | 辅助库的规范读路径与校验 | 三个辅助库统一读规范路径：`dbs/ModIdsToFix.xml`、`dbs/UseThisInstead/replacements.json.gz`、`dbs/rimworld-versions/rimworld_versions.json`；`DbKind` 增加 `NoVersionWarning` / `UseThisInstead` / `RimworldVersions`，`verify` 与 `/api/dbs/{key}/verify`、`rimsort db verify` 共用同一套领域校验。判定复用现有 `VerifyReport` 字段：NoVersionWarning 报 `entries`、大小写归一后的 `duplicate_keys`、空 `<li>` 的 `empty_package_id`；UseThisInstead 报替换条目数、上游 `rules` 数组重复的 `oldWorkshopId`、`newPackageId` 为空的 `empty_package_id`；RimworldVersions 只要求合法 JSON 且顶层为对象或数组，`entries` 按顶层对象 / 数组条目数（与 ADR 0015 状态计数一致） | ADR 0015 D2 已确立规范库为 Rust 全部读路径的统一入口，规范库名沿用 S0002 / S0004；校验放 `core::db::verify` 才能让 CLI / HTTP / UI 不漂移；RimworldVersions 上游结构由仓库维护，强约束字段会拒绝未来格式 | 校验直接读 `dbs/<仓库名>/` 原始仓库文件（与 Python 互读时出现两份来源，状态 / 校验 / 提示可能不一致）；为三个辅助库另造一套校验 JSON 响应（前端与 CLI 多套解析）；RimworldVersions 强制 `versions` / `depots` 形状（当前 canonical 测试样本是版本→packageId 映射，上游还会变） | `crates/core/src/db/verify.rs`、`crates/core/src/db/io.rs`、`crates/core/src/db/mod.rs`、`crates/server/src/api.rs`、`crates/cli/src/cmd/db.rs` |
| D4 | 列表提示（版本不匹配 / 推荐替代） | `ModSummary.warnings` 增加稳定机器码，固定顺序 `version_mismatch`、`use_this_instead`；`ModDetail` 增加可选 `replacement`（`name / author / package_id / workshop_id / versions`）。判定对齐 Python `metadata_controller.py:460-506`：`version_mismatch` 要求模组有 `supportedVersions`、当前实例 `ModsConfig.xml` 的游戏版本可解析出 `主.次` 且不在支持列表中；包名小写命中 `ModIdsToFix.xml` 则抑制。`use_this_instead` 按模组 `published_file_id` 精确匹配替换表。辅助库缺失、损坏或对应 `external_*_metadata_source = Disabled` 时不报错、不出提示；`aux.db` 的 `ignore_warnings=true` 时该模组两类警告都不下发。列表与详情每次请求在 blocking 池里读取规范库并计算，不缓存警告；辅助库解析失败只影响提示，不使列表 500 | Python 列表在显示前过滤 `ignore_warning_list` 且用 `no_version_warning` 抑制版本警告，按 `published_file_id` 找替代；`ModSummary.warnings` 字段已在契约中，补机器码是加法变更；前端列表 / 详情需要替代名称与工坊 id，放 `ModDetail` 避免列表每行膨胀 | 在扫描阶段把警告写进 `ListedMod`（设置切 Disabled 或辅助库更新后需要重扫，且扫描结果与库状态耦合）；直接下发中文文案（i18n 无法切换）；把 `incompatibleWith` / 缺失依赖也塞进 `ModSummary.warnings`（这些已有 `/api/check` 与排序警告两套通道，重复且语义混杂） | `crates/server/src/mods_view.rs`、`crates/server/src/api.rs`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/components/DetailDrawer.svelte`、列表行组件、`apps/desktop/src/lib/i18n/{zh,en}.ts` |
| D5 | DB Builder 契约 | 新增 `POST /api/dbs/build`（body 可选 `{ "include_dlc_deps": bool=true, "update_existing": bool=false }`，未知字段 400），成功后返回 `202 { task_id }`，任务 `kind = "db"`；API key 取 `settings.json` 的 `steam_apikey`（缺失 / 空白在起任务前 400，不回显 key），WebAPI 根地址用 `AppState::steam_base()`（测试注入本地 stub），进度与取消复用任务模型、`CancelToken` 与 `POST /api/tasks/{id}/cancel`。成功后先 `backup_db` 备份现有 `dbs/steamDB.json`，`update_existing=true` 走 `update_steam_db` 流式合并保留本地字段，`false` 走 `save_steam_db` 原子覆盖；失败 / 取消不改旧库。不提供「从已安装模组 About.xml 播种」的 `all_mods` 模式（当前 `build_steam_db` 只有 QueryFiles 全量发现） | 既有 `run_steam_full_update` 已有完整的发现 / 详情 / 进度 / 取消与 `state.set_steam_base` 测试钩子，补一个明确入口即可满足验收；`update_existing` 默认 `false` 与 Python `build_steam_database_update_toggle=False` 一致；不暴露 API key 到设置摘要（H12） | 复用 `POST /api/dbs/update {key:"steam"}` 承载 Builder（其语义受 `external_steam_metadata_source` 影响，`Configured file path` 会读文件而非联网构建，且无覆盖选项）；把构建放同步 handler（无进度、难取消）；支持 `all_mods` 但 core 不实现（范围膨胀到扫描耦合） | `crates/server/src/api.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/tools/DbBuilderTab.svelte` |
| D6 | Compare / Merge 契约 | 新增 `POST /api/dbs/compare` 与 `POST /api/dbs/merge`，只针对 Steam 数据库（当前 `dbs/steamDB.json` 与 `backups/db/` 下的 `steamDB-*` 备份）：输入 `DbFileRef` 为 `{ "kind": "current" }` 或 `{ "kind": "backup", "name": "<文件名>" }`，文件名必须等于 `file_name()`、无路径分隔符且位于 `backups/db/`，否则 400 / 404。`GET /api/dbs` 每项增加 `backups: string[]`（最近 50 个，按修改时间倒序，只给文件名）。Compare 对齐 Python `db_builder.py:292-338`：从两份 JSON 的 `database` 对象提取 `dependencies`（数组或对象键），遍历 B 的条目，跳过 A 中 `unpublished=true` 或缺 A 条目无依赖的项，仅在 A 依赖集非空且与 B 不同才列入差异，响应 `{ "total_a", "total_b", "discrepancies": [{ "mod_id", "name", "deps_a", "deps_b" }] }`，数组排序保证确定性；只读不写盘。Merge 用 `crates/core/src/db/merge.rs` 的 `MergeOptions::db_builder()` 把 `source` 递归合并进 `base`，写回规范 `dbs/steamDB.json` 前 `backup_db`，原子写并触发 `DbsChanged`，响应 `{ "entries", "message": "Steam 库已合并：N 条" }`。两者同步在 `spawn_blocking` 执行（非任务）；设置只读时 Merge 409、Compare 仍可读 | Python 的 Compare / Merge 对话框明确只面向 Steam DB，差异报告只读取 `database.*.dependencies`；只允许当前库与备份目录内的文件名，前端无需接触真实路径（I4），且每个输入都在 `backups/db/` 可回退；合并固定写回规范库并在写前备份（ADR 0012 I3） | 允许任意绝对路径输入（违反 I4，且前端没有可靠文件选择器）；把 Compare / Merge 做成异步任务（小库毫秒级，徒增轮询与取消复杂度）；只做只读 Compare、不落 Merge（Python 已有且 P2 要求接入）；支持所有六个库的泛型合并（XML / gzip / 规则库语义不同，`merge_value` 不适用） | `crates/core/src/db/compare.rs`（新增）、`crates/core/src/db/merge.rs`、`crates/server/src/api.rs`、`crates/server/src/lib.rs`、`crates/server/src/state.rs` |
| D7 | 元数据源设置契约 | `SettingsSummary` / `SettingsPatch` 增加五个库共 20 个与 `settings.json` 同名的扁平字符串字段：`external_<库>_metadata_source`、`external_<库>_file_path`、`external_<库>_url`、仓库字段（`steam` / `community_rules` 用 `external_*_metadata_repo`，三个辅助库用 `external_*_repo_path`）。`source` 写只接受 `Configured URL` / `Configured git repository` / `Configured file path` / `Disabled` 四值；旧值 `Configured Path` 读时按 `Configured file path` 展示，写入规范化。`PATCH /api/settings` 把补丁应用到当前设置后校验**最终组合**：URL 来源要求 `_url` 非空且 `http(s)`；git 来源要求仓库字段非空且通过 ADR 0015 的 `validate_git_repo_url`；本地文件来源要求 `_file_path` 非空；`Disabled` 不校验其它字段（保留原值）。单字段最长 2048 字符、拒绝 NUL / CR / LF。只读设置 409；未知字段 400；不暴露、不允许 PATCH `steam_apikey`。来源字段变更后刷新 `AppState` 设置快照并触发 `ModsChanged` 事件（列表警告会随 Disabled 变化） | 沿用 ADR 0012 D7「与 `settings.json` 同名扁平字段」的先例，不引入嵌套对象破坏旧前端；最终组合校验避免单独改 source 留下空 URL 的坏状态；设置里已有默认值，不需要迁移；不暴露 API key 遵循 H12 | 改成 `metadata_sources` 嵌套对象（破坏既有 `SettingsSummary` 平铺契约与前端测试）；在 PATCH 时校验 URL 可达 / 文件存在（离线或共享盘暂不可用时会卡住保存，更新任务会给出运行期 400）；允许 `steam_apikey` 读写（敏感值不应通过 GET 摘要回传）；把来源设置塞进数据库页（属于设置页的「设置」职责，数据库页管更新与状态） | `crates/server/src/settings.rs`、`crates/server/src/api.rs`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/lib/i18n/{zh,en}.ts` |
| D8 | 前端页面归属与交互 | 保持五页不变：数据库页顶部加「数据库 / DB Builder」二级切换（复用现有 `DatabaseTab`，新增 `DbBuilderTab`）；DB Builder 页内分 Build / Compare / Merge 三张卡，Build 显示进度条、阶段文案与取消按钮，Compare 展示差异列表（工坊链接用新窗口打开），Merge 二次确认后覆盖当前 Steam 库并刷新 bootstrap。设置页增加「数据库来源」分组，五个库各一张卡（来源下拉 + 条件显示的 URL / 仓库 / 路径输入），保存走 `PATCH /api/settings`。列表行与详情抽屉按 `warnings` 机器码显示提示与替代建议；760 / 1024 / 1440 无横向溢出 | ADR 0012 D3 明确 DB Builder 子视图放数据库页，不新增一级导航；现有设置页已按分组表单实现，沿用同一保存模式；列表提示需要 i18n | 新增一级「工具」页（破坏 ADR 0010 导航）；把 DB Builder 做成弹窗（进度 / 差异列表空间不足，窄屏更差）；设置页直接写 `settings.json`（绕过只读护栏与备份） | `apps/desktop/src/components/pages/DatabasePage.svelte`、`apps/desktop/src/components/tools/DbBuilderTab.svelte`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/components/DetailDrawer.svelte`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts` |

门禁：`Proposed` → `Accepted` 前本表不得有「待定」。

## 不变量

- **I1 规则 round-trip 不丢数据**：`GET /api/rules/{source}` → 前端编辑 → `PUT` 后，未编辑的规则键、目标条目、comment 数组、未知字段逐字保留；`incompatibleWith` 与 comment 编辑只增删对应键，不重建规则对象；服务端仍统一盖 `timestamp`。外部规则的 `incompatibleWith` 不进入排序器，排序 golden 结果不变（H7）。
- **I2 辅助库提示只读且可降级**：列表 / 详情计算提示只读规范路径，不写任何文件；辅助库缺失 / 损坏 / 来源 `Disabled` 时返回空提示而不使列表失败；`ignore_warnings=true` 时该模组不下发 `version_mismatch` / `use_this_instead`；`warnings` 机器码顺序固定为 `version_mismatch` 在前、`use_this_instead` 在后。
- **I3 数据库工具安全**：Build / Merge 写 `dbs/steamDB.json` 前必须备份到 `backups/db/` 且原子写；失败 / 取消后旧库逐字节不变；Compare 不改盘；`GET /api/dbs` 与 Compare / Merge 只接受库 key 或 `backups/db/` 内的备份文件名，绝不下发或接受任意绝对路径（I4）；网络只经 `crates/integrations`（H5）。
- **I4 设置校验与只读护栏**：`SettingsSummary` 新增字段全部与 `settings.json` 同名，未知字段 / 非法枚举 / 缺少来源必填值返回 400；只读设置 409；不得在摘要、错误、日志中回显 `steam_apikey`（H12）；旧 `Configured Path` 值读取后按 `Configured file path` 处理并规范化保存。
- **I5 校验口径统一**：六个库的 `verify` 判定只在 `crates/core/src/db/verify.rs` 实现，CLI `rimsort db verify` 与 `GET /api/dbs/{key}/verify` 只做参数映射与输出；新增辅助库的 `VerifyReport` 字段语义固定在本 ADR D3，不得在 server 另写一套检查。

## 方案

### P0：规则编辑器与辅助库

1. **规则模型与编辑（D2）**
   - `crates/core/src/db/model.rs` 的 `ExternalRule` 增加 `incompatible_with: OrderedMap<SubExternalRule>`（`#[serde(rename = "incompatibleWith", default, skip_serializing_if = "is_empty_map")]`）；原有 `extra` 继续保留其它未知键。
   - `apps/desktop/src/lib/rules.ts`：`RuleSide` 扩为 `loadAfter | loadBefore | incompatibleWith`；`RuleView` 增加 `incompatibleWith`；`RuleTarget` 带 `comment`；新增 `setRuleTargetComment` / `setRuleFlagComment` / `ruleCommentText`（数组取第一个非空项）；`addRuleTarget` / `removeRuleTarget` 对三类表通用；`ruleTargetCount` / `hasRuleContent` / `pruneRulesDocument` 覆盖 `incompatibleWith` 与空数组 comment。
   - `RuleEditorTab.svelte` 增加「不兼容」目标区（添加 / 移除 target、编辑 name 与 comment），并为 `loadAfter` / `loadBefore` / `incompatibleWith` 目标及 `loadTop` / `loadBottom` 提供 comment 编辑；保存路径沿用现有 `PUT /api/rules/{source}`。
2. **辅助库领域与校验（D3）**
   - `DbKind` 增加三个变体及 `file_name` / `parse` / `label`；`db_path` 使用规范路径（`UseThisInstead/replacements.json.gz`、`rimworld-versions/rimworld_versions.json`）。
   - `verify.rs` 增加 `verify_mod_ids_to_fix` / `verify_replacements` / `verify_rimworld_versions`；`load_replacements` 的 `rules` 数组重复 `oldWorkshopId` 检测只在 `verify` 侧统计，不改变加载结果；`json_entry_count` 下沉到 core 供状态与校验共用。
   - `/api/dbs/{key}/verify` 的 `parse_db_key` 增加 `no_version_warning` / `use_this_instead` / `rimworld_versions`，label 与 `/api/dbs` 保持一致；错误提示列出全部六个别名。CLI `Target` 增加 `NoVersionWarning` / `UseThisInstead` / `RimworldVersions`（clap kebab-case：`no-version-warning` 等），`all` 扩为六个库，缺失文件仍跳过。
3. **列表提示（D4）**
   - `mods_view::list` / `detail` 接收当前设置摘要与当前游戏版本（`api.rs` 从 `state.settings_summary()` 与实例 `ModsConfig::from_file` 取得并传入）；内部每次请求读取规范辅助库（`load_mod_ids_to_fix` / `load_replacements`），解析失败按空集处理。
   - `summarize` 输出 `warnings`；`detail` 额外在命中替换表时填 `replacement`。前端 `ModSummary.warnings` / `ModDetail.replacement` 类型补齐；详情抽屉在警告区显示 i18n 文案与替代信息（工坊链接 `https://steamcommunity.com/sharedfiles/filedetails/?id=<workshop_id>`），列表行用提示图标 / 文案；mock 数据补两种警告样例。

### P1：数据库工具与元数据源设置

1. **DB Builder（D5）**
   - `POST /api/dbs/build`：解析可选 body（缺省 `{}`）；校验 `settings.steam_apikey` 非空、设置非只读，失败分别在起任务前返回 400 / 409；创建 `kind="db"` 任务，异步跑 `build_steam_db_with_cancel`（`SteamBuildConfig.base_url = state.steam_base()`，`include_dlc_deps` 来自 body，`expiry_secs` 沿用现有全量更新对 `database_expiry` 的读取）。进度回调更新任务百分比与阶段文案，取消令牌与 `task_is_active` 联动；成功后按 `update_existing` 选择 `update_steam_db` 或 `save_steam_db`，写前 `backup_db`，成功 `finish_db_update` 发 `DbsChanged`。
   - 与现有 `run_steam_full_update` 共用构建 / 进度 / 取消辅助函数，避免复制两份进度逻辑。
2. **Compare / Merge 与备份列表（D6）**
   - `crates/core/src/db/compare.rs` 放纯函数 `compare_steam_databases(a: &Value, b: &Value) -> CompareReport` 与 `steam_db_ref` 解析辅助；对 `database` 缺失 / 非对象按空库比较；依赖提取兼容数组与对象键；输出按 `mod_id` 排序。
   - `GET /api/dbs` 的 `DbStatus` 增加 `backups: Vec<String>`：按库规范文件名前缀（`steamDB-` 等）扫描 `backups/db/`，文件名去重，按修改时间倒序截取 50 个；只返回文件名。
   - `POST /api/dbs/compare`：解析 `{a, b}`（未知字段 400），解析 `DbFileRef`（备份名非法 400、文件不存在 404），读取两份 JSON（格式错误 422 或 400，按既有 `read_json_value` 错误映射）→ `spawn_blocking` 调 `compare_steam_databases` → 200。
   - `POST /api/dbs/merge`：解析 `{base, source}`，检查只读（409），读两份 JSON，`merge_value(&mut base, &source, &MergeOptions::db_builder())`，`backup_db` 后用 `write_json_value` 原子写 `dbs/steamDB.json`，触发 `DbsChanged`，返回 `{entries, message}`。
   - 路由注册在 ready 路由层（与 `/api/dbs/update` 同级），body 限制沿用现有 64 MiB。
3. **元数据源设置（D7）**
   - `SettingsSummary` 末尾追加 20 个字段并更新 `from_settings` / `defaults`；`SettingsPatch` 逐键解析（字符串类型、长度、控制字符），`apply_to` 与 `apply_settings` 写入 `Settings` 对应字段（沿用 `SettingsStore::save` 既有备份 / 原子写与只读检查）。
   - 在 `apply_settings` 写盘前对合并后的设置调用 `validate_external_sources(&Settings)`：按每个库的最终 `metadata_source` 检查对应 URL / 仓库 / 路径，错误文案带字段名且不回显 URL 中凭据；`Configured Path` 归一为 `Configured file path`。
   - 设置变更触及 `external_*` 任一字段时，写盘成功后刷新 `AppState` 设置摘要快照并 `state.emit(ServerEvent::ModsChanged { lists: vec!["active", "inactive"] })`，让列表提示刷新。
   - `SettingsPage.svelte` 增加「数据库来源」分组：五张库卡片（Steam 元数据、社区规则、免版本警告、Use This Instead、版本兼容库），来源下拉四选一，按选择显示 URL / 仓库 / 本地路径输入；`steam` / `community_rules` 的仓库字段绑定 `external_*_metadata_repo`，三个辅助库绑定 `external_*_repo_path`；保存成功更新摘要并 toast；mockApi / fixtures 同步字段。
4. **前端 DB Builder 视图（D8）**
   - `DatabasePage.svelte` 增加二级切换（`db.tab.databases` / `db.tab.builder`）；`DatabaseTab` 保持现状（只读 / 更新按钮 / 状态）。
   - `DbBuilderTab.svelte` 三卡：
     - Build：`include_dlc_deps`、`update_existing` 复选框 + 构建按钮；提交后轮询任务并显示进度与阶段，`running/queued` 时显示取消按钮（调用 `cancelTask`），终态 toast 并刷新 bootstrap；只读时禁用。
     - Compare：A / B 下拉（当前库 + `steam` 备份），比较按钮，结果摘要与差异表（mod id、名称、A / B 依赖集合、工坊链接）。
     - Merge：base / source 下拉（当前库 + `steam` 备份），合并按钮先弹二次确认（说明会覆盖当前 `steamDB.json` 且自动备份），完成展示消息并刷新 bootstrap。
   - `api.ts` / `mockApi.ts` 增加 `buildDb`、`compareDb`、`mergeDb`；`types.ts` 增加 `DbStatus.backups`、`DbBuildRequest`、`DbFileRef`、`DbCompareResponse`、`DbMergeResponse`；i18n zh / en 补全部新文案。

### 兼容与迁移

- 无破坏性变更：不改 `settings.json` 字段名与默认值、不改六个库的规范文件格式、不改 `communityRules.json` / `userRules.json` 结构；`ExternalRule` 增加显式 `incompatibleWith` 后旧规则文件照常读取，未知字段仍进 `extra`。
- `GET /api/dbs` 仅增加 `backups` 数组字段；`ModDetail` 仅增加可选 `replacement`；`ModSummary.warnings` 从恒空变为机器码数组——旧前端若不认识新机器码按普通字符串展示不崩溃，需在本次同步 i18n。
- `SettingsSummary` 末尾追加字段、`SettingsPatch` 扩展白名单，旧客户端忽略新字段即可；`PATCH /api/settings` 若不传外部来源字段不校验这些库的当前值（但若当前设置里已有非法组合，修改无关字段不会触发外部来源校验）。
- 回滚：数据库工具写前均有 `backups/db/` 备份；规则库 `PUT` 已有 `backups/rules/`；设置沿用 `SettingsStore` 既有写前备份；辅助库更新备份沿用 ADR 0015。

### 边界与例外

- 外部规则的 `incompatibleWith` 只做存储与编辑，不参与排序或 `/api/check` 的不兼容判断（D2；Python `create_external_rules` 口径如此）。模组 `About.xml` 的 `incompatibleWith` 仍按现有排序 / 检查逻辑处理。
- `rimworld_versions` 在 P2 只做状态 / 更新 / 校验 / 设置 / 版本记录计数，不实现 Python `download_rimworld_dialog.py` 的游戏版本下载界面（属 P4 外部工具）。
- DB Builder 只跑 WebAPI 全量发现（`no_local` 等价模式），不实现 Python `all_mods` 的「先用已安装模组 About.xml 播种」模式；`all_mods` 若需要另立 ADR。
- Compare / Merge 只支持 Steam DB 的当前库与 `backups/db/` 备份，不支持任意本地文件路径选择或其它五个库；这与 Python 对话框的 Steam DB 语义一致，也避免前端触碰真实路径（I4）。
- 设置页不提供 `steam_apikey` 编辑（H12）；DB Builder 缺 key 时提示用户在 `settings.json` 配置，API key 管理归 P5 设置收口。

## 测试清单

- **领域单测（core）**：`ExternalRule` 带 `incompatibleWith` / 字符串与数组 comment / 未知字段的 round-trip；`load_sort_rules` 不受 `incompatibleWith` 影响（golden）；三个辅助库 `verify` 的干净 / 重复键 / 空项 / 坏 JSON / 非对象顶层；`compare_steam_databases` 对齐 Python 的跳过 unpublished、缺 A 条目、空 A 依赖、依赖数组 / 对象、排序确定性；`merge_value` 既有用例保持通过。
- **HTTP E2E（`crates/server/tests/api_e2e.rs`，H14 离线）**：`GET / PUT /api/rules/user` 保存并回读 `incompatibleWith` + comment + 未知字段；`/api/dbs/{key}/verify` 对三个辅助库的存在 / 缺失 / 损坏报告；列表与详情在 `ModsConfig.xml` 版本不匹配、`ModIdsToFix.xml` 豁免、`replacements.json.gz` 命中、来源 `Disabled`、`ignore_warnings` 五种组合下的 `warnings` / `replacement`；`POST /api/dbs/build` 用本地 Steam stub（`state.set_steam_base`）验证进度 / 成功覆盖与合并 / 缺 key 400 / 失败与取消保留旧库、有 `backups/db/` 备份；`POST /api/dbs/compare` 差异结果与非法备份名 400 / 缺失 404；`POST /api/dbs/merge` 写回并备份、只读 409；`GET / PATCH /api/settings` 20 个字段持久化、四类来源校验、非法枚举 / 空 URL / 未知键 400、只读 409、`Configured Path` 归一；`GET /api/dbs` 返回备份文件名。
- **CLI E2E（`crates/cli/tests/db_verify_e2e.rs`）**：`rimsort db verify all` 六个库（含缺失跳过）；三个辅助库独立 target 的退出码 0 / 1 / 2。
- **前端**：`rules.test.ts`（14 例）覆盖 `incompatibleWith` / comment / 未知字段 / prune；`api.test.ts` 与 `dev/mockApi.test.ts` 覆盖 DB 三端点、settings 20 字段、`backups`、`replacement` 契约与 mock；`svelte-check`、`make ui`（三档宽度无横向溢出）。组件级 DOM 测试因新增依赖需评审未落地（AGENTS §7），以契约 + mock 测试 + 构建检查覆盖。
- **手动验证**：用临时 `RIMSORT_HOME` 与本地 fixture 在数据库页完成 Build（mock Steam API 或本地 stub）→ Compare → Merge；设置页切换五库来源并验证列表提示随 Disabled 消失；Python 版读取 Rust 保存后的 `userRules.json`（含 `incompatibleWith` / comment）与辅助库规范文件确认互读。
- **门禁**：文档阶段 `make doc-lint`、`make constraint-check`、`make adr-check`；实现阶段 `make check`、`make ui`、`npm test`。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 规则编辑器补齐 `incompatibleWith` / comment；三个辅助库加载、`DbKind` / verify / CLI 扩展与列表提示 | 中 |
| **P1** | `POST /api/dbs/build`（进度 / 取消）、Compare / Merge、备份列表、数据库页 DB Builder 视图、五组元数据源设置与校验、设置页分组 | 中高 |

## 后果

- **正向**：规则编辑器可无损编辑社区库全部字段；辅助库可体检并参与列表提示；数据库页补齐 Build / Compare / Merge；五组元数据源可在设置页修改。
- **负向**：新增端点与字段，需要同步类型、mock、fixture 与契约测试；列表 / 详情每次读取辅助库，需控制单次请求开销（库小且按请求读取）。
- **风险与缓解**：辅助库损坏按 I2 降级；Build 写前备份、成功前原子替换并检查取消；来源非法时按最终组合校验并提示字段名。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/db/model.rs`、`crates/core/src/db/io.rs`、`crates/core/src/db/verify.rs`、`crates/server/src/mods_view.rs`、`crates/server/src/api.rs`、`crates/cli/src/cmd/db.rs`、`apps/desktop/src/lib/rules.ts`、`apps/desktop/src/lib/stores/rules.svelte.ts`、`apps/desktop/src/components/tools/RuleEditorTab.svelte`、`apps/desktop/src/components/DetailDrawer.svelte`、`apps/desktop/src/lib/list/ModRow.svelte` | `crates/core/tests/db_roundtrip.rs`、`crates/core/src/db/verify.rs` 单测、`crates/server/src/api.rs::sort_rules_tests`、`crates/server/tests/api_e2e.rs`、`crates/cli/tests/db_verify_e2e.rs`、`apps/desktop/src/lib/rules.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | `3df0a9b` |
| P1 | 已落地 | `crates/core/src/db/compare.rs`、`crates/server/src/api.rs`、`crates/server/src/lib.rs`、`crates/server/src/settings.rs`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/components/tools/DbBuilderTab.svelte`、`apps/desktop/src/components/pages/DatabasePage.svelte`、`apps/desktop/src/components/pages/SettingsPage.svelte` | `crates/core/src/db/compare.rs` 单测、`crates/server/src/settings.rs` 单测、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | `3df0a9b` |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented，P0 / P1 已落地；S0002 / S0004 / S0006 / S0007、本 ADR 与 ADR 0012 已同轮回填。
- 已完成：`ExternalRule.incompatibleWith` 与 comment round-trip；规则编辑器补齐 `incompatibleWith` / 目标与标志 comment；三辅助库 verify / CLI / 列表与详情提示；`/api/dbs/build|compare|merge`、`backups`、Build 取消 watcher；设置 20 字段摘要 / PATCH 校验 / `Configured Path` 归一 / `ModsChanged`；数据库页 DB Builder 与设置页来源分组。
- 未决：组件级 DOM 测试因仓库无 Svelte 测试依赖且新增依赖需评审未落地，由 `rules.test.ts` / `api.test.ts` / `mockApi.test.ts` 与 `svelte-check` / `make ui` 覆盖。
- 下一步：无后续期；ADR 0012 P3 已由 ADR 0019 落地；代码随 `3df0a9b` 提交。
- 已知坑：`load_sort_rules` 只映射排序四字段，`incompatibleWith` 不得并入 `SortExternalRule`；comment 清空删键保留未知字段；辅助库损坏静默降级为空提示；Build 失败 / 取消不动旧库；Compare `total_a/b` 含全部条目，仅差异跳过 unpublished；设置仓库字段 steam / community_rules 用 `_metadata_repo`，三辅助库用 `_repo_path`。