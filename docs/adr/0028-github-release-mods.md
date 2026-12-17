# ADR 0028: GitHub Release 模组生命周期

Status: Accepted（2026-12-17，P0 已落地；P1 代码与测试已落地，待真实 GitHub 在线冒烟）
Date: 2026-12-17
Related: ADR 0006（Git / GitHub 集成）、ADR 0012（对齐路线 P4 Git / GitHub 生命周期）、ADR 0022（Git 更新与 ZIP 安装）；S0004、S0014
相关约束：H1、H4、H5、H6、H12、H14、H18、H19

## 背景

ADR 0012 P4 的「Git / GitHub 生命周期」还缺 GitHub Release 模组的管理闭环：

- 现有 `POST /api/git/install`（`crates/server/src/git.rs`）只把仓库当作普通 Git 模组克隆并直接克隆到 `local_folder/<repo>`，不会记录 `owner/repo`、不会按 Release 下载 ZIP，也不支持版本切换。
- `crates/integrations/src/github/mod.rs` 已有 `releases(owner, repo, per_page)` 与 `download(url, destination, cancel)`；`crates/integrations/src/git/install.rs` 已有带 `About/About.xml` 校验与 zip-slip 防护的 `install_from_zip`，以及带凭据与浅克隆的 `install_from_git`。
- Python 原版 `app/utils/github/` 已定义 `github_mods` 表（`aux.db`）、Release 选择（只取非自动生成的 `.zip` 资产）、按发布时间比较的更新检查、版本切换（备份 → 安装 → 失败回滚）与 GitHub Mods 面板。Rust 版没有对应表、端点与入口。
- 状态枚举只区分 `ModType::Git`（看 `.git` 目录），Release ZIP 安装后的模组不会被识别为 Git 模组；如果直接混入 Git 更新流程，会误报更新。

