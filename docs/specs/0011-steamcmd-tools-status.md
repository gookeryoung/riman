# S0011 SteamCMD / TODDS 外部工具与工具可用性状态

规格编号：S0011
来源代码：`crates/core/src/settings/mod.rs`、`crates/core/src/paths.rs`、`crates/integrations/src/steam/install.rs`、`crates/integrations/src/todds_install.rs`、`crates/server/src/state.rs`、`crates/server/src/steam.rs`、`crates/server/src/steamcmd.rs`、`crates/server/src/todds.rs`、`crates/server/src/todds_install.rs`、`crates/server/src/tools.rs`、`crates/server/src/settings.rs`、`apps/desktop/src/components/IntegrationsPanel.svelte`、`apps/desktop/src/components/StatusBar.svelte`、`apps/desktop/src/lib/stores/tools.svelte.ts`、`apps/desktop/src/lib/stores/steam.svelte.ts`、`apps/desktop/src-tauri/src/main.rs`
最后核对：2026-12-17
相关 ADR：ADR 0005、ADR 0018、ADR 0024
相关约束：H1、H2、H5、H12、H14、H19

`POST /api/steamcmd/install` 把官方 SteamCMD 安装 / 重装到托管目录，`POST /api/todds/install` 把官方 TODDS 安装 / 更新到托管目录；`AppState::steamcmd()` / `AppState::todds()` 在注入与设置之外自动识别本机已有工具（兼容 Python 版数据布局）；`GET /api/tools/status` 聚合底部状态栏的 Steam 客户端、SteamCMD、TODDS 可用性；`steamworks` 自动探测与订阅门控按本规格收敛（替代 S0007 中旧的「一次性 ensure 探测」口径）；Windows 桌面壳默认编译 Steamworks 并随包分发 `steam_api64.dll`。

## SteamCMD 解析、自动识别与托管目录

- 路径解析优先级（`AppState::steamcmd`，每次调用从磁盘读当前 `settings.json`）：CLI `--steamcmd` / 环境变量 `RIMAN_STEAMCMD` 注入 > `settings.json` 的 `steamcmd_path`（trim 非空时按可执行文件或安装目录解析，配置非空但无效时不回退自动识别）> 自动识别 `autodetect_steamcmd(paths, settings)`。
- 自动识别顺序（只检查文件存在，不写盘、不联网、不启动进程）：
  1. 当前活动实例目录 `<实例目录>/steamcmd/<可执行文件名>`；再 `steamcmd_install_path/steamcmd/<名>` 与 `steamcmd_install_path/<名>`（兼容 Python 版把 SteamCMD 放在当前实例目录的布局）；没有活动实例但 `current_instance` 非空时查 `<数据根>/instances/<名>/steamcmd/<名>`；
  2. 托管目录 `<数据根>/steamcmd/<名>`（`Paths::steamcmd_dir()`）；
  3. 同一数据根其他实例 `<数据根>/instances/*/steamcmd/<名>`（按路径字典序）；
  4. 旧版数据根 `Paths::legacy_roots()`（`~/.rimsort-rs` 与 Python 版目录如 `%LOCALAPPDATA%\RimSort`）：活动实例 `<旧根>/instances/<实例名>/steamcmd/<名>`，以及 `<旧根>/steamcmd/<名>`；
  5. `PATH` 中依次查找 `steamcmd.exe` / `steamcmd.sh` / `steamcmd`；
  6. Windows 常见安装目录：`%ProgramFiles(x86)%\Steam\steamcmd`、`%ProgramFiles%\Steam\steamcmd`、`%LOCALAPPDATA%\Steam\steamcmd`、`C:\SteamCMD`（均查 `<目录>/<可执行文件名>`）。
