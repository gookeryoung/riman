# ADR 0018: Steam 收尾：ACF 写回接线、订阅面与启动就绪（ADR 0012 P4 子 ADR）

Status: Implemented
Date: 2026-12-16
Related: ADR 0005、ADR 0012（D2 / D5 / P4）、ADR 0016；`crates/integrations/src/steam/{acf,acf_ops,steamworks,client,launch}.rs`、`crates/server/src/{api,launch,steam,task,settings,lib}.rs`、`apps/desktop/src/`、`docs/specs/0007-http-api-integrations.md`、`docs/specs/0002-data-layout-and-settings.md`

## 背景

ADR 0012 把第 4 批（P4）定为「Workshop 更新检查与更新面板、Steam 其余（浏览器最小版、验证文件、订阅界面）、Git / GitHub 生命周期、zip 安装、TODDS 全量、应用更新」，并要求 P4 新增对外 HTTP 面或配置字段前另开子 ADR。对照 Python 原版（`F:\StudyCodes\RimSort-OLD\app\utils\steam\`、`acf_utils.py`）与 `steamfiles` / `SteamworksPy` 盘点后，Steam 栈的底层大多已具备，缺的是「接通」与四处行为差异：

- **ACF 写回**：`crates/integrations/src/steam/acf.rs` 已改为保序、可写（`to_acf_string` / `write_to_file`，输出格式对齐 `steamfiles.acf.dumps`）；新增 `crates/integrations/src/steam/acf_ops.rs` 内置原版依赖 `steamfiles` 的四个写操作（`purge_mods`、`cleanup_orphaned_items`、`import_workshop_sections`、`merge_workshop_items`）与 `clear_depot_cache`。但这些函数还没有任何 server 端点或任务调用它们；实例设置 `steamcmd_auto_clear_depot_cache` 只有字段、未生效；`SettingsSummary` / `SettingsPatch` 也未暴露该字段。
- **Steamworks**：`crates/integrations/src/steam/steamworks.rs` 已补齐重订阅第 5 阶段 `DownloadItem(high_priority=True)` 与批量等待策略（先发完整批请求，再共用 30 秒等待窗口）。但 `crates/server` 没有订阅 / 取消订阅 / 重订阅端点，前端也没有入口，`crates/server/src/state.rs` 只在 DB Builder 里启用过 Steamworks；`steam_client_integration` 是实例字段但未被任何代码读取。
- **Steam 状态与可用性**：`GET /api/steam/status` 只有 `{ metadata, download }` 两个布尔值（`docs/specs/0007-http-api-integrations.md:19`）；没有 Steam 是否运行的探测，也没有「拉起 Steam 后重试初始化」的原版流程（`app/utils/steam/availability.py`）。
- **启动就绪**：`crates/server/src/launch.rs` 只按 `launch_via_steam_protocol` 选择 Steam 协议或直启，没有原版 `main_content_panel.py:2890-3020` 的 `steam_appid.txt` 写入 / 删除与「协议启动要求 `steam_client_integration=true`」的前置校验。
- **Workshop 更新检查**：`app/utils/steam/workshop_utils.py:161` 的 `query_workshop_update_data`（`GetPublishedFileDetails` 回写 `aux.db` 的 `external_time_created` / `external_time_updated`）与设置 `steam_mods_update_check`（刷新列表后自动检查）没有 Rust 实现；`aux_db` 字段已存在但无写入方。
- **SteamCMD 周边**：`crates/integrations/src/steam/cmd.rs` 只有「下载指定 pfid 到临时目录再搬运」，缺原版 `setup_steamcmd`（下载 / 解压 / 重装）、`clear_depot_cache` 端点、`download_game_version`（依赖交互式终端输入 Steam 账号与 Steam Guard）与 `create_symlink`（属 P5 实例服务）。
- **排查与浏览器**：原版 `steam://validate/294100` 验证文件、清 Steam 缓存、修复 library、清理孤儿 ACF 条目属于 ADR 0012 P3 / P4；原版 Steam 浏览器基于 Qt WebEngine，Rust 侧受 H2 与安装包体积约束不能照搬。