按 `AGENTS.md` §3，本项新增持久化表、HTTP 端点与任务 kind，属于 S2，以本 ADR 固化；P4 剩余子项已没有其他 GitHub 契约。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 范围与分期 | 本 ADR 锁定 GitHub Release 模组的安装、跟踪、更新检查、版本切换与跟踪记录清理（P0），以及自动更新执行 / 转为普通 Git / 持久化 Release 缓存（P1）。P0 不做后台自动更新队列、不做「转换为 Git 跟踪」 | 先把用户可见的生命周期闭环做完整；后台自动升级会改文件且需用户预期，转换 Git 需重克隆，留给 P1 | 把自动更新与转换一起塞进 P0（范围膨胀、回滚路径难测）；只做检查不做版本切换（用户仍无法完成更新） | `crates/server/src/github_mods.rs`、`crates/core/src/aux_db/mod.rs` |
| D2 | 跟踪表与持久化 | `aux.db` 新增 `github_mods` 表，列与 Python 原版一致：`id`、`owner_repo`、`mod_path`、`installed_version`、`installed_asset_name`、`installed_commit_sha`、`auto_update`、`created_at`、`updated_at`，唯一约束 `(owner_repo, mod_path)`。不新增 `settings.json` 字段；Release 列表缓存在 `AppState` 内存中，进程重启后重新查询 | 与 Python 原版可互读同一份 `aux.db`；不新增全局数据库文件与迁移；内存缓存避免重复请求又无需落盘 schema | 新建 Rust 专属 SQLite 文件（多一份迁移与损坏面，Python 读不到）；不持久化跟踪表（重启后无法检查更新）；把跟踪信息塞进 `auxiliary_metadata` 新增列（破坏 Python 兼容） | `crates/core/src/aux_db/mod.rs`、`crates/server/src/state.rs` |
| D3 | 仓库 / 版本 / 资产解析 | 只接受 `github.com` / `www.github.com` 的 `owner/repo` 地址（含 `https://`、`.git`、`/tree/...` 与 `git@github.com:`）。`version` 省略或为空：有 Release 时取最新稳定版（`prerelease` / `draft` 除外；无稳定版回退列表首个），无 Release 时走 HEAD 克隆；`version = "HEAD"` 走浅克隆；显式 tag 必须精确匹配。Release 资产只接受名称以 `.zip` 结尾且不以 `source code` 开头的文件；恰好一个自动选中，多个必须用 `asset` 精确指定。Release ZIP 下载上限 64 MiB（声明大小与落盘字节都检查） | 与 Python `get_custom_zip_assets` / `get_latest_stable_release` 口径一致；排除 GitHub 自动生成的源码 zip（不是 RimWorld 模组包）；显式 tag 失败直接报错避免静默装错版本；64 MiB 上限与现有 `zip-install` 对齐 | 接受任意 host / 任意下载 URL（SSRF 与凭据外泄面）；v 前缀或模糊匹配 tag（误装）；资产多个时猜第一个（可能装到源码包）；下载不设上限（大文件打爆磁盘） | `crates/integrations/src/github/mods.rs`、`crates/server/src/github_mods.rs` |
| D4 | 安装与切换的原子替换 | 目标目录固定为当前实例 `local_folder/<repo>`（仅允许 `local_folder` 的直接子目录）。先在 `local_folder` 下的临时目录完成下载 + 解压 / 克隆 + `About/About.xml` 校验，再以 `<name>.rimsort_backup` 为备份替换目标：成功删除备份，失败恢复备份并删除半成品。初始安装遇同名非空目录返回 `409 conflict`，请求显式 `overwrite: true` 才替换。本模块任务统一 kind `github-mod`，与 `git-install` / `zip-install` 互斥 | 复用 `install_from_zip` / `install_from_git` 的校验与回滚基础；同盘临时目录保证 rename 原子；备份名与 Python `.rimsort_backup` 一致；互斥避免两个安装任务同时写 `local_folder` | 直接解压覆盖原目录（中途失败留下混合文件）；允许删除 `local_folder` 外路径（任意目录删除风险）；每次新建不同 task kind 导致互斥表膨胀 | `crates/integrations/src/github/mods.rs`、`crates/server/src/github_mods.rs` |
| D5 | HTTP 面 | 新增 5 个受保护端点：`GET /api/github/mods` 返回跟踪列表（含内存缓存的最新版本 / 更新标记 / Release 选项）；`POST /api/github/mods/check` 同步查询所选（空 = 全部）仓库的 Release 并返回更新后的列表，单个仓库失败只在该项返回 `check_error` 稳定错误码，不使整个请求失败；`PATCH /api/github/mods/{id}` 改 `auto_update`；`POST /api/github/mods/install` 请求 `{ url, version?, asset?, overwrite? }` 返回 `202 + task_id`；`POST /api/github/mods/{id}/switch` 请求 `{ version, asset? }` 返回 `202 + task_id`。`{id}` 是模组 `path_hash`，响应与任务消息不含本机路径 | 与现有 `path_hash` 指代模组（S0001 §9）一致；检查是只读查询，与 `POST /api/github/update/check` 一样同步返回；单仓库失败降级满足 P4「离线 / 限流可降级不崩」；安装 / 切换是写盘长任务，沿用 `202 + task_id` | 列表响应暴露 `mod_path`（违 H12）；检查也起任务再让前端轮询拼结果（无进度收益、增加任务清理）；单个仓库失败整单 502（一个坏仓库阻断其余更新检查） | `crates/server/src/lib.rs`、`crates/server/src/github_mods.rs` |
| D6 | 删除联动与错误脱敏 | `POST /api/mods/delete` 在 `aux_db_time_limit == 0` 删除 aux 行时同步删除该路径的 `github_mods` 行（不依赖 SQLite 外键级联）；更新检查错误映射为 `github.rate_limited` / `github.network` / `github.not_found` / `github.unauthorized` / `github.forbidden` / `github.server` / `github.decode` / `github.io` / `github.cancelled` / `github.unexpected` 固定码，任务失败写固定中文消息与 `{ code }` | 避免删除模组后留下孤儿跟踪行；错误码稳定便于前端 i18n 与测试；不把 GitHub 原始 URL / 路径 / 响应正文带进任务消息（H12） | 建表交给外键 `ON DELETE CASCADE`（旧库迁移无法补外键，且 `PRAGMA foreign_keys` 依赖连接）；直接把上游错误 `to_string()` 透出（可能含 URL 与路径） | `crates/server/src/mods_delete.rs`、`crates/core/src/aux_db/mod.rs`、`crates/server/src/github_mods.rs` |
| D7 | 安全与测试 | token 只按现有 `resolve_github_token` 解析并放入 `GitHubClient` 请求头；不新增外部域名；GitHub API / 资产下载测试全部走回环 stub 与临时 `RIMSORT_HOME`；不修改 `settings.json` / `ui-prefs.json` schema；规格契约放新文件 S0014，S0007 不改（已满） | 满足 H12 / H14 / H19；避免 S0007 超过 16 KB 文档门禁 | 测试访问真实 GitHub；把新端点追加到已满的 S0007；在服务端日志记录 release body / token | `docs/specs/S0014`、`crates/server/tests/api_e2e.rs` |

