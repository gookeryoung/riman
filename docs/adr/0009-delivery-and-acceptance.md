# ADR 0009: 交付形态、性能预算与验收口径

Status: Implemented（2026-12-18，P0–P2 已落地，本机验证通过；发布前人工冒烟按发布流程执行）
Date: 2026-12-15
Related: `docs/specs/0005-migration-roadmap.md`、ADR 0001、ADR 0007；Python 原版 `app/utils/update_utils.py`、`packaging/`

## 背景

「迁移完成」需要一个可判定标准。只说「功能都能用」无法回答三个问题：
多少个功能算齐、多快算达标、出了问题怎么退回旧版。

Python 版的交付事实：Nuitka 打包，内置 Python 运行时与 Qt；
应用自身通过 GitHub Releases 检查更新（`app/utils/update_utils.py`），安装包体积与冷启动都受解释器与 Qt 初始化影响。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 交付矩阵 | Windows：NSIS 安装包 + 便携 zip；Linux：AppImage + deb（仅 Windows / Linux 两平台） | 覆盖现有 Windows / Linux 用户 | 只出 Windows：Linux 用户被迫留在旧版 | `packaging/`、`.github/workflows/` |
| D2 | 体积预算 | Windows 安装包 ≤ 25 MB；AppImage ≤ 35 MB；不打包数据库、备份、主题 | H1 | 把 `steamDB.json` 打进包：单库就几十 MB，且更新频繁 | `packaging/` |
| D3 | 性能预算 | 冷启动到首屏 ≤ 1.2 s；2000 模组冷扫描 ≤ 2 s；单次排序 ≤ 300 ms；常驻内存 ≤ 400 MB | H3 | 只测「能跑」：回归无法发现 | `crates/core/benches/`、`apps/desktop/` |
| D4 | 功能验收 | 以「行为清单」逐项签署：每项写明 Python 版行为、Rust 版验证方式、差异结论 | 避免「差不多」式验收 | 只看 issue 数量：无法证明行为一致 | `docs/specs/0005-migration-roadmap.md` |
| D5 | 灰度 | 内部 dogfood → 公开 beta（与旧版共存）→ 默认下载；旧版继续提供 | 排序是高风险行为，需要真实 modlist 验证 | 一次性替换：出问题无法回退 | `docs/releases/` |
| D6 | 质量门禁 | 每个 tag 必须通过：`make check`、Windows / Linux 两平台 CI 构建、golden 排序语料、冒烟清单 | 发布可重复 | 手工构建 + 口头确认：不可追溯 | `.github/workflows/release.yml` |
| D7 | 性能回归 | 相对上一 tag，任一预算指标退化 > 20% 阻断发布 | 防止「一次小改慢一半」 | 只看绝对值：小步退化会累积到不可用 | `crates/core/benches/` |
| D8 | 明确不做 | 不追求像素级还原 Qt 界面；不移植 Qt 专有动画；不做移动端、云端同步与 macOS 版本（仅交付 Windows / Linux） | 交互等价优先于视觉一致；macOS 不在目标平台内 | 像素级还原：成本高且用户收益低；继续投入 macOS：维护成本超出收益 | — |

> 范围修订（2026-12-16）：明确不做 macOS 版本，交付矩阵收窄为 Windows + Linux；packaging 脚本、CI / release
> workflow、冒烟与文档中的 macOS 产物、任务与承诺同步移除。

## 不变量

- **I1 可回退**：任一发布版本都能与上一版共存（数据目录兼容，见 ADR 0008），且旧版下载不撤。
- **I2 可复现构建**：同一 tag 在 Windows / Linux 两平台 CI 上构建成功，版本号与产物名一致。
- **I3 预算可测**：三个性能指标都有可执行基准，不靠人工感觉。
- **I4 差异可追溯**：与 Python 版的每一处行为差异都能指到 ADR 或 S0005 的一行。

## 方案

### 验收矩阵（摘要）

