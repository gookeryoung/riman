# ADR 0015: 外部数据库在线更新（Configured URL / Git 来源）

Status: Accepted
Date: 2026-12-16
Related: ADR 0004、ADR 0005、ADR 0006、ADR 0008、ADR 0012（D2 / P2）、ADR 0014；`crates/core/src/db/source.rs`、`crates/integrations/src/http/`、`crates/integrations/src/git/`、`crates/server/src/api.rs`、`crates/server/src/state.rs`、`docs/specs/0002-data-layout-and-settings.md`、`docs/specs/0007-http-api-integrations.md`

## 背景

Python 版的外部数据库来源有四组取值（`Configured URL` / `Configured file path` / `Configured git repository` / `Disabled`）：

- `Configured URL`：`app/controllers/main_content_controller.py:884-907` 的 `_do_download_database` 把任务交给 `DatabaseDownloadTask`，从设置里的 `external_*_url` 下载 ZIP，解压到 `dbs/<仓库名>/`（`app/utils/http_downloader.py:55-130` 负责解压、拆掉 GitHub 压缩包的单层 `<repo>-<branch>/` 包装、写 `.http_cache.json` 缓存 `etag` / `last_modified`，并以下次请求的 `If-None-Match` / `If-Modified-Since` 换取 `304` 跳过重复写入）；`_resolve_db_path` 再去读 `dbs/<仓库名>/<文件名>`。
- `Configured git repository`：`_do_git_clone` 把仓库 clone 到同一目录，之后 `_resolve_db_path` 直接读该目录下的文件。
- `Configured file path`：读设置的 `_file_path`；`Disabled`：禁用。

RimSort‑rs 现状（S1 最小修复后）：