约束沿用：Steamworks 是可选 feature，不进入默认发行包（ADR 0012 D5）；不新增 UI 框架与第三方依赖（H2、AGENTS §7）；不在摘要 / 日志 / 错误里回显 API key（H12）；测试不访问真实 Steam / 游戏目录（H14）；网络与子进程只在 `crates/integrations`（H5）。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 范围与分期 | 分四期：P0 ACF 写操作接线（删除模组 purge、设置 `steamcmd_auto_clear_depot_cache` 生效、清理 depotcache 端点、导入 ACF 合并）；P1 Steam 状态扩展 + 可用性探测 + 启动就绪（`steam_client_integration` / `steam_appid.txt` / 协议前置校验）；P2 订阅 HTTP 面与界面入口（订阅 / 取消 / 重订阅、黑名单过滤）；P3 Workshop 更新检查（`POST /api/steam/workshop/check-updates` 与 `steam_mods_update_check` 自动触发）。SteamCMD 安装 / 下载游戏版本、孤儿清理与验证文件入口、浏览器最小版留到后续子 ADR 或 P3 / P5 批次，不在本 ADR 施工 | P0–P3 是一个用户可见闭环（删模组 → 清 SteamCMD 残留、装好 Steam 客户端 → 能订阅 / 更新检查）；把 SteamCMD 安装与交互式游戏下载混进来会拉长单次回归面，且 `download_game_version` 需要终端交互，服务端模型不同 | 把四期压成一个大改动一次提交；把 Steamworks 改为默认启用（ADR 0012 D5 已否决）；内嵌 WebEngine 复刻浏览器（违反 H2 / H1 体积约束） | `crates/server/src/{api,launch,steam,task,settings,lib}.rs`、`apps/desktop/src/` |
| D2 | ACF 写操作契约 | ① 删除模组任务（`DELETE /api/mods/{id}` 或现有删除入口，若尚无删除端点则本 ADR 只落库函数与单测，不新增删除端点）在 `steamcmd_auto_clear_depot_cache=true` 且模块属于 SteamCMD 时调用 `acf_ops::purge_mods`：ACF 写盘走原子写、不生成 `.backup`，失败不改旧 ACF 且不影响模组删除结果（告警写任务 detail）；② 新增 `POST /api/steam/depotcache/clear`（无 body）：SteamCMD 已配置时调用 `acf_ops::clear_depot_cache`，返回 `{ cleared: bool }`，未配置 400；③ 新增 `POST /api/steam/acf/import`（body `{ content: string }`，即用户在界面选择 ACF 文件后读出的文本；不接受服务端绝对路径，I4）：调用 `import_workshop_sections` 合并进 SteamCMD ACF，写前复制 `<acf>.backup`，返回 `ImportReport`；④ 孤儿清理（`cleanup_orphaned_items`）与 `merge_workshop_items` 只保留库函数，入口放到 P3 排查页子 ADR；⑤ 所有 Pfid 先过 `validate_published_file_id`，非纯数字的 manifest id 不参与 depotcache 删除 | `acf_ops` 已完成并单测（含非数字 manifest 防穿越）；`steamcmd_auto_clear_depot_cache` 语义与原版 `steamcmd_purge_mods` 的 `auto_clear_enabled` 参数一致（设置开启才清理）；导入只允许文本 / 文件名，避免把 HTTP body 变成任意文件读写 | 允许 body 传服务端任意路径（违反 I4，可被用来改写任意 `.acf`）；每次 purge 都写 `.backup`（删除模组高频，备份文件会堆在 SteamCMD 目录）；把孤儿清理塞进删除流程（原版在排查页，需二次确认） | `crates/integrations/src/steam/acf_ops.rs`、`crates/server/src/api.rs`、`crates/server/src/steam.rs`、`crates/server/src/settings.rs` |
| D3 | Steam 状态与可用性探测 | `GET /api/steam/status` 响应扩为 `{ metadata, download, steamworks, steam_running }`：`steamworks` 取 `"disabled"` / `"unavailable"` / `"ready"` 三值（来自 `Steamworks::status`，不触发初始化），`steam_running` 为进程探测结果。探测在 `crates/integrations/src/steam/availability.rs` 实现：Windows 用固定参数 `tasklist /FI "IMAGENAME eq steam.exe" /NH` 判输出，Linux 读 `/proc/*/comm`（不引新依赖、不拼 shell 字符串）。新增 `POST /api/steam/ensure`：Steam 未运行时按平台拉起 Steam（Windows `steam.exe` 或 `steam://open/main` 协议，Linux `steam` 命令，失败返回 400 带原因），随后由客户端逻辑做带重试的 `Steamworks::init`；该端点不在状态轮询里自动调用 | 原版 `availability.py` 会检查进程、拉起 Steam、等待初始化；服务端把它拆成「只读状态」与「显式拉起」两个动作，状态轮询无副作用；探测用固定命令 / `/proc` 读取不需要新 crate（AGENTS §7 新增依赖需先问人） | 在 `GET /api/steam/status` 里顺手拉起 Steam（读接口带副作用，轮询会反复弹 Steam）；引入 `sysinfo` 等新依赖做进程枚举（要先评审）；把 `steamworks` 初始化放在 `AppState::new`（默认构建与无 Steam 环境会改变启动路径） | `crates/integrations/src/steam/availability.rs`（新增）、`crates/server/src/steam.rs`、`apps/desktop/src/lib/types.ts`、`docs/specs/0007-http-api-integrations.md` |
| D4 | 启动就绪（`steam_client_integration`） | ① `SettingsSummary` / `SettingsPatch` 增加当前实例字段 `steam_client_integration: bool`（沿用 `launch_via_steam_protocol` 的实例字段读写方式）；② `POST /api/launch` 在创建任务前校验：`launch_via_steam_protocol=true` 且 `steam_client_integration=false` → 400 `invalid_request`（提示先在设置里开启 Steam 客户端集成）；③ 直启且 `steam_client_integration=true`：启动前写 `<game_dir>/steam_appid.txt` 内容 `294100`（macOS 写 `<game_dir>/../steam_appid.txt`），已存在且内容一致不重写；直启且 `steam_client_integration=false`：启动前删除已存在的 `steam_appid.txt`；写 / 删失败记任务 detail 告警但不阻断启动（对齐原版尽力而为）；④ 协议启动仍忽略 `run_args`（ADR 0005 已定），不初始化 Steamworks | 原版 `main_content_panel.py:2890-3020` 的行为口径；`steam_appid.txt` 是游戏进程与 Steam 客户端通信的前提，属于用户可见行为变化，必须写进设置页与规格书 | 不校验协议启动前置（原版会中止并提示，直接启动会走 Steam 客户端默认启动方式，行为不一致）；写 `steam_appid.txt` 失败时中止启动（原版继续启动，失败原因多数是只读目录，阻断反而更差）；把 `steam_client_integration` 变成全局设置（原版是实例字段） | `crates/server/src/launch.rs`、`crates/server/src/settings.rs`、`crates/integrations/src/steam/launch.rs`（`steam_appid.txt` 辅助）、`apps/desktop/src/components/pages/SettingsPage.svelte` |
| D5 | 订阅 HTTP 面 | 新增 `POST /api/steam/subscribe`、`POST /api/steam/unsubscribe`、`POST /api/steam/resubscribe`，body 均为 `{ pfids: string[] }`（去重保序，空列表 / 非法 id 400，未知字段 400）：门控 = `feature = "steamworks"` 已编译 + 当前实例 `steam_client_integration=true` + `Steamworks` 已初始化，任一不满足 400 `invalid_request`（不回显凭据）；已有未终态 `kind = "steamworks"` 任务时 409 `conflict`；成功返回 202 `TaskRef`，任务在 `spawn_blocking` 里调 `SteamClient::subscribe_mods` / `unsubscribe_mods` / `resubscribe_mods`，完成后 `Task.detail` 写逐条结果（`SubscriptionOutcome[]`；resubscribe 为 `{ unsubscribed, subscribed, downloads }`）。订阅 / 重订阅前先用 `core` 的 `Blacklist` 过滤 pfid，被忽略的 id 进 `detail.ignored` 且不发给 Steamworks | `steamworks.rs` 与 `client.rs` 已具备三个方法与逐条结果结构；复用任务模型可看到进度 / 终态与失败原因；黑名单过滤是原版 `check_if_pfids_blacklisted` 的语义，放在发起前避免无效订阅 | 同步 handler 直接调用（订阅 100 个要跑数秒到数十秒，会占住请求）；不设并发门控（同一时刻多个订阅任务会互相抢 Steamworks 回调锁）；把订阅结果做成 `ServerEvent` 推送（任务 detail 已有统一读取路径，无需新事件） | `crates/server/src/api.rs`、`crates/server/src/steam.rs`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts` |
| D6 | 订阅界面入口 | 不新增页面：模组右键菜单、缺失模组面板、详情抽屉增加「订阅 / 取消订阅 / 重新订阅」动作；仅在 `steam_client_integration=true` 且状态 `steamworks = ready` 时可用，否则置灰并提示「需启用 Steam 客户端集成并保持 Steam 运行」；操作前二次确认（会改动 Steam 账号的订阅列表），任务完成后 toast 并刷新列表 | 原版入口在右键菜单与 missing mods 对话框（`base_mods_panel.py` / `mods_panel.py`）；现有界面已有右键菜单与详情抽屉，复用最省改动 | 新建「Steam」页（ADR 0010 五页导航已定）；在列表行加常驻订阅按钮（每行状态与布局膨胀，窄屏溢出） | `apps/desktop/src/components/`（右键菜单 / 缺失模组面板 / 详情抽屉）、`apps/desktop/src/lib/stores/`、i18n |
| D7 | Workshop 更新检查 | 新增 `POST /api/steam/workshop/check-updates`（无 body）：需要合法 `steam_apikey`（缺失 400）与当前实例；从已扫描列表里取 `workshop` / `steamcmd` 类型且有 `published_file_id` 的模组，经 `SteamClient` 的 WebAPI 分块 `GetPublishedFileDetails`（复用现有 `public_api` 分块与限流），把 `time_created` / `time_updated` 写入对应模组 `aux.db` 的 `external_time_created` / `external_time_updated`（缺失字段不写、写前不覆盖用户字段），返回 202 任务（`kind = "workshop_update"`），`detail = { checked, updated, failed_pfids }`；`SettingsSummary` / `SettingsPatch` 暴露 `steam_mods_update_check: bool`，为真时前端在每次列表刷新成功后自动调用该端点（同一时刻只允许一个未终态任务，否则 409） | 原版 `query_workshop_update_data` 与 `steam_mods_update_check`（`main_content_panel.py:914`）的语义；`aux_db` 字段与 `AuxEntry` 已有，无需迁移；前端触发放在刷新后与原版一致 | 把检查做成扫描的一部分（无 key / 限流会拖慢扫描，且失败会污染扫描结果）；由后端后台定时轮询（原版是刷新后检查，引入后台服务违反 AGENTS §7）；写回前自动更新模组列表（仅写 aux 时间戳，是否更新由用户决定） | `crates/server/src/api.rs`、`crates/server/src/steam.rs`、`crates/server/src/settings.rs`、`apps/desktop/src/lib/stores/mods.svelte.ts` |
| D8 | 不纳入本 ADR 的项 | ① SteamCMD 安装（`setup_steamcmd`）与 `download_game_version`：不内置交互式终端下载游戏版本（需要 Steam 账号 / Steam Guard 交互），后续如要做另开 ADR，先只做非交互的 SteamCMD 安装 / 重装；② 验证文件 `steam://validate/294100`、修复 library、清 Steam 缓存、孤儿清理入口：归 ADR 0012 P3 排查页；③ 浏览器最小版：用系统默认浏览器打开工坊页 / 详情页（`https://steamcommunity.com/sharedfiles/filedetails/?id=<pfid>`），站内订阅走 P2 端点；④ `create_symlink`：归 P5 实例创建 | 这些要么依赖交互式终端 / 系统工具，要么属于 P3 / P5 已有范围；浏览器用系统浏览器满足「能去工坊页面并订阅」且不碰 H2 | 在 WebView 里内嵌 steamcommunity（Tauri 壳需要放开外部域名与权限、体积与安全面都增加）；跳过 ADR 直接做 SteamCMD 安装（写用户目录、下载外部二进制，属于新配置 / 外部请求，AGENTS §7 要求先问人） | `crates/integrations/src/steam/`、`apps/desktop/src/` |

