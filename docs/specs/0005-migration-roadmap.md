# S0005 迁移路线与验收矩阵

规格编号：S0005
来源代码：本仓 `docs/adr/`、`docs/specs/`
最后核对：2026-12-15（规划态）
相关 ADR：ADR 0001、ADR 0002、ADR 0003、ADR 0004、ADR 0005、ADR 0006、ADR 0007、ADR 0008、ADR 0009
相关约束：H1、H3、H7、H8、H10

## 1. 目标与非目标

**目标**：用 Rust + Tauri 交付行为与既有实现等价的 riman，安装包与启动显著变轻，
领域逻辑可测，旧数据零配置可用。

**非目标**：像素级还原 Qt 界面；新增云端 / 账号 / 移动端能力；替换 RimWorld 本身的加载机制。

## 2. 阶段

| 阶段 | 周期（1–2 人） | 交付物 | 退出条件 |
|---|---|---|---|
| **P0 基础** | 2–3 周 | workspace、`core` 模型与 XML 读取、扫描、错误模型、fixture 语料 | 2000 fixture 扫描 ≤ 2 s；`make check` 绿 |
| **P1 排序与 CLI** | 3–4 周 | 规则编译、tier、两种算法、环检测、`riman sort` / `check` | golden 语料全绿或差异全部登记；排序 ≤ 300 ms |
| **P2 桌面 MVP** | 3–4 周 | Tauri 壳、内嵌 server、列表 / 详情 / 拖拽 / 排序 / 写回、实例切换 | 用真实 2000+ 列表完成「排序 → 写回 → 游戏内确认」 |
| **P3 数据与在线** | 4–5 周 | 数据库读写与更新、DB Builder、Steam WebAPI + ACF、规则编辑器、筛选、颜色 / 标签 / 备注 | 库与 Python 版互读；断网可用 |
| **P4 扩展能力** | 4–6 周 | SteamCMD 下载、Git / GitHub、日志分析、TODDS、备份、i18n、主题、Steam 窗口 | 冒烟清单全通过 |
| **P5 发布** | 2–3 周 | Windows / Linux 两平台产物、基准报告、beta 灰度、文档 | 验收矩阵签署；回退演练通过 |

阶段之间不是瀑布：P2 开始后，P3 的只读接口可以与 UI 并行；但 **P1 的 golden 语料未通过前不得进入 beta**。

> 编号说明：本表的 P0–P5 是**项目级阶段**；各 ADR「分期」里的 P0/P1/P2 是**该决策内部的实现顺序**，
> 两套编号不对应。引用时写「S0005 的 P2」或「ADR 0003 的 P1」，不要只写「P2」。

## 3. 工作流与依赖

| 工作流 | 内容 | 依赖 | 主要 ADR |
|---|---|---|---|
| A 领域 | 模型、XML、扫描、规则、排序 | 无 | ADR 0002、ADR 0003 |
| B 存储 | 库读写、原子写、aux、设置迁移 | A 的模型 | ADR 0004、ADR 0008 |
| C 服务 | axum、SSE、任务、bootstrap | A、B | ADR 0001 |
| D 界面 | 列表、详情、拖拽、设置、规则编辑器 | C 的端点 | ADR 0007 |
| E 集成 | Steam、SteamCMD、Git、GitHub、TODDS | A、B | ADR 0005、ADR 0006 |
| F 交付 | 打包、CI、基准、冒烟 | 全部 | ADR 0009 |

## 4. 验收矩阵

每项在 beta 前必须有结论：通过 / 有差异（附 ADR 或本表行号）/ 不适用。

