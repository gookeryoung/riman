# S0013 应用更新下载与安装交接契约

规格编号：S0013
来源代码：`crates/core/src/paths.rs`、`crates/integrations/src/update.rs`、`crates/server/src/app_update.rs`、`crates/server/src/state.rs`、`crates/server/src/lib.rs`、`apps/desktop/src-tauri/src/main.rs`、`apps/desktop/src-tauri/src/app_update.rs`、`apps/desktop/src/components/IntegrationsPanel.svelte`、`apps/desktop/src/lib/runtime.ts`、`apps/desktop/src/lib/types.ts`
最后核对：2026-12-18（更名 riman 后更新源沿用既有外部仓库 `RimSort/RimSort`，见 ADR 0033 边界）
相关 ADR：ADR 0006、ADR 0012、ADR 0027、ADR 0033
相关约束：H1、H4、H5、H6、H12、H14、H19

`POST /api/github/update/download` 把 riman 最新稳定版安装包下载到 `<RIMAN_HOME>/cache/updates/` 并做 sha256 校验；桌面壳通过原生命令 `install_app_update` 把已校验安装包交给 Windows 安装器或替换当前 Linux AppImage。端点受 token 保护，位于 `ready_only` 路由，沿用 S0006 的 `{ code, message, details }` 错误体。

## 下载端点

- 请求：`POST /api/github/update/download`，无 body（传 `{}` 亦可）；不接受版本号、URL、资产名或路径参数。
- 门控顺序：设置 `github_update_check_enabled = false` → `400 invalid_request`；已有未终态 `app-update` 任务 → `409 conflict`；成功 `202 + { "task_id": "task-000001" }`，任务 `kind = "app-update"`。设置读取失败 `500 internal_error`。
- 任务开始清空内存 prepared 状态与 `<root>/cache/updates/` 内的旧文件。
- 下载流程：`GET /repos/RimSort/RimSort/releases/latest` → 仅稳定版（`prerelease=false`、`draft=false`）且 tag 比当前版本新 → `select_asset` 选当前平台资产 → 安装器类型必须是 `windows-exe` / `windows-msi` / `appimage` → 必须有 `sha256:` digest → 大小 ≤ `MAX_APP_UPDATE_BYTES`（104857600）→ 下载到 `<asset_name>.part` → sha256 通过后替换为 `<asset_name>`。
- 阶段进度：`running` 时 `progress = 2`（获取最新版本）/ `20`（下载安装包）/ `80`（校验安装包），终态 `100`；任务 `message` 不出现本机路径。
- 成功终态 `succeeded`，`detail = { "asset_name": string, "installer": "windows-exe" | "windows-msi" | "appimage", "sha256": "<64 hex>" }`；同时 `AppState.prepared_update` 保存该文件。
- 失败终态 `failed`，`detail = { "code": string }`，`message` 为固定中文；`code` 取：
  - `update.no_update`：当前已是最新版本；
  - `update.no_asset`：没有匹配当前平台的资产；
  - `update.unsupported_installer`：选中资产不是受支持的安装器；
  - `update.missing_digest`：release 资产缺 sha256 digest；
  - `update.too_large`：资产声明或落盘大小超过 100 MiB；
  - `update.checksum_mismatch`：sha256 不匹配；
  - `update.io`：缓存写入 / 清理 / 重命名失败；
  - `github.*`：查询 release 或下载失败（沿用 `GitHubError::code()`），`message` 为固定中文，不含原始错误文本。
- 取消：`POST /api/tasks/{id}/cancel` 置任务 `cancelled`（消息 `已取消`）；下载客户端分片取消，`.part` 被删除，不设置 prepared。
- 缓存清理：失败 / 取消后同时删除 `.part` 与同名旧最终文件，不留不可信安装包；成功文件保留至桌面壳消费或下一次下载任务开始。

## 桌面壳原生命令

