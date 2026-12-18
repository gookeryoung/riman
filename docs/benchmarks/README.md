# 性能基准

H3 的三条预算里，扫描与排序由这里的自动化基准守，冷启动到首屏 ≤ 1.2 s 属 GUI 行为，靠
[发布前冒烟清单](../releases/smoke-checklist.md) 第 1 项手工计时（`docs/releases/`）。

除 H3 外，这里也覆盖领域层典型性能敏感路径：存档解析、外部列表导入匹配、健康检查、
ModsConfig 解析与渲染、steamDB 读取、Player.log 分析。所有指标都有可执行基准与基线，
先记录当前值，再按同一口径守回归。

## 1. 口径

- **三次取中位数**：每个指标跑 `--runs` 次（默认 3），先跑一次预热不计入，避免首轮缺页把中位数抬高；
- **亚毫秒批量采样**：单次不到 1 ms 的路径（ModsConfig 解析 / 渲染）每次采样重复 50 次，
  结果折算回单次操作毫秒数，避免时钟粒度与调度噪声误触发 20% 门禁；
- **同机比较**：绝对值只在同一台机器上可比，跨机器的差异用平台判定跳过（见 §6）；
- **只测领域层**：基准只跑 `crates/core`，不碰 UI 与网络，测量结果不受 Tauri / 前端波动影响；
- **合成语料**：不依赖 Steam、真实游戏目录或用户存档；需要落盘的语料（扫描、steamDB、日志）
  写到系统临时目录并在结束时删除（H14）。

## 2. 指标

当前基线见 [`baseline.json`](baseline.json)：2026-12-18 在 Windows x64 参考机
（Intel Core Ultra 9 285K，Windows 11 10.0.26300）上 `make bench` 实测，release bench profile，
三次取中位数，共 15 项指标（2000 与 5000 模组两组）。

| 指标 | 对应环节 | 合成语料 / 测法 | 预算（类型） | 当前基线 |
|---|---|---|---|---|
| `sort.topological.2000` | 拓扑排序 | 2000 个合成模组，链式 `loadAfter` + 跨 10 格依赖边 | 300 ms（H3） | 26.30 ms |
| `sort.alphabetical.2000` | 字母排序 | 同数据量，纯字母序排序 | 300 ms（H3） | 26.39 ms |
| `sort.topological.5000` | 拓扑排序 | 5000 个合成模组，同上生成方式 | 150 ms（工程） | 74.49 ms |
| `sort.alphabetical.5000` | 字母排序 | 同上数据量，纯字母序排序 | 300 ms（工程） | 74.42 ms |
| `scan.cold.2000` | 冷扫描 | 临时目录 2000 个模组，每 3 个带 `PublishedFileId.txt` | 2000 ms（H3） | 85.00 ms |
| `scan.cold.5000` | 冷扫描 | 临时目录 5000 个模组，同上生成方式 | 500 ms（工程） | 303.44 ms |
| `save.parse.64mib` | `.rws` 存档模组列表解析 | 约 64 MiB 合成存档：`<game>` 里塞满带假 `<modIds>` 的 `<pawn>` 噪声，800 个模组在末尾 `meta`；只计解析，不含读盘 | 200 ms（工程，2.2×基线） | 93.04 ms |
| `import.resolve.2000` | ModsConfig / 存档导入匹配 | 2000 个已扫模组 × 2000 个 packageId：倒序、混大小写、`_steam` 后缀、重复项与 1 个未安装项 | 30 ms（工程，2.6×基线） | 11.42 ms |
| `check.report.2000` | 模组健康检查 | 2000 个活动模组：链式 + 跨段 `loadAfter`、`modDependencies`、少量 `incompatibleWith` | 100 ms（工程，2.6×基线） | 37.79 ms |
| `check.report.5000` | 模组健康检查 | 5000 个活动模组，同上规则生成 | 150 ms（工程） | 106.09 ms |
| `modsconfig.parse.2000` | 读取激活列表 | 2000 个 `<li>` `activeMods` + `knownExpansions`；批量 50 次折算单次 | 5 ms（工程，6.6×基线） | 0.723 ms |
| `modsconfig.render.2000` | 写回激活列表 | 同配置渲染完整 XML；批量 50 次折算单次 | 2 ms（工程，8.9×基线） | 0.220 ms |
| `db.load.steam.10000` | 启动 / 刷新数据库 | 10000 条合成 steamDB，4 空格缩进 JSON 落临时文件后 `load_steam_db` | 50 ms（工程，3.3×基线） | 14.61 ms |
| `logs.analyze.8mib` | Player.log 分析 | 约 8 MiB / 60000 行，含 Windows、Unix 路径、错误与异常栈；整文件脱敏并分类 | 60 ms（工程，2.5×基线） | 26.21 ms |
| `search.files.2000` | 文件搜索 | 临时目录 2000 个合成模组（`About/About.xml`），每 20 个 1 条命中；默认选项（`xml_only=true`、跳过四个目录）完整扫描 2000 文件并并行读取 | 300 ms（工程 / P3 验收） | 125.35 ms |