| 维度 | 判定 | 证据 |
|---|---|---|
| 排序 | golden 语料逐条一致或规则等价 | `sort_golden` 报告 |
| XML 写回 | round-trip 逐字一致 | `mods_config_roundtrip` |
| 数据库 | 与 Python 版互相读写 | 兼容样本测试 |
| 配置 | 真实 `settings.json` 迁移后功能等价 | 迁移样本 + 手工核对 |
| 界面 | 主路径可用、三档无溢出、2000 行流畅 | 冒烟录屏 + 手测清单 |
| 体积 / 性能 | 达预算 | CI 产物与基准报告 |

### 发布前冒烟清单

1. 全新安装 → 首次启动 → 自动探测 RimWorld 目录。
2. 加载 2000+ 模组列表 → 排序 → 写回 → 游戏内确认顺序。
3. 切换实例 → 保存 / 恢复模组列表。
4. 更新数据库 → 规则编辑器改一条 → 重新排序。
5. 断网启动 → 核心功能可用（H19）。
6. 回退旧版 → 配置与列表仍可读。

### 兼容与迁移

无破坏性变更；发布说明必须写明「数据目录与旧版兼容，可随时回退」。

### 边界与例外

- Linux 无 WebKitGTK 的发行版：安装包注明依赖，启动时给出缺失提示。

## 测试清单

- CI：Windows / Linux 两平台构建 + `make check` + 文档门禁。
- 基准：`cargo bench`（排序 / 扫描）与前端性能采样（首屏、滚动）。
- 冒烟：上述清单在 beta 前逐条执行并留记录。
- 回归：上一 tag 与本 tag 的预算对比表。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | CI 骨架、版本号单一来源、构建脚本 | 低 |
| **P1** | Windows / Linux 两平台产物 + 冒烟清单 | 中 |
| **P2** | 基准固化 + 回归门禁 + 灰度发布 | 中 |

## 后果

