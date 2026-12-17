# ADR 0029: GitHub Release 模组 P1 增强（自动更新、转换 Git、缓存持久化）

Status: Implemented（2026-12-17，P0 已落地，提交 f489103）
Date: 2026-12-17
Related: ADR 0028（GitHub Release 模组生命周期 P1）、ADR 0012（对齐路线 P4）、ADR 0022（Git 更新与 ZIP 安装）；S0014、S0002
相关约束：H4、H5、H6、H12、H14、H18、H19

## 背景

ADR 0028 的 P0 已落地安装 / 跟踪 / 检查 / 版本切换闭环，但 P1 仍缺三项用户可见能力：

- `github_mods.auto_update` 只持久化开关，检查更新后不会执行安装；
- 没有「转换为普通 Git 跟踪」，用户无法把 Release ZIP 安装的模组退出 Release 生命周期；
- Release 列表缓存只在 `AppState` 内存中，重启后需要重新查询才能展示最新版本 / Release notes / 版本下拉。

三项分别涉及新的 HTTP 端点、持久化缓存文件与任务动作，按 `AGENTS.md` §3 为 S2；在 ADR 0028 D1 已批准 P1 范围的基础上，由本 ADR 固化具体契约。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 自动更新执行边界 | `POST /api/github/mods/check` 保持只读（只刷新 Release 缓存，不修改模组目录与跟踪行）。前端在手动检查返回后筛选 `auto_update && installed && has_update && latest_version` 的项，按列表顺序逐个调用现有 `POST /api/github/mods/{id}/switch`（`version = latest_version`；多个自定义 ZIP 资产取该 Release 首个，与现有切换默认一致），每个任务按 400 ms 轮询到终态，失败不阻断后续项；全部结束后汇总 toast 并刷新列表。不做后台定时检查 | 保持检查端点无副作用易测；复用已有切换任务的互斥、备份回滚与令牌解析；与 Python 原版检查后自动排队的行为对齐，但不引入常驻调度器与设置接线 | 在 `check` 处理器内直接启动更新任务（检查变写操作、同步请求语义混乱）；服务端新增自动更新队列与启动定时器（需要新生命周期/配置字段，超出 P1）；仅返回候选由用户逐个点切换（未实现自动更新） | `apps/desktop/src/components/tools/GitHubModsDialog.svelte` |
| D2 | 转换为 Git 跟踪 | 新增受保护端点 `POST /api/github/mods/{id}/convert-to-git`（无 body），校验顺序：只读 `409` → 未知 id `404` → 读取设置失败 `400` → 跟踪行目录不是当前实例 `local_folder` 直接子目录 `409` → 模组安装 / 更新任务互斥 `409`；成功 `202 + { task_id }`，任务 `kind = "github-mod"`、动作 `ConvertToGit`。`installed_asset_name` 非空时按 `HEAD` 浅克隆默认分支最新提交并原子替换目标目录；已是 HEAD 克隆时只删跟踪行不改文件。成功后删除 `github_mods` 行，模组留在普通 Git 模组列表；失败保持固定错误码与路径脱敏 | 与安装 / 切换一致复用 `github-mod` 任务互斥、临时目录校验、`.rimsort_backup` 回滚与凭据解析；无需新增任务 kind；Python 原版也是发布版重克隆 HEAD、已是 HEAD 只移除跟踪行 | 同步执行克隆（长任务阻塞 HTTP、无进度/取消）；总是重克隆 HEAD（已是 Git 的模组白白替换目录）；新增 `convert-git` 任务 kind（互斥表膨胀且与安装任务并发写同一目录） | `crates/server/src/github_mods.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/lib/api.ts` |
| D3 | Release 列表持久化缓存 | 写入 `<RIMSORT_HOME>/cache/github-releases.json`（`Paths::github_releases_cache_file()`），格式 `{ "schema_version": 1, "entries": { "<owner/repo>": [Release...] } }`。`AppState` 启动加载；缺失 / 解析失败 / 版本不符记日志降级为空；检查、安装、切换取得 Releases 后更新内存并串行落盘（先写 `.json.tmp` 再 rename），落盘失败只记日志不影响请求。缓存不含 token 或本机模组路径；`cache/` 不参与 full 迁移 | 重启后列表立即有最新版本 / Release notes / 版本选项，避免重复请求；缓存目录与 ADR 0014、ADR 0027 一致，不污染 `aux.db` 与设置迁移；原子替换避免半截 JSON | 把缓存塞进 `aux.db` 新表（多一份 schema 与迁移面，Python 侧无对应表）；只在 `settings.json` 存（污染配置 schema）；落盘失败让检查失败（缓存是加速而非真值）；写入无锁并发导致旧快照覆盖新快照 | `crates/core/src/paths.rs`、`crates/server/src/state.rs`、`crates/integrations/src/github/mod.rs` |
| D4 | 前端交互与文案 | 跟踪行新增「转为 Git 跟踪」按钮：点击先 `window.confirm` 说明发布版会重克隆并替换目录；调用 `convertGithubMod(id)` 后轮询任务，成功 toast 并刷新模组列表与 bootstrap；失败行内错误 + toast；只读 / 忙碌时禁用。`检查更新` 完成后按 D1 自动更新并提示「已自动更新 N 个模组」或「完成 X 个，失败 Y 个」。`mockApi` 转换移除跟踪项并返回成功演示任务；`types.ts` / `api.ts` / `i18n`（zh、en）同步 | 转换会替换用户模组目录，必须先确认；与现有批量刷新的交互模式一致；mock 保持契约可离线验证 | 直接执行无确认（数据被替换且不可撤销）；把转换放下拉菜单隐藏入口；失败只弹 toast 不留在行内（用户看不到具体原因） | `apps/desktop/src/components/tools/GitHubModsDialog.svelte`、`apps/desktop/src/lib/{api.ts,types.ts,dev/mockApi.ts,i18n/zh.ts,i18n/en.ts}` |
| D5 | 安全与测试 | 缓存、任务 `detail` 与响应不含 `mod_path` / `local_folder` / token；任务失败文案仍为固定中文 + 稳定错误码；自动化测试全部走回环 stub 与临时 `RIMSORT_HOME`，覆盖缓存重启读取、转换为 Git（HEAD 只删跟踪行与本地仓库重克隆两条路径）、mock / API 契约 | 满足 H12 / H14 / H19；本地仓库（`file://`）单测可在不联网情况下覆盖重克隆分支 | 用真实 GitHub 克隆做自动化测试（H14 / H19 禁止且受本机网络限制）；把缓存内容或绝对路径放进任务 detail 便于调试（泄路径） | `crates/server/tests/api_e2e.rs`、`crates/server/src/github_mods.rs`（单测）、`apps/desktop/src/lib/{api.test.ts,dev/mockApi.test.ts}` |

