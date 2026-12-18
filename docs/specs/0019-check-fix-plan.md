# S0019 检查结果一键修复计划

规格编号：S0019
来源代码：`crates/core/src/fix_plan.rs`、`crates/core/src/check.rs`、`crates/server/src/api.rs`、`crates/server/src/check_view.rs`、`apps/desktop/src/components/CheckDialog.svelte`、`apps/desktop/src/lib/stores/mods.svelte.ts`
最后核对：2026-12-18
相关 ADR：ADR 0037、ADR 0017、ADR 0027
相关约束：H7、H12、H18

本规格补充 S0006 的检查修复端点；与既有规格冲突时以本规格为准。

## 1. 端点

### 1.1 `POST /api/check/fix-plan`

- 请求体为空或 `{}`，也可传筛选对象（ADR 0037 P1，字段均可省略、不接受未知字段）：
  - `categories`：启用的检查类别子集，取值 `dependency` / `duplicate` / `load_order`；省略表示全部，空数组表示不生成任何动作。
  - `exclude`：排除的动作 key，取值 `enable:<package_id>`（规范化小写 packageId）、`disable:<path_hash>`、`replace:<from_path_hash>`、`reorder`。
  - 非法 JSON、未知字段、未知类别或非法 key → `400 invalid_request`。
- 要求 `X-Riman-Token`。只读模式照常可用（纯只读计算）。
- 响应 `200 { active: path_hash[], actions: FixPlanAction[], after: CheckReportView }`：
  - `active`：应用返回的 `actions` 后的完整激活顺序；`actions` 为空时等于当前内存激活顺序。
  - `actions`：动作列表，见 §2；传入筛选时只包含仍要应用的动作。
  - `after`：以 `active` 作为激活顺序重跑 `GET /api/check` 同口径检查得到的完整 `CheckReportView`（S0006）。
- 只读不变量：不修改内存激活列表、不写 `ModsConfig.xml`、不写任何文件、不修改规则库；也不受只读模式限制。
- 隐私：响应只含 `path_hash`、packageId 与模组名，不出现绝对路径或模组描述正文（H12）。
- 无活动模组或没有可自动修复项时返回 `actions: []`，`active` 等于输入顺序，`after` 等于当前检查结果。
- 规则库读取失败与 `GET /api/check` 一致，返回 `500 internal_error`。

## 2. 动作模型

| `kind` | 字段 | `reason` | 含义 |
|---|---|---|---|
| `enable` | `id`, `package_id`, `name`, `owner_id`, `owner_package_id` | `missing_dependency` | 启用已安装但未启用的依赖 |
| `disable` | `id`, `package_id`, `name` | `duplicate` | 规范副本与重复副本都活动时停用重复副本 |
| `replace` | `from_id`, `to_id`, `package_id`, `name` | `duplicate_canonical` | 重复副本活动而规范副本未活动时，同位置换成规范副本；`from_id` 为重复副本、`to_id` 为规范副本 |
| `reorder` | `moved` | `load_order` | 按排序契约重排；`moved` 为原有模组中位置变化数量 |

- 输出顺序固定：先 `enable`，再 `disable`，再 `replace`，最后 `reorder`；同类按 `packageId` 升序（同 packageId 再按路径升序），保证相同输入逐字节一致。
- `enable` 的 `owner_id` / `owner_package_id` 取按 packageId 升序的第一个需要它的活动模组；同一依赖只出现一个 `enable` 动作。
- 仅生成四类动作：不自动停用不兼容对中的任一方、不自动启用 `not_installed`、不自动替换 `use_this_instead`、不自动停用无效 / 未知活动项。

## 3. 算法与保护

