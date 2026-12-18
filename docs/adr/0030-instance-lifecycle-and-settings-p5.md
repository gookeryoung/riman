# ADR 0030: 实例生命周期、九组设置页与 P5 体验长尾

Status: Implemented（2026-12-18，P0 / P1 已落地，本机验证通过；发布前人工清单按 D7 留发布流程）
Date: 2026-12-17
Related: ADR 0012（对齐路线 P5）、ADR 0011（实例切换）、ADR 0008（配置与备份）；S0002、S0005
相关约束：H7、H10、H12、H14、H15、H18、H19

## 背景

ADR 0012 的 P5 批次（第 5 批：实例、设置与发布收口）尚未开始，范围包括：

- 实例创建 / 克隆 / 备份 / 恢复 / 删除。当前服务端只有 `GET /api/instances`、`POST /api/instances/switch` 与 `GET/PATCH /api/instance`，前端没有实例管理入口；Python 原版 `app/services/instance_service.py` 与 `app/controllers/instance_controller.py` 是行为参考。
- 九组设置页完整化。当前 `SettingsPage.svelte` 只有 7 组（general / sorting / launch / backup / paths / integrations / sources），若干已落盘的设置项没有界面，实例管理也缺少归属。
- 体验长尾：活动列表分隔线、翻译状态、存档对比提示与设置项接线。
- 发布收口：S0005 验收矩阵 #17 手工清单、2000+ 模组进游戏、安装包冒烟与文档状态同步。