| # | 能力 | Python 版行为 | Rust 版验证方式 |
|---|---|---|---|
| 1 | 读取 `ModsConfig.xml` | 保留顺序与原文 | round-trip 用例 + 真实样本 |
| 2 | 写回 `ModsConfig.xml` | 游戏可读、顺序正确 | 游戏内实测 + 解析回读 |
| 3 | About.xml 基础字段 | 名称 / 作者 / 版本 / 描述 | fixture 逐字段比对 |
| 4 | ByVersion 覆盖 | `prefer_versioned` 开关生效 | 开关两态用例 |
| 5 | 无效模组 | 保留并标记原因 | fixture + UI 展示 |
| 6 | 拓扑排序 | tier0–3 + 层内字母序 | golden 语料 |
| 7 | 字母排序 | RimPy 强制插入语义 | golden 语料 |
| 8 | 循环依赖 | 报错并展示环 | 构造环用例 + UI 文案 |
| 9 | 缺失依赖 | 报告不中断 | 报告字段断言 |
| 10 | 重复 packageId | 按来源优先级去重 | 多副本 fixture |
| 11 | 规则合并 | About < Community < User | 三层规则冲突用例 |
| 12 | 规则编辑器 | 增删改查 + 保存 | 手工 + E2E |
| 13 | Steam 库读取 | 条目字段完整 | 与 Python 版互读 |
| 14 | DB Builder | 分页拉取 + 合并写库 | mock server + 限额真实跑 |
| 15 | WebAPI 失败降级 | 提示但不崩 | 断网 / 401 / 429 用例 |
| 16 | SteamCMD 下载 | 进度与结果 | 真实小体积条目 |
| 17 | 实例管理 | 克隆 / 备份 / 恢复 | 手工清单 |
| 18 | 设置迁移 | 旧配置直接可用 | 真实 `settings.json` 样本 |
| 19 | 颜色 / 标签 / 备注 | 读写 `aux.db` | 与 Python 版互读 |
| 20 | 日志分析 | 解析 `Player.log` 报错 | 样本日志比对 |
| 21 | 主题 / i18n | 切换即时生效 | 手工 + 截图 |
| 22 | 应用更新 | 检查 + 下载 + 替换 | dry-run + 手工 |
| 23 | 体积 | 现状记录 | `make b` 产物 |
| 24 | 性能 | 现状记录 | 基准三项 |

## 5. 基准方法

| 指标 | 方法 | 记录 |
|---|---|---|
| 冷扫描 | 2000 个 fixture 目录，清空缓存后 `riman scan --time` | 三次取中位数 |
| 排序 | 同上列表，`riman sort --time`，两种算法各三次 | 三次取中位数 |
| 首屏 | 冷启动到列表可交互（录屏时间戳） | 三次取中位数 |
| 内存 | 稳定后 RSS | 任务管理器 / `ps` |

参考机配置与结果写在本文件 §8，随版本更新；退化 > 20% 阻断发布（ADR 0009 D7）。

## 6. 风险登记

| # | 风险 | 影响 | 缓解 |
|---|---|---|---|
| R1 | 排序行为漂移 | 用户游戏崩溃 / 顺序错乱 | golden 语料 + 规则满足性校验 + beta 灰度 |
| R2 | Python 基线本身不确定（同名 / 集合顺序） | 无法逐条比对 | `tie_groups` + 规则等价口径（S0003 §7） |
| R3 | Steam WebAPI 限流或字段变更 | 建库失败 | 限速 + 缓存 + 降级；字段用可选解析 |
| R4 | Tauri 在 Linux 的 WebKitGTK 差异 | 渲染 / 拖拽异常 | CI 构建 + Windows / Linux 冒烟 |
| R5 | 旧数据迁移损坏 | 用户配置丢失 | 备份 + 只读降级 + 回退演练 |
| R6 | 自研拖拽与虚拟列表的边界 bug | 交互不可用 | 状态机单测 + 录制回放 |
| R7 | 体积超预算（libgit2 / rusqlite） | 违反 H1 | P5 前做体积核算，必要时把 git 改为可选 feature |
| R8 | 范围蔓延（顺手加新功能） | 延期 | 非目标清单 + S2 评审 |

## 7. 里程碑与决策点

| 决策点 | 时点 | 需要确认 |
|---|---|---|
| M1 | P0 结束 | 模型与 XML 口径是否可冻结（ADR 0002 Accepted） |
| M2 | P1 结束 | 排序是否达到可灰度（ADR 0003 Accepted） |
| M3 | P2 结束 | 内嵌 HTTP 面是否保留（ADR 0001 复核） |
| M4 | P4 结束 | 首发功能清单冻结（Steamworks 是否进首发） |
| M5 | P5 结束 | 是否默认推荐 Rust 版（ADR 0009 灰度结论） |

## 8. 基准记录