- `crates/core/src/db/source.rs` 已按 Python `_resolve_db_path` 分解来源与路径，`crates/server/src/state.rs` 启动时会把已有来源文件（如 Python 版 `dbs/Community-Rules-Database/communityRules.json`）导入规范库 `dbs/communityRules.json`，`crates/server/src/api.rs` 的 `POST /api/dbs/update` 可以重新读取已解压好的仓库目录。
- 但 `Configured URL` 的在线 ZIP 下载尚未接入：来源文件不存在时 `api.rs` 直接返回 400（提示「当前版本尚未接入该来源的在线下载」），用户无法在 Rust 版里下载或刷新规则库；`Configured git repository` 同理。
- Python 版与 Rust 版共用同一数据根（ADR 0008 D1）。Rust 版若只写规范库而不再生成 `dbs/<仓库名>/`，Python 版看到的仍是旧快照，反之亦然。
- ADR 0012 D2 要求 P2（含「元数据源设置」）动工前另开子 ADR；本 ADR 只覆盖数据库来源的在线更新，规则编辑器与 DB Builder 等其余 P2 项沿用 ADR 0012。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 本期覆盖范围 | P0 只做 `community_rules` 的 `Configured URL` ZIP 下载与导入；P1 复用同一管线接 `Configured git repository`（复用 `integrations::git::sync_repository`）以及另外三个辅助库（`no_version_warning`、`use_this_instead`、`rimworld_versions`）的 URL / git 更新。`steam` 组保持 S0007 现行分流：`Configured file path` 读本地文件，其余来源走 Steam WebAPI / 公开端点刷新，不改回下载 `steamDB` 压缩包 | 用户当前触发的缺口在社区规则库；社区规则是纯 JSON、体积小、无协议特殊值，先打通风险最低；Steam 的 WebAPI 全量发现已有测试与真实用户路径，贸然切回 ZIP 会改变已有行为；辅助库格式不同（XML / gzip / 多文件），需要各自的落点映射，放 P1 | 一次性把五组库都改成 ZIP 下载（范围过大，回归面覆盖 Steam 全量发现与三个不同格式的库）；只做 desktop 前端直接下载（绕过任务状态、备份与 H5 分层）；等待 P2 整体一次性做完（用户当前错误无法解除） | `crates/server/src/api.rs`、`crates/core/src/db/source.rs` |
| D2 | 目录布局与规范库 | 下载解压目录沿用 Python 布局 `dbs/<仓库名>/`（仓库名取 `external_*_repo` 末段并去 `.git`，校验规则复用 `crates/core/src/db/source.rs` 的 `external_repo_dir_name`），缓存边车文件仍为 `.http_cache.json`（键 `etag` / `last_modified` / `downloaded_at`，与 Python 同名）；Rust 的规范工作库仍是 `dbs/communityRules.json`（S0002 / S0004：状态、排序、规则编辑器、`db verify` 都读它）。成功下载并解析 `dbs/<仓库名>/communityRules.json` 后，按现有更新链路备份到 `backups/db/`、盖服务端 `timestamp`、原子写规范库；`dbs/<仓库名>/` 保留原样供 Python 互读 | Python 已按此布局读取（`_resolve_db_path`），互读不需要迁移；规范库是 Rust 现有全部读路径的统一入口，改动最小；S0004 已规定 `timestamp` 由服务端在更新时重盖 | 统一只写规范库（Python 版读不到新规则，互读失败）；让 Rust 直接读 `dbs/<仓库名>/communityRules.json` 并放弃规范库（会改动排序 / 规则编辑 / 校验 / 状态的全部读路径，且破坏现有备份与 timestamp 口径）；把压缩包直接解到 `dbs/` 根（与 Python 的仓库子目录布局分叉，且会把仓库里的无关文件散进 `dbs/`） | `crates/core/src/db/source.rs`、`crates/server/src/api.rs`、`crates/server/src/state.rs` |
| D3 | HTTP 语义 | 只接受 `http` / `https` URL（起任务前校验，其他协议 400）；下载走 `crates/integrations` 的 HTTP 能力并扩展「流式二进制 GET」（复用现有超时、重试、`Retry-After`、限速、`CancelToken` 与错误脱敏，不新增裸 `reqwest` 调用点）；带 `.http_cache.json` 时发 `If-None-Match` / `If-Modified-Since`，`304` 视为已是最新（任务成功，不备份、不改 `timestamp`）；`200` 流式落到 `dbs/` 下临时文件，单包上限 128 MiB，超限中止；重定向由客户端跟随（GitHub archive 会跳 codeload） | 与 Python `http_downloader.py` 的条件请求语义一致；流式落地避免大包进内存（H3）；网络只在 integrations（H4 / H5）；体积上限防异常响应拖垮磁盘与内存 | 无条件每次全量下载（浪费流量且与 Python 缓存边车不兼容）；引入新 HTTP 依赖 / 在 server 里直接 `reqwest`（破坏 H5 与现有重试脱敏口径）；把整个响应读进内存再判断大小（大包内存翻倍） | `crates/integrations/src/http/client.rs`（新增流式下载入口）、`crates/server/src/api.rs` |
| D4 | 解压、校验与原子替换 | 把 `crates/integrations/src/git/install.rs:109-141` 的 zip-slip 安全解压抽成可复用的归档工具；数据库下载使用更严格策略：含越界路径（`..` / 绝对路径）、符号链接 / 设备文件、超过条目数或解压总大小上限（256 MiB）的归档整包判为无效；先解到 `dbs/.<仓库名>_extracting-<id>/`，若只有一个顶层目录则拆包，确认目标文件存在且能被 `load_external_rules` 解析后，再做目录替换（旧目录改名 `.bak` → 新目录移入 → 删除 `.bak`；任一步失败恢复旧目录并删除临时目录）；规范库写入沿用 `backups/db/` + `atomic_write` | 现有安装器解压只跳过危险条目，下载的数据库应当整包拒绝更安全；先解析后替换保证失败时旧规则库与旧目录完整（ADR 0004 I1 / H9）；临时目录放在 `dbs/` 同分区，rename 才具备原子性 | 边解压边覆盖旧目录（失败留下半套文件，Python 版也会读到坏库）；用 `extract_zip` 的「跳过危险条目」语义（缺文件才发现，错误不直观）；解压到系统临时目录再跨盘移动（可能非原子且受权限 / 空间影响） | `crates/integrations/src/archive.rs`（新增，抽出 `extract_zip`）、`crates/server/src/api.rs` |
| D5 | 任务、错误与取消 | `POST /api/dbs/update {"key":"community_rules"}` 对 URL / git 来源仍返回 `202 { task_id }`（`kind = db`），异步执行：检查缓存 → 下载 → 校验解压 → 解析 → 备份写入，阶段进度写入任务 `message` / `progress`；取消沿用 `CancelToken`，取消后不替换目录与规范库；网络失败、非 200 / 非 304、非法 ZIP、解析失败、体积超限都使任务 `failed` 并给出可读原因，旧库 / 旧目录 / 旧缓存保持不变；`Configured URL` 且 `_url` 为空在起任务前 400；本地文件与 `Disabled` 行为不变；错误消息不含凭据（H12） | 复用现有任务模型与 SSE / `/api/tasks`，前端不用新增轮询；失败不变更现有数据是 ADR 0004 的既有口径；配置错误在起任务前拒绝，和现有 `update_db` 一致 | 同步阻塞在 HTTP handler 里下载（长请求无进度、取消困难）；失败时清空旧库等待重试（用户失去可用规则库）；新增独立 `/api/dbs/download` 端点（多一套契约且无收益） | `crates/server/src/api.rs`、`crates/server/src/task.rs` |
| D6 | 配置与 UI 契约 | 只使用 `settings.json` 已有的 `external_*_metadata_source` / `_url` / `_repo` 字段，不新增 schema 字段或设置版本号；下载源在任务里按设置快照执行；数据库页现有「更新」按钮与成功 / 失败 toast 不变，仅成功文案区分「已更新 N 条」与「已是最新」；`Configured URL` 的 URL 校验失败在 400 里说明是哪个设置字段（不回显 URL 里的凭据） | S0002 §3.2 已完整保留 Python 的四组来源字段，最小修复也已按来源分流；避免为同一能力再造配置字段 | 新增 Rust 专属 `download_url` 字段（与 Python 设置分叉）；在设置页做来源编辑控件（属 P2 其余项，可后续单独 ADR / 任务） | `crates/server/src/api.rs`、`apps/desktop/src/components/tools/DatabaseTab.svelte` |