本项新增多个写盘 HTTP 端点、`settings.json` 的 `active_mods_dividers` 读取 / 写入语义与任务 kind，按 AGENTS.md §3 与 ADR 0012 D2 属于 S2；2026-12-17 人工指示继续推进后依次实施方案 P0（实例生命周期）与 P1（九组设置页、分隔线、翻译与存档对比提示），均已落地。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 实例生命周期端点 | 新增 4 个受保护端点：`POST /api/instances`（body `{ name, clone_from?, copy_local_mods?, copy_workshop? }`，无 `clone_from` 为空白实例，有则为克隆）、`POST /api/instances/{name}/backup`、`POST /api/instances/restore`（body `{ archive, name?, overwrite? }`）、`DELETE /api/instances/{name}`。均返回 `202 + { task_id }`，任务 kind=`instance`、动作 `Create` / `Clone` / `Backup` / `Restore` / `Delete`；任务结束后前端刷新 `/api/instances`，全部操作不自动切换当前实例 | 克隆、归档、解压、删除数据目录是长任务，沿用 `202 + task_id` 和任务互斥比同步请求更安全且可取消；不自动切换避免用户意外改变当前上下文（切换仍走现有 `/switch`） | 同步执行复制 / 压缩（阻塞 HTTP 且无进度）；操作成功后自动切换（可能让用户误以为当前模组列表变了）；为每种操作新增 task kind（互斥表膨胀） | `crates/server/src/instance_lifecycle.rs`、`crates/server/src/api.rs`、`crates/server/src/lib.rs` |
| D2 | 实例数据与归档边界 | 新建 / 克隆目标目录固定为 `<RIMSORT_HOME>/instances/<name>`；拒绝空名、路径分隔符、`Default`（大小写不敏感）与已存在实例名。克隆只把源实例的 config 复制到新工作区 `InstanceData/Config`，`local_folder` 指向新工作区 `Mods` 并复制源本地模组（可选 `copy_local_mods`，默认 true）；`game_folder` 继承源路径，`workshop_folder` 默认继承源路径、`copy_workshop=true` 时才复制。备份写成 `<RIMSORT_HOME>/backups/instances/<name>-<UTC 时间戳>.zip`，ZIP 内是实例工作区与 `rimsort-instance.json`（schema_version=1、名称、4 个路径字段、run_args 等实例字段），不包含游戏安装目录与外部 workshop 目录 | 不复制数 GB 的游戏安装目录，避免磁盘占满与耗时；实例目录在数据根内，删除与恢复都可控；归档携带恢复所需的实例元数据，能独立还原一个实例 | 克隆整个游戏目录（体积与时间不可控，且游戏本体可共用）；备份整个 `game_folder` / `workshop_folder`（用户目录可能数十 GB）；把归档只存成设置片段（恢复后实例不完整） | `crates/server/src/instance_lifecycle.rs`、`crates/core/src/paths.rs` |
| D3 | 恢复 / 删除与保护规则 | 恢复只接受受管 `backups/instances/` 下的归档文件名或绝对 `.zip` 路径；先解压到 `<RIMSORT_HOME>/instances/.restore-<id>`，校验 `rimsort-instance.json`、拒绝越界路径 / 符号链接 / 设备文件、条目上限 200000、解压总大小上限 8 GiB，通过后原子改名为目标实例；目标存在必须显式 `overwrite: true` 且先备份旧工作区。恢复后的路径字段只保留真实存在的目录，不存在则清空并在任务 detail 给出数量。删除禁止 `Default` 与当前实例，只删 `<RIMSORT_HOME>/instances/<name>` 工作区与 settings 条目，绝不删除 `game_folder` / `config_folder` / `local_folder` / `workshop_folder` 指向的外部目录；删除前先把工作区改名为 `.deleting-<id>` 再移除设置，失败回滚目录名 | 防 Zip Slip / 符号链接逃逸 / 解压炸弹；防误删游戏与存档；当前实例被删除会导致运行态悬空，先让用户切换；先改名再改配置保证半途失败可恢复 | 允许恢复任意 ZIP 且不校验（任意目录写入风险）；删除时连同配置或模组目录 rmtree（H10 / 用户数据风险）；允许删除当前实例并自动回落 Default（行为隐式、可能删错） | `crates/server/src/instance_lifecycle.rs`、`crates/core/src/settings/mod.rs` |
| D4 | 实例操作护栏 | 所有实例写操作（创建 / 克隆 / 备份 / 恢复 / 删除）在设置只读时 `409`；存在未终态任务（`sort` / `apply` / `launch` / `git-install` / `zip-install` / `github-mod` / `instance`）时 `409`。设置写回统一走 `SettingsStore::save_with_backup`；实例任务成功 detail 只含 `{ action, name, file?, entries? }` 等不含绝对路径的字段，失败用固定中文消息 + `{ code }`，错误码取 `instance.invalid_name` / `instance.conflict` / `instance.not_found` / `instance.invalid_archive` / `instance.io` / `instance.cancelled` | 与现有只读 / 任务互斥口径一致；备份设置防坏写；不泄露本机路径（H12）；固定错误码便于前端 i18n 与 E2E 断言 | 只读模式仍允许写归档（破坏只读降级）；允许实例任务与排序并发（同写实例目录）；把绝对路径拼进错误消息（泄露用户目录） | `crates/server/src/instance_lifecycle.rs`、`crates/server/src/task.rs`、`crates/server/src/state.rs` |
| D5 | 九组设置页与摘要扩面 | `SettingsPage.svelte` 固定 9 组：general、appearance、sorting、launch、backup、paths、instances、integrations、sources。从 general 拆出 appearance（theme、locale、主题开关与显示相关项）；新增 instances 组复用 D1 操作与实例列表。`SettingsSummary` / `PATCH /api/settings` 只新增已有行为接线的白名单字段：`color_background_instead_of_text_toggle`、`include_mod_notes_in_mod_name_filter`、`enable_backup_before_update`、`enable_themes`；不改既有字段名与默认值，不引入无行为接线的死开关 | 九组覆盖原版设置能力且不新增一级导航（保持 ADR 0010 五页壳）；只暴露已落盘且已实现语义的字段，避免「开关无效」；沿用白名单校验与只读保护 | 直接照搬原版十个设置标签（超出 P5 的「九组」口径且与现有分组重复）；暴露全部 `settings.json` 字段（大量未接线 / 危险高级项）；把实例管理放成第六个一级页（违背 ADR 0010） | `crates/server/src/settings.rs`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/mockApi.ts` |
| D6 | 分隔线、翻译状态与存档对比 | 分隔线为纯界面概念：新增 `GET /api/mods/dividers` 与 `PUT /api/mods/dividers`，项格式 `{ id, label, after }`（`after` 为 `path_hash` 或 `null`；id 唯一、label ≤ 80 字符、`after` 必须为当前激活列表中的 `path_hash` 或 null），持久化到 `settings.json` 的 `active_mods_dividers`；不写入 `ModsConfig.xml`，不参与排序、导出与游戏启动。翻译状态为只读扫描标记：模组列表 / 详情显示是否缺少当前语言翻译（读 `Languages/` 目录判断，不修改模组，不做自动添加翻译）。存档对比为只读：按最新存档 modIds 与当前激活列表生成多 / 少 / 顺序不同提示，`show_save_comparison_indicators`（server 内部读取既有 `settings.json` 字段，不扩 PATCH 白名单）控制是否显示，不写存档 | 分隔线只影响展示，写进 ModsConfig.xml 会破坏 H7 / XML round-trip；翻译自动添加会改用户模组目录，风险高，先做只读提示；存档对比只读符合 H10；现有 `active_mods_dividers` 与 `show_save_comparison_indicators` 字段已存在，无需改 schema | 分隔线写进 `ModsConfig.xml`（游戏不认，破坏导出）；自动给模组加翻译文件（改第三方模组，可能被更新覆盖）；存档对比直接写 `.rws`（破坏存档风险） | `crates/server/src/api.rs`、`crates/server/src/mods_view.rs`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/components/DetailDrawer.svelte` |
| D7 | 发布收口与验收 | 代码侧验收：S0005 #17 手工清单可在界面完成（新建 → 克隆 → 备份 → 修改 → 恢复 → 切换 → 删除），设置九组可达且保存后重启仍生效，分隔线 / 翻译状态 / 存档对比提示可用；`make check`、`make ui`、`npm test -- --run` 与文档门禁全绿。发布侧（2000+ 真实模组进游戏、NSIS / 便携 zip / deb 产物冒烟、README / S0005 状态同步）仍按 ADR 0009 人工验证，不在本 ADR 自动验收范围 | 代码可自动化验证边界清晰；真实游戏与打包冒烟依赖外部环境（本机无完整 2000+ 模组与签名环境，H19 禁止测试联网）；避免把人工验收写成自动化承诺 | 用合成 fixture 声称 2000+ 模组进游戏通过（不真实）；在 CI 访问真实游戏目录或联网安装（违反 H14 / H19） | `docs/specs/0005-migration-roadmap.md`、`docs/specs/0002-data-layout-and-settings.md`、`README.md` |

