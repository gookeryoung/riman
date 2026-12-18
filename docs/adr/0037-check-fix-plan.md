# ADR 0037: 检查结果的一键修复计划

Status: Implemented
Date: 2026-12-18
Related: `crates/core/src/check.rs`、`crates/core/src/sort/mod.rs`、`crates/server/src/api.rs`、`crates/server/src/check_view.rs`、`apps/desktop/src/components/CheckDialog.svelte`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`docs/specs/0006-http-api.md`、ADR 0017、ADR 0027

## 背景

`GET /api/check` 计算七类问题并返回 `CheckReportView`（`crates/server/src/api.rs:700`、`crates/server/src/check_view.rs:17`、`crates/core/src/check.rs:269`），包括缺失依赖（`crates/core/src/check.rs:455`）、顺序违规（`crates/core/src/check.rs:509`）、重复 packageId、不兼容、版本问题、无效模组与配置问题。`CheckDialog.svelte` 目前只把问题列出来并链接到模组详情，没有任何修复动作；用户得逐个记住缺失依赖、手动启用、再拖顺序、再判断重复副本该留哪一个。同类工具已经提供列表内问题徽标与「启用依赖 / 按规则移动」的一键修复。

风险在于修复会直接改用户的激活列表：必须可预览、可撤销、不自动落盘，并且不能替用户做有歧义的取舍（例如互不兼容的两个模组该保留谁）。另外 `POST /api/mods/active` 要求一次提交完整顺序（`crates/server/src/api.rs:329`），前端已有 50 步撤销栈与 `dirty` 状态（`apps/desktop/src/lib/stores/mods.svelte.ts:31`、`:233`），可以直接复用。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 整体方案 | 新增纯领域模块 `fix_plan`：基于当前检查上下文计算「动作列表 + 结果顺序」，服务端只读暴露，前端预览后沿用现有 `/api/mods/active` 应用 | 计划算法复用 `check_with_context` 与 `Sorter`，不复制一套规则；应用与撤销走已经过测试的路径；服务端无状态、无并发写 | 服务端直接改内存激活列表（新增写端点、破坏「只有 `/api/mods/active` 改内存」的边界）；前端自己算修复顺序（规则与排序逻辑跨层重复，容易漂移） | 新模块 `crates/core/src/fix_plan.rs`、`crates/server/src/api.rs`、`apps/desktop/src/components/CheckDialog.svelte` |
| D2 | 接口语义 | `POST /api/check/fix-plan`（请求体为空或 `{}`，需 token）→ `200 { active, actions, after }`。`actions` 是给人看的动作列表；`active` 是完整的 `path_hash[]` 结果顺序；`after` 是对结果顺序重跑检查得到的 `CheckReportView` | 一次请求即可给出「做什么 + 点了之后列表长什么样 + 还剩什么问题」；`after` 直接复用检查视图，无需为「剩余问题」定义第二套模型 | 单独引入 `unresolved` 结构（与 `CheckReportView` 重复，容易和真实检查结果不一致）；把计划塞进 `GET /api/check` 响应（不生成计划时也背着额外计算与载荷）；用任务 + 轮询（纯计算毫秒级，没必要） | `crates/server/src/lib.rs`、`crates/server/src/api.rs` |
| D3 | 自动修复动作集合 | 只生成四类动作：① `enable`：活动模组缺失且已安装的依赖（递归到闭包，按 `merged_rules` + `SortOptions` 解析，替代 packageId 与 `modDependencies` 开关口径与检查一致）；② `disable`：重复 packageId 中规范副本与重复副本都活动时停用重复副本；③ `replace`：重复副本活动而规范副本未活动时，在同一位置把重复副本换成规范副本；④ `reorder`：启用动作或原顺序违规存在时，用 `Sorter` 对结果活动集合排序，若顺序变化则给出 | 这四类都有唯一、可判定的正确答案；`enable` 闭包解决「A 依赖 B、B 依赖 C」逐轮补齐；`replace` 避免把同名模组整体停用 | 自动停用不兼容对中的任意一方（用户才能决定留谁）；自动启用 `not_installed` 或替用户下载；自动替换 `use_this_instead`（需要先安装替代物）；自动停用无效 / 未知活动项（可能只是目录暂时不可访问，交给用户处理并在 `after` 中展示） | `crates/core/src/fix_plan.rs`、`crates/core/src/check.rs`（共享内部解析函数） |
| D4 | 保护集合与失败收敛 | 计划绝不生成针对未安装模组的 `enable`，绝不生成针对 Core 与 S0008 所列官方 DLC package 的 `disable` / 去除性 `replace`；若结果活动集合让 `Sorter` 报环，则 `actions` 为空、`active` 保持原顺序、`after` 里保留环信息 | 官方内容不可由修复计划禁用/替换；有环时任何顺序都不满足全部规则，给出「动作 + 顺序」会误导用户 | 有环时仍强行应用部分启用动作（顺序无法保证满足规则，违反「修复」承诺）；静默忽略环（用户看不到为什么没修） | `crates/core/src/fix_plan.rs` |
| D5 | 顺序保持策略 | 没有 `enable` 且原检查没有 `load_order_violations` 时，不运行排序，只按 `disable` / `replace` 改动列表并保持其余相对顺序；只要运行了 `Sorter`，`reorder` 动作的 `moved` 为与原顺序相比位置发生变化的模组数（>0 才输出该动作） | 避免「只想启用一个依赖」顺手把 2000 个模组重排；一旦排序就复用 golden 语料覆盖的排序契约（H7），不写第二套插入算法 | 手工把依赖插到最小下标位置（对传递依赖、tier、`loadTop` / `loadBottom`、字母回退都要重新实现，容易与排序契约不一致）；始终全量重排（无违规时也改变用户手工顺序） | `crates/core/src/fix_plan.rs`、`crates/core/src/sort/`（只调用） |
| D6 | 应用与撤销 | 对话框里点「应用修复」只调用现有 `POST /api/mods/active` 提交 `plan.active`；前端复用 `pushUndo` 压入一次快照，置 `dirty = true`，不调用 `/api/sort/apply`；随后显示 `after` 的检查结果 | 一次修复 = 一步撤销；不落盘，退出前仍需用户显式保存，符合「改内存 vs 写盘」边界；`after` 让用户立即看到剩余问题 | 应用时自动保存到 `ModsConfig.xml`（越过用户确认，且失败无法用前端撤销栈恢复）；每个动作单独调用一次 `/api/mods/active`（撤销栈被拆成多步） | `apps/desktop/src/components/CheckDialog.svelte`、`apps/desktop/src/lib/stores/mods.svelte.ts` |
| D7 | 前端交互 | `CheckDialog` 增加「生成修复方案」按钮（仅当当前报告有可动作项时才启用或可见）：先展示动作清单（启用 / 停用 / 替换 / 重排及原因、涉及模组名）与「应用后剩余 N 项问题」；按钮「应用并复查」→ 提交并刷新为 `after`，可继续撤销；无可动作项时按钮不出现，仅保留现有列表 | 预览先行，用户知道每一步改什么；`after` 直接把「未自动修复」的问题留在原列表里 | 点击检查项旁的闪电图标直接改（无整体预览，容易误触）；有动作就自动应用（违反可预览要求） | `apps/desktop/src/components/CheckDialog.svelte` |
| D8 | 只读模式与错误 | 设置处于只读模式时 `fix-plan` 照常可用（纯只读计算）；应用走既有 `/api/mods/active` 的现有规则；状态变化导致的未知 `path_hash` 由前端在应用前按当前列表过滤并提示重新生成方案 | 只读模式限制的是写盘与写操作，不该阻止诊断与预览 | 只读模式下禁用整个检查修复（无理由阻止只读计算）；服务端缓存计划（模组列表或规则在两次请求间可能变化，缓存会给出过期顺序） | `crates/server/src/api.rs`、`apps/desktop/src/components/CheckDialog.svelte` |

