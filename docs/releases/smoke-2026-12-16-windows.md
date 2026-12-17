# 冒烟记录：Windows x64（0.1.0，2026-12-16）

按 [冒烟清单](smoke-checklist.md) 在 Windows 真机（x64）对 0.1.0 的便携 zip 与 NSIS 安装包做**预检**。
结论：**未通过，不进 beta**——第 1 项首屏不可用（见 §2），第 2–5 项本次未执行。

> 同日复测：§2 的首屏阻断（CORS / `/api/bootstrap` / `/api/settings` / `/api/mods` 契约）与 §5 的
> RimWorld 路径自动探测、设置页路径编辑均已修复并在真机复测通过（见 §6）；第 2–5 项仍未执行。
>
> 当晚重打产物复测（见 §7）：`dist/` 的 NSIS 与便携 zip 已用修复后的代码重打；便携 zip 在全新目录 +
> 空数据根下首次启动自动探测并显示首屏，冷启动到首屏中位数 0.516 s；NSIS 双击安装随后由人工复测通过（§8），
> 同节记录旧版回退实跑。
>
> 2026-12-17 补记：第 3 项已在真机桌面壳上以两实例完成切换 / 保存 / 恢复，见 §13。

## 1. 结果

| # | 检查项 | 结果 | 证据 / 说明 |
|---|---|---|---|
| 1 | 全新安装 → 首次启动 | 不通过 | 见 §2；另缺 RimWorld 目录自动探测与设置页路径编辑（§5） |
| 2 | 2000+ 模组：扫描 → 排序 → 写回 | 未执行 | 真机只有 325 个模组（4 本地 + 321 创意工坊），没有 2000+ 列表；性能数字见 [基准口径](../benchmarks/README.md) |
| 3 | 切换实例 | 通过（2026-12-17 真机两实例） | 见 §13：页头下拉切换两实例，排序保存只写目标实例，切回恢复原激活顺序 |
| 4 | 更新数据库 → 规则编辑器改一条 → 重新排序 | 未执行 | 同上 |
| 5 | 断网启动 | 未执行 | — |
| 6 | 回退旧版 | 数据层通过，未实跑旧版 | 见 §3 |

## 2. 第 1 项：首屏「无法连接本地服务」

环境：Windows x64 真机；`RimSort-0.1.0-windows-x64-portable.zip` 解压到 `F:\DevCache\rimsort-smoke\portable`。

1. 双击 `rimsort-desktop.exe`：窗口出现（标题 RimSort，webview 文档地址 `http://tauri.localhost/`），
   随后显示错误页「无法连接本地服务」/「无法连接本地服务，请确认 rimsort serve 正在运行」。
2. 进程活着并持有 `%LOCALAPPDATA%\RimSort\instances.lock`（内容 `pid=43728`）：数据根已落在
   `%LOCALAPPDATA%\RimSort`，单实例锁生效；关闭窗口后锁立即释放（`rimsort serve` 可重新拿到锁）。
3. 另起 `rimsort serve --port 18777`（隔离 `RIMSORT_HOME`）验证跨源调用：
   - `OPTIONS /api/bootstrap`，带 `Origin: http://tauri.localhost`、`Access-Control-Request-Method: GET`、
     `Access-Control-Request-Headers: x-rimsort-token` → **401**，响应里没有任何 `Access-Control-*` 头；
   - `GET /api/health` 带同一 `Origin` → 200，但响应同样没有 `Access-Control-Allow-Origin`。

判定：webview 页面源是 `http://tauri.localhost`，调 `http://127.0.0.1:<port>` 属跨源；server 没有 CORS 层，
`OPTIONS` 预检还被 token 中间件挡成 401 → 浏览器判网络错误，前端进 `connection = "error"`，**首屏不可用**。
即使补上 CORS，`/api/bootstrap` 的载荷（`version` / `home` / `mods` / `uptime_secs`）与前端 `Bootstrap` 类型
（`instance` / `counts` / `dbs` / `read_only` / `settings`）也对不上——ADR 0001 已记为待实现契约。

