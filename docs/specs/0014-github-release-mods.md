# S0014 GitHub Release 模组生命周期契约

规格编号：S0014
来源代码：`crates/core/src/aux_db/mod.rs`、`crates/integrations/src/github/mod.rs`、`crates/integrations/src/github/mods.rs`、`crates/server/src/github_mods.rs`、`crates/server/src/state.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/tools/GitHubModsDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`
最后核对：2026-12-17
相关 ADR：ADR 0006、ADR 0012、ADR 0022、ADR 0028
相关约束：H1、H4、H5、H6、H12、H14、H18、H19

GitHub Release 模组以 `aux.db` 的 `github_mods` 表为跟踪记录：安装 / 切换先通过 GitHub Releases 选出自定义 `.zip` 资产或 `HEAD` 浅克隆，在临时目录完成校验后再替换 `local_folder/<repo>` 并写跟踪行。端点受 token 保护，位于 `ready_only` 路由，错误体沿用 `{ code, message, details }`。Release 列表缓存持久化在 `<RIMSORT_HOME>/cache/github-releases.json`（ADR 0028 P1 / ADR 0029）。

## 跟踪表（`aux.db`）

`crates/core/src/aux_db/mod.rs` 在打开数据库时执行 `CREATE TABLE IF NOT EXISTS`，列与 Python 原版一致：

```sql
CREATE TABLE IF NOT EXISTS github_mods (
    id INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT,
    owner_repo VARCHAR NOT NULL,
    mod_path VARCHAR NOT NULL,
    installed_version VARCHAR NOT NULL,
    installed_asset_name VARCHAR,
    installed_commit_sha VARCHAR,
    auto_update BOOLEAN NOT NULL DEFAULT 0,
    created_at DATETIME,
    updated_at DATETIME,
    UNIQUE (owner_repo, mod_path),
    FOREIGN KEY(mod_path) REFERENCES auxiliary_metadata(path)
);
```

- 路径：`<RIMSORT_HOME>/dbs/aux.db`；仅新增表，不改既有表与行。
- Rust 模型 `GitHubModEntry`（`core` 导出）：`id`、`owner_repo`、`mod_path`、`installed_version`、`installed_asset_name: Option<String>`、`installed_commit_sha: Option<String>`、`auto_update: bool`、`created_at: Option<String>`、`updated_at: Option<String>`；布尔兼容 `0/1` 与 `'true'/'false'` 文本。
- `AuxStore` 方法：`github_mods()`、`github_mod_by_path(path)`、`upsert_github_mod(owner_repo, mod_path, installed_version, asset_name, commit_sha)`（按 `(owner_repo, mod_path)` 写入或更新，保留已有 `auto_update` 与 `created_at`，刷新 `updated_at`）、`set_github_mod_auto_update(path, bool)`、`delete_github_mod_by_path(path)`。
- 删除联动：`AuxStore::delete` 先删 `github_mods` 中同 `mod_path` 的行，再删主行，避免外键阻塞；`POST /api/mods/delete` 仅在 `aux_db_time_limit == 0` 删除 aux 行时走到该路径，删除失败时跟踪行保留。

## Release 缓存（`cache/github-releases.json`）

- 路径：`<RIMSORT_HOME>/cache/github-releases.json`（`Paths::github_releases_cache_file()`），位于 `cache/`，full 迁移不复制。
- 格式：`{ "schema_version": 1, "entries": { "<owner/repo>": [Release...] } }`，`Release` 字段与 GitHub API 返回值一致；不保存 token、本机模组路径或临时目录路径。
- 加载：`AppState` 启动时读取；文件不存在、无法解析或 `schema_version` 不为 `1` 时记日志并降级为空缓存，不阻断启动。
- 写入：`POST /api/github/mods/check`、安装 / 切换任务成功取得 Releases 后更新内存缓存并串行落盘（写临时文件后 rename）；落盘失败只记日志，不影响当前请求结果。`GET /api/github/mods` 在重启后可直接读取缓存中的 `latest_version` / `has_update` / `releases` / `release_notes`。

## 仓库 / 版本 / 资产解析