## 不变量

- **I1 只读**：`POST /api/check/fix-plan` 不修改内存激活列表、不写 `ModsConfig.xml`、不写任何文件、不修改规则库。
- **I2 保护集合**：计划不含未安装模组的 `enable`；不含针对 Core 或官方 DLC package 的 `disable`，`replace` 的 `to_id` 也不能是未安装项。
- **I3 顺序契约**：若 `actions` 含 `reorder`，则 `active` 必须等于 `Sorter` 在「应用 enable / disable / replace 后的活动集合」上的输出；若不含 `enable` 且原检查无 `load_order_violations`，则不得含 `reorder`，且除 `disable` / `replace` 目标外的模组相对顺序不变。
- **I4 闭环**：`enable` 动作对每个活动模组缺失的已安装依赖逐层补齐；仅当启用某个依赖会让结果集合成环时，本次计划不输出任何动作（`active` 等于输入顺序）。
- **I5 隐私**：响应只含 `path_hash`、packageId 与模组名，不出现绝对路径或模组描述正文（H12）。
- **I6 确定性**：相同模组列表、激活顺序、规则与设置下，`actions` 与 `active` 逐字节一致（动作按固定顺序输出：先 `enable`，再 `disable` / `replace`，最后 `reorder`；同类按 packageId 升序）。
- **I7 应用可撤销**：前端应用一份计划只产生一步撤销与一次 `dirty` 置位，不自动写盘。

