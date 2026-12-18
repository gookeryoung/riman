# S0003 排序契约

规格编号：S0003
来源代码：`crates/core/src/sort/`；对照 Python 版 `app/controllers/sort_controller.py`、`app/sort/topo_sort.py`、`app/sort/alphabetical_sort.py`、`app/utils/constants.py`
最后核对：2026-12-15（P0–P2 已落地，51 份 golden 语料通过）
相关 ADR：ADR 0003、ADR 0002
相关约束：H7、H3、H8

## 1. 输入

| 输入 | 类型 | 说明 |
|---|---|---|
| 模组集合 | `&[ListedMod]` | 已扫描、已解析 About；内部按路径排序后按 packageId 去重 |
| 激活集合 | `BTreeSet<PathBuf>` | 来自 `ModsConfig.xml` |
| 规则来源 | `AboutXml.rules` + `sort::ExternalRule` | Community / User 由调用方以 `packageId → ExternalRule` 注入 |
| 算法 | `SortAlgorithm::Topological` / `Alphabetical` | 默认 Topological |
| 开关 | `SortOptions` | `use_moddependencies_as_load_these_before`、`use_alternative_package_ids` |

输出：`SortResult { order: Vec<PathBuf>, warnings }`（顺序即加载顺序），或 `SortError`。
`warnings` 含 `missing_dependencies`、`invalid_mods`、`unknown_active_paths`、`incompatibilities`、
`ignored_inferred_edges`（S0003 §6）。**排序与 warnings 都只覆盖激活集合**：未活动模组的无效条目、
重复 packageId、缺失依赖、不兼容与推断边都不进入排序警告（ADR 0013 D1）。

## 2. 规则合并

优先级（低 → 高）：`AboutXml` → `CommunityRules` → `UserRules`。

| 字段 | 合并方式 |
|---|---|
| `load_after` / `load_before` / `incompatible_with` | 集合并集 |
| `dependencies` | 按 packageId 后者覆盖前者 |
| `loadTop` / `loadBottom`（Python 旧名 `load_first` / `load_last`） | 逻辑或；只取社区与用户两层（About.xml 没有这两个字段） |

外部规则当前只带 `loadAfter` / `loadBefore` / `loadTop` / `loadBottom`（S0004），
`ExternalRule.dependencies` 是给后续库格式预留的合并口径，现有语料为空。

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

只对「两端都在激活集合内」的规则建边并生成警告；缺失依赖、不兼容对、推断边都只在激活集合上统计。
活动模组的依赖按激活集合判定：已安装但未激活同样计入 `missing_dependencies`（未活动模组不产生排序警告）。
未满足的依赖是否统计与 `use_moddependencies_as_load_these_before` 无关：即使不转成边，也照常报告。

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

复杂度：最坏 O(V²)，V ≤ 5000 时可接受（实测门槛见 H3）。实现用节点 id 与位置索引（`positions[id]`）以 O(1) 判断已插入与定位父 / 候选位置，消除逐次 `order.contains` / `position` 线性扫描；`Vec::insert` 的平移仍保留最坏 O(V²) 复杂度，输出与 Python 口径逐条一致。

## 6. 错误

| 错误 | 触发 | 返回 |
|---|---|---|
| `Cycle { cycles }` | 存在环 | 422 / CLI 退出码 4；`cycles` 为闭合的 packageId 路径列表（首尾相同） |
| `InvalidMod { path, reason }` | 激活集合内条目无法参与排序（无 About / 重复 packageId；未活动同包名副本不告警） | 包含在结果 `warnings`，不中断 |

**不返回部分结果**：有环时整次排序失败（I3）。环检测在激活子图上、任何 tier 排序之前完成；
因此两种算法对同一个环的结论一致（Python 的 Alphabetical 不检测环，见 §9）。
`missing_dependencies` 不是错误：声明了但不在激活集合（未安装或已安装未激活）的依赖只进 `warnings`（ADR 0003 D8 / ADR 0013 D1）；`check_dependencies_on_sort=false` 只抑制上报，不改变排序结果。
全量（活动 + 未活动）问题分析由独立的 `GET /api/check` 提供（S0006 / ADR 0013 D2–D3），不复用排序 warnings。

### 6.1 命令行

```bash
riman sort --mods <DIR>... [--config ModsConfig.xml] [--algorithm topological|alphabetical] [--time]
```

- stdout 每行一个 packageId（加载顺序），警告与 `--time` 的计时走 stderr，
  便于 `riman sort ... > order.txt` 这类自动化用法。
- 不给 `--config` 时排全部扫描到的模组；给了就只排激活列表，按 packageId 大小写不敏感匹配，
  列表里扫不到的条目只提示、不失败。
- 退出码：0 成功；4 有环（与锁冲突的 3 区分）；其它错误 1。

## 7. golden 语料

位置：`crates/core/tests/fixtures/golden/<case>-<topo|alpha>.json`。
生成器：`scripts/export-sort-golden.py`，直接调用基线实现（Python）的 `CompiledDependencyData.build` 与
`Sorter.sort`（把 PySide6 / loguru / networkx 等与排序无关的依赖换成桩）。

```bash
python scripts/export-sort-golden.py --baseline <基线仓库路径>
```

| 字段 | 说明 |
|---|---|
| `name` | 用例名 |
| `algorithm` | `topological` / `alphabetical` |
| `options` | 两个排序开关，缺省 `false` / `true` |
| `mods` | `[{path, package_id, name, rules}]`；`rules` 含 `about` / `community` / `user` 三层 |
| `active` | 激活路径列表（顺序无关） |
| `expected` | 基线实现输出的路径列表 |
| `tie_groups` | 允许组内顺序不同的 packageId 组（可选） |
| `expect_error` | `cycle` 时表示该用例应当报环（可选） |
| `python_version` | 生成语料的 Python 版版本 |
| `generated_by` | 生成器路径 |
| `baseline_commit` | 生成语料时基线仓库的 git 短 sha |

比对规则：

- `expect_error = "cycle"`：必须返回 `SortError::Cycle`，且每条路径首尾相同。
- `tie_groups` 为空：输出必须与 `expected` 逐条一致。
- 非空：组内顺序可变，但组外顺序一致，且必须通过「规则满足性校验」。
- 满足性校验只覆盖显式 `loadAfter` / `loadBefore`（三层合并后）：推断边与显式规则冲突时会被有意丢弃
  （D7），强求它成立会把正确行为判成回归；推断结果由 `expected` 逐条比对覆盖。

真实数据抽查（2026-12-15）：Steam 创意工坊 294100 的 321 个目录（去重后 319 个 packageId），
用同一套字段口径喂给 Python 版与 `riman sort`，Topological / Alphabetical 均逐条一致。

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
| Python 的 `toposort` 丢弃自依赖（`toposort.py` 里 `e != item`），自环被静默忽略 | Rust 按 ADR 0003 D6 报 `Cycle`；`sort_topo` 有自环用例 |
| Alphabetical 在 Python 不检测环，会给出违反环的顺序 | Rust 两种算法都先统一判环（I3） |
| 环检测在 Python 是逐 tier 子图 + networkx 打印 | Rust 在激活子图上一次性检测，返回闭合路径 |
| 推断边按 Python dict 顺序处理，冲突时保留先到者 | Rust 按 packageId 顺序处理，冲突计数一致且结果可复现 |
| 名称缺失时 Python 用 `name error in mod about.xml` 占位 | About 解析已回落到 packageId（ADR 0002），排序直接用该名称 |