## 3. 第 6 项：数据目录兼容（数据层）

- Python 原版真实数据在 `%LOCALAPPDATA%\RimSort`：96 个键、`current_instance = 原版1.6`、两个实例都指向真实
  RimWorld / LocalLow Config / 创意工坊目录、`modlists/` 10 份，**没有** `schema_version`。
- 原代码 Windows 默认根用 `APPDATA`（漫游）：`rimsort version` 打出 `data C:\Users\zhou\AppData\Roaming\RimSort`，
  与 Python 版不是同一目录。改 `LOCALAPPDATA` 后输出 `data C:\Users\zhou\AppData\Local\RimSort`。
- 用隔离副本（复制 `settings.json` + `modlists/`）跑 `rimsort settings export`：0→1 迁移只新增
  `schema_version: 1`，其余 96 个键逐字不变，`backups/settings/settings-<ts>.json`（7,231 B）已生成，无 warning。
- 实机双击便携版后核对真机 `settings.json`：同样只多出 `schema_version: 1`，其余字段不变，备份
  `settings-1797388148.json` 已生成。
- Python 版读取时 `_from_dict` 对不认识的键直接跳过（`app/models/settings.py:567`），多出的 `schema_version` 不会报错。

未做：没有真正启动 Python 原版去读迁移后的 `settings.json`（本机 Python 环境缺依赖，见 §5）。

## 4. 本次一并修掉的打包 / 数据目录缺陷

| 缺陷 | 现象 | 修正 |
|---|---|---|
| Windows 数据根写成 `%APPDATA%` | 与 Python 版 `%LOCALAPPDATA%` 不兼容 | `crates/core/src/paths.rs` 改 `LOCALAPPDATA`（ADR 0008 勘误、S0002 §1） |
| NSIS 默认 `currentUser` | 装进 `$LOCALAPPDATA\RimSort`，与数据目录同名冲突 | `tauri.conf.json` 加 `bundle.windows.nsis.installMode = "perMachine"`（`%ProgramFiles%\RimSort`，需管理员） |
| 便携 zip 装错 exe | 1.4 MB 的 zip 里 `RimSort.exe` 其实是 CLI（3.6 MB）：Windows 大小写不敏感，`RimSort.exe` 命中了 `rimsort.exe` | `scripts/package.mjs` 按 `cargo metadata` 的 bin 名取 `rimsort-desktop.exe`；zip 6.3 MB，哈希与 `release/rimsort-desktop.exe` 一致 |

## 5. 未做的验证与阻塞

- **NSIS 安装包未实跑**：`perMachine` 需要管理员提权，当前会话无提权；只核对了生成的 `installer.nsi`
  （`!define INSTALLMODE "perMachine"`、`RequestExecutionLevel admin`、`$PROGRAMFILES64\${PRODUCTNAME}`）。
- **首次启动自动探测 RimWorld 目录没实现**：没有注册表 / `libraryfolders.vdf` 探测，设置页也没有路径编辑；
  全新机器（没有 Python 版配置）启动是 0 个模组。
- **冷启动到首屏 ≤ 1.2 s 未测**：界面进错误页，没有可测的「首屏」。
- **2000+ 模组列表未测**：真机只有 325 个模组。
- **CORS、`/api/bootstrap` 完整契约、`/api/settings`、`ModSummary` 全字段**：ADR 0001 已列为待实现契约，本次未改。
- **Python 原版实跑未做**：本机 `python` 缺 `platformdirs` 等依赖，没有启动旧版验证读回。

## 6. 复测：预检阻断修复后的首屏与路径编辑（同日）

预检后修复（同一工作树，提交依次为）：`d331d67` 本地 API 补 CORS 白名单与 `OPTIONS` 预检；
`00da332` `/api/bootstrap` 对齐前端 `Bootstrap`、实现 `GET|PATCH /api/settings`（`ui-prefs.json` 存
`theme` / `show_tags`）；`8cd3914` `/api/mods` 列表与详情对齐 `ModSummary` / `ModDetail`；
`c0ca35f` RimWorld 路径自动探测（`crates/integrations/src/autodetect.rs`、`has_rimworld_executable`、
启动写回）与 `GET|PATCH /api/instance`、`POST /api/instance/autodetect`、设置页路径编辑。