- **正向**：发布有客观门槛；回退路径清晰。
- **负向**：两平台 CI 成本上升；基准需要稳定参考机。
- **风险与缓解**：基准噪声导致误判；用固定 CI runner + 三次取中位数，并在 S0005 记录参考配置。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `VERSION`、`scripts/version.mjs`、`scripts/package.mjs`、`.github/workflows/ci.yml` | `make check-fast`、`make dist DRY=1` | 901f1ce |
| P1 | 已落地 | `packaging/README.md`、`scripts/package.mjs`、`.github/workflows/release.yml`、`docs/releases/smoke-checklist.md`；server 面：`crates/server/src/{cors,settings,mods_view,instance_paths,instance}.rs`、`crates/integrations/src/autodetect.rs`、`crates/core/src/instances/executable.rs`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/components/ShellHeader.svelte`、`apps/desktop/src/lib/stores/app.svelte.ts` | `make check`、`make ui`、`cargo test -p rimsort-server --test api_e2e instance`（8 passed）、`apps/desktop/src/lib/api.test.ts`；Windows 实机复测见 `docs/releases/smoke-2026-12-16-windows.md` §6（首屏通过）、§7（便携包全新目录首启、冷启动 0.516 s）、§8（NSIS 安装 + 旧版回退实跑）、§9（合成 2000 模组排序 / 写回 / 备份）、§10（规则库接入排序修复 + 规则生效复测）、§11（第 4 项完整 UI 链路通过）、§12（第 5 项模拟断网）与 §13（第 3 项真机两实例切换 / 保存 / 恢复）；Linux 部分记录见 `docs/releases/smoke-2026-12-16-linux.md`（deb 重建、CLI 排序、Xvfb 下 GUI 启动）；第 3 项已由 ADR 0011 实现并做过真实 serve / mock UI 冒烟（`2d0851f`），第 2 项进游戏确认、Linux 完整桌面待首个 tag；2026-12-17 补齐 `scripts/package.mjs` 内置 AppImage 裁剪/重打与桌面壳 release strip（WSL Ubuntu 26.04 实测 AppImage 36,325,880 B / deb 8,574,516 B） | 0ddde64、d331d67、00da332、8cd3914、c0ca35f、5dd2a99、2d0851f；2026-12-17 AppImage 裁剪/重打；2026-12-18 本机验证：`make check`（Rust / 文档 / 治理脚本全绿）、`make ui`、`npm test -- --run`（203 passed）、`make dist DRY=1`（Windows x64 计划校验）通过；发布前人工项（第 2 项真机进游戏确认、Linux 真实桌面与首个 tag 的 `release.yml` 实跑）按发布流程执行 |
| P2 | 已落地 | `crates/core/benches/sort.rs`、`crates/core/benches/scan.rs`、`scripts/check-bench.mjs`、`docs/benchmarks/README.md`、`docs/releases/README.md` | `make bench`、`make bench-check`（基线 `docs/benchmarks/baseline.json`） | 88a0976 |

> P1 预检（2026-12-16，Windows 真机，记录见 `docs/releases/smoke-2026-12-16-windows.md`）：**未通过，不进 beta**。
> 一并修正：① `crates/core/src/paths.rs` 的 Windows 默认数据根 `%APPDATA%` → `%LOCALAPPDATA%`（与 Python 版一致，
> ADR 0008 勘误、S0002 §1）；② NSIS `installMode: perMachine`（`%ProgramFiles%\RimSort`，需管理员），
> 避开与数据目录撞名；③ 便携 zip 按 `cargo metadata` 的 bin 名取桌面壳 exe（早先的 1.4 MB zip 误装了 CLI），
> 尺寸 4.1 MB / 1.4 MB → 4.7 MB / 6.3 MB。仍阻断第 1 项的问题：server 缺 CORS（webview 跨源调 `127.0.0.1` 被拒）、
> `/api/bootstrap` 与 `/api/settings` 契约未对齐前端、无 RimWorld 目录自动探测与设置页路径编辑。
>
> P1 复测（同日，记录见同一文档 §6）：**首屏阻断已清除**——`c0ca35f` 的 release exe 在真机真数据上首屏显示
> 「原版1.6」、活动 31 / 未活动 294 / 总计 325，列表项带来源（`WS` / `GIT`）与形态（`C#` / `XML`）徽标；
> 设置页「RimWorld 路径」四字段来自 `GET /api/instance`、可改可校验（非法游戏目录被 400 拒绝并提示原因）；
> 空数据根上自动探测经注册表找到 Steam 根 `D:\Games\Steam` → `libraryfolders.vdf` → `E:\SteamLibrary`，
> 写回 4 个路径并扫描 325 个模组 / 激活 31 个（0 警告）。仍未做：全新安装包（NSIS / 便携 zip）双击复测、
> 冷启动到首屏 ≤ 1.2 s 计时、冒烟第 2–5 项。
>
> P1 再现（同日晚，记录见同一文档 §7）：`node scripts/package.mjs` 重打 `dist/` 产物（NSIS 4.8 MB / 便携 zip 6.5 MB）。
> 便携 zip 解压到全新目录 + 空 `RIMSORT_HOME` 首次启动：首屏「实例：Default」、活动 31 / 总计 325，自动探测写回
> 4 个路径并生成备份；冷启动到首屏三次 0.584 / 0.516 / 0.491 s，**中位数 0.516 s（≤ 1.2 s 达标）**，
> 空数据根首启 0.484 s。NSIS 安装包已用 7-Zip 解包确认含新 exe，但本会话无管理员权限，双击安装（UAC）仍待人工复测。
>
> P1 人工复测（同日晚，记录见同一文档 §8）：管理员提权下完成 NSIS 安装（`%ProgramFiles%\RimSort`，注册表项
> `DisplayVersion 0.1.0`，安装后已启动一次）；Python 原版 v1.10.1 实跑读到当前数据与实例「原版1.6」，
> 保存后去掉 `schema_version`（ADR 0008 已知行为，下次 Rust 启动补回并多一份备份）。Windows 第 1 项安装包路径齐；
> 仍缺第 2–5 项与 Linux 记录。
>
> P1 合成数据复测（同日晚，记录见同一文档 §9）：独立 `RIMSORT_HOME` + 2000 个合成模组（1999 条 `loadAfter`、
> 初始倒序）：CLI 排序中位数 27.0 ms、含扫描墙钟 191–230 ms；安装版 GUI 首屏 0.779 s、活动 2000，点「排序」→「保存」
> 写回 2000 项、依赖违例 0、生成改前备份（50,154 B）。第 2 项的「进游戏确认」需真实 2000+ 模组列表，仍未做。
>
> P1 第 4 项复测（同日晚，记录见同一文档 §10）：发现 `/api/sort` 未读取外置规则库，修复于 `5dd2a99`
> （server 每次排序现读 `communityRules.json` / `userRules.json` 并按 About → Community → User 合并，坏文件使任务失败；
> 新增 3 个 e2e）。合成 2000 模组 GUI 复测：写入 `Synth.M2000 → loadBottom` 后点排序，末项变为 `Synth.M2000`，
> 其余 1999 项相对顺序不变。第 3、5 项与第 4 项的「更新数据库」段仍未做。
>
> P1 第 4 项完整链路（同日晚，记录见同一文档 §11）：独立 4 模组夹具 + 本地 Configured Path 的 steamDB 源；
> 界面驱动 工具→数据库→更新（entries 0→3，任务成功）→ 规则编辑器改 `Synth.Charlie` 置底并保存 →
> 关闭后点排序 → 顺序 `Alpha, Bravo, Delta, Charlie`（新规则生效、其余相对顺序不变）。第 4 项通过。
>
> P1 第 5 项与 Linux 部分记录（同日晚，记录见同一文档 §12 与 `smoke-2026-12-16-linux.md`）：用代理指向
> `127.0.0.1:9` 模拟断网——325 模组首屏可开、Steam 库在线更新任务失败并提示「网络请求失败」不崩溃、
> `/api/health` 200 且排序成功；4 模组合成夹具离线排序 + 保存写回成功并生成备份（非物理断网，真实数据
> 未写回）。Linux 侧修复 `parse_reg_install_path` 的平台 cfg（Linux `clippy -D warnings` 通过），重建
> deb 7,258,060 B；合成 2000 CLI 排序中位 22.3 ms；Xvfb 下 GUI 窗口 `RimSort` 1280x800 创建并扫描
> 2000 模组存活（无真实桌面交互；AppImage 未做）。
>
> P1 打包补齐（2026-12-17）：`scripts/package.mjs` 内置 Linux AppImage 裁剪与重打（解包 → 移除随包
> WebKitGTK / JavaScriptCore / ICU → `chmod -R a+rX` → 复用原 AppImage runtime 段 → 用 Tauri 缓存
> `linuxdeploy-plugin-appimage` 自带的 appimagetool 重打；裁剪/重打阶段不联网），并给独立 Cargo 项目的
> 桌面壳加 `[profile.release] strip = "symbols"`（去掉约 8 MB 符号表）；同时修复 Linux 专属
> `availability.rs::run_status` 的按值 / `&mut` 不匹配（Linux 编译原先失败）。WSL2 Ubuntu 26.04 实测：
> Tauri 默认 AppImage 87.98 MiB → 裁剪重打 **36,325,880 B（34.6 MiB，≤ 35 MB）**，deb 8,574,516 B（8.18 MiB）；
> AppImage 在 Xvfb 下扫描 2000 模组存活；`node --test scripts/tests/package.test.mjs` 11 passed。
>
> P1 第 3 项真机记录（2026-12-17，记录见同一文档 §13）：隔离 `RIMSORT_HOME` + 真机 329 模组库，两个实例
> 分别指向真机 `ModsConfig.xml` 的隔离副本（Default 16 激活 / 原版1.6 15 激活）；页头下拉切换后计数随配置切换，
> 在「原版1.6」排序 → 保存 → 仅写 `config-b` 并生成改前备份，切回 Default 恢复 16 项原顺序（`config-a` 与源文件
> SHA-256 一致、真机数据未动）。第 3 项通过。