| 日期 | 版本 | 冷扫描 | 排序（拓扑） | 排序（字母） | 首屏 | 内存 | 安装包 |
|---|---|---|---|---|---|---|---|
| 2026-12-15 | 规划态 | 未测 | 未测 | 未测 | 未测 | 未测 | 未测 |
| 2026-12-15 | 0.1.0 | 未测 | 39.8 ms | 50.9 ms | 未测 | 未测 | 未测 |
| 2026-12-15 | 0.1.0（`make bench`） | 147.3 ms | 28.5 ms | 35.1 ms | 未测 | 未测 | 4.1 MB（NSIS）/ 1.4 MB（便携 zip） |
| 2026-12-15 | 0.1.0（WSL Ubuntu 26.04, ext4） | 6.9 ms | 14.9 ms | 23.3 ms | 未测 | 未测 | 6.68 MB（deb） |
| 2026-12-16 | 0.1.0（数据根 / 安装模式 / 便携包修正后） | 147.3 ms | 28.5 ms | 35.1 ms | 未测 | 未测 | 4.7 MB（NSIS）/ 6.3 MB（便携 zip） |
| 2026-12-16 | 0.1.0（P1 路径/契约修复后重打） | 147.3 ms | 28.5 ms | 35.1 ms | 0.516 s | 未测 | 4.8 MB（NSIS）/ 6.5 MB（便携 zip） |
| 2026-12-16 | 0.1.0（发布候选重打） | 87.3 ms | 27.0 ms | 33.3 ms | 未测 | 未测 | 5.3 MB（NSIS）/ 7.2 MB（便携 zip） |
| 2026-12-17 | 0.1.1（发布准备） | 91.5 ms | 26.7 ms | 33.0 ms | 未测 | 未测 | 未测（仅干跑打包计划） |

