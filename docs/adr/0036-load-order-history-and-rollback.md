# ADR 0036: 加载顺序历史与一键回滚

Status: Implemented
Date: 2026-12-18
Related: `crates/server/src/api.rs`、`crates/core/src/mods/mods_config.rs`、`crates/core/src/backups.rs`、`crates/core/src/settings/mod.rs`、`crates/server/src/settings.rs`、`crates/server/src/instance.rs`、`crates/server/src/troubleshoot.rs`、`docs/specs/0002-data-layout-and-settings.md`、`docs/specs/0006-http-api.md`、ADR 0002、ADR 0012

## 背景

`POST /api/sort/apply` 在写回 `ModsConfig.xml` 前会把原文件备份到 `<数据根>/backups/mods_config/`（`crates/server/src/api.rs:1014`、`crates/server/src/api.rs:1025`），备份名为 `ModsConfig-<unix 秒>[-序号].xml`（`crates/core/src/mods/mods_config.rs:274`），写回成功后按设置 `max_backups` 清理旧备份（`crates/server/src/api.rs:1030`、`crates/core/src/backups.rs:51`）。但路由表里只有 `POST /api/sort/apply`（`crates/server/src/lib.rs:226`），没有列出备份或恢复的入口；用户要回滚只能手动打开数据目录、辨认时间戳文件名再复制回 Config 目录，且默认只保留 3 份（`crates/core/src/settings/mod.rs:231`，校验范围 1..=10，`crates/server/src/settings.rs:682`）。

