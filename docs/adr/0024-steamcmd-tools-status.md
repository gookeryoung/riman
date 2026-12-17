# ADR 0024: SteamCMD 外部集成、工具可用性状态与订阅门控修复

Status: Accepted
Date: 2026-12-17
Related: ADR 0005（Steam 集成）、ADR 0018（Steam 对齐收口）、ADR 0020（模组删除）；S0002、S0007、S0011

## 背景

1. SteamCMD 原先只能通过 `--steamcmd` / `RIMSORT_STEAMCMD` 注入：`settings.json` 没有 SteamCMD 路径字段，也没有下载 / 安装入口（Python 原版会在 `steamcmd_install_path/steamcmd/` 自动下载官方包并运行更新）。用户无法在界面内指定或安装 SteamCMD。
2. 只解析注入值、设置路径与托管目录时，即使本机已按 Python 版布局在 `instances/<实例>/steamcmd/steamcmd.exe` 或旧 `%LOCALAPPDATA%\RimSort` 放好 SteamCMD，界面仍显示「下载 不可用 / 未注入 SteamCMD」；TODDS 也只认 `--todds` / 环境变量 / 随包目录，没有路径设置与界面入口。
3. 底部状态栏只显示模组数量 / 保存状态等，无法一眼看到 Steam 客户端、SteamCMD、TODDS 纹理优化是否可用。
4. 删除（联动取消订阅）与订阅 / 取消订阅 / 重新订阅存在门控缺陷：`steamworks=ready` 只由 `POST /api/steam/ensure` 探测设置，而 Steam 已运行时外部集成页的「确保 Steam 运行」按钮被禁用；`GET /api/steam/status` 不触发探测；前端 `steamStatus` 只在挂载时加载一次。于是 Steam 客户端明明在运行，界面与接口仍提示「需启用 Steam 客户端集成并保持 Steam 运行」。
5. Windows 桌面壳原先没有启用 `steamworks` feature，也没有处理隐藏子命令 `steamworks-worker`，也没有随包 `steam_api64.dll`，界面恒显示「Steamworks 订阅 未编译」；用户只能手工构建 CLI 并用 `RIMSORT_STEAMWORKS_WORKER` 指过去。