门禁：`Proposed` → `Accepted` 前本表不得有「待定」。

## 不变量

- **I1 ACF 写操作安全**：`acf_ops` 的写盘全部走 `rimsort_core::fs::atomic_write`；写失败时旧 ACF 字节不变（`cleanup_orphaned_items` / `import_workshop_sections` 会用 `<acf>.backup` 恢复）；只修改 `AppWorkshop.WorkshopItemsInstalled` / `WorkshopItemDetails` 两个节并原位保留其余键与键序；Pfid 必须纯数字，manifest id 非纯数字时不得拼进 depotcache 路径；purge 删除的 depotcache 文件只能位于调用方给定的目录内。
- **I2 启动契约不变与显式变化**：`launch_via_steam_protocol=true` 且 `steam_client_integration=false` 必须在建任务前 400；直启的 `steam_appid.txt` 写入 / 删除只在 `steam_client_integration=true` 时写、`=false` 时删；写 / 删失败不阻断启动；`run_args` 透传与协议启动忽略参数的行为不变（ADR 0005 / 0012 D7）。
- **I3 Steamworks 门控**：订阅类端点在 feature 未编译、实例 `steam_client_integration=false` 或 Steamworks 未就绪时返回 400 且不创建任务 / 不触碰原生 API；默认发行包（无 feature）下 `GET /api/steam/status` 的 `steamworks` 恒为 `disabled`（ADR 0024 D7 修订：Windows 桌面发行包默认编译 feature，Linux / macOS 仍无 feature）；所有新端点错误消息不含 API key。
- **I4 不引入任意路径读写**：ACF 导入只接受 ACF 文本内容或受控文件名，不接受服务端任意路径；新端点只操作当前实例配置的 SteamCMD / Workshop 路径。
- **I5 更新检查只写 aux 时间戳**：`check-updates` 只写匹配模组的 `external_time_created` / `external_time_updated`，不修改 `ModsConfig.xml`、`settings.json` 或模组文件；`steam_apikey` 永不进入响应与日志。