1. 用与 `GET /api/check` 相同的上下文（模组列表、激活顺序、`SortOptions`、社区 / 用户规则、游戏版本与辅助库）调用 `check_with_context`。
2. 依赖闭包：从 `missing_dependencies` 中 `kind == not_active` 且 `owner_active` 的条目取 `resolved_path`；对每个新启用模组按 `merged_rules` + `installed_match` 继续求已安装但未启用的依赖，循环到不再新增；`not_installed` 不进入 `enable`。备选 packageId 沿用 `use_alternative_package_ids_as_satisfying_dependencies`。
3. 重复副本：遍历 `duplicate_packages`，按 §2 规则生成 `disable` / `replace`；同一规范副本已有一份重复副本被替换时，其余活动重复副本改为 `disable`。
4. 结果顺序：原顺序去掉 `disable` 目标、`replace` 原位换入规范副本，再按 packageId 升序追加 `enable` 路径（已存在则跳过）。
5. 排序：存在 `enable` 或原报告 `load_order_violations` 非空时，将结果活动集合交给 `Sorter`（复用现行排序契约与规则）；`Ok(sorted)` 时若 `moved > 0` 输出 `reorder` 且 `active = sorted`；`Err(Cycle)` 时不输出任何动作、`active` 保持原顺序、`after` 保留当前检查结果。无 `enable` 且无顺序违规时不运行排序，除 `disable` / `replace` 目标外保持相对顺序。
6. 以 `active` 重跑 `check_with_context` 得到 `after`。
7. 保护集合：不生成针对未安装模组的 `enable`；不生成针对 Core 与官方 DLC packageId（`ludeon.rimworld*`，`dlc_by_package_id`）的 `disable` / `replace`。
8. 筛选范围（P1，`FixPlanScope`）：关闭 `dependency` 跳过依赖闭包；关闭 `duplicate` 跳过 `disable` / `replace`。排除的 `enable`（按 packageId）不启用且阻断它的依赖闭包；排除的 `disable` / `replace`（按原路径映射）保留对应副本继续激活（被排除的 `replace` 不占用替换名额）。关闭 `load_order` 或排除 `reorder` 时不运行 `Sorter`，`active` 保持未排序的组合顺序。被保留（未停用 / 未替换）的活动重复副本若遇到排序，会在结果顺序中紧跟同 packageId 的代表副本插回（保持组合顺序），不被 `Sorter` 折叠；`actions` / `active` / `after` 始终互相一致。

## 4. 前端交互

- `CheckDialog` 在当前报告存在可动作项（活动模组缺失且已启用的依赖、活动重复副本或顺序违规）时显示「生成修复方案」按钮；只读模式下按钮照常可用。
- 点击后调用 `POST /api/check/fix-plan`，在问题列表上方展示动作清单（类别、动作说明与原因）与「应用后剩余 N 项问题」；`actions` 为空时提示没有可自动修复项，不显示应用按钮。
- P1 筛选：生成方案后记录完整候选动作，按类别展示「修复范围」开关（缺失依赖 / 重复副本 / 加载顺序，仅展示候选里存在的类别）并可逐条勾选 / 取消动作；每次变化把 `categories` 与 `exclude` 传回 `POST /api/check/fix-plan` 重算部分计划（局部请求按序号丢弃过期响应），清单保留全部候选并置灰未勾选项，实时更新「应用后剩余 N 项问题」与应用按钮（无已选动作时禁用并提示）；重新检查或应用成功后重置为全部勾选。
- 点击「应用并复查」：
  - 前端按最新模组列表过滤未知 `path_hash`；若过滤掉条目，应用后提示重新生成方案并刷新当前检查结果。
  - 只调用现行 `POST /api/mods/active` 提交 `active`；`ModsStore.applyFixPlan` 压入一步撤销、置 `dirty = true`、清理详情缓存并刷新列表，不调用 `/api/sort/apply`、不自动写盘（I7）。
  - 应用成功后对话框直接展示 `after` 检查结果，可继续单步撤销。
- 重新检查会清空未应用的方案与提示。
- 前端类型 `FixPlan` / `FixPlanAction` / `FixPlanCategory` / `FixPlanRequest`（`apps/desktop/src/lib/types.ts`）、`api.checkFixPlan(request?)`、`apps/desktop/src/lib/fixPlan.ts`（动作类别与稳定 key 映射）与 `mockApi` 演示实现（支持 `categories` 与 `exclude`）；中英文 i18n 同步。

## 5. 不变量

- 只读：计划计算不改内存、不写盘、不改规则。
- 保护：无未安装模组的 `enable`；无 Core / 官方 DLC 的 `disable` 或去除性 `replace`。
- 顺序契约：含 `reorder` 时 `active` 等于 `Sorter` 在结果活动集合上的输出；无 `enable` 且无原顺序违规时不含 `reorder`。
- 闭环：活动模组缺失的已安装依赖逐层补齐；启用导致结果成环时本次不输出任何动作。
- 确定性：相同输入下 `actions` 与 `active` 逐字节一致。
- 应用可撤销：一次计划应用只产生一步撤销与一次 `dirty` 置位，不自动写盘。

## 6. 测试映射

| 范围 | 测试 |
|---|---|
| 领域算法 | `crates/core/src/fix_plan.rs` 单测（闭包、备选 id、重复副本、顺序、成环、官方保护、确定性、P1 类别开关 / 单条排除 / 排除阻断闭包 / 保留重复副本） |
| HTTP E2E | `crates/server/tests/api_e2e.rs`：`check_fix_plan_is_readonly_applies_and_hides_paths`、`check_fix_plan_returns_empty_actions_for_clean_or_empty_state`、`check_fix_plan_scoped_selection_recomputes_partial_plan` |
| 前端 | `apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/fixPlan.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`、`apps/desktop/src/lib/stores/mods.test.ts`（`applyFixPlan` 单步撤销 / `dirty` / 未知 id 过滤） |