备份文件只是几十 KB 的 XML，保留更多份成本很低。路线图 0.2 的 F1 要求补齐「历史列表 + 一键回滚」。此外，`troubleshoot` 的 `reset_mods_config` 会在 `backups/troubleshoot/<时间戳>/` 另存一份原配置（`crates/server/src/troubleshoot.rs:612`），与 `backups/mods_config/` 是两套位置。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 历史数据来源 | 沿用 `backups/mods_config/ModsConfig-<unix 秒>[-序号].xml` 作为唯一事实来源，列表时实时扫描目录，不新增索引 / 数据库 | 现有写备份与剪枝路径不变，零迁移；目录规模受保留份数上限约束 | 在 `aux.db` 建历史表（双写、两处真相，还要处理旧备份回填）；另建 `history/` 目录（与既有备份割裂） | `crates/core/src/backups.rs`、`crates/server/src/api.rs` |
| D2 | 保留份数与设置 | `max_backups` 允许范围扩到 1..=100，缺省值 3 → 30；只对新建配置与缺字段文档生效，已有 `settings.json` 中写明的数值（包括 3）原样保留；`schema_version` 保持 1 | 无法区分旧默认 3 与用户显式选择 3，不静默改写更符合 H10 的保守口径；设置页已暴露该项，用户可自行调大 | 升 schema v2 把 3 批量改成 30（会覆盖显式选择）；固定 30 与设置脱钩（同一目录两套保留口径） | `crates/core/src/settings/mod.rs:231`、`crates/server/src/settings.rs:682`、设置页文案 |
| D3 | 备份列表接口 | `GET /api/mods/config-backups` → `200 { items: [{ id, created_at, mod_count }] }`，按 `created_at` 降序、同秒按文件名降序（与剪枝顺序一致）；只列能被 `ModsConfig` 解析且 `activeMods` 非空的 `.xml` 文件；`id` 为纯文件名；最多返回 200 条 | 界面只需要时间、规模与标识；不向 HTTP 暴露绝对路径（H12）；解析失败的文件无法恢复，列出来只会误导 | 返回绝对路径或目录路径（违反 H12）；列表携带完整 `activeMods`（30 份 × 2000 条响应过重，差异预览留给 P1 详情） | `crates/server/src/api.rs`、`crates/server/src/lib.rs` |
| D4 | 恢复接口与写回口径 | `POST /api/mods/config-restore`，body `{ "id": "<文件名>" }` → `202 { task_id }`（任务 `kind = "restore"`）。写回只取备份中的 `activeMods`：读取当前 `ModsConfig.xml`，`set_active_mods` 后原子写回，保留当前文件其余字段与编码；成功后用 `active_order_from_config` 刷新内存激活顺序并推 `mods_changed` | 与 `apply` 同一任务模型；只恢复列表可避免把别的实例的旧 `version` / `knownExpansions` 带回目标文件；满足 H8 / H9 | 整文件字节覆盖（会带回旧版本号、扩展列表，破坏目标文件其余字段）；同步恢复（与异步 `apply` 任务竞争写同一文件）；读内存配置演示而非写盘（"一键回滚"必须落盘才有效） | `crates/server/src/api.rs`、`crates/server/src/instance.rs:373`、`crates/core/src/mods/mods_config.rs` |
| D5 | 恢复的前置校验与并发 | 同步前置校验：`id` 含路径分隔符 / 非 `.xml` / 非法字符 → `400 invalid_request`；备份不存在 → `404 not_found`；备份解析失败或 `activeMods` 为空 → `422 parse_error`；无活动实例或当前 `ModsConfig.xml` 不存在 / 解析失败 → `400 invalid_request`；已有未终态的 `apply` 或 `restore` 任务 → `409 conflict`。任务内先把当前文件备份到同目录（同命名规则），再写回归档的列表并剪枝 | 错误在起任务前暴露，避免用户拿到一个注定失败的任务；恢复与 `apply` 必须互斥；恢复前再备份保证恢复本身也可回滚 | 允许与 `apply` 并发（同一文件两个写者，可能交错覆盖）；校验放到任务内部（前端只看到异步失败，无法区分 404 / 422） | `crates/server/src/state.rs`、`crates/server/src/api.rs` |
| D6 | 历史覆盖范围 | `backups/mods_config/` 只记录 `apply` 与 `restore` 的改前备份；`troubleshoot` 的 `reset_mods_config` 继续备份到 `backups/troubleshoot/`，不并入本列表 | 职责与既有备份格式不变；重置备份是独立目录结构，合并需要额外解析与跨目录校验 | 统一所有写入路径到同一历史（扩大重构面；troubleshoot 备份格式不同且属于另一条排查链路） | `crates/server/src/troubleshoot.rs:612`（不变） |
| D7 | 前端入口与交互 | `ModsPage` 顶部操作区新增「历史」按钮，打开新组件 `LoadOrderHistoryDialog.svelte`：列出本地时间、模组数，每项提供「恢复」，经 `ConfirmDialog` 确认；恢复期间禁用写操作，完成后靠 `mods_changed` 刷新列表与计数；失败只展示任务错误 | 与现有对话框和确认流一致；不改变主列表布局 | 放进检查弹窗（语义不属检查）；恢复前自动挑最新备份直接恢复（无确认的高风险写操作） | `apps/desktop/src/components/LoadOrderHistoryDialog.svelte`、`apps/desktop/src/lib/api.ts` |

## 不变量

- **I1 列表只读**：`GET /api/mods/config-backups` 不创建目录、不写文件、不改设置与内存状态。
- **I2 标识与隐私**：列表项只含 `id`、`created_at`、`mod_count`；`id` 匹配纯文件名，不含路径分隔符或 `..`；列表、任务消息与错误中不出现绝对路径（H12）。
- **I3 恢复前必有备份**：成功的 `restore` 在写入目标前必须为当前 `ModsConfig.xml` 生成一份同目录新备份；写入目标失败时原文件不得损坏（H9）。
- **I4 恢复语义**：恢复只替换当前 `ModsConfig.xml` 的 `activeMods` 列表（条目写规范小写 packageId，空条目跳过），当前文件的 `version`、`knownExpansions`、未知字段与编码保持原样（H8）。
- **I5 单写者**：任一时刻同一实例最多有一个未终态的 `apply` 或 `restore` 任务；第二个请求返回 `409 conflict`。
- **I6 保留最新**：按 `max_backups` 剪枝后，最新一份备份仍然存在；剪枝不会在恢复完成前删除本次用于恢复的备份与恢复前新生成的备份。

