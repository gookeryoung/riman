# S0003 排序契约

规格编号：S0003
来源代码：`crates/core/src/sort/`（规划中）；对照 Python 版 `app/controllers/sort_controller.py`、`app/sort/topo_sort.py`、`app/sort/alphabetical_sort.py`、`app/utils/constants.py`
最后核对：2026-12-15（规划态）
相关 ADR：ADR 0003、ADR 0002
相关约束：H7、H3、H8

## 1. 输入

| 输入 | 类型 | 说明 |
|---|---|---|
| 模组集合 | `Map<PathBuf, ListedMod>` | 已扫描、已解析 About |
| 激活集合 | `Set<PathBuf>` | 来自 `ModsConfig.xml` |
| 规则来源 | About / Community / User | 合并顺序见 §2 |
| 算法 | `Topological` / `Alphabetical` | 默认 Topological |
| 开关 | `use_moddependencies_as_loadTheseBefore`、`use_alternative_package_ids` | 来自设置 |

输出：`Vec<PathBuf>`（顺序即加载顺序），或 `SortError`。

## 2. 规则合并

优先级（低 → 高）：`AboutXml` → `CommunityRules` → `UserRules`。

| 字段 | 合并方式 |
|---|---|
| `load_after` / `load_before` / `incompatible_with` | 集合并集 |
| `dependencies` | 按 packageId 后者覆盖前者 |
| `load_first` / `load_last` | 逻辑或 |

## 3. tier 划分

| tier | 成员来源 | 扩展方式 |
|---|---|---|
| 0 | 内置名单（见 §3.1） | 并入其递归依赖 |
| 1 | `loadTop == true` 且不在 tier0 | 并入其递归依赖 |
| 2 | 其余激活模组 | 无 |
| 3 | `loadBottom == true` | 并入其递归反向依赖 |

- tier 之间**允许重叠**；最终按 tier0 → tier1 → tier2 → tier3 拼接，按首次出现去重。
- 递归扩展只保留激活集合内的模组。
- `loadTop` 命中 tier0 名单时不再进 tier1。

### 3.1 内置名单

tier0：`zetrith.prepatcher`、`brrainz.harmony`、`brrainz.visualexceptions`、`ludeon.rimworld`、
`ludeon.rimworld.royalty`、`ludeon.rimworld.ideology`、`ludeon.rimworld.biotech`、`ludeon.rimworld.anomaly`、`ludeon.rimworld.odyssey`。

tier1：`adaptive.storage.framework`、`aoba.framework`、`aoba.exosuit.framework`、`ebsg.framework`、
`imranfish.xmlextensions`、`thesepeople.ritualattachableoutcomes`、`ohno.asf.ab.local`、
`oskarpotocki.vanillafactionsexpanded.core`、`owlchemist.cherrypicker`、`redmattis.betterprerequisites`、
`smashphil.vehicleframework`、`unlimitedhugs.hugslib`、`vanillaexpanded.backgrounds`。

## 4. 建边

| 规则 | 边 |
|---|---|
| `A.loadAfter = {B}` | `A → B`（B 先） |
| `A.loadBefore = {B}` | `B → A` |
| `A.modDependencies = {B}`（开关打开） | `A → B`，但 A 属 tier1 / tier3 时不建；与显式反向边冲突时丢弃并计数 |
| `A.incompatibleWith = {B}` | 不建排序边；记入不兼容报告（对称） |

只对「两端都在激活集合内」的规则建边；未满足的依赖进 `missing_dependencies`。

## 5. 算法

### 5.1 Topological

1. 取激活子图（只保留激活 packageId 与其间的边）。
2. Kahn 分层：初始零入度集合为第 1 层；移除后新的零入度集合为下一层，重复到空。
3. 每层内按 `(name.lowercase(), package_id)` 升序。
4. 依次拼接各层；层内缺路径的条目跳过。

### 5.2 Alphabetical

1. 全部激活模组按 `(name.lowercase(), package_id)` 升序。
2. 逐个插入结果序列；插入前，把其依赖按名称升序递归插入到「当前模组之前、且不早于已插入的被依赖者」的位置。
3. 已存在的模组不重复插入。

复杂度：最坏 O(V²)，V ≤ 5000 时可接受（实测门槛见 H3）。

## 6. 错误

| 错误 | 触发 | 返回 |
|---|---|---|
| `Cycle { cycles }` | 存在环 | 422 / CLI 退出码 4；`cycles` 为 packageId 路径列表 |
| `MissingMod { package_id }` | 仅报告，不中断 | 包含在结果 `warnings` |
| `InvalidMod { path, reason }` | 条目无效 | 包含在结果 `warnings` |

**不返回部分结果**：有环时整次排序失败（I3）。

## 7. golden 语料

位置：`crates/core/tests/fixtures/golden/<case>.json`。

| 字段 | 说明 |
|---|---|
| `name` | 用例名 |
| `algorithm` | `topological` / `alphabetical` |
| `mods` | `[{path, package_id, name, rules}]` |
| `active` | 激活路径列表（顺序无关） |
| `expected` | Python 版输出（路径或 packageId 列表） |
| `tie_groups` | 允许组内顺序不同的 packageId 组（可选） |
| `python_version` | 生成语料的 Python 版版本 |

比对规则：

- `tie_groups` 为空：输出必须与 `expected` 逐条一致。
- 非空：组内顺序可变，但整体必须通过「规则满足性校验」且组外顺序一致。

## 8. 示例

输入：`A(loadAfter=[D,E])`、`B`、`C`、`D(loadAfter=[E])`、`E`，全为激活。

- Topological：层1 = {B, C, E}（按名排序）→ 层2 = {D} → 层3 = {A}。
- Alphabetical：按名插入 A 时强制插入 E、D，得到 `A` 段落内的 `E, D, A`。

两种结果都满足规则，但序列不同——这正是「Tie 组外可比较、组内只校验规则」的原因。

## 9. 与 Python 版的已知差异

| 差异 | 处理 |
|---|---|
| 同名模组在 Python 中受 `set` 迭代顺序影响 | 用 `tie_groups` 标为规则等价，不算回归 |
| Python 的 `sorted()` 只按名称，未定义同名时的次序 | Rust 显式加 packageId 作为第二键；同名场景进 `tie_groups` |
| 环路径顺序不稳定 | 只断言「环集合相同」，不断言环内起点 |