> 只填实测数字；未测写「未测」，不写估算值。
>
> 排序一列来自 `cargo test -p riman-core --release --test sort_perf -- --nocapture`（本机 SSD）：
> 2000 个模组、每模组 3 条 `loadAfter` 边，进程内计时；预算 300 ms（H3）。
> CLI 复测（release，真实工坊 319 个模组）：拓扑 5.0 ms / 字母 4.8 ms，
> 命令为 `riman sort --mods <工坊目录> --time`（只计排序，不含扫描）。
>
> 第三行来自 ADR 0009 P2 的基准：`make bench`（2000 个合成模组，三次取中位数，
> 口径见 `docs/benchmarks/README.md`），基线文件 `docs/benchmarks/baseline.json`；
> 安装包体积来自 `make dist` 的真实产物（H1 预算 25 MB）。首屏与内存仍是手工项。
>
> 第四行在 WSL Ubuntu 26.04（ext4）上跑同一个 `make bench`：扫描快约 20 倍，差在文件系统而不是算法，
> 这也说明跨平台不该比较相对值（ADR 0009 D7 的同平台判定）。Linux 的 AppImage 本地未出包——
> 打包要现下 `linuxdeploy`，本机到 GitHub 不通——留给 CI 验证；deb 6.68 MB 已在本地产出。
>
> 2026-12-16 修正：便携 zip 早先（1.4 MB）把同一 target 目录里 CLI 的 `riman.exe` 当成桌面壳打了进去——
> Windows 文件系统大小写不敏感，按 productName `riman` 猜的 `riman.exe` 会命中 CLI 的 `riman.exe`。现在按 `cargo metadata`
> 的 bin 名取 `riman-desktop.exe`（17.9 MB），zip 6.3 MB；NSIS 改为 `perMachine`（4.7 MB），装到
> `%ProgramFiles%\riman`，不再与数据目录 `%LOCALAPPDATA%\RimSort` 撞名。
>
> 第六行：`node scripts/package.mjs` 用修复后的代码重打产物后，便携 zip 解压到全新目录并以空 `RIMAN_HOME`
> 首启（自动探测写回 4 路径、扫描 325 模组 / 激活 31）；首屏 0.516 s 为进程 spawn → 列表行渲染且状态栏就绪的
> 三次中位数（0.584 / 0.516 / 0.491 s，经 WebView2 远程调试端口轮询首屏 DOM；空数据根首启单次 0.484 s）。
> 扫描 / 排序沿用 `make bench` 的 2000 合成数据中位数；内存仍未测。
>
> 同日晚合成 2000 模组（独立 `RIMAN_HOME`）补充验证：`riman sort --time` 三次 26.6 / 27.5 / 27.0 ms（中位数 27.0 ms），
> 安装版 GUI 首屏 0.779 s（含扫描 2000 个合成模组，活动 2000）；点排序 / 保存写回 2000 项、依赖违例 0、改前备份生成
> （详见 `docs/releases/smoke-2026-12-16-windows.md` §9）。
>
> 2026-12-16 Linux 复测（WSL Ubuntu 26.04，ext4；详见 `docs/releases/smoke-2026-12-16-linux.md`）：修复
> `parse_reg_install_path` 的平台 cfg 后 `cargo clippy --workspace --all-targets -- -D warnings` 通过；
> 重建 deb 7,258,060 B（6.92 MiB）；合成 2000 CLI 排序中位数 22.3 ms（21.4–22.6 ms）、进程墙钟 39–41 ms；
> Xvfb 下桌面壳创建 1280x800 `riman` 窗口并扫描 2000 模组存活（无真实桌面交互，六项清单未在 Linux 完整执行）。
>
> 2026-12-16 发布候选（ADR 0012 P0 / P1 之后收尾重打）：`make bench-check` 冷扫描 87.28 ms、拓扑 26.97 ms、
> 字母 33.29 ms（三次中位数，均低于预算且相对基线退化 -3% 至 -39%）；`node scripts/package.mjs` 重打
> Windows NSIS 5,560,829 B（5.3 MiB）/ 便携 zip 7,508,384 B（7.2 MiB）。首屏未重测，沿用第 6 行的 0.516 s。
> 发布说明与验证记录见 `docs/releases/v0.1.0.md`。
>
> 2026-12-16 Linux 收官（WSL2 Ubuntu 24.04，ext4；tag `v0.1.0`）：Tauri 2.13.1 默认 AppImage 会打包
> WebKitGTK / JavaScriptCore / ICU，产物 82.52 MiB 超出 H1；按「Linux 依赖系统 WebKitGTK」口径从 AppDir
> 移除这些库后用同一 appimagetool 重打为 **32,082,424 B（30.6 MiB，≤ 35 MB）**；deb **8,492,048 B（8.10 MiB）**。
> 合成 2000 CLI 排序中位数 **20.5 ms**（20.2–21.3 ms）；AppImage 与 deb 二进制在 Xvfb 下均创建
> 1280x800 `riman` 窗口并扫描 2000 模组存活（详见 `docs/releases/smoke-2026-12-16-linux.md` §4）。
> `scripts/package.mjs` 尚未内置 AppImage 裁剪步骤，后续 CI 出包前需补齐。
>
> 2026-12-17 打包补齐（WSL2 Ubuntu 26.04）：`scripts/package.mjs` 内置 AppImage 裁剪重打（移除 WebKitGTK / JavaScriptCore / ICU，复用缓存 appimagetool）；桌面壳 release strip 符号；修 Linux `availability.rs` 编译错误。AppImage 87.98 MiB → 36,325,880 B（≤35 MB），deb 8,574,516 B；Xvfb 下扫描 2000 模组存活。
> Cargo 项目加 `[profile.release] strip = "symbols"`（去掉约 8 MB 符号表）；同步修复 Linux 专属
> `availability.rs::run_status` 的按值 / `&mut` 编译错误。实测 Tauri 默认 AppImage 87.98 MiB →
>
> 2026-12-17 扩展性能基准（Windows x64，Intel Core Ultra 9 285K，Windows 11 10.0.26300；`make bench`
> 三次中位数，口径与设计见 `docs/benchmarks/README.md`）：H3 三项为冷扫描 85.21 ms、拓扑排序 26.16 ms、
> 字母排序 32.77 ms；新增领域层敏感路径基线为存档解析（64 MiB 合成 `.rws`）90.20 ms、导入匹配
> （2000×2000）11.60 ms、健康检查（2000 活动模组）38.02 ms、ModsConfig 解析 / 渲染 0.762 / 0.225 ms、
> steamDB 读取（10000 条）15.08 ms、Player.log 分析（约 8 MiB）23.59 ms。基线同步写入
> `docs/benchmarks/baseline.json`（`recorded_at` 2026-12-17），8 个 bench 目标由 `make bench` 统一执行。
>
> 2026-12-17 0.1.1 发布准备：`make bench-check`（8 目标 / 10 指标）冷扫描 91.53、拓扑 26.73、字母 33.00、存档 91.93、导入 11.55、检查 38.75、ModsConfig 0.70/0.23、steamDB 15.20、Player.log 23.88 ms；全部预算内，相对基线 -8.1%～+7.4%。发布说明见 `docs/releases/v0.1.1.md`。
>
> 2026-12-18 0.2 P1 性能项：`/api/dbs` 按六库与备份目录指纹缓存并在写操作后主动失效；`analyze_player_log` 从文件尾分块反查 tail 起点并分块统计前缀换行；字母排序用节点 id + 位置索引；`make bench-check` 全绿（字母排序 27.14 ms / -17.2%，Player.log 8 MiB 27.32 ms / +15.8%，steamDB 15.14 ms / +0.4%，10 项在预算内）。
> 2026-12-18 0.2 P2：sort/scan/check 补 5000 指标并入 baseline（拓扑 74.49/150、字母 74.42/300、冷扫描 303.44/500、检查 106.09/150 ms）；perf-fixture/perf-ui 固化口径：2000 首屏 959.12 ms、RSS 422.24 MB、筛选 p95 32.66 ms；5000 首屏 1718.17 ms、RSS 419.67 MB、筛选 p95 69.92 ms（5000 首屏 / 筛选未达标，转后续优化）。