## 不变量

- **I1 检查不改模组**：`POST /api/github/mods/check` 只更新 Release 缓存，不写 `github_mods`、不替换模组目录；自动更新只通过后续 `switch` 任务发生。
- **I2 转换前校验范围**：`convert-to-git` 只允许操作当前实例 `local_folder` 的直接子目录；任务互斥与安装 / 切换共享 `github-mod` / `git-install` / `zip-install`。
- **I3 重克隆失败不改跟踪**：发布版转换在临时目录克隆并校验通过后才替换目标并删除 `github_mods` 行；克隆 / 校验 / 替换失败时原目录与跟踪行保持不变，已是 HEAD 的转换只删除跟踪行且绝不改文件。
- **I4 缓存可丢且脱敏**：缓存缺失、损坏或写入失败不影响接口正确性（最多降级为无缓存）；缓存与任何响应 / 任务 / 错误均不含 token、本机模组路径或临时目录路径。
- **I5 转换后退出 Release 生命周期**：成功转换后该模组不再出现在 `/api/github/mods` 列表中，也不能再按 Release 版本切换，直至重新安装 Release 版。

## 方案

### 数据模型 / 持久化

- `cache/github-releases.json`：`schema_version` + `entries: BTreeMap<owner_repo, Vec<Release>>`；`Release` / `ReleaseAsset` 在 integrations 中派生 `Serialize`。
- `AppState` 新增 `Tokio::sync::Mutex` 串行化落盘；`set_github_releases` 改为异步，先更新内存快照再 `spawn_blocking` 写临时文件 + rename；写入失败仅 `tracing::warn!`。
- 启动加载时忽略不存在 / 无法解析 / 版本不符的缓存；不修改 `settings.json` 与 `aux.db` schema。

### HTTP 端点

- 新增 `POST /api/github/mods/{id}/convert-to-git`（见 D2），其余端点契约保持不变；`check` 仍返回 `200 { items }`。

### 任务