- 托管可执行文件名：Windows 为 `steamcmd.exe`，其他平台为 `steamcmd.sh`。
- 读取工具设置失败（`settings.json` 损坏 / 不可读）时按 `Settings::defaults_for(root)` 并 `ensure_instance_defaults` 继续探测，不让状态端点失败。
- `steamcmd_path` 默认 `""`；`PATCH /api/settings` 校验 ≤ 2048 字符且禁止 `\0` / `\r` / `\n`，写入前 trim。`SettingsSummary` / `PATCH` 同时暴露既有布尔项 `steamcmd_validate_downloads`（默认 `true`）、`steamcmd_delete_before_update`（默认 `false`）。`SteamCMD 不可用` 文案为「未检测到 SteamCMD（可在外部集成设置 steamcmd_path、用 `riman serve --steamcmd <路径>`、环境变量 RIMAN_STEAMCMD 指定，或安装托管 SteamCMD）」。
- ADR 0024 P1 网络字段（顶层全局设置）：`download_proxy`（默认 `""`，显式 HTTP(S) 代理）与 `steamcmd_download_url`（默认 `""`，SteamCMD 压缩包镜像）。`PATCH` 校验：原始值禁控制字符 / 反斜杠，trim 后 ≤ 2048 字符且空串允许（清除），非空须以 `http://` 或 `https://` 开头、有主机名、禁内部空白且禁止 authority 携带用户凭据（`@`，H12 不存不回显密码）。`AppState::download_proxy()` 读设置非空值并传给 SteamCMD 安装、TODDS 下载与 GitHub release 查询（`GitHubConfig::proxy` / `HttpClientConfig::proxy`，仅 `reqwest::Proxy::all` 支持 http/https，未引入 socks）；空值跟随系统 / 环境变量。
- 下载地址优先级（`AppState::steamcmd_download_url`）：测试覆盖 `set_steamcmd_download_url` > `settings.json` 的 `steamcmd_download_url` 非空值 > 平台官方包（Windows `https://steamcdn-a.akamaihd.net/client/installer/steamcmd.zip`，Linux `.../steamcmd_linux.tar.gz`，macOS `.../steamcmd_osx.tar.gz`）；仅接受 `http(s)` URL，测试可经 `AppState::set_steamcmd_download_url` 指向回环 stub（`clear_steamcmd_download_url` 清除覆盖）。

## TODDS 解析与自动识别

- 路径解析优先级（`AppState::todds`）：CLI `--todds` / 环境变量 `RIMAN_TODDS` 注入 > `settings.json` 的 `todds_path`（trim 非空时按可执行文件或含 `todds(.exe)` 的目录解析，配置非空但无效时不回退自动识别）> 自动识别 `autodetect_todds(paths, settings)`。
- 自动识别顺序（只检查文件存在，不写盘；不触发下载 / 安装，托管安装 / 更新见下节）：
  1. 随包目录（`bundled_todds()`）：当前可执行文件旁的 `todds/todds(.exe)` 与 `resources/todds/todds(.exe)`；
  2. 当前活动实例 `<实例目录>/todds/<名>` 与 `steamcmd_install_path/todds/<名>`；没有活动实例但 `current_instance` 非空时查 `<数据根>/instances/<名>/todds/<名>`；
  3. `<数据根>/todds/<名>`；
  4. 旧版数据根：活动实例 `<旧根>/instances/<实例名>/todds/<名>` 与 `<旧根>/todds/<名>`；
  5. Windows 常见安装目录：`%LOCALAPPDATA%\riman\todds`、`%LOCALAPPDATA%\Programs\riman\todds`、`%ProgramFiles%\riman\todds`，以及旧版 RimSort 同名目录（只读兼容）；
  6. `PATH` 中依次查找 `todds.exe` / `todds`。
- 可执行文件名：Windows 为 `todds.exe`，其他平台为 `todds`。`TODDS 不可用` 文案为「未检测到 TODDS（可在外部集成设置 todds_path、用 `riman serve --todds <路径>` 或环境变量 RIMAN_TODDS 指定）」。
- `GET /api/todds/status` 与 `POST /api/todds/run` 都经 `AppState::todds()` 解析，因此注入、设置路径与自动识别共用同一结果；`POST /api/todds/run` 的预设 / 自定义命令 / 试运行 / 覆盖 / 参与目录仍按下列设置读取。`todds` 任务成功且非试运行时维护 `<root>/todds-converted.json`（ADR 0025）：`optimize`（含自定义预设与启动前钩子）标记目标命中的非官方且 `Textures/` 含 PNG 的扫描模组，`clean` 清除目标命中的扫描模组；失败 / 取消 / 试运行不改状态。

## TODDS 托管安装 / 更新与打开文件夹