改动涉及新增 HTTP 端点、`settings.json` 字段与任务 kind、Windows 桌面默认编译 Steamworks 与打包资源，按 `AGENTS.md` §3 定级为 S2，需 ADR 记录契约取舍。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | SteamCMD 路径与托管安装 | 新增全局设置 `steamcmd_path`（默认 `""`）；解析优先级：`--steamcmd` / `RIMSORT_STEAMCMD` 注入 > `steamcmd_path` > 自动识别（先当前实例，再托管目录 `<数据根>/steamcmd/` 等，见 D5）。新增 `POST /api/steamcmd/install`（body 严格 `{ reinstall?: boolean }`），下载官方平台包（win zip / unix tar.gz），校验大小与路径后解压到 `.staging`，成功再替换托管目录，失败保留旧安装；任务 `kind = "steamcmd_install"`。下载与解压放 `crates/integrations`，server 只做协议校验、任务互斥与取消 watcher | 托管目录归应用数据根管理（H14），不污染用户自定义路径；下载落盘与解压属外部适配（H5）；沿用现有 `git` 安装任务的任务 / 取消模式；压缩包上限与条目校验防 zip slip 与解压炸弹 | 仅环境变量 / CLI（用户无法在界面指定或安装）；把下载逻辑写在 `crates/server`（违反 H5 且不便单测）；直接解压到目标目录（失败会破坏旧安装） | `crates/core/src/settings/mod.rs`、`crates/core/src/paths.rs`、`crates/integrations/src/steam/install.rs`、`crates/server/src/steamcmd.rs`、`crates/server/src/state.rs`、`crates/server/src/settings.rs` |
| D2 | 工具可用性聚合状态 | 新增 `GET /api/tools/status`：`{ steam: { running, integration_enabled, steamworks }, steamcmd: { available, managed }, todds: { available } }`，只返回布尔 / 枚举，不回显路径或 key；底部状态栏每 10 秒及页面恢复可见时轮询，用颜色圆点显示 Steam / SteamCMD / TODDS 状态与中文 tooltip | 单端点一次取齐三项工具可用性，状态栏只需一个 store；Steam 进程探测与 Steamworks 状态复用 `GET /api/steam/status` 同一刷新逻辑；H12 要求响应不含本机路径 | 状态栏分别轮询 `/api/steam/status`、`/api/todds/status` 再加新 SteamCMD 端点（多次进程探测、状态可能不一致）；引入后台常驻监控服务（H11 / 不新增后台服务） | `crates/server/src/tools.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/lib/stores/tools.svelte.ts`、`apps/desktop/src/components/StatusBar.svelte` |
| D3 | Steamworks 自动就绪与门控 | `GET /api/steam/status` / `GET /api/tools/status` 调 `refresh_steam_status()`：Steam 未运行时把缓存 `ready` / `unavailable` 复位为未初始化；运行且集成开启、支持 Steamworks 但未就绪时，「未运行 → 运行」边沿立即探测一次，其余按 10 秒冷却重试一次。订阅 / 取消订阅 / 重新订阅及删除联动取消订阅改用 `require_steamworks_ready()`：先只读探测进程，未运行明确报「Steam 客户端未运行」，运行中未就绪先探测一次再判定。`steamworks_state()` 在未启用集成或未编译 feature 时恒为 `disabled`（不再返回 `unavailable`）。`POST /api/steam/ensure` 在 Steam 已运行时也可点击重新探测 | 根因是就绪态只在一次性 ensure 里生成且缓存永不失效；把只读探测放进状态端点、把「必要时探测一次」放进门控，才能覆盖首次启动 Steam、Steam 重启与无 ensure 的删除路径；测试可注入 `SteamworksProbe`（H14） | 前端轮询 `POST /api/steam/ensure` 强制探测（GET 端点带副作用且 ensure 语义含拉起 Steam）；只在组件挂载时刷新本地 state（多入口不同步）；把未编译 feature 报成 `unavailable`（误导为环境故障） | `crates/server/src/state.rs`、`crates/server/src/steam.rs`、`crates/server/src/mods_delete.rs`、`apps/desktop/src/lib/stores/steam.svelte.ts` |
| D4 | 前端门控提示与集成面板 | `steamStatus` store 统一维护 `canSubscribe`、`subscriptionHint`（按原因分：未开启集成 / 不支持 Steamworks / Steam 未运行 / 未就绪）与 `refreshIfNeeded()`；模组页删除、列表右键菜单、详情抽屉、合集 / Workshop 弹窗在操作前或打开时按需刷新，失败 toast / 按钮 title 使用对应原因。`IntegrationsPanel.svelte` 新增 SteamCMD 卡片（状态、路径保存、两个下载开关、安装 / 二次确认重装），Steam 卡片在运行中且未就绪时按钮显示「重新检测 Steam 集成」 | 固定一句话提示无法指出真实原因，也是本次 bug 的直接可见症状；共享 store 让状态栏、列表与详情在同一份状态上判断，避免多次加载不一致 | 每个组件各自维护副本并在挂载时加载一次（旧实现，多入口不同步）；把「未开启集成」和「Steam 未运行」合并成同一句提示（无法指导用户操作） | `apps/desktop/src/lib/stores/steam.svelte.ts`、`apps/desktop/src/components/IntegrationsPanel.svelte`、`apps/desktop/src/components/StatusBar.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/components/DetailDrawer.svelte` |
| D5 | SteamCMD / TODDS 自动识别与路径设置 | `AppState::steamcmd()` / `AppState::todds()` 的优先级改为：CLI / 环境变量注入 > `settings.json` 的 `steamcmd_path` / `todds_path`（非空即用、不静默回退）> 自动识别（只读文件存在、不联网、不启进程）。SteamCMD 自动识别顺序：活动实例 `steamcmd/`（含 `steamcmd_install_path` 与 `steamcmd_install_path/steamcmd`）→ 托管目录 → 数据根其他实例 → 旧版 RimSort 数据根实例 / 根 → PATH → Windows 常见 Steam / SteamCMD 目录。TODDS 自动识别顺序：随包 `todds/` / `resources/todds/` → 活动实例 `todds/`（含 `steamcmd_install_path/todds`）→ `<数据根>/todds/` → 旧数据根实例 / 根 → Windows 常见 RimSort 安装目录 → PATH。新增全局字段 `todds_path`（默认 `""`，校验同 `steamcmd_path`：≤ 2048 字符、禁 `\0\r\n`、trim）；每次解析从磁盘读当前设置，读盘失败退回 `Settings::defaults_for(root)` 并补实例默认值 | 用户机器已有 Python 版兼容布局的 `instances/Default/steamcmd/steamcmd.exe`，界面仍报下载不可用；Python 原版在同一位置查找 SteamCMD、在 `todds/todds(.exe)` 查找 TODDS。自动识别列出全部候选目录而不递归扫盘，开销小且可预测；不把探测结果回写设置，避免移动目录后留下失效路径 | 只识别 CLI / 环境变量 / 托管目录（本次 bug 根因）；扫描全盘找可执行文件（慢、不可控）；把探测到的路径写回 `settings.json`（与显式 `steamcmd_path` / `todds_path` 语义混淆，且工具升级 / 移动后 stale） | `crates/server/src/steam.rs`（`autodetect_steamcmd`）、`crates/server/src/todds.rs`（`autodetect_todds`）、`crates/server/src/state.rs`（`load_tool_settings`）、`crates/core/src/settings/mod.rs`（`todds_path`） |
| D6 | Steam API key 与 TODDS 设置面 | `SettingsSummary` / `PATCH /api/settings` 暴露 7 个 TODDS 字段：`todds_path`、`todds_preset`、`todds_custom_command`、`todds_active_mods_target`、`todds_dry_run`、`todds_overwrite`、`auto_delete_orphaned_dds`；`todds_preset` 只接受 `optimized` / `custom`（`clean` 由 `POST /api/todds/run { action: "clean" }` 强制），自定义命令 ≤ 2048 字符禁 `\0\r\n` 并 trim。`steam_apikey` 作为**只写**字段加入 `PATCH`（trim、≤ 256 字符、禁控制字符、非空恰好 32 字符、空串清除、错误不回显值），不加入 `SettingsSummary`，`GET / PATCH` 响应不含该键。`IntegrationsPanel.svelte` 增加 Steam API key 密码框、保存、半自动引导（`metadata=false` 时显示三步指引，提供「获取 API Key」外链 `https://steamcommunity.com/dev/apikey` 与「从旧版导入」按钮）、TODDS 路径 / 预设 / 自定义命令 / 四个开关，并把不可用提示改为指向设置 / 环境变量 / 自动识别；新增 `POST /api/steam/apikey/import-legacy`（只读旧根 `settings.json` 与 `instances/*/settings.json` 中合法的 `steam_apikey`，用 `SettingsPatch` 写回当前顶层设置，`200 { imported }`，不回显 key / 路径） | 原版有这些设置项，前端此前没有入口，用户无法清除或更新已保存的 key，也无法调 TODDS 参数；`steam_apikey` 只写符合 H12 与既有约定（摘要不暴露 key）；Steam 无 API key 读取 / 导出接口，只能在登录 Steam 后网页生成，半自动引导把外链、步骤与旧配置复用放进面板，不替用户登录或抓取凭据；布尔 / 枚举校验沿用 settings 模块既有 parse 模式 | 在 `SettingsSummary` 返回 key 或掩码值（泄漏长度 / 片段，H12）；让预设接受 Python 历史值 `clean` 并持久化（运行端点已有独立 clean 动作，避免语义重复）；新增独立 `/api/steam/apikey` 设置端点（多一套协议与状态，设置面已有白名单 PATCH；迁移旧配置用专用只读导入端点）；自动读取 Steam 客户端凭据或代用户登录生成 key（不安全且无对应接口） | `crates/server/src/settings.rs`、`crates/server/src/steam.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/stores/settings.svelte.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/components/IntegrationsPanel.svelte`、`apps/desktop/src/lib/i18n/{zh,en}.ts` |
| D7 | Windows 桌面默认 Steamworks 与 DLL 分发 | Windows 桌面壳通过 `cfg(target_os = "windows")` 目标依赖启用 `rimsort-server` 的 `steamworks` feature；`apps/desktop/src-tauri/src/main.rs` 在初始化 Tauri 前分流隐藏子命令 `RimSort.exe steamworks-worker <action> [pfid...]` 到 `rimsort_server::run_steamworks_worker` 并按退出码退出；`packaging/windows/steam_api64.dll`（来自 `steamworks-sys 0.13.0` win64 redistributable，317,080 B）由桌面壳 `build.rs` 与 CLI `build.rs`（仅 `--features steamworks` Windows 构建）复制到 Cargo profile 目录，`tauri.windows.conf.json` 的 `bundle.resources` 随 NSIS 安装到 exe 同目录，便携 zip 也拷贝该 DLL。Linux / macOS 桌面保持不编译 feature，CLI 保持可选 `--features steamworks`。在 Windows 桌面发行口径上修订 ADR 0005 D4 / ADR 0018 I3「默认发行包无 feature」 | 桌面用户的主要入口是桌面壳，默认启用后「Steamworks 订阅 未编译」消失且无需额外环境变量；worker 复用当前 exe 的隐藏子命令，替代用 `RIMSORT_STEAMWORKS_WORKER` 指向 CLI exe；DLL 入库并由构建脚本 / 安装器 / 便携包统一分发，避免用户手工放置；317 KB 仍在 H1 25 MB 预算内；Linux 不编 feature 以规避 `.so` 分发与系统库差异 | 让用户继续用 CLI + 环境变量指 worker（普通桌面用户不可用，是本次未编译症状）；全平台桌面默认启用（Linux 需处理 `libsteam_api.so` 与 Steamworks SDK 许可 / 体积，未在本次需求内）；运行时从本机 Steam 客户端目录复制 DLL（版本 ABI 不可控、用户未装 Steam 时失效） | `apps/desktop/src-tauri/Cargo.toml`、`Cargo.lock`、`build.rs`、`src/main.rs`、`tauri.windows.conf.json`、`crates/cli/build.rs`、`crates/server/src/lib.rs`、`packaging/windows/steam_api64.dll`、`packaging/README.md`、`scripts/package.mjs` |
| D8 | TODDS 打开文件夹与官方版本下载 / 更新 | 托管安装写 `<数据根>/todds/`（`Paths::todds_dir()`）并在 `.rimsort-version` 记录 release tag；`GET /api/todds/status` 扩为 `{ available, managed, installed_version }`；新增 `POST /api/todds/install`（严格 body `{ reinstall?: boolean }`，任务 `kind = todds_install`，与 `todds` / `texture_convert` 互斥，进度 `5 / 25 / 100`）、`POST /api/todds/update/check`（`{ managed, installed_version, latest_version, update_available }`）、`POST /api/todds/open-folder`（服务端解析已配置路径 / 已解析可执行文件 / 回退创建并打开托管目录，无任意路径参数，成功 `{ opened: true }`）。版本来自 GitHub `todds-encoder/todds` latest release（复用 `GitHubClient`，基地址取 `AppState::github_base()`），按平台选官方资产 `todds_Windows_<tag>.zip` / `todds_Linux_x86_64_<tag>.zip` / `todds_Darwin_arm_<tag>.zip` / `todds_Darwin_i386_<tag>.zip`；下载（≤ 64 MiB）与严格解压（复用 `archive::extract_zip_strict`，2000 条目 / 256 MiB）放 `crates/integrations/src/todds_install.rs`，先解压到 `.staging` 校验可执行文件再替换托管目录，失败 / 取消保留旧安装。前端 TODDS 卡片路径输入旁加「打开文件夹」，托管后显示「更新 TODDS」（二次确认，`reinstall=true`）与「检查更新」，未托管显示「安装 TODDS」并轮询任务到终态 | TODDS 官方已持续在 GitHub 发布跨平台预编译包（Python 原版 `distribute.py` 使用同一资产命名规则），用户无需手工下载解压；与 SteamCMD 托管安装保持同一任务 / 取消 / 只写托管目录模式（H5 / H14）；打开文件夹只由服务端解析目录，防止变成任意路径打开接口（H12） | 只让用户手动下载并填写 `todds_path`（本次需求明确要求下载安装与更新）；给 `/api/todds/open-folder` 接收任意路径参数（越权风险）；安装到 `todds_path` 自定义目录（破坏用户自定义安装、失败会污染）；在 server 内直接写下载解压逻辑（违反 H5 且不便单测） | `crates/integrations/src/todds_install.rs`、`crates/server/src/todds_install.rs`、`crates/server/src/todds.rs`、`crates/core/src/paths.rs`、`apps/desktop/src/components/IntegrationsPanel.svelte`、`apps/desktop/src/lib/{types.ts,api.ts,dev/mockApi.ts,i18n/zh.ts,i18n/en.ts}` |