## 9. 交付物清单

| 交付物 | 位置 | 状态 |
|---|---|---|
| 工作区与门禁 | `Makefile`、`scripts/` | 已迁移 |
| agent 规则与角色卡 | `AGENTS.md`、`.agents/skills/`、`.pi/` | 已迁移 |
| 决策记录 | `docs/adr/0001`–`0012` | 已起草 |
| 规格书 | `docs/specs/0001`–`0005` | 已起草 |
| 开发环境说明 | `docs/development.md` | 已起草 |
| Rust 代码 | `crates/` | P0 / P1 已落地：workspace + `core` 读取链 + `server` 回环面、排序任务与 SSE（`POST /api/sort`、`/api/tasks`、`/api/events`）+ CLI `serve` / `sort`；排序引擎（ADR 0003）代码就绪、51 份 Python golden 语料全绿；库存储与 `aux.db` 兼容层（ADR 0004 的 P0–P2，含大库流式）代码就绪；Steam WebAPI / ACF / SteamCMD / 合集展开 / 可选 Steamworks（ADR 0005 的 P0–P2）代码就绪，订阅切换、DLC 安装态与 `GetAppDependencies` 软依赖均已接通；Git / GitHub 集成（ADR 0006 的 P0–P2：git2 操作、REST、token 迁移、更新检查、PR 流程）代码就绪；设置读写 / 备份 / 0→1 迁移与实例模型（ADR 0008 的 P0/P1）代码就绪，CLI 提供 `settings export` / `import`、server 提供 `GET /api/settings/health`；2026-12-16 起 ADR 0009 P1 在 server 侧补了 CORS、`/api/bootstrap`、`GET / PATCH /api/settings`、`/api/mods` 前端契约与 `GET / PATCH /api/instance`（含启动自动探测）；ADR 0011 补了 `GET /api/instances`、`POST /api/instances/switch` 与页头多实例切换（P2 实例切换落地）；ADR 0012 P0 把 5 个排序 / 扫描设置开关接入 `SortOptions` / `ScanOptions`（扫描开关变化即时重扫）、排序任务成功写脱敏 `Task.detail`、新增 `PATCH /api/mods/{id}/aux` 与前端设置开关 / 警告面板 / 详情抽屉编辑；ADR 0012 P1 新增 `POST /api/launch`（Steam 协议 / 直启、`run_args`、启动前 TODDS、存档备份与轮转）、`POST /api/mods/import` / `GET /api/mods/export`（ModsConfig 与 `.rws` 解析、只改内存 / 导出不改盘）、`POST /api/sort/apply` 按 `max_backups` 轮转备份并禁止空激活列表回落、`clear_moves_dlc` 清除语义，以及前端 Run / 导入导出弹窗 / 设置分组 |