1. **首屏**：`npm run tauri build -- --no-bundle` 重建 `F:\DevCache\cargo-target\release\rimsort-desktop.exe`
   （20.8 s），真机真数据（`%LOCALAPPDATA%\RimSort`，实例「原版1.6」）启动。窗口正常显示首屏：
   顶栏「实例：原版1.6」；活动 `[31]`、未活动 `[294]`、统计总计 325 / 活动 31 / 未活动 294 / 警告 0；
   列表项带 `WS` / `GIT` 来源徽标与 `C#` / `XML` 形态徽标；状态栏「就绪」。预检里的「无法连接本地服务」不再出现。
2. **设置页路径**：点「设置」→ 对话框显示「RIMWORLD 路径」四字段，值来自 `GET /api/instance`：
   游戏目录 `E:\SteamLibrary\steamapps\common\RimWorld`、配置目录
   `C:\Users\zhou\AppData\LocalLow\Ludeon Studios\RimWorld by Ludeon Studios\Config`、本地模组目录
   `E:\SteamLibrary\steamapps\common\RimWorld\Mods`（创意工坊目录在滚动区内）。
3. **校验**：把游戏目录改成 `C:\no-such-rimworld` 点「保存设置」→ 顶部提示
   「出错了：游戏目录里没有找到 RimWorld 可执行文件（Windows：RimWorldWin64.exe / RimWorldWin.exe）」，
   对话框保持打开、未落盘（`PATCH /api/instance` 400）；取消并关窗后进程与窗口正常退出。
4. **全新数据根的自动探测写回**（数据层，不经 GUI）：临时用 `instance::bootstrap` 对空数据根跑一遍
   （探针代码已删）：注册表找到 Steam 根 `D:\Games\Steam` → `libraryfolders.vdf` 找到
   `E:\SteamLibrary`；写回 `game_folder = E:\SteamLibrary\steamapps\common\RimWorld`、
   `config_folder = C:\Users\zhou\AppData\LocalLow\Ludeon Studios\RimWorld by Ludeon Studios\Config`、
   `local_folder = E:\SteamLibrary\steamapps\common\RimWorld\Mods`、
   `workshop_folder = E:\SteamLibrary\steamapps\workshop\content\294100`，并置
   `steam_client_integration` / `launch_via_steam_protocol = true`；扫描 325 个模组（4 本地 + 321 创意工坊）、
   按 `ModsConfig.xml` 激活 31 个、0 条警告；`backups/settings/` 生成 1 份改前备份。
5. **仍未做**：全新安装包（NSIS / 便携 zip）路径下的双击复测（本轮用 `cargo build` 的 release exe + 既有
   数据根；便携 zip 未重打）；冷启动到首屏 ≤ 1.2 s 仍未计时；第 2–5 项未执行。

## 7. 复测：重打产物后的第 1 项（同日晚）

按 ADR 0009「下一步 1」重打 `dist/` 产物并复测第 1 项（同一工作树，HEAD `f445cab`）：

1. **产物**：`node scripts/package.mjs`（`tauri build --bundles nsis`）重打：
   `RimSort-0.1.0-windows-x64-setup.exe` 4.8 MB（5,053,807 B，≤ 25 MB）、
   `RimSort-0.1.0-windows-x64-portable.zip` 6.5 MB（6,770,512 B，内含 `rimsort-desktop.exe` 18,355,712 B +
   `README.txt` + `LICENSE.txt`）。zip 内 exe 与 `target/release/rimsort-desktop.exe` SHA-256 一致
   （`75F724EA…`）；NSIS 安装包用 7-Zip 解包得到同尺寸同版本（0.1.0）的 `rimsort-desktop.exe`，仅 3 字节
   bundle 类型标记不同。