## 不变量

- **I1 不回显路径 / key**：`GET /api/tools/status`、`GET /api/steam/status`、`GET /api/todds/status`、SteamCMD / TODDS 安装与更新检查任务消息和错误消息都不包含本机绝对路径或 API key；`SettingsSummary` 与 `PATCH /api/settings` 响应不含 `steam_apikey`（H12）。
- **I2 托管目录隔离**：`POST /api/steamcmd/install` 只写 `<数据根>/steamcmd/`，`POST /api/todds/install` 只写 `<数据根>/todds/`；失败或取消时保留旧安装并清理临时文件，不修改 `steamcmd_path` / `todds_path` 指向的自定义路径。自动识别不写盘。
- **I3 Steam 只读探测不拉起**：状态端点与门控只做进程 / Steamworks 探测，不启动 Steam 客户端；拉起只发生在 `POST /api/steam/ensure`。
- **I4 无 feature 恒 disabled**：未启用 `steam_client_integration` 或未编译 `steamworks` feature（且未注入测试 probe）时 `steamworks` 恒为 `disabled`。Windows 桌面包默认编译 feature 后仅在集成开关 + Steam 状态满足时进入探测。
- **I5 显式工具路径优先且不静默回退**：`steamcmd_path` / `todds_path` 非空时只按该路径解析，即使文件不存在也返回不可用，不自动改用其他检测结果；空串才走自动识别。