## 方案

### P0：ACF 写操作接线

1. `SettingsSummary` / `SettingsPatch` 增加 `steamcmd_auto_clear_depot_cache: bool`（当前实例字段，默认 `true`，与 Python 版同名；无当前实例且值非默认时 `409`）。
2. `POST /api/steam/depotcache/clear`：解析当前实例的 SteamCMD 路径（`crates/server/src/steam.rs` 已有配置来源）；未配置 / 目录缺失 400 `invalid_request`；调用 `acf_ops::clear_depot_cache`，成功返回 `{ "cleared": bool }`；设置只读不影响（清的是 SteamCMD 缓存目录，`steamcmd_ignore` 等其他保护沿用现有实例校验）。
3. `POST /api/steam/acf/import`：body `{ "content": string }`（大小上限 16 MiB，超限 400）；要求当前实例配置了 SteamCMD ACF 路径且文件存在（否则 400）；把 `content` 写入 `RIMSORT_HOME/tmp/` 下的临时 ACF 文件后调用 `acf_ops::import_workshop_sections(steamcmd_acf_path, temp_path)`，返回 `ImportReport`；`applied=false` 时也返回 200 与前后计数（表示无变化）。若后续删除模组入口存在则在该任务里接 `acf_ops::purge_mods`（传入 `steamcmd_auto_clear_depot_cache` 门控与 depotcache 目录），否则本期内保持库函数 + 单测并在 ADR 交接里注明。
4. `steam.rs` 增加一个解析 SteamCMD 路径的辅助函数（acf / depotcache / install 三个路径），供 P0–P2 端点共用。