- 前端桥（`window.__RIMAN__`）：`installAppUpdate: () => window.__TAURI_INTERNALS__.invoke('install_app_update')`；无参数。
- 命令只读取 `AppState` 中的 `PreparedUpdate` 副本并确认文件存在；最终成功后清空 prepared。成功返回 `"installer_started"` 或 `"appimage_replaced"`；失败返回固定中文：
  - `尚未下载更新包或已安装，请重新下载`（无 prepared）；
  - `更新包文件不存在，请重新下载`（文件已被删除）；
  - `当前安装包不支持自动安装`（`deb` / `zip` / `dmg` / `unknown`）；
  - `无法定位当前 AppImage 文件，请手动安装`（Linux 无 `$APPIMAGE` 或目标不存在）；
  - `启动安装程序失败` / `替换 AppImage 失败`。
- Windows：`.exe` 直接交互式启动；`.msi` 启动 `msiexec /i <path>`；不传静默参数；安装包保留给安装器。
- Linux：目标为 `$APPIMAGE`；流程为复制 prepared → `<AppImage>.new` → 权限 `0755` → `AppImage → <AppImage>.bak` → `.new → AppImage`；第二步 rename 失败时把 `.bak` 恢复为 `AppImage` 并删除 `.new`。替换成功后不立刻拉起新进程，由用户重新启动；应用下次启动时删除残留 `<AppImage>.bak`。
- 成功后约 1.5 s，壳执行与关窗相同的 `Shell::stop` 收尾流程并退出；失败不退出、不消费 prepared。

## 前端契约

- `IntegrationsPanel.svelte` 的 GitHub 卡片：`updateResult.available = true` 时提供「下载并安装更新」按钮。
  - `nativeInstallAppUpdate()` 不存在（浏览器 / mock）时按钮禁用并显示「自动安装仅在桌面应用可用」；`!github.update_check_enabled`、有忙任务或下载任务未终态时禁用。
  - 点击调用 `downloadGithubUpdate()`（`POST /api/github/update/download`）→ 每 800 ms 轮询 `GET /api/tasks`，用 `task.message` 显示阶段；`succeeded` 后调用原生安装，提示 `安装程序已启动，应用即将退出`（Windows）或 `更新已替换，应用即将退出，请重新启动`（AppImage）；`failed` 行内错误 + toast 任务消息；`cancelled` toast `已取消下载更新`。
  - 轮询在组件销毁时停止；任务未出现在列表时继续轮询，列表请求失败时停止并恢复按钮。
- 类型（`types.ts`）：`AppUpdateInstaller = "windows-exe" | "windows-msi" | "appimage"`、`AppUpdateDetail`（成功 / 失败并集）、`AppUpdateInstallOutcome = "installer_started" | "appimage_replaced"`；`TaskDetail` 并入 `AppUpdateDetail`。`runtime.ts` 增加 `InstallAppUpdateFn` / `nativeInstallAppUpdate`。
- `api.ts` 增加 `downloadGithubUpdate(): Promise<TaskRef>`；`mockApi.ts` 返回一个立即 `succeeded` 的演示 `app-update` 任务（`detail = { asset_name: "riman-demo.AppImage", installer: "appimage", sha256: "00" }`），不执行真实安装。
- i18n：`task.kind.app-update` 中文「应用更新」/ 英文「App update」；`integrations.github.update.*` 新增下载 / 下载中 / 任务消息 / 安装提示 / 取消 / 自动安装不可用 / 原生桥缺失文案（zh、en 同步）。
## 更新前备份（ADR 0030 P1）

`enable_backup_before_update = true`（默认）时，下载并校验更新包成功、任务标 `succeeded` 前，把现有 `settings.json` 与 `ui-prefs.json`（若存在）复制到 `backups/app_update/<unix_millis>/`；源文件只读不改，备份失败仅记录告警、不阻断桌面壳安装交接。见 S0017 §1。