2. **便携 zip 全新目录 + 空数据根首启**：解压到 `F:\DevCache\rimsort-smoke\portable-1217`（新建空目录），
   `RIMSORT_HOME=F:\DevCache\rimsort-smoke\fresh-home-1220`（空目录）启动。窗口首屏显示「实例：Default」、
   活动 `[31]` 与已渲染的模组列表，stderr 记录「扫描到 325 个模组，激活 31 个」。首次启动自动探测并写回
   `settings.json`：`game_folder = E:\SteamLibrary\steamapps\common\RimWorld`、
   `config_folder = …\Ludeon Studios\RimWorld by Ludeon Studios\Config`、`local_folder = …\RimWorld\Mods`、
   `workshop_folder = E:\SteamLibrary\steamapps\workshop\content\294100`，并置
   `steam_client_integration` / `launch_via_steam_protocol = true`；`backups/settings/` 生成 1 份改前备份（5,520 B）。
   新数据根默认语言为 `en_US`，首屏文案为英文（「Mod manager」「ACTIVE」），不是缺陷。
3. **冷启动到首屏**：口径为进程 spawn → 首屏列表行已渲染且状态栏就绪（`就绪` / `Ready`），经 WebView2
   远程调试端口轮询 DOM 计时（`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=…`），
   关闭走 `CloseMainWindow` 正常收尾。
   - 真机真数据（`%LOCALAPPDATA%\RimSort`，325 模组 / 31 激活）三次：0.584 s / 0.516 s / 0.491 s，**中位数 0.516 s**；
     页面内 `performance.now()` 约 112–124 ms。
   - 空数据根首次启动 1 次：0.484 s（含自动探测 + 写回 + 扫描）。
   均 ≤ 1.2 s（H3）。
4. **NSIS 安装仍未实跑**：当前会话非提权（`IsInRole(Administrator) = False`），`perMachine` 安装包
   （`installer.nsi` 仍为 `!define INSTALLMODE "perMachine"` / `RequestExecutionLevel admin`）双击会弹 UAC，
   留待人工管理员双击复测；已完成的替代核对是 7-Zip 解包确认内含新 exe。
5. **仍未做**：探测失败时的空白表单手动指定（本机自动探测总能命中，仅 §6 验证过非法路径校验）、
   第 2–5 项、Linux 冒烟。

## 8. NSIS 安装包人工复测与旧版回退实跑（同日）

1. **NSIS 双击安装（人工，12:24）**：管理员提权下运行 `RimSort-0.1.0-windows-x64-setup.exe` 完成安装：
   `C:\Program Files\RimSort\rimsort-desktop.exe`（18,355,712 B，SHA-256 `822062AE…`，与 7-Zip 解包的 NSIS
   载荷一致）、`uninstall.exe`；注册表卸载项 `DisplayName = RimSort`、`DisplayVersion = 0.1.0`、
   `InstallLocation = "C:\Program Files\RimSort"`。安装后 12:24:38 启动过应用（`%LOCALAPPDATA%\RimSort\instances.lock`
   记录 `pid=16372`）；数据目录仍为 `%LOCALAPPDATA%\RimSort`，未与安装目录冲突。
   第 1 项在 Windows x64 的安装包路径至此补齐：便携 zip（§7）与 NSIS 安装包均完成首次启动。
2. **第 6 项旧版实跑（人工，12:26）**：Python 原版 `C:\Environment\RimSort-v1.10.1\RimSort.exe` 启动，
   窗口标题 `RimSort v1.10.1 | 原版1.6 Instance`——能读当前数据根与实例，未停在设置损坏错误页；
   旧版保存时把 7,070 B（含 `schema_version: 1`）写回为 7,231 B 的 Python 格式（`schema_version` 被去掉，
   生成 `backups/settings/settings.json.backup` / `.old`），与 ADR 0008 已知行为一致（下次 Rust 启动会补回
   `schema_version` 并多一份备份）。旧版界面里的模组列表与只读横幅细节以人工复测为准。