- `GET /api/todds/status` 响应 `ToddsStatus = { available, managed, installed_version }`：`available` 为解析到的可执行文件存在；`managed` 为托管目录 `<数据根>/todds/`（`Paths::todds_dir()`）存在可执行文件；`installed_version` 读自托管目录 `.riman-version`（缺失时回退旧 `.rimsort-version`，都缺失 / 非法为 `null`）；不回显路径（H12）。
- `POST /api/todds/install`：body 严格 `{ reinstall?: boolean }`（未知字段 / 非对象 / 非布尔 `400 invalid_request`）；托管目录已存在可执行文件且 `reinstall != true` → `400`（提示传 `reinstall=true`）；已有未终态 `todds_install` / `todds` / `texture_convert` 任务 → `409 conflict`；成功 `202 { task_id }`，任务 `kind = todds_install`，进度 `5`（查询最新版本）/ `25..=80`（下载按 `Content-Length` 百分比细粒度上报，缺长度时按每 ≥ 512 KiB 上报已下载 KiB，进度只在上升时更新）/ `100`，成功消息 `TODDS 安装完成（<tag>）`，取消消息 `已取消`，失败消息以 `TODDS 安装失败：` 开头（不回显本机路径）。
- 版本查询复用 GitHub 发布接口 `repos/todds-encoder/todds/releases/latest`（基地址取 `AppState::github_base()`，测试指向回环 stub；`download_proxy` 非空时经代理）；按平台挑官方资产：Windows `todds_Windows_<tag>.zip`、Linux x86_64 `todds_Linux_x86_64_<tag>.zip`、macOS arm64 `todds_Darwin_arm_<tag>.zip` / Intel `todds_Darwin_i386_<tag>.zip`；其他平台任务失败（`TODDS 安装失败：当前平台（os/arch）没有可用的 TODDS 发布包`）。下载限 64 MiB，严格解压到 `.staging`（≤ 2000 条目 / ≤ 256 MiB，拒绝越界路径 / 符号链接），校验 `todds(.exe)` 并写入 `.riman-version` 后替换托管目录；失败 / 取消保留旧安装并清理临时文件，不改写 `todds_path` 指向的自定义路径。
- `POST /api/todds/update/check`：查询最新 release 并与托管安装比较，`200 { managed, installed_version, latest_version, update_available }`（`update_available = managed && installed_version != latest_version`）；GitHub 失败 → `502 upstream_error`，消息前缀 `TODDS 更新检查失败：`；同样使用 `download_proxy`。
- `POST /api/todds/open-folder`：只由服务端解析目录，不接受路径参数。已解析到 TODDS 可执行文件 → 打开其所在目录；`todds_path` 配置为存在的目录 / 文件 → 打开该目录 / 其父目录；配置的路径不存在 → `400 invalid_request`（不回显路径）；未配置且无可解析 TODDS → 创建并打开托管目录 `<数据根>/todds/`。成功 `200 { opened: true }`，系统打开失败 `500 internal`。

## 设置 API（工具字段）

`GET /api/settings` 的 `SettingsSummary` 暴露（SteamCMD 3 字段 + P1 网络 2 字段 + TODDS 7 字段）：