## 方案

### 数据模型与接口

备份文件保持现状，不新增磁盘结构。列表响应：

```json
{
  "items": [
    { "id": "ModsConfig-1766000000.xml", "created_at": 1766000000, "mod_count": 321 }
  ]
}
```

- `created_at` 取文件名里的 Unix 秒；文件名异常但可解析的旧文件回落到修改时间（无则 0）。
- `mod_count` 取备份 `activeMods` 条目数（去空条目后计数）。
- 响应上限 200 条，防止目录被外部塞入大量文件时拖慢界面；超出的按排序截断。

恢复请求与任务：

```json
POST /api/mods/config-restore
{ "id": "ModsConfig-1766000000.xml" }
→ 202 { "task_id": "task-000123" }
```

任务成功 detail 示例：`已恢复 318 个 activeMods 条目（其中 2 个未匹配本实例已安装模组）`。恢复流程：

1. 读取备份文件并解析为 `ModsConfig`，取 `active_mods()` 的 packageId 列表；空列表拒绝。
2. 读取当前实例当前的 `ModsConfig.xml`（不存在或解析失败则任务失败，不动目标文件）。
3. 若当前文件存在，按 `unique_backup_path` 的命名规则在当前备份目录生成一份「恢复前」备份并原子写入原字节。
4. 在当前配置对象上 `set_active_mods(恢复的 packageId)`，`write_to` 原子写回目标路径。
5. 用 `active_order_from_config(&恢复后的配置, &mods)` 计算内存激活顺序并 `set_active_order`，推 `mods_changed`（`active`、`inactive`）。
6. 按当前 `max_backups` 剪枝；剪枝失败只记 warning，不影响恢复成功结果。

### 兼容与迁移

- 旧版本留在 `backups/mods_config/` 的备份直接出现在列表里，无需迁移；旧备份的列表解析与恢复口径相同。
- `max_backups` 只扩大合法范围（旧值 1–10 全部仍合法）；缺省值变化仅影响新建配置或字段缺失的文档，不改写既有数值。回滚方式：把设置改回原来的份数。
- 无 schema_version 变化、无数据库格式变化、无 CLI 参数变化。

### 边界与例外

- `backups/mods_config/` 不存在或为空：返回 `{ "items": [] }`，不创建目录。
- 目录中混入损坏 XML、空 `activeMods`、非 `ModsConfig` XML 或其他扩展名：列表跳过，不报错；直接请求恢复返回 `422`。
- 恢复的列表包含当前实例未安装的 packageId：照常写入 `ModsConfig.xml`（与原文件兼容），内存只激活已匹配的模组，任务 detail 报未匹配数量。
- 恢复的列表包含重复 packageId：按 `set_active_mods` 现有语义保留条目，由检查功能提示重复；不会在恢复阶段擅自去重。
- 设置只读模式不拦截只读的列表查询；恢复是否受只读模式限制沿用 `apply` 的现有口径（当前 `apply` 不受设置只读拦截），避免两个写回入口行为不一致。

## 测试清单