## 9. 第 2 项（合成 2000 模组的离线链路；游戏内确认未做）

真实机只有 325 个模组，无法对真实 2000+ 列表做「进游戏确认」；改用 2000 个合成模组
（`F:\DevCache\rimsort-smoke\synth-2000`，独立 `RIMSORT_HOME`，不碰真机数据与游戏目录）验证
扫描 → 排序 → 写回 → 备份全链路。每个模组为 `game\Mods\ModNNNN\About\About.xml`，
`packageId = Synth.MNNNN`，除 `Synth.M0001` 外各有 1 条指向更小下标的 `loadAfter`（共 1999 条边），
初始 `ModsConfig.xml` 的 2000 个激活项按 NNNN 倒序（全部违背依赖约束）。

- **CLI 计时**（release `rimsort sort --mods game\Mods --config config\ModsConfig.xml --time`，三次）：
  排序 26.6 / 27.5 / 27.0 ms（中位数 27.0 ms，≤ 300 ms）；进程墙钟 229.8 / 221.4 / 191.5 ms
  （含扫描 2000 个模组、解析与打印）。排序输出 2000 行、去重 2000、依赖违例 0。
- **GUI 端到端**（安装版 `C:\Program Files\RimSort\rimsort-desktop.exe`，`RIMSORT_HOME` 指向合成数据根）：
  首屏 0.779 s、活动 `[2000]`、bootstrap `counts = {active: 2000, inactive: 0, total: 2000, warnings: 0, errors: 0}`；
  点「排序」→ 任务 `succeeded`「已排序 2000 个模组（0 条警告）」（界面等待 69 ms）；
  点「保存」→ 任务 `succeeded`「已写回 2000 个模组（跳过 0 个无 packageId）」（界面等待 47 ms），状态栏「已写回 ModsConfig.xml」。
- **写回核对**：`config\ModsConfig.xml` 的 `activeMods` 2000 项、首项 `Synth.M0001`、末项 `Synth.M1991`、
  1999 条 `loadAfter` 违例 0；`home\backups\mods_config\ModsConfig-1797395347.xml`（50,154 B）为改前倒序
  （首 `Synth.M2000`、末 `Synth.M0001`）。
- **未做**：冒烟第 2 项的「进游戏确认」（需要真实 2000+ 模组列表并由 RimWorld 加载）；第 3–5 项未执行。

## 10. 第 4 项（规则编辑器改一条 → 重新排序；更新数据库未做）

复测第 4 项时发现：`POST /api/sort` 只按 `About.xml` 与设置里的算法排序，没有把
`dbs/communityRules.json` / `dbs/userRules.json` 传给 `Sorter`（`with_community_rules` /
`with_user_rules` 无调用点），规则编辑器保存后重新排序不会生效。修复（`5dd2a99`）：
`run_sort` 每次排序现读两份规则库并按 About → Community → User 合并；文件不存在视为空库，
存在但解析失败时任务 `failed` 并报「读取社区规则库失败 / 读取用户规则库失败」。
新增 3 个 e2e：`PUT /api/rules/user` 写入 loadBottom 后排序生效、社区规则 loadAfter 生效、
坏规则文件使排序任务失败。

合成 2000 模组端到端复测（重建后的 release exe，`RIMSORT_HOME=synth-2000\home`）：
- 初始激活顺序 2000 项：首 `Synth.M0001`、末 `Synth.M1991`；
- 经规则编辑器同一接口 `PUT /api/rules/user` 写入 `Synth.M2000 → loadBottom`（200，entries = 1）；
- 点界面「排序」→ 任务 `succeeded`「已排序 2000 个模组（0 条警告）」；
- 排序后 2000 项的末项变为 `Synth.M2000`（新规则生效），去掉该项后其余 1999 项相对顺序与排序前逐项一致。
- 未做：先「更新数据库」再改规则的完整链路（合成数据根未配置外部库来源）；第 3、5 项未执行。