## 不变量

- **I1 不删外部目录**：实例删除与覆盖恢复只触碰 `<RIMSORT_HOME>/instances/<name>` 与受管归档目录；任何指向游戏、配置、模组或 workshop 的外部路径只从设置中移除引用，不做递归删除。
- **I2 默认实例受保护**：`Default` 不能被删除、覆盖恢复或重命名；当前实例必须先切换后才能删除。
- **I3 先校验后落盘**：克隆、恢复先在临时目录 / 暂存路径完成并校验，再原子改名；失败清理暂存且不改 `settings.json`。
- **I4 归档不可逃逸**：恢复拒绝绝对路径、`..`、符号链接、设备文件、超过 200000 条目或解压超过 8 GiB 的归档。
- **I5 路径不出服务端**：实例生命周期响应、任务 detail / message 与错误响应不含绝对路径；归档只返回受管文件名。
- **I6 分隔线不参与游戏数据**：`active_mods_dividers` 不进入排序输入、`ModsConfig.xml` 导出或写回；分隔线 id 唯一且 `after` 必须指向当前激活模组的 `path_hash` 或 `null`。
- **I7 只读与互斥**：设置只读或存在未终态任务时，所有实例写操作与分隔线写入均拒绝并返回 `409`。

## 方案

### HTTP 端点

- `POST /api/instances`：`{ "name": string, "clone_from"?: string, "copy_local_mods"?: bool, "copy_workshop"?: bool }` → `202 + { task_id }`。
- `POST /api/instances/{name}/backup`：无 body → `202 + { task_id }`；成功 detail `{ action: "backup", name, file }`（`file` 为 `backups/instances/` 下的文件名）。
- `POST /api/instances/restore`：`{ "archive": string, "name"?: string, "overwrite"?: bool }` → `202 + { task_id }`。
- `DELETE /api/instances/{name}`：无 body → `202 + { task_id }`。
- `GET /api/mods/dividers` → `{ "items": [Divider] }`；`PUT /api/mods/dividers`：`{ "items": [Divider] }` → `{ "items": [Divider] }`，校验失败 `400`、只读 `409`。

### 数据模型 / 持久化