### P1：Steam 状态、可用性探测与启动就绪

1. `crates/integrations/src/steam/availability.rs`（新增）：`is_steam_running() -> bool`（Windows `tasklist` 固定参数；Linux 遍历 `/proc/*/comm` 找 `steam`）；`launch_steam() -> Result<()>`（Windows 优先 `steam.exe` 已知路径再回退 `steam://open/main` 协议，Linux `Command::new("steam")`）；全部用 `cfg(target_os = ...)`，失败映射为 `Error::Launch`。
2. `GET /api/steam/status` 扩展 `steamworks` / `steam_running` 字段；`POST /api/steam/ensure`：未运行则 `launch_steam()`，返回 `{ "started": bool, "steam_running": bool }`。
3. `SettingsSummary` / `SettingsPatch` 增加 `steam_client_integration`（写入当前实例，同 `launch_via_steam_protocol` 的处理位置）。
4. `crates/server/src/launch.rs`：建任务前校验协议启动前置；直启时按 D4 写 / 删 `steam_appid.txt`（辅助函数放 `crates/integrations/src/steam/launch.rs`，路径由 `Instance` 的 `game_folder` 推导；macOS 用上一级目录）。任务 `detail` 记录 `steam_appid` 操作结果（成功 / 失败原因）而不在日志里打印完整游戏路径以外的信息。
5. 设置页增加「Steam 客户端集成」开关（与「通过 Steam 协议启动」同分组），并在切换协议启动且未开集成时给出提示。