`crates/integrations/src/github/mods.rs`：

- `parse_github_repo(input) -> Option<GitHubRepoRef>`：仅接受 `github.com` / `www.github.com` 的 `owner/repo`；支持 `https://`、`http://`、`.git` 后缀、`/tree/...` 与 `git@github.com:`；返回 `owner`、`repo`、`repo_name`、`owner_repo`、`clone_url`。其它 host 或缺失 owner/repo 为 `None`。
- `is_custom_zip_asset(name)`：名称以 `.zip` 结尾（不区分大小写）且不以 `source code` 开头（不区分大小写）。
- `latest_stable_release(releases)`：在非 `prerelease` 且非 `draft` 的 Release 中按 `published_at` 降序取第一个；若无稳定版则回退列表首个；空列表返回 `None`。
- `find_release(releases, tag)`：`tag_name` 精确匹配，不做 v 前缀或模糊匹配。
- `select_zip_asset(release, requested?)`：在自定义 ZIP 资产中筛选；未指定时 0 个 → `NoAsset`，多个 → `Multiple { count }`，恰好 1 个自动选中；指定 `asset` 时按名称精确匹配，缺失 → `NotFound`。
- `has_update(releases, installed_version)`：无 Release 返回 `false`；`installed_version == "HEAD"` 或当前列表中找不到已装 tag 返回 `true`；否则取最新稳定版与已装 Release：两者都有非空 `published_at` 时按 ISO 字符串比较 `latest > installed`，否则回退为 tag 不相等。
- `MAX_RELEASE_ZIP_BYTES = 64 MiB`：声明大小超过上限在解析阶段报 `github_mod.too_large`；实际下载使用 `GitHubClient::download_limited` 流式计数，超限返回 `GitHubError::TooLarge`（HTTP 映射 `github.too_large`）。
- `backup_path_for(target)`：`<target>.rimsort_backup`；`swap_mod_directory(staged, target)`：已有目标先移到备份，再把临时目录 rename 到目标；任一步失败恢复备份并清理半成品。临时目录位于 `local_folder/.rimsort-github-*`，任务结束由 RAII 清理。

## HTTP 端点

`{id}` 一律为模组的 `path_hash`（与 S0001 §9 一致）；响应、任务消息与错误均不包含 `mod_path` / `local_folder` 绝对路径。

### `GET /api/github/mods`

- 返回 `200 { "items": [GitHubModItem] }`，按 `github_mods` 查询顺序（`id` 升序）。
- `GitHubModItem` 字段：
  - `id`（`path_hash`）、`name`（当前扫描模组名；缺失时回退 `repo` 名）、`owner_repo`；
  - `installed_version`、`installed_asset_name`、`installed_commit_sha`、`auto_update`；
  - `installed`：当前扫描是否仍存在该模组；
  - `latest_version`：内存 Release 缓存的最新稳定版 tag，无缓存或空为 `null`；
  - `has_update`：按缓存 Release 与已装版本比较，无缓存为 `false`；
  - `release_notes`：最新稳定版正文去首尾空白后截断到 200 字符（超出加 `…`），无则 `null`；
  - `releases`：`[{ tag, name, published_at, prerelease, notes, assets: [{ name, size }] }]`（缓存为空数组）；
  - `check_error`：仅检查失败时出现，值为稳定错误码。

### `POST /api/github/mods/check`

- 请求体 `{ "ids"?: ["<path_hash>"] }`，`deny_unknown_fields`；缺省或空数组 = 全部跟踪项；`null` / 重复 id 去重后按首次出现处理。
- 校验：`ids` 含空白串或不在跟踪列表 → `400 invalid_request`；未知 id 不发起外部请求。
- 行为：按所选跟踪项涉及的仓库去重后依次请求 `GET /repos/{owner}/{repo}/releases?per_page=30`；成功写入 `AppState.github_releases` 内存缓存与 `cache/github-releases.json`（键 `owner_repo`）；单个仓库失败只记录 `check_error = GitHubError::code()`，不使整个请求失败，且不影响同次其它仓库。检查端点本身不安装模组、不修改跟踪行。
- 返回 `200 { "items": [GitHubModItem] }`：始终返回**全部**跟踪项（未选中的沿用既有缓存与无 `check_error`）；若单项仓库失败但此前有该仓库缓存，仍返回旧缓存版本信息并带 `check_error`。