- 实例工作区：`<RIMSORT_HOME>/instances/<name>/{InstanceData/Config, Mods}`；克隆与恢复由 `crates/server/src/instance_lifecycle.rs` 在 `spawn_blocking` 中完成，归档读写复用现有 zip 安全解压工具。
- `rimsort-instance.json`（用 `serde` 与现有实例模型对齐，不新增字段名）：`schema_version`、`name`、实例设置子集（四个路径、`run_args`、启动与 Steam 相关字段）。恢复时路径不存在则清空。
- 分隔线持久化到现有 `settings.json` 的 `active_mods_dividers`（JSON 数组，未知字段保留），不改 schema 版本；`GET/PUT` 通过 `SettingsStore::load` / `save_with_backup` 读写，仅当 `active_mods_dividers` 字段可读时允许更新。
- 翻译状态与存档对比不落盘，按需从扫描结果 / 最新存档计算；响应只含 `path_hash`、布尔或计数，不回显路径。

### 任务与前端

- `TaskKind = "instance"`，动作 `InstanceAction { Create { name, clone_from, copy_local_mods, copy_workshop }, Backup { name }, Restore { archive, name, overwrite }, Delete { name } }`；取消通过现有 `CancelToken`，在复制 / 压缩 / 解压的块边界检查。
- 前端新增 `InstancesSettingsSection`（位于设置页 instances 组，提供新建、克隆、备份、恢复、删除按钮与实例列表）；操作先 `window.confirm`，提交后按现有 400 ms 轮询任务，结束 toast 并刷新实例列表。不新增一级导航。
- 分隔线在活动列表中以可拖拽行展示，支持新增 / 重命名 / 删除；翻译缺失在列表行与详情显示徽标；存档对比在列表顶部显示差异摘要。`api.ts`、`mockApi.ts`、`types.ts` 与 `i18n`（zh / en）同步。

### 兼容与迁移

- 不删除、不重命名既有 `settings.json` 字段；`active_mods_dividers` 已是现有字段，仅补充受校验读写接口。
- 不新增全局数据库文件与 `aux.db` 表；历史 `settings.json` 无该字段时按空数组处理。
- 新增端点与任务 detail 可被旧客户端忽略；实例归档 `rimsort-instance.json` 带 `schema_version: 1`，未来版本不兼容时返回 `400 invalid_request`。

### 边界与例外

- 不复制游戏安装目录与外部 workshop 目录（除非显式 `copy_workshop`）；克隆后 `run_args` 保留源值，由用户在设置中调整。
- 不实现自动添加翻译文件，不写 `.rws` 存档；存档对比只读取最新存档。
- 真实 2000+ 模组进游戏、三平台安装包冒烟与发布说明更新按 D7 留人工完成；本机无 2000+ 模组与发布签名环境。

## 测试清单

- 领域 / 服务单测：实例名校验、归档 manifest 校验、Zip Slip / 符号链接 / 超限拒绝、恢复路径清空逻辑、分隔线校验与 `settings.json` round-trip。
- HTTP E2E（临时 `RIMSORT_HOME`）：创建空白 / 克隆（复制 config 与本地模组、不复制游戏目录）、备份 → 恢复（含覆盖保护与损坏归档拒绝）、删除（Default 拒绝 / 当前实例拒绝 / 不删除外部目录 / 成功后 settings 移除）、只读与任务互斥 409、`GET/PUT /api/mods/dividers` 正常与非法输入、所有响应不含绝对路径。
- 前端：`SettingsPage` 九组切换与 instances 组操作确认 / 刷新、分隔线与徽标展示的 `api.test.ts` / `mockApi.test.ts`、`npm test -- --run`、`make ui`。
- 手工清单：S0005 验收矩阵 #17 全流程；发布冒烟按 D7 人工执行并记录。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 实例生命周期端点、`instance` 任务、归档格式与安全护栏、instances 设置组与前端操作、测试与 S0002 文档更新 | 高（删除 / 恢复 / 克隆会触碰用户目录；靠受管目录、先暂存后改名、保护 Default 与二次确认收敛） |
| **P1** | 九组设置页与 4 个摘要字段接线、分隔线端点与列表交互、翻译状态与存档对比只读提示、测试与 S0002 / S0005 同步 | 中（设置页改动面大、分隔线顺序与模组列表同步；靠 contract 测试与 mock 覆盖收敛） |
| **发布收口** | S0005 #17 手工清单、2000+ 模组进游戏、三平台产物冒烟、README / S0005 状态同步 | 高（依赖外部真实环境，人工执行） |