## 11. 第 4 项完整链路（工具 → 数据库 → 规则编辑器 → 排序，UI 驱动）

独立夹具 `F:\DevCache\rimsort-smoke\synth-rules4`：4 个合成模组（Alpha / Bravo / Charlie / Delta，
packageId `Synth.*`，初始激活顺序即字母序），`external_steam_metadata_source = Configured Path` 指向
`steamDB-source.json`（core `steamdb-sample.json` 副本）。用重建后的 release exe + 隔离 `RIMSORT_HOME`，
经 WebView2 调试端口驱动真实界面点击：

1. 首屏：`active = Synth.Alpha, Synth.Bravo, Synth.Charlie, Synth.Delta`；`/api/bootstrap` 里 steam 库 `entries = 0`。
2. 工具 → 数据库 → Steam Workshop 行点「更新」：任务 `db` `succeeded`「Steam 库已更新：3 条（新增 3，更新 0）」；
   `dbs/steamDB.json` 写出 1,508 B，刷新后 `entries = 3`。
3. 工具 → 规则编辑器 → 用户规则 → 搜索 `Synth.Charlie` → 勾选「置底（loadBottom）」→「保存规则」：
   `dbs/userRules.json` 写出 `{"synth.charlie":{"loadBottom":{"value":true}}}`（163 B，规则编辑器按小写 packageId 归一化）。
4. 关闭对话框，点主界面「排序」：任务 `sort` `succeeded`「已排序 4 个模组（0 条警告）」；
   激活顺序变为 `Synth.Alpha, Synth.Bravo, Synth.Delta, Synth.Charlie`（修改的规则生效，其余 3 个相对顺序不变）。

第 4 项按本地 Configured Path 来源通过；Steam 公开详情在线更新端点本次未触发（合成模组无 Workshop pfid）。
## 12. 第 5 项（模拟断网：扫描 / 排序 / 写回可用，在线更新明确失败）

口径说明：**不是物理断网**，而是启动 release exe 时临时把 `HTTP_PROXY` / `HTTPS_PROXY` / `ALL_PROXY`
（大小写均设）指向 `http://127.0.0.1:9`（黑洞端口），`NO_PROXY` 保留 `127.0.0.1,localhost,::1`；
全程隔离 `RIMSORT_HOME`，不改真实数据与 `ModsConfig.xml`。

- **夹具**：`F:\DevCache\rimsort-smoke\offline-home`，只复制真实 `%LOCALAPPDATA%\RimSort\settings.json`
  （7,231 B，Python 旧版保存后无 `schema_version` 的版本）。Rust 版首次启动按 ADR 0008 迁移补回
  `schema_version: 1`（写回 7,070 B），并生成备份 `backups\settings\settings-1797396414.json`（7,231 B）。
- **首屏与扫描**（真数据副本）：页面正常渲染，活动 31 / 未活动 294 / 总计 325（`warnings=0, errors=1`，
  真数据里的 1 个无效模组），未崩溃。脚本末行 `app alive and ready: false` 是误报：状态栏文本在排序后
  已被结果提示替换，`document.body.innerText.includes('就绪')` 不成立；进程存活由下述 health 与任务状态证明。
- **在线功能降级**：工具 → 数据库 → Steam Workshop 行点「更新」→ 任务 `db` `failed`，消息
  「拉取 Steam 详情失败：网络请求失败：error sending request」，界面未崩溃。
- **离线核心路径**：失败后 `GET /api/health` 200；`POST /api/sort` 202 → 排序任务 `succeeded`
  「已排序 31 个模组（41 条警告）」（仅内存排序，未点保存，不写真实 `ModsConfig.xml`）。
- **写回**（4 模组合成夹具 `synth-rules4`，同一代理环境变量）：界面点「排序」→
  `succeeded`「已排序 4 个模组（0 条警告）」；点「保存」→ `succeeded`「已写回 4 个模组（跳过 0 个无 packageId）」；
  `config\ModsConfig.xml` 仍为 `Synth.Alpha, Synth.Bravo, Synth.Charlie, Synth.Delta`，
  生成改前备份 `home\backups\mods_config\ModsConfig-1797396443.xml`（256 B）。