### P2：订阅 HTTP 面与界面入口

1. `crates/server/src/steam.rs`：`subscribe` / `unsubscribe` / `resubscribe` 三个 handler，校验与门控按 D5；创建 `kind = "steamworks"` 任务（`Task.detail` 存结果）；复用 `AppState` 中按需构造的 `Steamworks` 句柄（进程内只初始化一次，`OnceLock` 或 `State` 内缓存，初始化失败缓存错误原因，`POST /api/steam/ensure` 后可重试）。（2026-12-17 真实验证后修订：server 进程不再初始化 Steamworks，改为一次性子进程，见下方「修订」节。）
2. 黑名单过滤：读 `crates/core` 的 `Blacklist` 模型（沿用返回 `ignored` 列表，被忽略的 id 不进入原生调用）。
3. 前端：`api.ts` 增加三个调用与类型；右键菜单 / 缺失模组面板 / 详情抽屉按 D6 加入动作与置灰提示；i18n zh / en 文案；mockApi 补样例。

### P3：Workshop 更新检查

1. `crates/server/src/steam.rs` 增加 `check_workshop_updates` 任务：收集当前列表里 `workshop` / `steamcmd` 且带 `published_file_id` 的模组 → 分块 `GetPublishedFileDetails`（复用 `crates/integrations/src/steam/public_api.rs`）→ 批量写 `aux.db` 的 `external_time_created` / `external_time_updated`（只更新返回里存在的字段）→ 完成 `detail`。
2. `SettingsSummary` / `SettingsPatch` 增加 `steam_mods_update_check`；前端在列表刷新成功后自动触发（失败静默 toast 提示，不阻塞列表）；设置页「高级」分组增加开关。
3. 端点与任务 `kind = "workshop_update"`，并发门控按 D7。

### 兼容与迁移

- `GET /api/steam/status` 增加两个字段属加法变更，旧前端忽略即可；`SettingsSummary` 末尾追加三个字段（`steamcmd_auto_clear_depot_cache`、`steam_client_integration`、`steam_mods_update_check`），旧客户端不传不变。
- `POST /api/launch` 新增一个 400 组合（`launch_via_steam_protocol=true && steam_client_integration=false`）：默认实例该字段为 `false`（与 Python 默认一致），此前对这类实例的协议启动会成功、升级后会被 400，需要在设置页提示并写入 `docs/specs/0007-http-api-integrations.md` 的变更说明。
- ACF 写操作改动的是 Steam / SteamCMD 目录里的 `appworkshop_294100.acf`：导入与清理前生成 `<acf>.backup`；purge 依赖原子写保证不出现半写。回滚只需恢复 `.backup`。

### 边界与例外

- `steam_appid.txt` 只由直启分支管理；协议启动不读不写该文件。
- `POST /api/steam/subscribe` 等端点在 Steam 客户端未运行时直接 400 提示先启动 Steam，不自动拉起（拉起走 `POST /api/steam/ensure`，由界面显式触发）。
- `steamworks` 初始化失败的原因（无许可 / 未登录 / DLL 缺失）原样进 `SteamworksStatus::Unavailable` 文案，但不得包含本机绝对路径以外的敏感信息。
- P0 的 ACF 导入若目标 SteamCMD ACF 解析失败，返回 422 `parse_error` 且不写任何文件。

## 测试清单