### `PATCH /api/github/mods/{id}`

- 请求体 `{ "auto_update": bool }`，`deny_unknown_fields`（缺失 / 额外字段 / 类型错误为 400 / 422 反序列化错误）。
- 行为：按 `{id}` 查找跟踪行并更新 `auto_update`；不要求设置可写（与其它 aux 编辑一致）。
- 返回 `200 { "item": GitHubModItem }`；未知 id → `404 not_found`；aux 读写失败 → `500 internal`。
- P0 只持久化开关；P1 由前端在检查返回后按 `auto_update && installed && has_update && latest_version` 筛选并逐个调用 `switch` 端点执行自动更新；服务端 `check` 仍保持只读（不直接修改模组）。不做后台定时检查。

### `POST /api/github/mods/install`

- 请求体 `{ "url": string, "version"?: string, "asset"?: string, "overwrite"?: bool }`，`deny_unknown_fields`。
- 校验顺序：
  1. 设置只读 → `409 conflict`（消息前缀「设置处于只读模式：」）；
  2. `url` 不是合法 GitHub 仓库地址 → `400 invalid_request`；
  3. `version`：去空白后空 = 省略；去除空值后若含控制字符或长度 > 128 字符 → `400 invalid_request`；
  4. `asset`：去空白后空 = 省略；含控制字符、`/`、`\` 或长度 > 256 字符 → `400 invalid_request`；
  5. 读取实例设置与 GitHub 设置失败 → `400 invalid_request`；
  6. 目标 `local_folder/<repo>` 已存在且为非空目录 / 非目录，且 `overwrite != true` → `409 conflict`（消息「目标模组目录已存在或非空；如需替换请传 overwrite=true」）；
  7. 存在未终态的 `github-mod` / `git-install` / `zip-install` 任务 → `409 conflict`（消息「已有模组安装或更新任务进行中」）。
- 成功 `202 + { "task_id": "task-000001" }`，任务 `kind = "github-mod"`。
- 版本 / Release / 资产解析失败在任务内以 `failed` 终态返回（不改变 202 提交语义）。

### `POST /api/github/mods/{id}/switch`

- 请求体 `{ "version": string, "asset"?: string }`，`deny_unknown_fields`。
- 校验顺序：只读 `409` → `version` 去空白后不能为空且满足校验（`400`）→ `asset` 校验（`400`）→ 未知 `{id}` `404` → 读取设置失败 `400` → 跟踪行 `mod_path` 的父目录必须等于当前实例 `local_folder` 且为直接子目录，否则 `409 conflict`（消息「该 GitHub 模组不在当前实例的本地模组目录中，无法切换版本」）→ 任务互斥 `409`。
- 成功 `202 + { "task_id": "..." }`，任务 `kind = "github-mod"`；切换允许替换既有目标目录（相当于 `overwrite=true`）。

### `POST /api/github/mods/{id}/convert-to-git`

- 无请求体；校验顺序：只读 `409` → 未知 `{id}` `404` → 读取设置失败 `400` → 跟踪行 `mod_path` 的父目录必须等于当前实例 `local_folder` 且为直接子目录，否则 `409 conflict`（消息「该 GitHub 模组不在当前实例的本地模组目录中，无法转换为 Git 跟踪」）→ 任务互斥 `409`。
- 成功 `202 + { "task_id": "..." }`，任务 `kind = "github-mod"`，动作 `ConvertToGit`。
- 行为：若跟踪记录 `installed_asset_name` 非空（发布版 ZIP 安装），按 `HEAD` 浅克隆默认分支最新提交并原子替换目标目录；若 `installed_asset_name` 为空（已是 HEAD 克隆），不重克隆也不改文件。成功后删除该路径的 `github_mods` 跟踪行，模组保留在普通 Git 模组生命周期中；失败沿用 `github-mod` 固定错误码且不删除跟踪行。

## `github-mod` 任务

- 任务互斥 kinds：`["github-mod", "git-install", "zip-install"]`。
- 阶段与进度（`running`）：
  1. `10`「正在查询版本信息」；
  2. 解析来源：
     - 请求版本为 `HEAD`：直接走 HEAD 浅克隆，不查询 Releases；
     - 其它情况：查询 Releases 并写入内存缓存；显式 tag 走 `find_release`（无匹配失败 `github_mod.release_not_found`）；省略版本取 `latest_stable_release`，无任何 Release 时回退 HEAD 浅克隆；
     - ZIP 来源：选资产、检查声明大小与 URL scheme（仅 `http` / `https`），进度 `35`「正在下载 {资产名}」，`download_limited` 写入暂存目录；
     - HEAD 来源：进度 `45`「正在克隆仓库」，凭据只经现有 `resolve_github_token` 解析后交给 `install_from_git`（depth 1）。
  3. 进度 `70`「正在校验并安装模组」：在 `local_folder/.rimsort-github-*` 内解压 / 克隆并校验 `About/About.xml`（复用 `install_from_zip` / `install_from_git`），随后检查取消、在非覆盖模式再次检查目标冲突、`swap_mod_directory` 原子替换。
  4. 写入 / 更新 `github_mods` 行（保留 `auto_update`，HEAD 写入 `installed_commit_sha`，ZIP 写入 `installed_asset_name`，另一字段清空）；`ConvertToGit` 动作改为删除该路径的 `github_mods` 行（`reclone=false` 时不进入克隆与重扫）。
  5. 重扫当前实例；成功更新 state、推送 `mods_changed` 事件并清理 TODDS 转换标记；重扫失败仍标记任务成功并在消息后追加「（刷新模组列表失败）」。
- 成功终态：`status = "succeeded"`，`progress = 100`，消息 `已安装模组 <repo>（<version>）` / `已切换模组 <repo> 到 <version>` / `已将 <repo> 转换为 Git 跟踪`；`detail = { "id": "<path_hash>", "owner_repo": "owner/repo", "version": "<tag>|HEAD", "asset_name": "<name>|null" }`。
- 失败终态：`status = "failed"`，`message` 为固定中文，`detail = { "code": "<稳定错误码>" }`；`code` 取值：
  - `github.*`：查询 Releases / 下载失败（`github.unauthorized`、`github.forbidden`、`github.not_found`、`github.rate_limited`、`github.server`、`github.network`、`github.decode`、`github.validation`、`github.io`、`github.too_large`、`github.unexpected`、`github.cancelled`）；
  - `github_mod.release_not_found`：显式 tag 不存在；
  - `github_mod.no_asset`：所选 Release 没有自定义 ZIP 资产；
  - `github_mod.ambiguous_asset`：多个自定义 ZIP 但未指定 `asset`；
  - `github_mod.asset_not_found`：指定的 `asset` 不在该 Release 的自定义 ZIP 中；
  - `github_mod.asset_url`：资产下载 URL 非法或非 http(s)；
  - `github_mod.too_large`：资产声明或实际下载超过 64 MiB；
  - `github_mod.missing_about` / `github_mod.invalid_archive` / `github_mod.io` / `github_mod.install`：解压、zip-slip、克隆、校验、替换或跟踪库写入失败（Git 错误只取 `ErrorKind` 固定文案，不透传原始 stderr / 路径）；
  - `github_mod.conflict`：非覆盖安装时目标已存在（提交后竞态）；
  - `github_mod.internal`：后台任务异常。
- 取消：`POST /api/tasks/{id}/cancel` 后任务终态 `cancelled`，`message = "已取消"`；下载 / 克隆阶段通过 `CancelToken` 中断并清理临时目录；已替换目标后不再响应取消。

## 前端契约

- 入口：模组页工具菜单「GitHub 模组」打开 `GitHubModsDialog.svelte`（`ModsPage.svelte` 挂载；`Escape` 优先关闭）。
- 安装表单：仓库地址（必填，前端校验仅接受 `http(s)://(www.)github.com/owner/repo...`）、版本（可选，占位提示「留空 = 最新稳定版；HEAD = 最新提交；或填 tag」）、ZIP 资产名（可选）、「目标已存在时覆盖」复选框；提交调用 `installGithubMod` 后每 400 ms 轮询 `listTasks`，终态成功 toast 并重置表单，失败行内错误 + toast，`settings.readOnly` 时全部禁用。
- 跟踪列表：展示名称、仓库、已装版本、最新版本、`有更新` / `已是最新`、`目录不存在`、`check_error`、Release notes；每行 `auto_update` 开关调用 `setGithubModAutoUpdate`；版本下拉包含 `HEAD` + 缓存的 Release tag（若当前已装版本不在列表则补入），所选 Release 有多个 ZIP 资产时显示资产下拉并在切换请求中传 `asset`；切换调用 `switchGithubMod` 并轮询任务，成功后刷新模组列表 / bootstrap 并重载跟踪列表。
- 工具栏：`检查更新` 调用 `checkGithubMods()`（全部）并更新列表；若存在 `auto_update && installed && has_update && latest_version` 的条目，按列表顺序逐个调用 `switchGithubMod`（版本取 `latest_version`，多个 ZIP 资产取 Release 首个自定义 ZIP），每个任务按 400 ms 轮询至终态；结束后汇总 toast（全部成功 / 部分失败）并刷新模组列表。检查端点本身不做安装。
- 跟踪行操作：`转为 Git 跟踪` 按钮先 `window.confirm` 提示（发布版模组将重克隆最新提交并替换目录），调用 `convertGithubMod(id)` 后轮询任务，成功 toast 并刷新模组列表与 bootstrap；失败行内错误 + toast；只读 / 忙碌时禁用。`刷新` 重新调用 `listGithubMods()`。
- 类型（`types.ts`）：`GitHubReleaseAsset`、`GitHubReleaseOption`、`GitHubModItem`、`GitHubModsView`、`GitHubModView`、`GitHubModInstallRequest`、`GitHubModSwitchRequest`、`GitHubModTaskDetail`、`GitHubModTaskErrorDetail`（并入 `TaskDetail` union）。
- `api.ts` 新增：`downloadGithubUpdate` 之后的 `listGithubMods()`、`checkGithubMods(ids?)`（空 / 省略发 `{}`）、`setGithubModAutoUpdate(id, autoUpdate)`（`PATCH /api/github/mods/{encodeURIComponent(id)}`）、`installGithubMod(request)`、`switchGithubMod(id, request)`、`convertGithubMod(id)`（`POST /api/github/mods/{encodeURIComponent(id)}/convert-to-git`）。
- `mockApi.ts`：内存演示跟踪项（空列表起步）；安装生成 `github-mod` 成功演示任务，非法地址 400、已有同仓库未 overwrite 409；检查将首项最新版置为 `v2.0.0` 并标 `has_update`；开关 / 未知 id 404；切换按演示 Release 校验 tag（未知 tag 返回失败任务 `detail.code = "github_mod.release_not_found"`），HEAD 切换写入演示 commit 与 `asset_name = null`；转换移除跟踪项并返回成功演示任务（缺失 id 404）。
- i18n：`task.kind.github-mod`（中文「GitHub 模组」/ 英文「GitHub mod」）；`mods.github_mods.action` 与 `github.mods.*` 命名空间（zh / en 同步，含自动更新与转换为 Git 文案）。

## 边界与例外

- 自动更新仅由前端在手动「检查更新」返回后触发（详见前端契约），不做后台定时检查；`check` 端点不直接改模组目录或跟踪行。
- 转换 Git 不提供反向转换（普通 Git 模组转回 Release 跟踪需重新安装）；私有仓库资产鉴权下载不实现（token 仅按现有 GitHub 设置解析用于 API / 下载请求头，不落日志与响应）。
- GitHub 自动化测试只访问回环 stub（`owner/repo` 指向本地 HTTP 服务），不访问真实 GitHub（H14 / H19）；真实 token 在线冒烟留待发布前人工验证。
- Release 缓存损坏、版本不匹配或落盘失败只降级为空缓存 / 记日志，不影响检查与列表接口返回。