- **未做**：物理断网（拔网卡 / 断路由）未验证；WebView2 自身的外部请求未触发；Steam 公开详情在线更新因
  合成模组无 pfid 仅验证到拉取失败提示；在线社区规则更新未测。判定：**第 5 项按模拟断网通过（部分）**，
  建议在真实离线环境复跑一次。

## 13. 第 3 项（真机两实例：切换 → 保存 → 恢复；2026-12-17）

环境：Windows x64 真机；隔离夹具 `F:\DevCache\rimsort-smoke\two-instances-1217`（独立 `RIMSORT_HOME=home`、
独立 `WEBVIEW2_USER_DATA_FOLDER=webview2-new`，不碰真机数据根与真实 `ModsConfig.xml`）。使用最新 release 桌面壳
（`F:\DevCache\cargo-target\release\rimsort-desktop.exe`，24,134,656 B，2026-12-17 14:54 构建，复制到夹具目录并随
`steam_api64.dll`），经 WebView2 远程调试端口 `9335` 驱动真实界面。

两实例共用真机模组目录（`E:\SteamLibrary\steamapps\common\RimWorld` 本地模组 +
`E:\SteamLibrary\steamapps\workshop\content\294100`，当前扫描 329 个模组，含 6 个官方本体 / DLC）。
`config_folder` 使用真实 `Config\ModsConfig.xml` 的两份隔离副本：`config-a`（16 个激活项，源文件逐字副本）与
`config-b`（删除 `joseasoler.TradingOptions`，15 个激活项）；`settings.json` 从真机副本出发，只替换两实例的
`config_folder` 与隔离实例目录。

1. **首屏（Default）**：页头下拉显示「实例：Default / 实例：原版1.6」，首屏 `活动 [16] / 未活动 [313] / 总计 329`，
   警告 0 / 错误 0；`GET /api/instance` 的 `config_folder = config-a`，`GET /api/instances` 当前为 Default。
2. **切换到原版1.6**：在页头下拉选「实例：原版1.6」，`/api/instances.current` 变为 `原版1.6`、`config_folder = config-b`，
   `bootstrap.counts = { active: 15, inactive: 314, total: 329 }`；`/api/mods/export` 的 15 个激活项不含
   `joseasoler.tradingoptions`；`settings.json` 写回 `current_instance = 原版1.6` 并生成 `backups/settings` 备份；
   `config-b\ModsConfig.xml` 尚未被改写。
3. **排序并保存**：点「排序」后保存按钮变为「保存更改」，激活顺序变化（`cqss.keyzallowutilities` 移到最后）；
   点「保存更改」→ 状态栏「已写回 ModsConfig.xml」；`config-b\ModsConfig.xml` 改写（mtime 17:56:18）且 `activeMods`
   仍为 15 项，生成 `home\backups\mods_config\ModsConfig-1797501378.xml`（912 B）。
4. **切回 Default 恢复**：页头下拉选回 Default，`/api/instance.config_folder = config-a`，`bootstrap.counts` 恢复
   `{ active: 16, inactive: 313, total: 329 }`，`/api/mods/export` 逐项恢复为 `config-a` 的 16 项原顺序（末项
   `joseasoler.tradingoptions`）；`config-a\ModsConfig.xml` 与源真机文件 SHA-256 一致、mtime 未变化（13:45:46），
   证明原版1.6 的保存未串写另一实例。
5. **隔离核对**：真机 `%LOCALAPPDATA%\RimSort\settings.json` 保持 2026-12-16 21:39:11 不变，真实
   `C:\Users\zhou\AppData\LocalLow\...\Config\ModsConfig.xml` 未被改写；本次所有读写均在夹具内。

判定：**第 3 项通过**——真机桌面壳 + 真机 329 模组库、两实例配置隔离，页头切换、排序保存、切回恢复与
写前备份均符合 ADR 0011；未触碰真机数据。