## 不变量

- **I1 路径不出服务端**：`github_mods` 相关 HTTP 响应、任务 `message` / `detail` 与错误响应不含 `mod_path`、`local_folder` 或资产本地路径；模组一律以 `path_hash` 指代。
- **I2 只跟踪 GitHub Release 模组**：`github_mods.owner_repo` 必须是解析通过的 GitHub `owner/repo`；任务成功前不写跟踪行，写入的 `installed_version` 必须与任务实际安装的 tag / `HEAD` 一致。
- **I3 资产选择不猜测源码包**：Release 资产筛选只保留 `.zip` 且名称不以 `source code` 开头的文件；多个资产而请求未指定 `asset` 时返回 `400 invalid_request`；零个返回 `400 invalid_request`。
- **I4 替换失败可恢复**：安装 / 切换先在临时目录校验通过再动目标目录；替换失败时原目录内容保持不变，`.rimsort_backup` 被恢复，临时目录被清理。
- **I5 任务互斥**：存在未终态的 `github-mod` / `git-install` / `zip-install` 任务时，新安装或切换请求返回 `409 conflict`；任务终态后才允许下一个。
- **I6 删除不留孤儿**：`POST /api/mods/delete` 删除 aux 记录时同步删除同路径的 `github_mods` 行；删除失败时跟踪行保留。
- **I7 外部失败不崩**：GitHub 网络 / 限流 / 认证错误在检查端点映射为单项 `check_error`，在安装 / 切换端点映射为 `502 upstream_error` 或任务失败固定码，不 panic、不泄露 token。

## 方案

### 数据模型

`aux.db` 新增（与 Python 原版同列）：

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

`AuxStore` 提供 `github_mods()`、`github_mod_by_path(path)`、`upsert_github_mod(...)`、`set_github_mod_auto_update(path, bool)`、`delete_github_mod_by_path(path)`；布尔兼容 `0/1` 与 `'true'/'false'` 文本。

### HTTP 端点

- `GET /api/github/mods` → `{ "items": [GitHubModItem] }`
- `POST /api/github/mods/check` 请求 `{ "ids"?: ["<path_hash>"] }` → `{ "items": [GitHubModItem] }`
- `PATCH /api/github/mods/{id}` 请求 `{ "auto_update": bool }` → `{ "item": GitHubModItem }`
- `POST /api/github/mods/install` 请求 `{ "url": "...", "version"?: "v1.2.3" | "HEAD", "asset"?: "mod.zip", "overwrite"?: bool }` → `202 + { "task_id": "..." }`
- `POST /api/github/mods/{id}/switch` 请求 `{ "version": "v1.2.3" | "HEAD", "asset"?: "mod.zip" }` → `202 + { "task_id": "..." }`

`GitHubModItem` 字段：`id`（`path_hash`）、`name`、`owner_repo`、`installed_version`、`installed_asset_name`、`installed_commit_sha`、`auto_update`、`installed`（当前扫描是否仍存在）、`latest_version`、`has_update`、`release_notes`（最新稳定版正文截断 200 字符）、`releases`（内存缓存的 Release 选项：`tag`、`name`、`published_at`、`prerelease`、`notes`、`assets: [{ name, size }]`）、`check_error`（无错误时省略）。

### 任务