## 交接（会话结束更新）

- 当前阶段：Implemented，P0 / P1 / P2 均已落地；2026-12-18 本机验证（`make check`、`make ui`、`npm test -- --run`（203 passed）、`make dist DRY=1`）通过。P1 已有 Windows 第 1、3、4、6 项与合成 2000 链路、模拟断网、Linux 产物与 Xvfb 记录；第 2 项真机进游戏确认、Linux 真实桌面与首个 tag 的 `release.yml` 实跑按发布流程人工执行
- 已完成：
  - P0：版本号单一来源（`VERSION` + 校验 / 升版脚本）、Windows / Linux 打包脚本与 H1 体积判定、CI 版本一致与打包计划作业；
  - P1：`tauri.conf.json` 打开 bundle 并补齐五件套图标与元数据；`packaging/` 定义随包资产边界，
    便携包改为 staging 拼装（exe + `resources/` + 便携说明 + `LICENSE.txt`）后压缩；产物目录改由
    `cargo metadata` 解析（`CARGO_TARGET_DIR` 指向工作区外）；`release.yml` 按 tag 出 Windows / Linux 产物；
    冒烟清单六项 + 判定规则；2026-12-16 预检修正数据根（`LOCALAPPDATA`）、NSIS 安装模式（`perMachine`）、
    便携包 exe 选择（`cargo metadata` 的 bin 名），记录见 `docs/releases/smoke-2026-12-16-windows.md`；
  - P1（续，2026-12-16）：本地 API 补 CORS 白名单与 `OPTIONS` 预检（`d331d67`）；`/api/bootstrap` 对齐前端
    `Bootstrap`、`GET|PATCH /api/settings`（`theme` / `show_tags` 存 `ui-prefs.json`，`00da332`）；`/api/mods`
    列表与详情对齐 `ModSummary` / `ModDetail`（`8cd3914`）；RimWorld 路径自动探测（注册表 `reg query` +
    `libraryfolders.vdf` + 平台候选，启动只填空写回）与 `GET|PATCH /api/instance`、`POST /api/instance/autodetect`、
    设置页「RimWorld 路径」编辑（`c0ca35f`）；真机复测见 `docs/releases/smoke-2026-12-16-windows.md` §6；
  - P1（续，2026-12-16 第 3 项）：实例列表与运行时切换（`2d0851f`，ADR 0011）——`GET /api/instances`、
    `POST /api/instances/switch`（写前备份、按目标实例重扫并恢复激活顺序、`mods_changed`、只读 / 排序写回中
    409、未知实例 404）、页头多实例下拉与未保存拦截、设置页路径表单随实例重读；E2E 2 例、前端契约测试、
    真实 serve 冒烟与无头 UI 三档核验通过；
  - P1（续，2026-12-17 第 3 项真机复测）：隔离 `RIMSORT_HOME` + 真机 329 模组库 + 两个 `ModsConfig.xml` 隔离副本，
    页头切换两实例（Default 16 / 原版1.6 15 激活）、排序保存只写目标实例并生成改前备份、切回恢复原顺序；
    记录见 `docs/releases/smoke-2026-12-16-windows.md` §13；
  - P1（续，2026-12-17 打包补齐）：`scripts/package.mjs` 内置 Linux AppImage 裁剪与重打（解包 → 去除随包
    WebKitGTK / JavaScriptCore / ICU → `chmod -R a+rX` → 复用原 runtime → 用 Tauri 缓存
    `linuxdeploy-plugin-appimage` 自带 appimagetool 重打，`APPIMAGETOOL` 可覆盖）；桌面壳独立 Cargo 项目加
    `[profile.release] strip = "symbols"`；修复 `availability.rs::run_status` 在 Linux 的编译错误；
    单测 `scripts/tests/package.test.mjs` 11 passed；WSL2 Ubuntu 26.04 实测 AppImage 36,325,880 B（34.6 MiB）/
    deb 8,574,516 B，AppImage（Xvfb）扫描 2000 模组存活；
  - P2：`crates/core/benches/`（sort / scan，自写 harness，三次取中位数）、`docs/benchmarks/`（口径 + 基线）、
    `scripts/check-bench.mjs`（超 H3 预算失败；同平台相对基线退化 > 20% 失败）、`make bench` /
    `make bench-check`、CI `bench` 作业、`docs/releases/README.md`（灰度三阶段 / 回退演练 / 发布说明模板）。