## 方案

### 接口与数据模型

- `POST /api/steamcmd/install`：body `{ "reinstall": false }`（可省略）→ `202 { "task_id": "task-000001" }`；已安装且未要求重装 `400 invalid_request`；已有未终态 `steamcmd_install` 任务 `409 conflict`。
- `GET /api/todds/status` → `{ "available", "managed", "installed_version" }`；`POST /api/todds/install`（`{ "reinstall": false }`，`409` 与 `todds` / `texture_convert` 互斥）、`POST /api/todds/update/check` → `{ "managed", "installed_version", "latest_version", "update_available" }`、`POST /api/todds/open-folder` → `{ "opened": true }`；细节见 S0011。
- `GET /api/tools/status` → `{ "steam": { "running", "integration_enabled", "steamworks" }, "steamcmd": { "available", "managed" }, "todds": { "available" } }`。
- `SettingsSummary` / `PATCH /api/settings` 新增 `steamcmd_path`、`steamcmd_validate_downloads`、`steamcmd_delete_before_update`、7 个 TODDS 字段（`todds_path` / `todds_preset` / `todds_custom_command` / `todds_active_mods_target` / `todds_dry_run` / `todds_overwrite` / `auto_delete_orphaned_dds`）与只写 `steam_apikey`；校验与落盘见 S0011。
- `POST /api/steam/apikey/import-legacy` → `{ "imported": true | false }`（无请求体；旧配置 `steam_apikey` 迁移，契约见 S0011）。
- `AppState::steamcmd()` / `AppState::todds()` 每次解析读当前 `settings.json`；`GET /api/steam/status` 的 `download` / `metadata`、`POST /api/steam/download`、`GET /api/todds/status`、`POST /api/todds/run` 全部走同一解析结果。