**预算类型**：H3 是 [`docs/CONSTRAINTS.md`](../CONSTRAINTS.md) 的硬约束（绝对值，任何平台都判）；
「工程」是给新增性能敏感环节设的项目护栏，用来尽早拦住数量级退化，不是新的 H 约束。
工程护栏按参考机基线约 2–3.5 倍取整；亚毫秒路径另留最小绝对余量（5 ms / 2 ms）以容忍跨机噪声。
调整工程护栏或基线必须按 §6 写清原因，并同步 bench 常量、`baseline.json` 与本表。

## 3. 覆盖说明

选这些环节是因为它们要么有硬预算，要么在真实使用里随数据量线性放大、且出过卡顿：

- **扫描 / 排序 / 检查**：2000 模组是 H3 硬预算，5000 模组是 0.2 工程护栏（冷扫描 ≤ 500 ms、
  拓扑 ≤ 150 ms、字母 ≤ 300 ms、健康检查 ≤ 150 ms）；打开模组页与每次排序必走；
- **存档解析**：`.rws` 主体几十到数百 MB，曾因整份 XML DOM 解析卡死；现走 quick-xml 事件流，
  只读 `savegame/meta/modIds` 并在读完即返回。基准只测纯解析 CPU，故意在 `<game>` 放同名
  `<modIds>` 噪声验证不会误收；
- **导入匹配**：`resolve_import` 把外部 packageId 列表匹配到已扫模组；当前实现按
  「id × 模组」遍历，2000 × 2000 是列表较大时的主要 CPU 路径；
- **健康检查**：`check` 汇总依赖、冲突、加载顺序与环，规则合并与排序之外会再跑一遍；
- **ModsConfig 解析 / 渲染**：启动读取与每次写回排序结果都会走；单次亚毫秒，用批量采样稳定计时；
- **steamDB 加载**：启动 / 刷新社区库时的主要 CPU 是 JSON 解析，测最常见的 4 空格明文读盘路径；
- **Player.log 分析**：大日志整文件读入、逐行路径脱敏与分类，耗时随日志行数线性上升；
- **文件搜索**：2000 个模组的默认文件搜索，根目录并行遍历 + 按根顺序 / 相对路径排序的分批并行读文件；预算取 S0005 0.3 P3 验收值，守 300 ms。

**不在自动化范围**：首屏、滚动、拖拽（GUI 行为，靠冒烟清单第 1 项或前端性能采样）；Steam / TODDS
子进程与网络（外部环境波动，属于集成层冒烟）；真实用户存档 / 数据库（H14 不依赖真实数据）。

合成数据是刻意的：因此在 CI 与本地都能跑。Linux（WSL Ubuntu / ext4）历史实测值见
`docs/specs/0005-migration-roadmap.md` §8：文件系统相关项（扫描）比 Windows 快一个量级，
差异来自文件系统，不是算法。

## 4. 怎么跑

```bash
make bench          # 跑全部基准，结果写到 target/bench/*.json
make bench-check    # 跑基准 + 和基线比（CI 与发版前用这个）
```

当前 `make bench` 依次运行 `sort`、`scan`、`save`、`import`、`check`、`mods_config`、`db`、`logs`、`search`
共 9 个 bench 目标、15 项指标（对应同名的 `target/bench/<kind>.json`；`sort` / `scan` / `check`
各含 2000 与 5000 两组）。新增 bench 时要同步
`crates/core/Cargo.toml` 的 `[[bench]]` 和 `scripts/make.sh` 的 `for bench in ...` 列表。

要单跑某一个，直接调 cargo，但 `--out` 必须给绝对路径：

```bash
cargo bench -p riman-core --bench save -- --out "$PWD/target/bench/save.json" --runs 5
```

cargo 跑 bench 时的工作目录是 **crate 目录**（`crates/core`），相对路径会落到
`crates/core/target/bench/`，看起来像「结果没生成」。`make bench` 已经替你拼成绝对路径。

`--enforce-budget` 让超预算的基准直接以非零码退出——`make bench-check` 会带上它。

## 5. 结果格式

每个 kind 一个文件（`sort.json` / `scan.json` / `save.json` / ...）：

```json
{
  "schema": 1,
  "kind": "save",
  "version": "0.1.0",
  "platform": "windows-x86_64",
  "metrics": [
    { "name": "save.parse.64mib", "median_ms": 90.200, "budget_ms": 1000.0, "samples_ms": [89.864, 90.200, 90.333] }
  ]
}
```

- `schema` 变化要同时改 `scripts/check-bench.mjs`；
- `platform` 是 `std::env::consts` 拼出来的 `os-arch`，用于判断能不能比基线；
- `samples_ms` 保留原始样本，便于复核中位数而不是只信一个数；批量采样指标记录的是折算后的单次操作毫秒数；
- `budget_ms` 为 `null` 表示仅记录、不做预算判定。

## 6. 基线与回归门禁