- 领域单测（`crates/core/src/backups.rs`、`crates/core/src/mods/mods_config.rs`）：列表元数据解析（文件名时间、回落 mtime）；`mod_count`；损坏备份跳过；`restore` 语义保留当前文件 `version` / `knownExpansions` / 未知字段与编码；重复与空条目行为。
- HTTP E2E（`crates/server/tests/api_e2e.rs`）：`apply` 生成备份后 `GET /api/mods/config-backups` 看到条目且无绝对路径；修改激活列表后 `POST /api/mods/config-restore` 成功，磁盘 `activeMods` 与备份一致、其余字段未变、恢复前新生成一份备份、`mods_changed` 事件与内存顺序刷新；非法 id / 路径穿越 `400`；不存在 `404`；损坏备份 `422`；无实例或当前配置缺失 `400`；`apply` / `restore` 未终态时再请求 `409`；列表只读不产生目录；`max_backups` 超过 100 的 PATCH 被拒、100 可通过；缺省设置 `max_backups == 30`。
- 前端单测 / 组件测试（`apps/desktop`）：API 包装、历史对话框渲染与确认恢复、失败提示、恢复后刷新；中英文 i18n key 齐全。
- 手动验证：`make dev` 或 `?mock=1` 下打开历史对话框恢复一次，确认列表与 `ModsConfig.xml` 一致；真实 server 冒烟在临时 `RIMAN_HOME` 下进行。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 列表接口、恢复任务、保留范围 / 默认值调整、历史对话框与确认流、规格与用户指南同步 | 低：只复用了既有备份目录与写回能力 |
| **P1** | 恢复前差异预览（新增 / 移除 / 重排的模组数与名单，读取备份的 `activeMods` 与当前激活列表对比）；按实例过滤历史（若多实例反馈出现互相干扰） | 低到中：只增加只读查询 |

## 后果

- **正向**：误排序或误保存后可一键回到任一份改前配置；恢复本身也可再回滚；新装默认保留 30 份历史；完全复用现有备份目录，不引入新存储与迁移。
- **负向**：列表需要每次实时读目录并解析小 XML（30 份量级可忽略）；设置页需同步「1–100」与默认值文案；目录不区分实例，多实例用户会看到共享历史（恢复只取 `activeMods`，且会报告未匹配数量，但 P1 前仍可能看到其他实例的列表）。
- **风险与缓解**：用户期望恢复的是「整个文件」——文案与文档明确写「只恢复启用列表，保留当前版本与扩展设置」；并发恢复与保存的竞争由 I5 的互斥任务挡住。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/backups.rs`、`crates/core/src/settings/mod.rs`、`crates/server/src/api.rs`、`crates/server/src/settings.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/LoadOrderHistoryDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`docs/specs/0018-load-order-history.md`、`docs/user-guide.md` | `crates/core/src/backups.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`；`make check`、`make ui`、`npm test -- --run`（205 passed）全绿 | 972d243 |
| P1 | 已落地 | `crates/core/src/backups.rs`（差异计算与单测）、`crates/server/src/api.rs`（`GET /api/mods/config-backup-diff`）、`crates/server/src/lib.rs`、`apps/desktop/src/components/LoadOrderHistoryDialog.svelte`（每行「对比当前」展开差异）、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`docs/specs/0018-load-order-history.md`、`docs/user-guide.md`；按实例过滤历史未做（为可选触发项） | `crates/core/src/backups.rs` 单测、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | f02bb85 |

## 交接（会话结束更新）

- 当前阶段：P0 与 P1（恢复前差异预览）已落地（Status: Implemented）；按实例过滤历史为可选项，未做
- 已完成：`backups/mods_config/` 历史列表与恢复接口、`max_backups` 1..=100 / 默认 30、`apply` 与 `restore` 互斥、`LoadOrderHistoryDialog` 与确认恢复流、`GET /api/mods/config-backup-diff` 差异预览（新增 / 移除 / 重排计数与名单，列表上限 50，未安装标记）与对话框展开对比、S0018 规格与用户指南同步
- 下一步：仅当出现多实例历史互相干扰反馈时再考虑按实例过滤；其余按路线图推进
- 已知坑：备份目录是数据根级共享目录，不按实例分；`troubleshoot` 的备份在另一目录；本机 `core.autocrlf=true` 会把规格文档检出为 CRLF，`scripts/check-docs.mjs` 按工作区字节计数，S0002 / S0006 已贴近 32 KB 上限（改动后需保持 LF 或把细节放进 S0018）；差异接口每次请求实时解析备份与当前激活列表，校验口径与恢复接口一致（缺 id / 非法 id 400，无实例 400，不存在 404，解析失败或空 activeMods 422）