- `github-mod` 任务步骤：解析目标（安装用 URL 或切换用已有跟踪行）→ 获取 Release / 下载 ZIP 或浅克隆 HEAD → 在线程池解压 / 克隆到 `local_folder` 下临时目录 → 原子替换目标目录 → 写 / 更新 `github_mods` 行 → 重扫并推送 `mods_changed`。
- 成功 `detail`：`{ "id": "<path_hash>", "owner_repo": "...", "version": "v1.2.3" | "HEAD", "asset_name": "..." | null }`。
- 失败 `detail`：`{ "code": string }`，`message` 固定中文，不含路径；`code` 取 `github.*`（`github.unauthorized` / `forbidden` / `not_found` / `rate_limited` / `server` / `network` / `decode` / `validation` / `io` / `too_large` / `unexpected` / `cancelled`）、`github_mod.release_not_found`、`github_mod.no_asset`、`github_mod.ambiguous_asset`、`github_mod.asset_not_found`、`github_mod.asset_url`、`github_mod.too_large`、`github_mod.missing_about`、`github_mod.invalid_archive`、`github_mod.io`、`github_mod.install`、`github_mod.conflict`、`github_mod.internal`。
- 取消：`POST /api/tasks/{id}/cancel` 通过 `CancelToken` 中断下载 / 克隆，任务终态 `cancelled`、`message = "已取消"`；已替换后不可取消，重扫阶段忽略取消。

### 前端

- 模组页工具菜单新增「GitHub 模组」入口，打开 `GitHubModsDialog`：顶部输入 GitHub 地址 + 可选版本 / 资产安装；列表展示跟踪模组（名称、仓库、已装版本、最新版本、自动更新开关），每行提供版本选择（缓存的 Release + HEAD）与切换按钮；工具栏「检查更新」刷新列表与 Release 选项；操作后刷新模组列表。
- `types.ts` 增加 `GitHubModItem` / `GitHubReleaseOption` / `GitHubReleaseAsset` / `GitHubModsView` / `GitHubModView` / `GitHubModInstallRequest` / `GitHubModSwitchRequest` / `GitHubModTaskDetail` / `GitHubModTaskErrorDetail`（后两者并入 `TaskDetail` union）；`api.ts` 增加 5 个方法；`mockApi.ts` 返回演示跟踪项与任务；`zh.ts` / `en.ts` 增加对应文案与 `task.kind.github-mod`。

### 兼容与迁移

- 不修改 `settings.json` / `ui-prefs.json`；`aux.db` 只新增表，旧库打开时 `CREATE TABLE IF NOT EXISTS` 自动补齐，不改既有表与行；Python 版仍可打开同一 `aux.db`。
- 不新增全局 Release 缓存文件；重启后首次检查重新请求 GitHub。
- 规格书新增 S0014，`docs/specs/README.md` 登记；S0007 不改。

### 边界与例外

- P0 不自动执行 `auto_update` 标记、不提供「转换为 Git 跟踪」；仅持久化开关，P1 再实现自动更新与转换。
- 不实现 GitHub 私有仓库的资产鉴权下载（只走公开资产 URL 与公开 Releases API；token 用于提高 API 限额）；私有仓库返回 `github.not_found` / 失败固定码。
- 不下载 `.tar.gz`、源码 zip、无资产 Release；不进行断点续传；不比较内容 hash，更新资格只按 Release tag / 发布时间。
- 真实 GitHub token 在线检查与安装仍需发布前人工冒烟；自动化只用回环 stub。

## 测试清单

- core 单测：`aux_db` 新表 round-trip（upsert / 列表 / 改 auto_update / 删除 / 文本布尔兼容），旧库打开自动补表。
- integrations 单测：GitHub URL 解析、`latest_stable_release` 与稳定版回退、资产筛选（排除 source code zip）、`download_limited` 超限在写入超限时报错并保留部分文件由调用方清理、目录替换备份与回滚。
- HTTP E2E：`api_e2e.rs` 覆盖安装（从 stub Release ZIP 安装并写跟踪行、重名 409 与 overwrite、显式 tag / 多资产报错 / 无资产报错）、检查（更新可用与无更新、单项网络错误降级 `check_error`、限流码）、版本切换（替换目录内容、HEAD 浅克隆、任务失败原目录不变、备份清理）、`PATCH auto_update`、删除模组后 `github_mods` 行清理，以及所有响应不含临时根路径。
- 前端：`api.test.ts` 5 个端点契约、`mockApi.test.ts` 演示流程、`npm test -- --run`、`make ui`。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | `aux.db` 的 `github_mods` 表与 CRUD；GitHub URL / Release / 资产解析与安全下载；5 个端点、`github-mod` 任务、原子替换与删除联动；`GitHubModsDialog` 与 API / mock / i18n；S0014 与 E2E | 中高（写用户模组目录与外部下载；靠临时目录校验、`.rimsort_backup` 回滚、任务互斥与回环 stub 收敛） |
| **P1** | 按 `auto_update` 标记在检查后自动更新；「转换为 Git 跟踪」；Release 列表持久化缓存；发布前真实 GitHub 在线冒烟 | 中 |