- `ModTaskAction` 新增 `ConvertToGit { reclone: bool }`：
  - `reclone = true`：走现有 HEAD 浅克隆 → 临时目录校验 → 原子替换（`allow_replace = true`）→ 删除 `github_mods` 行 → 重扫 / 推送 `mods_changed` / 清理 TODDS 转换标记；
  - `reclone = false`：仅删除 `github_mods` 行，不改文件；
  - 成功消息 `已将 <repo> 转换为 Git 跟踪`，`detail` 沿用 `{ id, owner_repo, version, asset_name: null }`。

### 前端

- `GitHubModsDialog` 的 `check()` 增加自动更新循环（D1）；每行新增转换按钮与确认（D4）；忙碌禁用条件包含转换中状态；所有文案 zh / en 同步。
- `api.ts` 增加 `convertGithubMod(id)`；`mockApi.ts` 实现内存转换；`api.test.ts` / `mockApi.test.ts` 补契约。

### 兼容与迁移

- 无 `settings.json` / `aux.db` schema 变更；新增 `cache/github-releases.json` 为可丢弃缓存，不参与 full 迁移，旧版本忽略即可。
- `convert-to-git` 是新增可选能力，不改变已有安装 / 切换 / 检查返回字段。

### 边界与例外

- 自动更新仅在用户触发检查更新后执行，不做后台定时检查；多 ZIP 资产自动更新取 Release 首个自定义 ZIP（与 UI 默认一致）。
- 转换是不可逆操作（不提供反向转换），已有 HEAD 克隆只移除跟踪行；转换后模组按普通 Git 模组规则检查和更新。
- Release 缓存仅缓存 GitHub API 的 Release 列表，不缓存 token 或下载内容。

## 测试清单

- 领域 / 集成单测：`github_mods` 单测覆盖本地仓库 HEAD 安装后转换重克隆（跟踪行清空、目录仍为 Git 且内容来自 HEAD、detail 字段正确）。
- HTTP E2E：`api_e2e.rs` 覆盖检查后 Release 缓存重启可读、转换为 Git（已是 HEAD 只删跟踪行、未知 id 404、响应不含路径）。
- 前端：`api.test.ts` 增加 `convert-to-git` 请求契约；`mockApi.test.ts` 增加转换成功与 404；`npm test -- --run`、`make ui`。
- 手动验证：Vite mock 下检查更新触发自动更新与转换 Git 按钮确认流程。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | Release 缓存持久化、`convert-to-git` 端点与任务、前端自动更新与转换按钮、mock / i18n / 测试、S0014 契约 | 中（写缓存文件与替换模组目录；靠原子 rename、临时目录校验、互斥任务与回环测试收敛） |

## 后果

- **正向**：重启后仍能立即看到 Release 信息；勾选自动更新的模组在检查后可自动升级；用户可退出 Release 生命周期转为普通 Git 模组。
- **负向**：多一个缓存文件与落盘失败日志；转换会重新克隆 HEAD（发布版模组短暂占用网络与磁盘）；前端检查后的自动更新会逐项串行执行，耗时随条目增加。
- **风险与缓解**：缓存损坏可忽略并重建；转换失败保留原目录与跟踪行；所有路径与 token 不进响应 / 任务 / 缓存。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/paths.rs`、`crates/integrations/src/github/mod.rs`、`crates/server/src/state.rs`、`crates/server/src/github_mods.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/tools/GitHubModsDialog.svelte`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` | `crates/server/src/github_mods.rs`（`head_install_clones_local_repo_and_tracks_head` 含转换重克隆）、`crates/server/tests/api_e2e.rs`（`github_mods_install_check_switch_patch_and_delete` 缓存重启、`github_mods_convert_to_git_removes_tracking_row_without_reclone_for_head`）、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`；`make check`、`make ui`、`npm test -- --run` 全绿 | f489103 |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented，P0 已落地并提交 `f489103`；真实 GitHub 在线冒烟仍按 ADR 0028 P1 待有网络 / 凭据环境完成。
- 已完成：Release 缓存持久化、`convert-to-git` 端点与任务、前端自动更新与转换按钮、mock / i18n / 测试与 S0014 契约；`make check`、`make ui`、`npm test -- --run` 与文档门禁全绿。
- 下一步：在具备直连 GitHub 资产下载与 token 的环境完成发布前真实在线冒烟，之后同步 ADR 0028 P1 与 ADR 0012 P4 为「已落地」。
- 已知坑：`POST /api/github/mods/check` 保持只读，自动更新在前端检查后串行调用 `switch`；`ConvertToGit` 对发布版走 `HEAD` 克隆（E2E 用已 HEAD 跟踪行验证不重克隆，单测用本地 `file://` 仓库验证重克隆）。