## 方案

### 数据模型与接口

`POST /api/check/fix-plan` 响应（示例）：

```json
{
  "active": ["hash.b", "hash.a", "hash.c"],
  "actions": [
    {
      "kind": "enable",
      "id": "hash.c",
      "package_id": "author.c",
      "name": "C",
      "reason": "missing_dependency",
      "owner_id": "hash.a",
      "owner_package_id": "author.a"
    },
    { "kind": "disable", "id": "hash.dup", "package_id": "author.dup", "name": "Dup", "reason": "duplicate" },
    { "kind": "replace", "from_id": "hash.dup", "to_id": "hash.canon", "package_id": "author.dup", "name": "Dup", "reason": "duplicate_canonical" },
    { "kind": "reorder", "moved": 12, "reason": "load_order" }
  ],
  "after": { "active_mods": 322, "inactive_mods": 1678, "total_issues": 1 }
}
```

- `after` 字段与 `GET /api/check` 的 `CheckReportView` 同构（示例只列了部分字段）。
- `enable` 的 `owner_id` / `owner_package_id` 取按 packageId 升序的第一个需要它的活动模组；同一依赖只出现一个 `enable` 动作。
- `replace` 的 `from_id` 是重复副本、`to_id` 是规范副本；`package_id` 两者相同。
- 没有可自动修复项时：`actions: []`，`active` 等于当前内存激活顺序，`after` 等于当前检查结果。

### 算法

1. 用与 `GET /api/check` 相同的上下文（模组列表、当前激活顺序、`SortOptions`、社区 / 用户规则、游戏版本与辅助库）调用 `check_with_context` 得到 `report`。
2. 收集 `enable`：从 `report.missing_dependencies` 中 `kind == not_active` 且 `owner_active` 的条目取 `resolved_path`，加入待启用集合；对每个新加入的模组，按 `merged_rules` 重新求其已安装但未激活的依赖，循环直到不再新增。`not_installed` 不进入 `enable`。
3. 收集 `disable` / `replace`：遍历 `report.duplicate_packages`，按 D3 规则映射到 `path_hash`；跳过触及保护集合的动作。
4. 组合结果活动集合：原顺序去掉被 `disable` / `replace` 掉的路径，同位置插入 `replace` 的目标，再追加 `enable` 路径。若原 `report.load_order_violations` 非空或存在 `enable`：对结果集合运行 `Sorter`；`Err(Cycle)` → 返回空动作与原顺序；`Ok(sorted)` → 若 `sorted` 与原顺序不同则生成 `reorder`（`moved` 按 D5 统计），`active` 取 `sorted`，否则 `active` 取结果集合顺序。其余情况不运行排序。
5. 将 `active` 转成 `path_hash[]`，用它作为 `active_order` 再调用一次 `check_with_context`，得到 `after` 并映射为 `CheckReportView`。
6. 所有中间集合用 `BTreeMap` / `BTreeSet` 或显式排序，保证 I6。

### 兼容与迁移

无破坏性变更：只新增端点与领域模块，不改 `ModsConfig.xml`、`settings.json`、数据库或排序契约；旧前端不调用新端点即可。规格书 S0006 / S0001 需补端点与模块说明。

### 边界与例外

- 当前没有激活模组：无可修复项，返回空 `actions`，`after` 中仍保留未安装的依赖等只读提示。
- 同一 packageId 多份副本都活动：按 `duplicate_packages` 的规范路径（`kept_path`）与重复路径（`duplicate_path`）处理，不自行重新选择规范副本。
- 依赖的替代 packageId：沿用 `SortOptions.use_alternative_package_ids_as_satisfying_dependencies`；`modDependencies` 推断开关沿用 `use_moddependencies_as_load_these_before`，与当前检查完全一致。
- 应用前模组列表已变化（例如后台重扫）：旧计划的 `path_hash` 可能已不存在；前端在应用前用最新列表过滤并提示重新生成，服务端 `/api/mods/active` 仍按现状对未知 id 返回 `400`。
- `after` 中的配置问题（`config_issues`）基于磁盘上的 `ModsConfig.xml`，不随内存修复变化；用户保存后重新检查才会消除。

## 测试清单