### 兼容与迁移

无破坏性变更：`steamcmd_path` / `todds_path` 默认空串，空串走自动识别（覆盖既有注入 / 托管 / 随包 / PATH 候选并新增 Python 兼容实例目录与旧数据根）；旧 `GET /api/steam/status` 字段不变，仅 `steamworks` 三态在「未编译 feature」场景从 `unavailable` 改为 `disabled`，前端与规格书同步；Windows 桌面壳默认编译 Steamworks 并随包装 DLL，不改变用户数据目录与 `settings.json` 既有键；旧配置的 `steam_apikey` 不自动写入，仅在用户点击「从旧版导入」时读取并落当前顶层 `settings.json`。详细契约见 S0011，字段见 S0002。

### 边界与例外

- 托管目录安装成功前 `steamcmd.available` 仍可从环境变量 / `steamcmd_path` / 自动识别得到；`managed` 只反映托管目录中是否存在可执行文件。
- 自动探测受限：Steam 未运行时不做 Steamworks 探测；10 秒冷却避免每次状态轮询都起子进程；Steam 停止后旧 `ready` 立即失效，避免「已关 Steam 仍显示就绪」。
- TODDS 自动识别只查候选目录与 PATH，不下载、不递归扫描磁盘；托管安装 / 更新按 D8 显式触发，写 `<数据根>/todds/` 且不修改 `todds_path`；SteamCMD 自动识别只查候选目录与 PATH，不递归扫描磁盘。
- `steam_apikey` 的 PATCH 校验只保证形状（32 字符等），具体 API key 格式仍由 `ApiKey::parse` 在使用端点与 `metadata` 状态里校验。
- Windows DLL 复制在目标与源内容一致时跳过，避免 `tauri dev` 运行中进程锁住 DLL 时反复告警；`build.rs` 复制失败只发 `cargo:warning`，不阻断不依赖该 DLL 的编译。