门禁：`Proposed` → `Accepted` 前本表不得有「待定」。

## 不变量

- **I1 失败不改坏数据**：下载、校验、解压、解析任一阶段失败或被取消时，`dbs/communityRules.json`、`dbs/<仓库名>/` 与 `.http_cache.json` 与操作前逐字节一致（临时文件 / 临时目录必须清理）。
- **I2 来源路径与 Python 对齐**：来源 → 本地路径的解析与 `_resolve_db_path` 一致；解压目录名只接受 `external_repo_dir_name` 校验通过的安全名称，任何来源都不能写到 `dbs/` 之外。
- **I3 分层不破**：HTTP 下载与归档解压只在 `crates/integrations`，规则 JSON 的解析 / 校验 / 写入在 `crates/core`，`crates/server` 只做设置读取、任务编排与状态映射；不得在 server 引入第二套 HTTP 客户端（H4 / H5）。
- **I4 归档安全**：ZIP 内含越界路径、符号链接 / 设备文件、超过条目数或解压总大小上限时整包拒绝；URL 只允许 `http` / `https`；单包下载体积上限 128 MiB。
- **I5 Python 互读**：成功更新后 `dbs/<仓库名>/communityRules.json` 与 `dbs/communityRules.json` 都能被 Python 版与 Rust 版作为 `ExternalRules` 读取；规范库保留服务端盖的 `timestamp`，备份写入 `backups/db/`。

## 方案

### 数据流

1. `POST /api/dbs/update` 读取设置并解析来源：
   - `Configured URL`：校验 `external_community_rules_url` 非空且为 `http(s)` → 任务 `db`（异步）；
   - `Configured git repository`（P1）：校验 `external_community_rules_repo` 非空 → 用 `integrations::git` 同步到 `dbs/<仓库名>/`，再走同一条导入链路；
   - `Configured file path` / `Disabled`：维持现状。
2. 任务检查 `dbs/<仓库名>/.http_cache.json`：能读出 `etag` / `last_modified` 就附带条件请求头；`304` 直接以「社区规则库已是最新」结束。
3. `200` 响应流式写入临时文件（同时计数，超过 128 MiB 中止并删除临时文件）；成功后解析 ZIP 到临时目录、拆单层包装、检查目标文件存在并 `load_external_rules` 解析成功。
4. 新的 `.http_cache.json` 随新目录一起写入临时目录，再替换 `dbs/<仓库名>/`（`.bak` 回滚保护；替换失败删除临时目录并恢复旧目录，旧缓存不变），按现有更新流程 `backup_db` → 盖 `timestamp = now_secs()` → `save_external_rules` 写 `dbs/communityRules.json`（写规范库失败则回滚目录替换）。
5. 任务成功发 `ServerEvent::DbsChanged`（沿用 `finish_db_update`），失败 / 取消保持旧文件，任务 `message` 为可读中文原因。

### P1 实现补充