- 实测数字（2000 模组合成数据，三次取中位数）：Windows x64 排序 28.5 / 35.1 ms、扫描 147.3 ms、
  安装包 4.8 MB（`perMachine`）、便携 zip 6.5 MB；Linux x64（WSL Ubuntu 26.04，ext4）：合成 2000 CLI
  排序 22.3 ms（21.4–22.6 ms）、`make bench` 扫描 6.9 ms、重建 deb 7,258,060 B（6.92 MiB）。
  扫描差约 20 倍来自文件系统（NTFS vs ext4）——这也是「跨平台只判预算、不比相对退化」的实证理由。
  冷启动到首屏（Windows 真机、325 模组真数据、WebView2 调试端口轮询 DOM，三次取中位数）：0.516 s。
- 下一步（首个 tag 之前）：
  1. ~~重打 `dist/` 的便携 zip 与 NSIS 安装包并实跑便携包；计冷启动到首屏；NSIS 双击安装人工复测~~（2026-12-16 晚完成：
     便携 zip 全新目录 + 空数据根首启通过，冷启动中位数 0.516 s；人工提权完成 NSIS 安装并启动，见 §8）；
  2. 补第 2 项的「进游戏确认」（合成 2000 模组的扫描 / 排序 / 写回 / 备份链路见 §9）；第 3 项真机两实例记录已补齐
     （§13，2026-12-17）；第 5 项已以代理黑洞模拟断网通过（§12），可在物理
     断网下复跑；第 4 项已通过（§10 修复排序读取外置规则库，§11 完整 UI 链路）；第 6 项旧版实跑已做（§8）；
     Linux 部分记录见 `docs/releases/smoke-2026-12-16-linux.md`（deb / CLI 排序 / Xvfb GUI 启动）；
  3. ~~把 AppImage 裁剪/重打内置进 `scripts/package.mjs`~~（2026-12-17 完成，见上）；仍待下一次 tag 在 CI
     实跑 `release.yml` 确认 Windows / Linux 四产物上传，并检查 AppImage ≤ 35 MB；顺带在真实 Linux 桌面复跑六项清单；
  4. 在 Linux CI 上录一份稳定基线，再把该平台的相对退化判定打开（当前只有 Windows 判 20% 退化）。