## 测试清单

- 集成层单测：`crates/integrations/src/steam/install.rs`（zip 安装、保留旧安装、zip slip / tar 路径校验、URL 校验与已安装拒绝）、`crates/integrations/src/todds_install.rs`（平台资产选择、严格解压、旧安装保留与已安装拒绝）。
- 设置单测：`crates/server/src/settings.rs`（`steamcmd_external_fields_parse_and_apply`、`todds_and_steam_apikey_fields_parse_and_apply`）。
- HTTP E2E：`crates/server/tests/api_e2e.rs`（`steam_status_reports_running_and_steamworks_states`、`steam_apikey_import_legacy_copies_valid_key_and_refreshes_metadata`、`steam_apikey_import_legacy_reports_false_when_key_missing_or_invalid`、`steam_subscription_gate_auto_probes_when_steam_already_running`、`steamcmd_install_downloads_extracts_and_reports_managed`、`steamcmd_install_failure_marks_task_failed_and_keeps_old_install`、`tools_status_reports_steam_steamcmd_and_todds_availability`、`tools_status_autodetects_instance_steamcmd_and_todds_and_persists_tool_settings`、`todds_open_folder_resolves_configured_exe_and_falls_back_to_managed_dir`、`todds_install_update_check_and_failure_from_stub_release`）。
- 前端：`apps/desktop/src/lib/dev/mockApi.test.ts`、`apps/desktop/src/lib/api.test.ts`（含 `importLegacySteamApiKey`）；`npm run check`（svelte-check）、`npm run build`、`npm test`（vitest）。
- 桌面壳 / worker 手动核验（2026-12-17，Windows）：`cargo check --release --manifest-path apps/desktop/src-tauri/Cargo.toml` 通过且 `release/steam_api64.dll` 已生成（与 `packaging/windows/steam_api64.dll` SHA-256 一致）；`cargo build -p rimsort-cli --features steamworks` 后 `rimsort.exe steamworks-worker probe` 输出 `RIMSORT_STEAMWORKS_RESULT {"ok":true,"detail":{}}`、退出码 0。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | SteamCMD 设置与托管安装端点、TODDS 官方 release 下载安装 / 更新 / 检查更新与打开文件夹、工具状态端点、Steamworks 自动就绪与订阅门控修复、状态栏工具状态、SteamCMD / TODDS 自动识别、TODDS 设置与 Steam API key 写入口及半自动引导 / 旧配置导入、集成面板补全、Windows 桌面默认 Steamworks + worker 分流 + DLL 随包、规格与测试 | 中（涉及新端点 / 新设置字段 / 下载解压外部进程 / 桌面打包资源；靠只写托管目录、大小与路径校验、失败保留旧安装、H1 体积判定收敛） |
| **P1** | 安装完成后自动执行一次 `steamcmd +quit` 自更新、下载进度细粒度上报、代理 / 镜像源配置 | 低 |

## 后果