- **领域单测**：`acf_ops`（已落地：purge 删条目与 manifest、非数字 manifest 忽略、cleanup 备份与幂等、import 递归合并与空表剪枝、双源合并优先级）；`availability` 用可注入的进程列表 / `/proc` fixture 测 `is_steam_running` 与命令拼装；`launch` 的 `steam_appid.txt` 写入 / 删除 / 内容一致跳过。
- **HTTP E2E**（`crates/server/tests/api_e2e.rs`，临时 `RIMSORT_HOME` + 临时 SteamCMD 目录）：`GET /api/steam/status` 新字段；`POST /api/steam/depotcache/clear` 成功 / 未配置 400；`POST /api/steam/acf/import` 成功写回 / 内容非法 422 / 未知字段 400；`POST /api/launch` 在协议 + 未开启集成时 400；订阅三端点在 feature 关或 `steam_client_integration=false` 时 400 且不建任务；`check-updates` 用本地 stub WebAPI 验证写 aux 时间戳与 `detail` 计数。
- **前端**：`api.test.ts` 补新类型与方法；mockApi 补订阅结果与状态字段；`make ui` 通过；760 / 1024 / 1440 无横向溢出。
- **手动验证**：真实 Windows + Steam 客户端：开启集成 → 订阅 / 取消 / 重订阅 1 个工坊模组 → 确认下载（`DownloadItem` 生效）；删除 SteamCMD 模组后确认 ACF 两个节与 depotcache manifest 已清理；协议启动在未开集成时得到提示。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | ACF 写操作接线：设置字段、depotcache 清理端点、ACF 导入合并端点；删除模组 purge 接线（如已有删除端点） | 低 |
| **P1** | Steam 状态扩展、可用性探测 / 拉起端点、`steam_client_integration` 设置与启动就绪（`steam_appid.txt`、协议前置校验） | 中 |
| **P2** | 订阅 / 取消 / 重订阅 HTTP 任务端点、黑名单过滤、界面入口 | 中 |
| **P3** | Workshop 更新检查端点、aux 时间戳回写、`steam_mods_update_check` 自动触发 | 中 |

## 后果

- **正向**：补齐 Python 原版 Steam 栈最后几块用户可见能力；ACF 写操作在 Rust 侧闭环，不再依赖 `steamfiles`；订阅「订阅了但不下载」的时序问题修复有了入口；Steamworks 继续保持可选，不增加默认发行包体积。
- **负向**：新增 5 个端点与 3 个设置字段，HTTP 契约与前端类型需要同步维护；`steam_appid.txt` 管理会在游戏目录写入一个文件；进程探测依赖平台命令输出格式。
- **风险与缓解**：平台命令输出差异（Windows 不同语言的 `tasklist` 输出）→ 只按进程名子串判断且用 fixture 测试，失败按「未知 = 未运行」保守处理；ACF 写坏 → 原子写 + `.backup` + golden 对照；订阅批量操作慢 → 已有任务模型与并发门控。

## 修订：Steamworks 一次性子进程（2026-12-17）

真实验证发现 Steam 按进程追踪 App Running：进程内 `SteamAPI_Init` 后即使 `SteamAPI_Shutdown` 也仍视为 App 294100 运行，`unsubscribe` 的 ACF 条目移除与内容清理要等进程退出（drop 后等 11.5 秒与 5 分钟均未清理，停进程后 4 秒内提交）；DB Builder 的 DLC 依赖查询在 server 进程内初始化也有同样问题。修订：

- server / CLI 主进程不再初始化 Steamworks；`AppState` 只缓存最近一次探测状态，`GET /api/steam/status` 契约不变。
- `crates/integrations/src/steam/worker.rs` 把原生调用放到短命子进程：默认调用当前 exe 的隐藏子命令 `rimsort steamworks-worker <action> [pfid...]`（`RIMSORT_STEAMWORKS_WORKER` 可覆盖，stdout 结果行 `RIMSORT_STEAMWORKS_RESULT {json}`），子进程退出后 Steam 立即提交清理。
- `ensure` 用 `probe` 子进程，订阅三端点用 `subscribe` / `unsubscribe` / `resubscribe`，DB Builder DLC 依赖用 `app-dependencies`；`Task.detail`、门控、黑名单与降级口径不变。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/integrations/src/steam/acf_ops.rs`、`crates/server/src/steam.rs`、`crates/server/src/settings.rs`、`apps/desktop/src/components/IntegrationsPanel.svelte` | `crates/server/tests/api_e2e.rs`、`crates/integrations/src/steam/acf_ops.rs` | ab430ab |
| P1 | 已落地 | `crates/integrations/src/steam/availability.rs`、`crates/integrations/src/steam/launch.rs`、`crates/server/src/steam.rs`、`crates/server/src/launch.rs`、`crates/server/src/settings.rs`、`apps/desktop/src/components/pages/SettingsPage.svelte` | `crates/server/tests/api_e2e.rs`、`crates/integrations/src/steam/availability.rs` | ab430ab |
| P2 | 已落地 | `crates/server/src/steam.rs`、`crates/integrations/src/steam/steamworks.rs`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/steamSubscriptions.ts`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/components/DetailDrawer.svelte`、`apps/desktop/src/components/ModListIoDialog.svelte` | `crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts` | ab430ab |
| P3 | 已落地 | `crates/server/src/steam.rs`、`crates/server/src/settings.rs`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/components/IntegrationsPanel.svelte` | `crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts` | ab430ab |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径，且「提交」列填真实 commit sha。