| 字段 | 类型 | 默认 | `PATCH` 校验 / 说明 |
|---|---|---|---|
| `download_proxy` | string | `""` | 显式下载代理（`http://` / `https://`）；原始值禁控制字符与 `\`，trim；≤ 2048 字符；禁内部空白与凭据（`@`）；空串清除并跟随系统 / 环境变量（ADR 0024 P1） |
| `steamcmd_download_url` | string | `""` | SteamCMD 压缩包镜像地址；同 `download_proxy` 的字符 / 长度 / 凭据校验；空串清除并使用平台官方地址（ADR 0024 P1） |
| `todds_path` | string | `""` | TODDS 可执行文件或安装目录；trim；≤ 2048 字符；禁止 `\0` / `\r` / `\n` |
| `todds_preset` | string | `"optimized"` | 只接受 `optimized` / `custom`（trim 后精确匹配）；`clean` 由 `POST /api/todds/run { action: "clean" }` 强制使用，不作为持久化预设 |
| `todds_custom_command` | string | `""` | 自定义命令；trim；≤ 2048 字符；禁止 `\0` / `\r` / `\n` |
| `todds_active_mods_target` | bool | `true` | `true` 只处理激活模组目录，`false` 处理 `local_folder` + `workshop_folder` |
| `todds_dry_run` | bool | `false` | 试运行，不实际写盘 |
| `todds_overwrite` | bool | `false` | optimized 预设覆盖已有 DDS |
| `auto_delete_orphaned_dds` | bool | `false` | 清理孤立 DDS 开关 |

- `steam_apikey` 为**只写**字段：`PATCH /api/settings` 可传（trim；≤ 256 字符；禁止控制字符；非空必须恰好 32 个字符；空串清除），错误消息不回显值；`SettingsSummary` 与 `GET / PATCH /api/settings` 响应不包含该字段（H12）。`GET /api/steam/status` 的 `metadata` 与需要 key 的端点仍按 `ApiKey::parse` 校验格式（32 位十六进制），可经该 `PATCH` 保存后生效。
- `POST /api/steam/apikey/import-legacy`（半自动引导的旧配置迁移）：无请求体；按 `Paths::legacy_roots()` 顺序在每个旧根的 `settings.json` 与按目录名字典序的 `instances/*/settings.json` 中查找顶层 `steam_apikey`；仅 `ApiKey::parse` 合法的 32 字符值（trim 后）经 `SettingsPatch` 写回当前顶层 `settings.json`（沿用只读 `409`、备份与未知字段保留），返回 `200 { imported: true }`；未找到或非法返回 `200 { imported: false }` 且不写盘。响应与错误不回显 key / 路径（H12），读旧配置失败按未找到处理。
- 上述字段全部落顶层全局 `settings.json`（与既有 `todds_*` / `steam_apikey` 同名键），写盘沿用只读 `409`、备份与未知字段保留；`SettingsPatch::apply_to` 同步更新摘要，`persist` 写回。前端 `SettingsSummary` 类型补齐 `download_proxy` / `steamcmd_download_url` 与 7 个 TODDS 字段，`SettingsPatch = Partial<SettingsSummary> & { steam_apikey?: string }`。

## POST /api/steamcmd/install

- body 严格 `{ reinstall?: boolean }`：未知字段、非对象或非布尔值 `400 invalid_request`。
- 托管目录已存在可执行文件且 `reinstall` 不为 `true` → `400 invalid_request`（提示传 `reinstall=true`）。
- 已有未终态 `kind = "steamcmd_install"` 任务 → `409 conflict`。
- 成功返回 `202 { task_id }`，任务 `kind = "steamcmd_install"`；进度 `10`（起始）/ `10..=80`（下载按 `Content-Length` 百分比细粒度上报，缺长度时按每 ≥ 512 KiB 上报已下载 KiB，进度只在上升时更新）/ `90`（`正在初始化 SteamCMD`，执行安装后自更新）/ `100`；成功消息固定 `SteamCMD 安装完成`，取消消息 `已取消`，失败消息以 `SteamCMD 安装失败：` 开头（不回显本机路径）。
- 安装细节：压缩包上限 64 MiB；zip 用内存解压、unix tar.gz 用系统 `tar` 后逐条校验路径（拒绝绝对路径 / `..` / 符号链接逃逸）；条目上限 2000、总字节上限 256 MiB；先解压到同根 `.staging` 再校验可执行文件，成功后替换托管目录，失败保留旧安装；下载文件落临时 `.download` 并在结束 / 失败时清理；取消经每 150ms 轮询 `task_is_active` 触发 `CancelToken`；`download_proxy` 非空时下载走代理。
- 安装后自更新（ADR 0024 P1）：安装成功后在托管目录同目录以 `+quit` 参数、空 stdin/stdout/stderr 静默启动一次 `steamcmd(.exe)`，超时 180 秒，`kill_on_drop`；取消时终止子进程并把任务置 `cancelled`（消息 `已取消`）；非零退出码 / 启动失败 / 超时只记 `warn` 日志（不含路径），不把任务改为失败，仍报 `succeeded` / `100` / `SteamCMD 安装完成`。测试经 `AppState::set_steamcmd_self_update` 注入（H14）。
- 安装只写托管目录，不修改 `steamcmd_path` 指向的自定义路径。

## GET /api/tools/status

响应 `ToolsStatus`（只读聚合，不含路径 / key，H12）：

```json
{
  "steam": { "running": true, "integration_enabled": true, "steamworks": "ready" },
  "steamcmd": { "available": true, "managed": false },
  "todds": { "available": true }
}
```

- `steam.running`：进程只读探测结果；端点调用 `refresh_steam_status()`，不拉起 Steam。`steam.steamworks` 与 `GET /api/steam/status` 同口径（`disabled` / `unavailable` / `ready`）。
- `steamcmd.available`：按解析优先级（含自动识别）找到且可执行文件存在；`steamcmd.managed`：仅托管目录 `<数据根>/steamcmd/` 中存在可执行文件（自动识别到实例目录的 SteamCMD 不会让 `managed = true`）。
- `todds.available`：按解析优先级（含设置路径与自动识别）找到且可执行文件存在。

## Steamworks 自动探测与订阅门控

- `GET /api/steam/status` 与 `GET /api/tools/status` 共用 `refresh_steam_status()`：
  - Steam 未运行：把缓存的 `ready` / `unavailable` 复位为未初始化，返回 `false`；
  - Steam 运行且集成开启、支持 Steamworks 但未就绪：从「未运行 → 运行」边沿立即探测一次；其余情况按 10 秒冷却（`STEAMWORKS_AUTO_PROBE_COOLDOWN`）重试一次；已就绪直接返回；
  - 未开启集成或未编译 `steamworks` feature（且未注入测试 probe）恒为 `disabled`。
- `steamworks_state()` 三态：未启用集成或不支持 → `disabled`；缓存 `Ready` → `ready`；其余（含未初始化 / 失败 / 旧 Disabled 缓存）→ `unavailable`。
- 订阅 / 取消订阅 / 重新订阅与删除时联动取消订阅的门控改用 `require_steamworks_ready()`：先校验集成开关与 feature 支持，再只读探测 Steam 进程；未运行明确报 `Steamworks 未就绪：Steam 客户端未运行，请先启动 Steam 客户端`；运行中但未就绪则先做一次子进程探测再判定，不再依赖先前是否调用过 `POST /api/steam/ensure`。
- `POST /api/steam/ensure`：Steam 未运行时拉起并轮询，随后最多 3 次子进程探测；Steam 已在运行时不再禁用该入口，可直接重新探测（`200 { started, steam_running }`）。

## Steamworks 桌面构建与分发（Windows）

- Windows 桌面壳在 `apps/desktop/src-tauri/Cargo.toml` 通过 `cfg(target_os = "windows")` 目标依赖启用 `riman-server` 的 `steamworks` feature，**Windows 桌面发行包默认编译 Steamworks**；Linux / macOS 不启用（CLI 仍用 `cargo build -p riman-cli --features steamworks` 可选启用）。这是对 ADR 0005 D4 / ADR 0018 I3「默认发行包无 feature」的 Windows 桌面修订（ADR 0024 D7）。
- 桌面壳 `main()` 在初始化 Tauri 前识别隐藏子命令 `riman.exe steamworks-worker <action> [pfid...]`，调用 `riman_server::run_steamworks_worker` 并以其退出码退出；因此 `worker::spawn_worker` 用 `current_exe()` 启动的一次性 Steamworks 子进程在桌面壳下无需 `RIMAN_STEAMWORKS_WORKER`（CLI 保持同名隐藏子命令）。
- 运行库 `packaging/windows/steam_api64.dll`（来自 `steamworks-sys 0.13.0` win64 redistributable，317,080 B）随仓库分发：
  - `apps/desktop/src-tauri/build.rs` 在 Windows 目标构建时把 DLL 复制到 Cargo profile 产物目录（与 exe 同目录；目标文件内容一致时跳过，避免 dev 期间运行中进程锁文件产生警告）；`crates/cli/build.rs` 在启用 `steamworks` feature 且目标为 Windows 时做同样复制；
  - `apps/desktop/src-tauri/tauri.windows.conf.json` 的 `bundle.resources` 把 `packaging/windows/steam_api64.dll` 映射为 `steam_api64.dll`，随 NSIS 安装到 exe 同目录；
  - `scripts/package.mjs` 的便携 zip 拷贝清单包含 `steam_api64.dll`；体积仍受 H1 25 MB 判定约束。
- 真实验证（2026-12-17，Windows）：`cargo check --release --manifest-path apps/desktop/src-tauri/Cargo.toml` 通过并在 `release/` 生成 DLL；`cargo build -p riman-cli --features steamworks` 后 `riman.exe steamworks-worker probe` 返回 `RIMAN_STEAMWORKS_RESULT {"ok":true,"detail":{}}`（退出码 0，依赖 DLL 成功加载与 Steam 客户端运行）。

## 前端契约

- 底部状态栏（`StatusBar.svelte`）经 `toolsStatus` store 每 10 秒及页面重新可见时刷新 `GET /api/tools/status`，并展示三个状态项：Steam 客户端（运行 / 未运行 + 集成与 Steamworks 状态）、SteamCMD（可用 / 托管安装 / 不可用）、TODDS（可用 / 不可用）。
- `IntegrationsPanel.svelte` 的 SteamCMD 卡片：可用 / 托管状态、`steamcmd_path` 输入与保存、`download_proxy` / `steamcmd_download_url` 两个输入与「保存下载设置」（前端同口径校验，错误提示不显值）、`steamcmd_validate_downloads` / `steamcmd_delete_before_update` 开关、安装 / 重新安装按钮（托管安装重装前二次确认）。
- Steam 卡片：运行中且 Steamworks 未就绪时按钮显示「重新检测 Steam 集成」；检查行后新增 Steam API key 密码输入框、保存按钮与提示（留空清除；保存后清空输入并刷新 Steam 状态；错误不回显 key）。`metadata=false` 时显示三步引导（获取 key → 粘贴保存 → 可选从旧版导入），并提供「获取 API Key」外链（打开 `https://steamcommunity.com/dev/apikey`，新窗口 `noopener noreferrer`）与「从旧版导入」按钮（调用 `POST /api/steam/apikey/import-legacy`，成功 / 保存后刷新 Steam 状态与共享 store；未找到时给出 info 提示）。
- TODDS 卡片：`todds_path` 路径输入与保存、路径旁「打开文件夹」按钮（不随设置只读禁用）、`todds_preset` 下拉（`optimized` / `custom`）、`todds_custom_command` 输入与保存、四个开关（`todds_active_mods_target` / `todds_dry_run` / `todds_overwrite` / `auto_delete_orphaned_dds`），保存后刷新 `GET /api/todds/status` 与设置摘要；状态 caps 显示可用性、托管安装与 `已安装 v{version}`；未托管显示「安装 TODDS」，托管后显示「更新 TODDS」（点击先二次确认，更新 / 重装走 `reinstall=true`）与「检查更新」按钮（结果提示发现新版本或已是最新）；安装任务轮询到终态后刷新 TODDS 状态、版本与 `toolsStatus`；不可用提示指向路径设置 / 安装 / `RIMAN_TODDS` / 自动识别而不只提 CLI。
- 未检测到 SteamCMD / Steam API key / 合集不可用时提示对应配置入口（`steamcmd.hint`、`steam.apikey.hint` 等），不再只提示 `--steamcmd` / `RIMAN_STEAMCMD` 注入。
- 订阅门控提示按原因区分（`integrations.steam.subscribe.*`）：未开启集成、构建不支持 Steamworks、Steam 客户端未运行、集成尚未就绪；打开模组操作菜单 / 详情抽屉 / 相关弹窗时按需调用 `steamStatus.refreshIfNeeded()`，失败时提示对应原因而非固定文案。
- 共享 store：`steamStatus` 维护 `canSubscribe`、`subscriptionHint`、`refreshIfNeeded()`；`toolsStatus` 去重并发加载。

## 测试落点

- 集成层单测：`crates/integrations/src/steam/install.rs`（zip 安装、旧安装保留、zip slip / tar 路径校验、URL 校验与已安装拒绝、`self_update_args`、子进程退出码 / 取消 / 错误不含路径）、`crates/integrations/src/todds_install.rs`（平台资产名选择、zip 越界 / 缺可执行文件 / 旧安装保留、已安装与非 http 地址拒绝）、`crates/integrations/src/http/client.rs`（`download_to_file_with_progress` 起点 `(0, Some(len))`、终点 `(len, Some(len))` 与单调递增）。
- HTTP E2E：`crates/server/tests/api_e2e.rs`（`steam_status_*`、`steam_apikey_import_legacy_copies_valid_key_and_refreshes_metadata`、`steam_apikey_import_legacy_reports_false_when_key_missing_or_invalid`、`steam_subscription_gate_auto_probes_when_steam_already_running`、`steamcmd_install_*`（含 `steamcmd_install_runs_self_update_and_ignores_its_failure`、`steamcmd_install_cancelled_during_self_update_marks_task_cancelled`）、`tools_status_reports_steam_steamcmd_and_todds_availability`、`tools_status_autodetects_instance_steamcmd_and_todds_and_persists_tool_settings`、`todds_open_folder_resolves_configured_exe_and_falls_back_to_managed_dir`、`todds_install_update_check_and_failure_from_stub_release`）。
- 设置解析单测：`crates/server/src/settings.rs`（`steamcmd_external_fields_parse_and_apply`、`todds_and_steam_apikey_fields_parse_and_apply`）。
- 前端：`apps/desktop/src/lib/dev/mockApi.test.ts`、`apps/desktop/src/lib/api.test.ts`（含 `importLegacySteamApiKey` 路径与空 body 断言）与 `make ui`（`svelte-check --fail-on-warnings`、`vite build`、`vitest run`）。