- 四个外部库（`community_rules` / `no_version_warning` / `use_this_instead` / `rimworld_versions`）共用在线更新管线：URL 下载与验证复用 P0 的 `HttpClient::download_to_file`、`.http_cache.json` 条件请求、严格解压、`.bak` 目录回滚与 `backups/db/` 备份；Git 来源缺失目录先浅克隆到临时目录再移入 `dbs/<仓库名>/`，已有仓库用 `sync_repository` 仅 fast-forward，`UpToDate` / `Ahead` 报已是最新。
- 规范库映射：`community_rules` → `dbs/communityRules.json`（盖服务端 `timestamp`）；`no_version_warning` → `dbs/ModIdsToFix.xml`（仓库目标优先根目录，否则取版本号最高的 `<主>.<次>/ModIdsToFix.xml`；版本子目录保留给 Python 互读）；`use_this_instead` / `rimworld_versions` 规范路径即仓库内的 `replacements.json.gz` / `rimworld_versions.json`（仓库名不同时原子复制）。
- `replacements.json.gz` 读取兼容 Python 上游 `{"version":"...","rules":[{"oldWorkshopId":...}]}`（S0004 §4）；`Configured file path` 对四个外部库同样按格式校验后备份并写规范库。
- `GET /api/dbs` 在末尾新增 `no_version_warning` 状态项（六库），数据库页 `no_version_warning` / `use_this_instead` / `rimworld_versions` 更新按钮放开；`steam` 分流不变。

### 接口与模块

- `crates/integrations/src/http/client.rs` 增加流式二进制 GET（带条件头、`CancelToken`、重试 / 限速 / 超时、响应状态与响应头读取；错误脱敏）。或新建 `http/download.rs` 并在 `http.rs` 导出。
- `crates/integrations/src/archive.rs`：从 `git/install.rs` 抽出的安全解压；提供「严格解压 + 顶层目录拆包 + 体积 / 条目上限」供数据库下载与安装器共用；`git/install.rs` 改调该模块，行为保持不变。
- `crates/server/src/api.rs`：`DbSource` 增加 URL / Git 来源分支与异步任务入口；`run_db_download_update` 实现上述数据流；错误文案沿用 `missing_community_rules_message` 中的设置字段名。
- 不新增 HTTP 端点、不修改 `Settings` / `SettingsSummary` / `types.ts` 契约（除成功 toast 文案取值来自任务消息，前端无需改结构）。

### 兼容与迁移

- 无破坏性变更：不新增 `settings.json` 字段、不改 `dbs/communityRules.json` / `dbs/<仓库名>/communityRules.json` 格式。
- 已有 Python 版下载目录与 `.http_cache.json` 直接复用：键名与 Python 相同；缓存缺失时退化为无条件 GET。
- 回滚：来源改回 `Configured file path` 指向旧 JSON，或从 `backups/db/` 恢复规范库即可；旧目录在替换时短暂保留为 `.<仓库名>_extract_bak`（成功后删除）。

### 边界与例外

- `steam` 组的 `Configured URL` / git 语义不随本 ADR 改变（见 D1）；如果未来要求与 Python 一致地拉取 `Steam-Workshop-Database` 压缩包，另行评审。
- 三个辅助库（`no_version_warning` / `use_this_instead` / `rimworld_versions`）的文件落点与格式检查放 P1；P0 不改它们的更新按钮状态（仍禁用）。
- GitHub 匿名访问限流返回 403 / 429 时按 `HttpClient` 既有重试策略处理，最终失败给出「稍后重试」提示，不自动切换镜像。
- 不从 ZIP 里读取任意模块 / 不执行任何脚本；只解析白名单目标文件（`communityRules.json`，P1 按库映射目标文件）。

## 测试清单