## 后果

- **正向**：用户可在 Rust 版内完成实例创建 / 克隆 / 备份 / 恢复 / 删除，不再需要回到 Python 版；设置页分组完整且无死开关；分隔线、翻译与存档对比提示补齐日常体验。
- **负向**：新增 4 个实例端点与 2 个分隔线端点、一个 `instance` 任务 kind；实例操作写盘面扩大，需要严格护栏与测试；设置页九组增加维护与 i18n 文案量。
- **风险与缓解**：误删用户数据 → 只删受管工作区、Default / 当前实例保护、先备份再覆盖；归档攻击 → 严格解压校验与上限；设置项无效 → 只暴露已接线字段并加 E2E；长任务阻塞 → 统一 `202 + task_id` 与取消。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/server/src/instance_lifecycle.rs`、`crates/server/Cargo.toml`、`crates/server/src/lib.rs`、`crates/server/src/api.rs`、`crates/server/src/git.rs`、`crates/server/src/github_mods.rs`、`apps/desktop/src/components/InstancesSettingsSection.svelte`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts`、`docs/specs/0002-data-layout-and-settings.md`、`docs/specs/0015-instance-lifecycle.md` | `crates/server/src/instance_lifecycle.rs`（4 单测）、`crates/server/tests/api_e2e.rs`（`instance_lifecycle_create_clone_backup_restore_delete_end_to_end`、`instance_restore_rejects_corrupt_and_zip_slip_archives`、`instance_lifecycle_rejects_busy_and_read_only`）、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`；`make check`、`make ui`、`npm test -- --run`、文档门禁全绿 | acb67f4 |
| P1 | 已落地 | `crates/server/src/settings.rs`、`crates/server/src/mods_view.rs`、`crates/server/src/mods_compare.rs`、`crates/server/src/mods_dividers.rs`、`crates/server/src/api.rs`、`crates/server/src/app_update.rs`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/components/DetailDrawer.svelte`、`apps/desktop/src/components/NavRail.svelte`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/lib/list/dividers.ts`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/lib/stores/drag.svelte.ts`、`apps/desktop/src/lib/stores/settings.svelte.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts`、`docs/specs/0017-p5-settings-dividers-insights.md`、`docs/specs/0013-app-update.md` | `crates/server/src/mods_dividers.rs`（2 单测）、`crates/server/src/mods_compare.rs`（2 单测）、`crates/server/src/app_update.rs`（备份单测）、`crates/server/tests/api_e2e.rs`（`p1_settings_fields_persist_and_control_list_insights`、`p1_dividers_endpoint_validates_and_persists_without_touching_modsconfig`）、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`、`apps/desktop/src/lib/list/dividers.test.ts`；`make check`、`make ui`、`npm test -- --run`、文档门禁全绿 | be168fc |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented，P0 / P1 已落地；2026-12-18 本机验证（`make check`、`make ui`、`npm test -- --run`（203 passed）、`make dist DRY=1`）通过，发布前人工清单按 D7 留发布流程。
- 已完成：P0 实例生命周期（4 个受保护端点、`instance` 任务、受管归档与保护规则、设置页 instances 分组）；P1 九组设置页与 4 个摘要字段接线、分隔线端点与活动列表交互、翻译缺失只读徽标、最新存档只读对比、应用更新前设置备份；S0017 补充规格与前后端测试。
- 下一步：无代码 / ADR 未完成项；发布前按 D7 / ADR 0009 人工执行发布收口清单（S0005 #17 手工清单、2000+ 真实模组进游戏、三平台产物冒烟与 README 状态同步）。
- 已知坑：`Default` 实例受保护且当前实例不能直接删除；实例归档只包含工作区与元数据；`active_mods_dividers` 不参与 `ModsConfig.xml` 与排序；`show_save_comparison_indicators` 不在 `PATCH /api/settings` 白名单；翻译缺失仅按 `Languages/` 目录判断且英文不提示；本机 `github.com:443` 超时与缺少 2000+ 真实模组/在线凭据限制发布冒烟。