- **正向**：用户可在界面内配置或一键安装托管 SteamCMD / TODDS，已存在的 Python 兼容布局 SteamCMD / TODDS 可被自动识别；TODDS 卡片可打开安装目录、检查更新并一键安装 / 更新；可保存 Steam API key、跟随半自动引导获取或导入旧配置 key 与调整 TODDS 预设 / 参数；底部状态栏直接看到 Steam / SteamCMD / TODDS 是否可用；Steam 已启动时订阅门控与删除联动不再误报；Windows 桌面壳开箱即支持 Steamworks 订阅，无需手工放 DLL 或设置 worker 环境变量。
- **负向**：状态栏每 10 秒访问一次 `/api/tools/status`，Steam 运行且未就绪时最多每 10 秒起一次 Steamworks 探测子进程；新增 `steamcmd_install` / `todds_install` 任务 kind、8 个设置字段、1 个只写字段与 1 个旧配置导入端点需前端与文档同步；TODDS 更新检查 / 安装依赖 GitHub 可达；Windows 桌面包增加约 310 KB 的 `steam_api64.dll` 并默认编译 Steamworks（仍需遵守 Steamworks SDK 许可）。
- **风险与缓解**：下载源不可达或压缩包异常会使任务失败但保留旧安装；TODDS 安装只支持官方列出平台（其他平台明确报错不写盘），下载前限制 64 MiB，解压前限制 2000 条目 / 256 MiB，拒绝绝对路径 / `..` / 符号链接逃逸；自动识别只在有限候选目录 / PATH 查文件，不启动进程；`SettingsSummary` / 状态端点 / TODDS 错误消息不回显路径或 key；测试全部使用回环 stub 与注入探测，不联网、不启动真实 Steam（H14 / H15）。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 进行中 | `crates/integrations/src/steam/install.rs`、`crates/integrations/src/todds_install.rs`、`crates/server/src/{steam.rs,todds.rs,todds_install.rs,steamcmd.rs,tools.rs,state.rs,settings.rs,lib.rs}`、`crates/core/src/settings/mod.rs`、`apps/desktop/src/components/{IntegrationsPanel.svelte,StatusBar.svelte}`、`apps/desktop/src-tauri/{Cargo.toml,build.rs,src/main.rs,tauri.windows.conf.json}`、`crates/cli/build.rs`、`packaging/windows/steam_api64.dll`、`scripts/package.mjs` | `crates/integrations/src/steam/install.rs`、`crates/integrations/src/todds_install.rs`、`crates/server/tests/api_e2e.rs`（含 `steam_apikey_import_legacy_*`）、`crates/server/src/settings.rs`、`apps/desktop/src/lib/dev/mockApi.test.ts`、`apps/desktop/src/lib/api.test.ts`、`npm run check` / `npm run build` / `npm test`、桌面壳 `cargo check --release`、worker `probe` 真实运行 | — |
| P1 | 未开始 | 待评估 | 待评估 | — |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：P0（含 D8 TODDS 打开文件夹 / 官方 release 下载安装与更新、D6 Steam API key 半自动引导与旧配置 `steam_apikey` 导入）实现、前后端定向测试、桌面壳 `cargo check --release`、worker `probe` 与文档（ADR 0024、S0002 / S0007 / S0011、`docs/development.md`）已完成。纯本任务路径与共享文件的本任务 hunk 已 `git add` 暂存；工作区同时存在并行会话的在途改动（`crates/core/src/mods/save_list.rs`、`crates/server/src/{mods_io,rentry,sort_detail,textures}.rs`、`mockApi.ts` / `types.ts` 中 `changed` 字段等），按 `AGENTS.md` §6.2 停在提交前：共享文件里尚未暂存的本任务 hunk 与并行改动留在工作区，等并行改动落库后再合并提交。
- 下一步：等并行改动落库后合并共享文件、提交本次路径（含共享文件里本次 hunk），回填 P0 提交 sha 并将 `Status` 改为 `Implemented`（同时把本行「进行中」改为「已落地」）。
- 已知坑：S0006 / S0007 接近 32 KB 上限，新契约放 S0011；unix tar.gz 解压依赖系统 `tar`；Windows 重装替换前需先清理旧目录；共享文件（`DetailDrawer.svelte`、i18n、S0007）中同时有他人已暂存改动，提交时需只挑本次 hunk 或等对方先落库；Windows 上 `tauri dev` 运行中会锁住 `target/debug` 的 `steam_api64.dll` / `WebView2Loader.dll`，`cargo check` 可能因 tauri-build 重写后者报 os error 32，验证桌面改动可用 `--release`（独立 profile 目录）；`steamcmd_install_path` 指实例内容根而非 SteamCMD 安装根，自动识别同时查它自身与它的 `steamcmd/` 子目录。