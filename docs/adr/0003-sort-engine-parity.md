# ADR 0003: 排序引擎——保持双算法、tier 语义与 Python 基线对齐

Status: Implemented
Date: 2026-12-15
Related: `docs/specs/0003-sorting-contract.md`、ADR 0002；Python 原版 `app/controllers/sort_controller.py`、`app/sort/topo_sort.py`、`app/sort/alphabetical_sort.py`、`app/models/metadata/metadata_structure.py`

## 背景

排序是 RimSort 的核心价值，也是迁移中最容易「看起来对、实际变了」的部分。
Python 版的行为由四段代码共同定义：

- `app/models/metadata/metadata_structure.py:560` 的 `CompiledDependencyData.build` 把三类规则（About / Community / User）编译成依赖图，并按 `loadTop` / `loadBottom` 把模组分到 tier 1 / tier 3；
- `app/controllers/sort_controller.py:113` 的 `generate_dependency_graphs` 扩展 tier（tier0 连同其递归依赖、tier3 连同其递归反向依赖），其余归 tier 2；
- `app/sort/topo_sort.py:11` 的 `do_topo_sort` 用 `toposort` 分层，层内按名称排序；
- `app/sort/alphabetical_sort.py:8` 的 `do_alphabetical_sort` 用「字母序 + 递归强制插入」复刻 RimPy 行为。

另有两个容易漏掉的口径：`loadTop` 命中 tier0 名单时不再进 tier1（`metadata_structure.py:620`）；
tier 之间允许重叠，最终靠 `dict.fromkeys` 去重且保留首次出现（`sort_controller.py:165`）。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 算法集合 | 保留 Topological（默认）与 Alphabetical 两种，语义 1:1 | 用户可见行为不能因重写而变 | 只保留 Topological：会让依赖字母序习惯的用户排序结果突变 | `crates/core/src/sort/mod.rs` |
| D2 | 图表示 | `BTreeMap<PackageId, BTreeSet<PackageId>>` 正向 + 反向 | 迭代顺序确定，天然满足可复现 | `HashMap` + `HashSet`：跨平台顺序不稳定，违反 H7 | `crates/core/src/sort/graph.rs` |
| D3 | Topological 实现 | Kahn 分层：每轮取出当前零入度集合作为一个 topolevel，层内按 `(name.to_lowercase(), package_id)` 排序 | 与 `toposort` 的分层定义一致；显式 tie-break 消除 Python 的集合顺序不确定性 | DFS 后序：产生的顺序不是「层」，与基线不一致 | `crates/core/src/sort/topological.rs` |
| D4 | Alphabetical 实现 | 先按名称排序，逐个插入；插入依赖时按 Python 的「回看已插入子段找最后一个被依赖者」规则定位 | 复刻 `alphabetical_sort.py:79-120` | 直接拓扑排序代替：结果与 RimPy 语义不同 | `crates/core/src/sort/alphabetical.rs` |
| D5 | tier 扩展 | tier0 ∪ 递归依赖；tier1 ∪ 递归依赖；tier3 ∪ 递归反向依赖；tier2 = 其余；允许重叠，最终按 tier0→1→2→3 拼接去重 | 复刻 `sort_controller.py:126-143` | 严格互斥分区：会改变已知框架 mod 的落位 | `crates/core/src/sort/tiers.rs` |
| D6 | 环处理 | 返回 `SortError::Cycle { cycles: Vec<Vec<PackageId>> }`；用 SCC 找环并转成闭合路径（packageId 序列，UI 再映射名称） | UI 需要展示「哪几个 mod 成环」；core 不弹窗 | 复刻 `networkx.simple_cycles` 后直接 panic/忽略：core 不可测且体验退化 | `crates/core/src/sort/cycle.rs` |
| D7 | modDependencies 当 loadAfter | 保留开关；tier1 / tier3 成员不参与推断；与显式规则冲突时丢弃推断边并计数 | 复刻 `metadata_structure.py:626-666` | 无条件转边：会让「框架 mod」被推断规则拖到错误层级 | `crates/core/src/sort/compile.rs` |
| D8 | 未安装依赖 | 声明了但不在当前集合的依赖不建边，计入 `missing_dependencies` 报告 | 与 Python 版过滤 `all_package_ids` 一致 | 建边到虚拟节点：会让排序在缺 mod 时整体偏移 | `crates/core/src/sort/compile.rs` |
| D9 | 性能 | 2000 模组、平均 3 条边：排序 ≤ 300 ms；Alphabetical 允许 O(n²) 但需实测 | H3 | 为 Alphabetical 引入复杂索引结构：可读性下降且收益有限 | `crates/core/src/sort/` |

## 不变量

- **I1 可复现**：同一输入（模组集合、规则、算法、开关）在任意平台、任意次数产生完全相同的输出（H7）。
- **I2 纯函数**：排序不读磁盘、不写磁盘、不访问网络；输入是内存模型。
- **I3 要么完整要么报错**：存在环时返回错误，不返回部分排序结果。
- **I4 tier 语义不变**：tier 划分、重叠与去重顺序与 Python 版一致。

## 方案

### 编译阶段