- **领域 / 集成单测**：条件头构造与 `.http_cache.json` 读写；304 判定；流式下载经本地回环 stub 验证成功 / 非 200 / 超限中止 / 取消；ZIP 解压拒绝越界路径、符号链接、超条目 / 超解压上限；单层目录拆包；目录替换失败回滚恢复旧目录；`git/install.rs` 改用共享解压后既有安装测试保持通过。
- **HTTP E2E（`crates/server/tests/api_e2e.rs`，只用本地回环 stub，H14）**：`Configured URL` 首次更新下载 ZIP → 生成 `dbs/Community-Rules-Database/communityRules.json`、`.http_cache.json`、`backups/db/` 备份并更新规范库 + 新 `timestamp`；第二次 stub 返回 304 → 任务成功「已是最新」且规范库与备份不变；stub 返回 500 / 非法 ZIP / 越界路径 ZIP / 解析坏 JSON → 任务失败且旧规范库、旧目录、旧缓存不变；`_url` 为空 / 非 http(s) → 起任务前 400；取消任务后不写盘；`Configured file path` 与 `Disabled` 原用例保持通过；Python 目录布局互读 fixture。
- **手动验证**：真实网络（默认 `https://github.com/RimSort/Community-Rules-Database/archive/refs/heads/main.zip`）点数据库页「更新」，确认 Python 版可读取 `dbs/Community-Rules-Database/communityRules.json`，Rust 版数据库页条目数与时间更新；离线断网时报错且旧规则库仍生效。
- **门禁**：实现阶段 `make check`；改前端文案时 `make ui`；文档阶段 `make doc-lint`、`make constraint-check`、`make adr-check`。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | `community_rules` 的 `Configured URL` ZIP 下载、条件缓存、安全解压、原子替换、规范库导入与 E2E | 中 |
| **P1** | `Configured git repository` 接入 `sync_repository`；三个辅助库 URL / git 更新与数据落点映射 | 中 |

## 后果

- **正向**：用户可在 Rust 版直接更新社区规则库，报错不再要求手工解压；`dbs/<仓库名>/` 与 `.http_cache.json` 保持 Python 互读；共享的解压 / 下载能力可被 P1 与后续工具复用。
- **负向**：新增流式下载与严格解压代码路径，测试需覆盖较多失败分支；`git/install.rs` 的解压重构需要回归安装测试；任务运行期间要维护临时目录清理。
- **风险与缓解**：GitHub 不可达 / 限流导致更新失败——保留旧库并提示稍后重试；ZIP 体积增长——用大小与条目上限兜底；目录替换在 Windows 上 rename 失败——先改旧名为 `.bak` 再移入，失败恢复旧目录。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 进行中 | `crates/integrations/src/http/client.rs`、`crates/integrations/src/archive.rs`、`crates/server/src/api.rs` | `crates/integrations/src/archive.rs`、`crates/integrations/src/http/client.rs`、`crates/server/tests/api_e2e.rs` | — |
| P1 | 进行中 | `crates/server/src/api.rs`、`crates/core/src/db/io.rs`、`apps/desktop/src/components/tools/DatabaseTab.svelte` | `crates/core/tests/db_roundtrip.rs`、`crates/server/tests/api_e2e.rs` | — |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Accepted；P0 与 P1 代码、测试与文档已实现并暂存（`cargo test -p rimsort-server` 全通过：44 单测 + 121 E2E + 3 其它；`cargo test -p rimsort-core --test db_roundtrip` 10 通过；`cargo test -p rimsort-integrations --lib` 114 通过；前端 `npm test` 109 通过），因工作区存在其他会话在途改动按 AGENTS §6.2 未提交，待提交后补 commit sha 并改为「已落地」。
- 已完成：P0 流式下载（`HttpClient::download_to_file`，条件头 / 304 / 128 MiB 上限 / 取消 / 重试）、共享归档（`extract_zip_lenient` / `extract_zip_strict` / `unwrap_single_top_directory`，安装器改调共享实现）、`api.rs` `CommunityRulesDownload` 任务（`.http_cache.json`、备份 + 盖 timestamp 写规范库、`.bak` 回滚与临时文件清理）及本地回环 stub E2E；P1 四个外部库统一 URL / Git / 本地文件更新（`no_version_warning` 版本子目录选最高版本、`use_this_instead` 上游 `rules` 数组兼容、`rimworld_versions` 映射）、`/api/dbs` 六库状态与前端更新按钮；本地 git 仓库 clone / fast-forward sync、辅助库 URL 与本地文件 E2E。
- 下一步：等其他会话在途改动稳定后跑 `make check` / `make ui` 并提交 P0+P1，回填 commit sha 将两期标「已落地」。
- 已知坑：`git/install.rs` 的 `extract_zip` 是私有函数，需要抽到共享模块且保持安装器行为不变；`.http_cache.json` 要与 Python 同名同键；GitHub archive URL 会 302 到 codeload，重定向跟随由 HTTP 客户端负责；`UseThisInstead` 上游文件是 `{"version","rules"}` 而非 S0004 旧映射形状（读取已兼容）；`NoVersionWarning` 仓库没有根 `ModIdsToFix.xml`，需按版本子目录定位；测试只用本地回环 stub 与本地 git 仓库（H14），不得联网；本机 cargo 缓存曾出现源文件 mtime 未触发重编，必要时 `cargo clean -p <包>` 强制重编。