- 领域单测（`crates/core/src/fix_plan.rs`）：缺失依赖闭包（A→B→C）；替代 packageId 与 `modDependencies` 开关；`not_installed` 不生成 `enable`；重复副本的 `disable` 与 `replace`；顺序违规时给出 `reorder` 且结果满足规则；无违规且无启用时不重排；成环时无动作且 `after` 含环；官方 DLC / Core 保护；确定性输出与动作排序。
- HTTP E2E（`crates/server/tests/api_e2e.rs`）：`POST /api/check/fix-plan` 只读（文件与内存激活顺序不变）；返回的 `active` 经 `POST /api/mods/active` 应用后再次 `GET /api/check` 问题数不增且目标问题消失；无动作场景；无实例 / 空列表；响应不含绝对路径。
- 前端单测 / 组件测试（`apps/desktop`）：对话框「生成修复方案 → 预览 → 应用并复查」流程；应用产生一步撤销、`dirty` 为真且未调用 `applySort`；未知 id 过滤提示；中英文 i18n 齐全。
- 手动验证：`?mock=1` 与临时 `RIMAN_HOME` 真实 server 各走一次完整流程，并确认保存前 `ModsConfig.xml` 未变化。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | `fix_plan` 领域模块、`POST /api/check/fix-plan`、`CheckDialog` 预览 / 应用 / 复查、i18n 与规格同步 | 中：算法需覆盖依赖闭包与排序契约的交互 |
| **P1** | 动作可勾选（只应用部分动作）；按检查类别开关自动修复范围（列表行内徽标与关系高亮由 ADR 0040 承接） | 中：需要重新计算部分计划与保持确定性 |

## 后果

- **正向**：常见检查问题从「逐个手动处理」变成「预览一次、应用一次、撤销一步」；复用排序契约与现有撤销机制，不新增写路径；`after` 让剩余问题一眼可见。
- **负向**：新增一个计算端点与前端对话框逻辑；依赖闭包需要在 `fix_plan` 内复用 `check.rs` 的内部解析函数（需把部分私有函数提升为 `pub(crate)`，不改变对外行为）。
- **风险与缓解**：计划生成到应用之间状态变化——前端过滤未知 id 并提示重新生成；修复结果不如预期——单步撤销 + 不自动保存；规则文件损坏——沿用 `/api/check` 现有错误返回。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/fix_plan.rs`、`crates/server/src/api.rs`、`apps/desktop/src/components/CheckDialog.svelte` | `crates/server/tests/api_e2e.rs`、`crates/core/src/fix_plan.rs` | `5c53aaf` |
| P1 | 已落地 | `crates/core/src/fix_plan.rs`（`FixPlanScope`、`compute_fix_plan_scoped` 与重复副本插回）、`crates/server/src/api.rs`（请求体 `categories` / `exclude`）、`apps/desktop/src/components/CheckDialog.svelte`（范围开关与动作勾选）、`apps/desktop/src/lib/fixPlan.ts`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`docs/specs/0019-check-fix-plan.md`、`docs/user-guide.md` | `crates/core/src/fix_plan.rs` 单测、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/fixPlan.test.ts`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | 2f7bedb |

## 交接（会话结束更新）

- 当前阶段：0.2 阶段 F2 P0 与 P1 已落地（Status: Implemented；S0019 已更新，S0006 / S0001 与用户指南已同步）
- 已完成：`fix_plan` 领域模块与单测、`POST /api/check/fix-plan` 与 HTTP E2E、`CheckDialog` 预览 / 应用并复查、`ModsStore.applyFixPlan` 单步撤销与 `dirty`、mock 与 i18n；P1 的请求体筛选（`categories` 关闭依赖 / 重复副本 / 加载顺序类别，`exclude` 排除 `enable:<packageId>` / `disable:<path_hash>` / `replace:<path_hash>` / `reorder`）、`compute_fix_plan_scoped`（排除 enable 同时阻断依赖闭包，关闭 load_order 不跑 Sorter，保留的活动重复副本紧跟代表副本插回避免被折叠）、对话框按类别开关与逐项勾选动作（变更后重新请求计划）
- 下一步：按路线图推进后续项；列表内诊断与关系高亮由 ADR 0040 承接
- 已知坑：`check.rs` 的 `installed_match` / `satisfied_in` 已提升为 `pub(crate)`；`S0006` 体积贴近 32 KB，后续端点细节优先写入独立规格；`after` 的 `config_issues` 仍来自磁盘配置，不随内存修复变化；空请求体保持 P0 兼容（等价全类别、不排除），非法 JSON / 未知字段 / 未知筛选前缀返回 400