1. 合并规则：About（最低）→ Community → User（最高）；`load_first` / `load_last` 取或；依赖按 packageId 后者覆盖前者。
2. 建边：`loadAfter` 建 `pid → dep`；`loadBefore` 建 `target → pid`；互为反向前提是两端都在集合内。
3. tier 初始化：`tier0 = 已知名单`；`loadTop && !tier0` → tier1；`loadBottom` → tier3。
4. 可选推断：`modDependencies` 转 `loadAfter`，跳过 tier1 / tier3，冲突边丢弃并计数。

### 排序阶段

| 算法 | 步骤 | 复杂度 |
|---|---|---|
| Topological | 过滤到 active 子图 → Kahn 分层 → 层内排序 → 拼接 | O(V+E) + 排序 |
| Alphabetical | 名称排序 → 逐个插入 → 依赖递归强制插入 | O(V²) 最坏 |

最终：按 tier0、tier1、tier2、tier3 依次排序，拼接后按首次出现去重。

### 与 Python 基线的比对口径

golden 语料由 Python 版对真实 modlist 生成（见 S0003），比对分两级：

- **严格相等**：语料中没有同名模组的场景，输出序列必须逐条相同。
- **规则等价**：存在同名模组或无约束同层模组时，允许组内顺序不同，但必须通过「规则满足性校验器」（每条 `loadAfter` / `loadBefore` 的先后关系成立）。

这样既不把 Python 的集合顺序偶然性固化成契约，也不放过真实回归。

### 兼容与迁移

- 不改变 `settings.json` 的算法字段与默认值（`Topological`）。
- 旧版排序结果不落盘，无数据迁移。

### 边界与例外

- 同一 packageId 的多个副本：在列表构建阶段按来源优先级取一个（ADR 0002 / S0002），排序只处理唯一 id。
- `loadTop` 与 `loadBottom` 同时为真：按 Python 版行为，先进 tier1，再进 tier3（最终位置由去重顺序决定：tier1 先出现）。
- 名称缺失：用 `missing.packageid` 的展示名参与排序，不 panic。

## 测试清单

- 单测：分层、层内 tie-break、tier 扩展与重叠、`loadTop` 命中 tier0、冲突推断边丢弃、未安装依赖。
- 环：两节点环、三节点环、自环、多个不相交环；错误里包含完整路径。
- golden：`sort_golden` 用例读取 `crates/core/tests/fixtures/golden/*.json`（由 Python 版导出）。
- 性能：`sort_perf` 生成 2000 节点随机图，release 下断言 < 300 ms。
- 手动：对同一真实 modlist 分别用 Python 版与 Rust CLI 排序，diff 输出。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 规则编译 + 图构建 + Topological + 环检测 | 中 |
| **P1** | Alphabetical + tier 扩展 + golden 语料比对 | 高（保真） |
| **P2** | 性能优化与基准固化 | 低 |

## 后果

- **正向**：排序成为纯函数，可用 golden 语料回归；错误可解释（环路径）。
- **负向**：Alphabetical 的 O(n²) 实现需要额外性能用例守护。
- **风险与缓解**：Python 基线本身在同名模组上不确定；用两级比对口径避免把偶然性写成契约，并在 S0003 记录该例外。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/sort/compile.rs`、`crates/core/src/sort/topological.rs`、`crates/core/src/sort/cycle.rs` | `crates/core/tests/sort_topo.rs` | `e918eaf` |
| P1 | 已落地 | `crates/core/src/sort/alphabetical.rs`、`crates/core/src/sort/tiers.rs` | `crates/core/tests/sort_golden.rs` | `e918eaf` |
| P2 | 已落地 | `crates/core/src/sort/mod.rs` | `crates/core/tests/sort_perf.rs` | `e918eaf` |

## 交接（会话结束更新）

- 当前阶段：P0–P2 全部落地并已提交（`e918eaf`）；排序入口为 `sort::Sorter`，规则编译 / tier / 两种算法 / 环检测各自独立可测。
- 已完成：三层规则合并、tier0–3 扩展与重叠去重、Topological 分层、Alphabetical 递归插入、SCC 环检测、缺失依赖与不兼容报告；51 份 golden 语料（含 12 组确定性随机 DAG）逐条对齐 Python 版。
- 已完成（真实数据）：Steam 创意工坊 294100 的 321 个目录（去重后 319 个 packageId）两种算法与 Python 版逐条一致；
  `rimsort sort --mods <DIR> [--config ModsConfig.xml] [--algorithm ...] [--time]` 已接入，stdout 每行一个 packageId，有环退出 4。
- 已完成（性能）：S0005 §8 记录 2000 模组进程内 39.8 / 50.9 ms（release），真实 319 模组 CLI 5.0 / 4.8 ms。
- 下一步：`crates/server` 的 `POST /api/sort` 已由 `68a2921` 接入（当前固定 Topological、未读 `sorting_algorithm`），
  补一条 HTTP E2E 覆盖正常顺序与环的 422；设置接线后改成读 `settings.json`。
- 已知坑：Python 的 `toposort` 会丢弃自依赖，自环在基线里被静默忽略，本实现按 D6 报环；Alphabetical 在 Python 侧不检测环，本实现两种算法都先统一判环。