## 交接（会话结束更新）

- 当前阶段：`Implemented`；P0–P3 的实现、前端入口、规格书（S0002 / S0007）与测试已提交到 `main`（`ab430ab feat(steam): 完成 ADR 0018 Steam 收尾接线`）。
- 验证：`cargo check --workspace --all-targets`、`cargo test -p rimsort-server`（139 e2e + 3 bootstrap）、`cargo test -p rimsort-integrations --lib`（132）、`cargo check -p rimsort-integrations --features steamworks --all-targets`、`cargo clippy -p rimsort-integrations -p rimsort-server --all-targets -- -D warnings`、`cargo fmt --all -- --check`、`npm run check`、`npm test`（119）、`npm run build`、`check-adr` / `check-docs` / `check-constraints` / `check-deps` 全部通过。
- 下一步：后续如做 SteamCMD 安装或验证文件入口按 D8 另开 ADR；「unsubscribe 即时生效」已按下方修订改为一次性子进程并完成真实验证。
- 真实验证（2026-12-17，Windows + 在线 Steam + RimWorld 294100）：
  - 构建与状态：`cargo build -p rimsort-cli --features steamworks` + exe 旁 `steam_api64.dll`；集成开启后 `GET /api/steam/status` 为 `unavailable`，`POST /api/steam/ensure` 后 `steamworks="ready"`。子进程探测退出约 2 秒后 `content_log` 记录 `Fully Installed,`（App Running 解除）。
  - 订阅：`unsubscribe` 任务 `succeeded`、Steam 日志 `Unsubscribed from item`；重构后 server 保持存活时 3.2 秒内 ACF 移除条目、内容 77 → 11 个残留，`status` 仍为 `ready`；`resubscribe` 的 `downloads[0].queued=true`，日志 `Download item ... result : OK`，恢复 77 文件与 ACF；`app-dependencies` worker 返回 `{"dependencies":{}}` 并退出。
  - `steam_appid.txt`：真实目录原值 `294100` 且 mtime 不变；篡改为 `000000` 后开启重写、关闭删除、再开启重建、无 `.tmp` 残留，测后恢复原值与原时间戳；假目录走 `POST /api/launch` 验证协议+关集成 400 且不写文件，直启 `detail.steam_appid.status` 依次 `created` / `unchanged` / `removed` / `unchanged`。
  - 其他端点：`depotcache/clear` 首次 `{cleared:true}`、再次 `{cleared:false}`；`acf/import` 改条目 `applied=true` 且生成 `.backup`、重复 `applied=false`、非法内容 422 `parse_error`、目标缺失 / 未知字段 400；`workshop/check-updates` 无 key 400；`steam/download` 未配 SteamCMD 400、假 SteamCMD 任务失败消息可读。
  - 行为差异与修复：重构前 server 进程内缓存 `Steamworks` 会让 Steam 认为 App 运行，`unsubscribe` 清理推迟到进程退出（5 分钟后仍未清理；`release_steamworks()` 无效）；已按「修订」节改为一次性子进程并完成上述验证。
- 已知坑：`steam_apikey` 不进 `SettingsSummary`，前端只通过 `GET /api/steam/status.metadata` 判断；`steam_mods_update_check` 自动触发放在 `mods.loadAll / refreshAll` 成功后（冷却 30 秒防回环）；feature 未编译时 `ensure` 仍可拉起 Steam 但状态保持 `disabled`，订阅接口按 400 门控；`steamcmd_auto_clear_depot_cache` 是当前实例字段（默认 `true`），`steam_mods_update_check` 是全局字段；Steamworks 原生调用只能在一次性 `steamworks-worker` 子进程里做，server / CLI 主进程内不要调用 `Steamworks::init`（否则 App Running 持续到主进程退出）；非 CLI 宿主需用 `RIMSORT_STEAMWORKS_WORKER` 指向 CLI exe（ADR 0024 D7 起 Windows 桌面壳已内置 `steamworks-worker` 隐藏子命令并随包分发 `steam_api64.dll`，不再需要该变量）。