# 性能基准

H3 的三条预算里，扫描与排序由这里的自动化基准守，冷启动到首屏 ≤ 1.2 s 属 GUI 行为，靠
[发布前冒烟清单](../releases/smoke-checklist.md) 第 1 项手工计时（`docs/releases/`）。

## 1. 口径

- **三次取中位数**：每个指标跑 `--runs` 次（默认 3），先跑一次预热不计入，避免首轮缺页把中位数抬高；
- **同机比较**：绝对值只在同一台机器上可比，跨机器的差异用平台判定跳过（见 §5）；
- **只测领域层**：基准只跑 `crates/core`，不碰 UI 与网络，测量结果不受 Tauri / 前端波动影响。

## 2. 指标

| 指标 | 场景 | 预算（H3） | 当前基线（Windows x64 开发机） |
|---|---|---|---|
| `sort.topological.2000` | 2000 个合成模组，链式 `load_after` + 跨段依赖边，拓扑排序 | 300 ms | 28.78 ms |
| `sort.alphabetical.2000` | 同数据量，纯字母序排序 | 300 ms | 34.43 ms |
| `scan.cold.2000` | 临时目录里 2000 个模组（每 3 个带 `PublishedFileId.txt`），冷扫描 | 2000 ms | 143.49 ms |

合成数据是刻意的：不依赖 Steam、不依赖真实游戏目录、不联网（H14），因此在 CI 与本地都能跑。
Linux（WSL Ubuntu / ext4）实测值见 `docs/specs/0005-migration-roadmap.md` §8：扫描 6.9 ms、排序 14.9 / 23.3 ms——
比 Windows 快一个量级，差异来自文件系统，不是算法。

## 3. 怎么跑

```bash
make bench          # 跑全部基准，结果写到 target/bench/*.json
make bench-check    # 跑基准 + 和基线比（CI 与发版前用这个）
```

要单跑某一个，直接调 cargo，但 `--out` 必须给绝对路径：

```bash
cargo bench -p rimsort-core --bench sort -- --out "$PWD/target/bench/sort.json" --runs 5
```

cargo 跑 bench 时的工作目录是 **crate 目录**（`crates/core`），相对路径会落到
`crates/core/target/bench/`，看起来像「结果没生成」。`make bench` 已经替你拼成绝对路径。

`--enforce-budget` 让超预算的基准直接以非零码退出——`make bench-check` 会带上它。

## 4. 结果格式

每个 kind 一个文件（`sort.json` / `scan.json`）：

```json
{
  "schema": 1,
  "kind": "sort",
  "version": "0.1.0",
  "platform": "windows-x86_64",
  "metrics": [
    { "name": "sort.topological.2000", "median_ms": 28.776, "budget_ms": 300.0, "samples_ms": [28.674, 29.633, 28.776] }
  ]
}
```

- `schema` 变化要同时改 `scripts/check-bench.mjs`；
- `platform` 是 `std::env::consts` 拼出来的 `os-arch`，用于判断能不能比基线；
- `samples_ms` 保留原始样本，便于复核中位数而不是只信一个数。

## 5. 基线与回归门禁

基线在 [`baseline.json`](baseline.json)，由 `node scripts/check-bench.mjs` 使用，判定两件事：

1. **超 H3 预算**：任何平台都判（预算是绝对值）；
2. **相对基线退化 > 20%**：只在同平台时判。不同 CPU / CI 机型之间比绝对值会稳定误报，
   误报一次之后所有人都会绕过这道门禁——宁可跨平台只守预算。

`--force` 可以强制跨平台比较，`--tolerance` 调容差，只用于排查，不要写进流水线。

更新基线的条件（三者之一，并在提交信息里写原因）：

- 有意改变排序 / 扫描算法，且新数值仍满足 H3；
- 换参考机（换机器必须重录，否则之后全是假退化）；
- 基线本身录错了（例如录基线时机器在跑别的重负载）。

做法：干净机器上 `make bench`，把 `target/bench/*.json` 里的 `median_ms` 抄进
`baseline.json`，同步改 `recorded_at` / `machine` / `platform`，跑 `make bench-check` 确认通过。

D7 的原话是「相对上一 tag 退化 > 20%」。仓库里只有一个基线文件，等价做法是：**每个 tag 发版后，
用该 tag 的数值覆盖基线**，下一个 tag 比的就是上一 tag 的口径。

当前基线录在 Windows x64 开发机上，所以 CI（ubuntu-latest）只守预算；等 Linux CI 上录一份
稳定基线后，再把该平台的相对退化判定打开。

## 6. 与 ADR 的关系

- 交付形态与验收口径：[ADR 0009](../adr/0009-delivery-and-acceptance.md)（D7 = 基准固化 + 20% 退化门禁）；
- 预算数值的硬约束口径：[`docs/CONSTRAINTS.md`](../CONSTRAINTS.md) 的 H3；
- 手工计时与游戏内验证：[发布前冒烟清单](../releases/smoke-checklist.md)。