基线在 [`baseline.json`](baseline.json)，由 `node scripts/check-bench.mjs` 使用，判定两件事：

1. **超绝对预算**：任何平台都判（H3 与工程护栏都是绝对值）；
2. **相对基线退化 > 20%**：只在同平台时判。不同 CPU / CI 机型之间比绝对值会稳定误报，
   误报一次之后所有人都会绕过这道门禁——宁可跨平台只守预算。

结果里出现基线没有的新指标也算失败：新增指标要同步更新基线。`--force` 可以强制跨平台比较，
`--tolerance` 调容差，只用于排查，不要写进流水线。

更新基线的条件（三者之一，并在提交信息里写原因）：

- 有意改变算法或数据结构，且新数值仍满足对应预算；
- 换参考机（换机器必须重录，否则之后全是假退化）；
- 基线本身录错了（例如录基线时机器在跑别的重负载）。

做法：干净机器上 `make bench`，把 `target/bench/*.json` 里的 `median_ms` 抄进
`baseline.json`，同步改 `recorded_at` / `machine` / `platform`，跑 `make bench-check` 确认通过。

D7 的原话是「相对上一 tag 退化 > 20%」。仓库里只有一个基线文件，等价做法是：**每个 tag 发版后，
用该 tag 的数值覆盖基线**，下一个 tag 比的就是上一 tag 的口径。

当前基线录在 Windows x64 开发机上，所以 CI（ubuntu-latest）只守预算；等 Linux CI 上录一份
稳定基线后，再把该平台的相对退化判定打开。

## 7. 前端、RSS 与筛选长任务（0.2 P2）

桌面壳首屏、进程树 RSS 与筛选主线程任务由可重复的本地脚本采集（依赖显示环境与 WebView2，
不进入 `check-bench.mjs`；发版前按冒烟清单同一口径记录）：

```bash
# 1. 生成 2000 / 5000 合成模组夹具（隔离目录，不动真实数据根）
node scripts/perf-fixture.mjs --count 2000 --out target/perf-ui/run-2000
node scripts/perf-fixture.mjs --count 5000 --out target/perf-ui/run-5000

# 2. 用当前发布桌面壳测量（--app 指向 tauri build 产出的 riman-desktop.exe）
node scripts/perf-ui.mjs --app <riman-desktop.exe> --home target/perf-ui/run-2000/home \
  --count 2000 --launches 3 --samples 20 --out target/perf-ui/2000.json
node scripts/perf-ui.mjs --app <riman-desktop.exe> --home target/perf-ui/run-5000/home \
  --count 5000 --launches 3 --samples 20 --out target/perf-ui/5000.json
```

口径：

- **首屏**：spawn 桌面壳（每轮新建 WebView2 用户目录）→ 活动列表面板出现可见行与计数且无连接错误；
  三轮取中位数；
- **RSS**：主进程 + 全部 WebView2 子进程 WorkingSet 之和；基线取首屏就绪时中位数，筛选后值另记在 JSON 的 `runs` 明细；
- **筛选**：向 `[data-global-search]` 派发 input 事件，等列表标题 / 首行 / 行数变化并完成两帧渲染；
  主线程任务取 CDP `Performance.getMetrics` 的 `TaskDuration` 差值（不含防抖等待），
  并用 `PerformanceObserver('longtask')` 统计 ≥ 50 ms 长任务；20 个查询取 p95。

2026-12-18 0.3 P3 复测（Windows x64 参考机，release 桌面壳，3 轮 / 每轮 20 次筛选；
相对 0.2 P2：2000 首屏 959.12→899.25 ms、筛选 p95 32.66→21.57 ms；5000 首屏 1718.17→1582.77 ms、
筛选 p95 69.92→26.79 ms）：

| 模组数 | 首屏中位数 | 目标 | RSS 中位数 | 筛选 p95 主线程任务 | 目标 | >100 ms 长任务 | 判定 |
|---|---|---|---|---|---|---|---|
| 2000 | 899.25 ms | ≤ 1000 ms | 428.70 MB | 21.57 ms | ≤ 50 ms | 0 | 通过 |
| 5000 | 1582.77 ms | ≤ 1500 ms | 408.49 MB | 26.79 ms | ≤ 50 ms | 0 | 首屏未达标 |

筛选派生缓存与服务端列表名称预筛后，2000 / 5000 的筛选 p95 均已达标；5000 首屏较 P2 改善约 8%
但仍高于 1500 ms，继续作为后续首屏 / 启动扫描优化的输入（不调阈值）。

## 8. 与 ADR 的关系

- 交付形态与验收口径：[ADR 0009](../adr/0009-delivery-and-acceptance.md)（D7 = 基准固化 + 20% 退化门禁）；
- 预算数值的硬约束口径：[`docs/CONSTRAINTS.md`](../CONSTRAINTS.md) 的 H3；
- 存档解析与导入路径：[ADR 0012](../adr/0012-riman-parity-roadmap.md)（P1 导入导出）；
- 手工计时与游戏内验证：[发布前冒烟清单](../releases/smoke-checklist.md)。