- 已知坑：`CARGO_TARGET_DIR` 被指到工作区外，任何「按默认 `target/` 找产物」的脚本都会静默找不到包；
  该 target 目录还被多个项目共用，`release/nsis/x64/installer.nsi` 会被别的构建覆盖，核对 NSIS 配置要在刚构建完时看；
  Windows 文件系统大小写不敏感，CLI 的 `rimsort.exe` 会被 `RimSort.exe` 命中，找桌面壳只能靠 `cargo metadata` 的 bin 名；
  与 Python 版交替运行：Rust 写回 `schema_version` 后 Python 保存时会丢掉它，下次 Rust 启动会再补一次并多一份备份；
  Linux AppImage 首次打包仍需 Tauri 下载 `linuxdeploy` 与 `linuxdeploy-plugin-appimage`（本机直连 GitHub 不通时
  先经镜像预置到 `~/.cache/tauri`；CI runner 直连即可），`scripts/package.mjs` 的裁剪/重打只用缓存工具与原 runtime；
  Tauri 在 Linux 依赖系统 WebKitGTK（`release.yml` 已装依赖，但发行版差异仍需实机验证）；
  `release.yml` 只上传 artifact，不建 Release。
  实例切换的边界与冒烟结果见 ADR 0011 交接（当前实例只换设置与内存，不写 `ModsConfig.xml`；有活动 `sort` / `apply` 任务时 409）。