## 后果

- **正向**：GitHub Release 模组从安装、跟踪、检查更新到版本切换有完整闭环；安装前校验 `About/About.xml` 与 zip-slip，替换失败不丢原模组；跟踪表与 Python 兼容。
- **负向**：`aux.db` 新增一张表；`local_folder` 下会短暂出现 `.rimsort_backup` / 临时目录；同步检查在慢网络下会让请求等待多个仓库响应。
- **风险与缓解**：GitHub 限流 / 断网时检查项写 `check_error` 而不崩；版本切换失败自动恢复备份；不自动后台更新（P1 另做），避免用户不知情改文件；测试全部回环 stub（H14 / H19）。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/aux_db/mod.rs`、`crates/core/src/lib.rs`、`crates/integrations/src/github/mod.rs`、`crates/integrations/src/github/mods.rs`、`crates/server/src/github_mods.rs`、`crates/server/src/github.rs`、`crates/server/src/app_update.rs`、`crates/server/src/state.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/tools/GitHubModsDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` | `crates/core/src/aux_db/mod.rs`（`github_mods_roundtrip_and_delete`）、`crates/integrations/src/github/mods.rs`（6 单测）、`crates/server/src/github_mods.rs`（3 单测，含 HEAD 克隆）、`crates/server/tests/api_e2e.rs`（`github_mods_*` 2 个 E2E）、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`；`make check`、`make ui`、`npm test -- --run`（172 passed）全绿 | 99ecac0、bf4e7d6 |
| P1 | 进行中 | ADR 0029：`crates/core/src/paths.rs`、`crates/integrations/src/github/mod.rs`、`crates/server/src/state.rs`、`crates/server/src/github_mods.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/tools/GitHubModsDialog.svelte`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts` | ADR 0029：`crates/server/src/github_mods.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`；`make check`、`make ui`、`npm test -- --run` 全绿；剩余发布前真实 GitHub 在线冒烟（本机 `github.com:443` 超时） | f489103 |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Accepted，P0（提交 `99ecac0`，样式修复 `bf4e7d6`）已落地并完成本机验证；P1 代码与测试已由 ADR 0029 落地（`f489103`：Release 缓存持久化、`convert-to-git`、前端检查后自动更新与转换按钮），仅剩发布前真实 GitHub 在线冒烟（本机直连 `github.com:443` 超时）。
- 已完成：D1–D7 P0 落地（`aux.db` `github_mods` 表与 CRUD、`AuxStore::delete` 联动清理避免外键阻塞、GitHub 仓库 / Release / 资产解析与 `download_limited` 64 MiB 限流、`GET/POST/PATCH /api/github/mods*` 5 端点与 `github-mod` 互斥任务、原子替换与失败回滚、`GitHubModsDialog` 与 `ModsPage` 入口、api / mock / i18n 与测试、S0014 规格及 README 索引）；P1 三项代码能力已按 ADR 0029 落地并通过 `make check`、`make ui`、`npm test -- --run` 与文档门禁。
- 下一步：在可直连 GitHub 资产下载且具备 token 的环境完成 P1 真实在线冒烟，通过后将 ADR 0028 / ADR 0012 P4 改「已落地」；ADR 0012 P5 子 ADR 0030 已起草待人工评审。
- 已知坑：`aux.db` 删除必须由 `AuxStore::delete` 先删 `github_mods` 再删 `auxiliary_metadata`（SQLite 外键顺序敏感）；`POST /api/github/mods/check` 即使只指定部分 `ids` 也返回全部跟踪项，单项错误仅写 `check_error`；版本 / 资产错误在 `202` 任务内失败而非提交时 400；多 ZIP 资产必须由请求 `asset` 精确指定，源码 zip 只按名称前缀 `source code` 排除；Release 缓存只在 `AppState` 内存中，服务重启后需重新检查；`github-mod` 与 `git-install` / `zip-install` 互斥；测试 stub 需同时提供 `/repos/{owner}/{repo}/releases` 与资产下载路由。