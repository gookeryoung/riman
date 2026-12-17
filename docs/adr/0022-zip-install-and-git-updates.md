# ADR 0022：ZIP 模组安装与 Git 模组更新（ADR 0012 P4 子 ADR 之二）

Status: Implemented
Date: 2026-12-17
Related: ADR 0012（D2 / P4）、ADR 0015（D4 / archive 工具）、ADR 0021；S0006、S0007

## 背景

ADR 0012 P4 把「Git / GitHub 生命周期、zip 安装」列为剩余范围，并要求新增 HTTP 面或持久化前另开子 ADR。现状：

- Git 模组安装已落地：`POST /api/git/install`（`crates/server/src/git.rs:117`）调用 `install_from_git`；扫描时模组根目录含 `.git` 判为 `ModType::Git`（`crates/core/src/mods/scan.rs:176`）。但用户无法检查已安装 Git 模组的远端更新，也无法批量 fast-forward 更新。
- Git 底层同步已具备：`sync_repository`（`crates/integrations/src/git/sync.rs:45`）按「fetch → 比较 → 脏工作区拒绝 → 仅 fast-forward」执行，已有本地仓库测试；缺的是更新检查口径与 HTTP / 前端接线。
- ZIP 安装底层已有 `install_from_zip`（`crates/integrations/src/git/install.rs:86`），但只支持「单模组、目标目录必须不存在 / 空目录」（`move_into_place`，`install.rs:196`），且没有 HTTP 端点与界面；原版 `_do_add_zip_mod`（`F:\StudyCodes\RimSort-OLD\app\views\main_content_panel.py:2346`）支持下载 URL 或选择本地 ZIP，并在目标文件冲突时让用户选择覆盖全部 / 跳过已存在 / 取消。
- GitHub Release 模组生命周期（跟踪表、版本切换、更新检查）需要新增持久化表并区分 Git / GitHub 来源，另行起草 GitHub Release 子 ADR；TODDS 首选项与应用更新也各自另开子 ADR。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 范围与拆分 | 本 ADR 只锁定 P4 的两项：Git 模组更新检查 / 批量更新（P0）与 ZIP 模组安装（P1）；Git 安装本体沿用 `POST /api/git/install`；GitHub Release 模组生命周期另开后续子 ADR | 两项都围绕既有 `sync_repository` / `install_from_zip` 接线，不新增持久化；GitHub 跟踪需要新表与版本切换语义，单独评审 | 把 Git / GitHub / zip 全塞进一份 ADR（持久化与 UI 面过大）；只做 zip 不做 Git 更新（P4 退出标准仍缺项） | 本文件、`crates/server/src/git.rs`、`crates/integrations/src/git/` |
| D2 | Git 更新检查口径 | 在 integrations 新增 `check_repository(path, &SyncOptions)`：与 `sync_repository` 共用「解析当前分支 → fetch → 比较本地与远端」；结果取 `up_to_date` / `update_available { local, remote, behind }` / `ahead` / `diverged { ahead, behind }`；不修改工作区，脏工作区不影响「远端是否领先」的判定，真正更新时再按 `sync_repository` 拒绝 | 复用既有 fetch / 分叉计算；检查只读工作区，和更新动作分离，避免「检查即写盘」 | 检查直接调用 `sync_repository`（会直接更新工作区，违背检查语义）；用 `git` CLI 解析输出（引入外部进程依赖，违背 ADR 0006 的 libgit2 口径） | `crates/integrations/src/git/sync.rs` |
| D3 | Git 检查 / 更新端点 | 新增 `POST /api/git/check`（body `{ ids?: string[] }`，缺省 / 空数组 = 当前实例全部 Git 模组）与 `POST /api/git/update`（body `{ ids: string[] }`，非空）。`ids` 只接受当前实例扫描结果里 `source=git` 的 `path_hash`，未知或非 Git 模组 `400 invalid_request`，没有可处理模组 `400`。均返回 `202 + task_id`；任务 kind 分别为 `git-check` / `git-update`，任一 `git-install` / `git-check` / `git-update` 未终态时 `409 conflict`。task `detail` 只回 `path_hash`、展示名、状态与提交短 hash / 数量，不含绝对路径（H12） | 拉取 / 更新受网络与仓库大小影响，沿用任务模型；只允许操作扫描结果中的 Git 模组，前端无法借端点碰任意路径（I4）；三类任务互斥避免并发 fetch / 写工作区 | 同步 200 返回（网络慢时请求阻塞且不可取消）；按 `id` 传真实路径（路径泄露且可越权操作任意仓库）；允许检查与更新并行（同仓库竞态） | `crates/server/src/git.rs`、`crates/server/src/lib.rs` |
| D4 | Git 更新执行语义 | `git-update` 顺序处理所选仓库，逐项调用 `sync_repository`（GitHub HTTPS 沿用安装时的内存 token 凭据；超时 300 s，支持取消）；结果项为 `updated { from, to }` / `up_to_date` / `ahead` / `dirty` / `diverged` / `error`。全部成功或无需更新时任务 `succeeded`；任一项失败时任务 `failed` 并在 `detail` 保留逐项结果；只要有更新，完成后重新扫描当前实例、替换内存模组列表并推 `mods_changed`，不改激活顺序 | `sync_repository` 已保证脏工作区 / 分叉不写工作区（I2）；逐项报告比整体失败更利于定位；重新扫描让列表反映版本 / 文件变化 | 遇到脏工作区自动 stash / 强制重置（可能丢用户改动）；分叉时 merge / rebase（引入冲突与不可回退）；全部成功或全部失败一刀切（看不到部分结果） | `crates/server/src/git.rs`、`crates/integrations/src/git/sync.rs` |
| D5 | ZIP 安装端点与来源 | 新增 `POST /api/mods/install-zip`（JSON `{ url, name?, conflict? }`，`url` 仅 http/https，`conflict` 取 `abort`（默认）/ `skip` / `overwrite`）；新增 `POST /api/mods/install-zip/upload?name=<文件名>&conflict=<...>`（body 为 `application/zip` 原始字节，沿用 64 MiB 请求体上限）。返回 `202 + task_id`，任务 kind `zip-install`；设置只读 `409`；已有未终态 `zip-install` 任务 `409 conflict`；URL 非法 / 文件名为空或含路径分隔符 / 控制字符 / `..` / 非 ZIP 魔数 `400` | 不新增多部分解析依赖即可同时覆盖「URL 下载」与「本地上传」；沿用全局 body 上限与任务模型；`name` 只用于裸模组的目录名与展示，服务端做安全字符校验 | 只支持 URL（原版还有本地选择）；引入 multipart 依赖或 base64 JSON（增加依赖 / 体积与内存放大）；接受任意本机路径由 server 解压（前端可指定任意路径） | `crates/server/src/mods_zip.rs`、`crates/server/src/lib.rs`、`crates/integrations/src/git/install.rs`、`crates/integrations/src/archive.rs` |
| D6 | ZIP 布局与冲突策略 | 解压到 `local_folder` 同盘临时目录（复用 `extract_zip_lenient`，跳过越界路径与符号链接）：根目录直接含 `About/About.xml` 视为裸模组，目标 `local_folder/<name>`；否则取直接含 `About/About.xml` 的顶层目录为模组根，逐个目标 `local_folder/<目录名>`；没有模组根拒绝。`abort` 遇到已有非空目标不写盘，任务 `failed` 且 `detail.code="zip_conflict"`（含冲突目录名与数量）；`skip` 只写入目标中不存在的文件；`overwrite` 先把受影响目标完整备份到 `backups/mods/zip-<时间戳>/`，再按归档内容覆盖同名文件、保留归档外旧文件；任一移动失败回滚本次已移动目标并恢复备份 | 布局识别覆盖裸模组、单层包装（`About` 在顶层目录）与多模组归档；`skip` / `overwrite` 的逐文件合并语义对齐 Python `_extract_zip_to_path`；备份与回滚满足 I3 | 目标非空一律拒绝（无法覆盖升级既有模组）；`overwrite` 直接删目录重建（丢归档外文件且失败不可恢复）；按整包冲突而非逐文件处理（与 Python 行为不一致） | `crates/integrations/src/git/install.rs`、`crates/server/src/mods_zip.rs` |
| D7 | 前端入口与交互 | 模组页操作栏新增「Git 更新」与「安装 ZIP」两个入口（`GitUpdateDialog.svelte`、`ZipInstallDialog.svelte`）：Git 弹窗从当前模组列表筛出 `source=git`，可「检查更新」并按状态分组、多选后先 `ConfirmDialog` 再「更新所选」；ZIP 弹窗支持 URL 输入与本地 `.zip` 文件选择、冲突策略选择，提交前二次确认，任务失败为 `zip_conflict` 时提示并让用户改选跳过 / 覆盖后重新提交；只读或对应能力不可用时禁用并说明原因；成功 / 部分失败后刷新模组与 bootstrap，复用现有任务轮询、toast 与中英文案；不新增一级导航 | 与现有 Workshop 更新 / Steam 浏览器入口同一操作栏和弹窗风格（ADR 0021 D6）；本地文件用 `<input type="file">` 读取后以原始字节上传，不依赖壳新增原生命令 | 新增一级页面或侧栏（超出五页导航，ADR 0010）；前端直接执行 git / 解压（绕过路径隔离、任务与只读门控）；把冲突选择做成无确认静默覆盖 | `apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/components/tools/GitUpdateDialog.svelte`、`apps/desktop/src/components/tools/ZipInstallDialog.svelte`、`apps/desktop/src/lib/i18n/` |

门禁：`Proposed` → `Accepted` 前本表不得有「待定」。

## 不变量

- **I1 只操作已知模组**：`/api/git/check` 与 `/api/git/update` 只接受当前实例扫描结果里的 `source=git` 模组 `path_hash`；请求体不接受绝对路径或仓库 URL。
- **I2 Git 更新不覆盖本地改动**：脏工作区 / 分叉 / detached HEAD 由 `sync_repository` 在写工作区前拒绝，对应仓库文件保持不变；检查动作不修改工作区。
- **I3 ZIP 写前可回退**：`abort` / `skip` / 校验失败不覆盖既有文件；`overwrite` 覆盖前把受影响目标备份到 `backups/mods/zip-*`，失败回滚；ZIP 解压沿用 lenient 防护，跳过越界路径与符号链接。
- **I4 路径零泄露**：新端点响应、任务 `detail` 与错误消息不含真实绝对路径（H12）；只回 `path_hash`、模组展示名、目录名、状态与数量。
- **I5 状态一致**：任何成功写入模组目录的 Git 更新 / ZIP 安装完成后，重新扫描当前实例并广播 `mods_changed`；不直接修改 `ModsConfig.xml` 或激活顺序。
- **I6 互斥与取消**：同一时间最多一个 `git-install` / `git-check` / `git-update` 与一个 `zip-install` 未终态任务；取消时停止下载 / 剩余仓库处理与文件移动，临时目录清理，不留下半成品。

## 方案

### 接口与数据流

1. `POST /api/git/check` → `202 { task_id }`，任务 `git-check`：`GitCheckDetail = { items: [{ id, name, status, ahead?, behind?, message? }] }`，`status` 取 `up_to_date | update_available | ahead | diverged | error`；单仓库失败只记该条 `error`，任务本身在产出完整报告后 `succeeded`（内部致命错误才 `failed`）。
2. `POST /api/git/update` → `202 { task_id }`，任务 `git-update`：`GitUpdateDetail = { items: [{ id, name, outcome, from?, to?, message? }], updated, failed }`，`outcome` 取 `updated | up_to_date | ahead | dirty | diverged | error`；`updated > 0` 时重扫并推 `mods_changed`。
3. `POST /api/mods/install-zip` / `POST /api/mods/install-zip/upload` → `202 { task_id }`，任务 `zip-install`：下载（`HttpClient::download_to_file`，可取消）或落盘上传字节到任务临时目录 → 解压识别模组根 → 按 `conflict` 校验 / 备份 / 移动 → 重扫并推 `mods_changed`。成功 `detail = ZipInstallDetail = { installed: string[], skipped_files, overwritten_files, backup_name? }`；冲突时失败 `detail = { code: "zip_conflict", conflicts: string[], conflict_count }`。
4. 前端 `api.ts` / `mockApi.ts` 增加 `checkGitMods` / `updateGitMods` / `installZipFromUrl` / `installZipUpload`；`types.ts` 增加对应请求 / 结果类型；辅助状态分组与文件名校验放 `gitUpdate.ts` / `zipInstall.ts` 并提供单测；两个弹窗复用 `Modal` / `ConfirmDialog` / 任务轮询与 toast。

### 兼容与迁移

无破坏性变更：不新增或修改 `settings.json` / `dbs/aux.db` schema，不改既有端点响应；只新增两个 Git 端点、两个 ZIP 端点与前端入口。GitHub Release 跟踪表留待后续子 ADR。

### 边界与例外

- 无 Git 模组 / 传入空 `ids` 的更新请求 `400 invalid_request`；检查请求 `ids` 为空数组视同全部。
- ZIP 上传文件名为空、含 `/` `\`、控制字符、`.` / `..` 或超过 128 字符 `400`；ZIP 无 `About/About.xml`、解压失败、下载非 2xx / 超时按任务失败并给出固定中文原因，不回显临时路径。
- 覆盖策略的备份只保留在 `backups/mods/`，不自动清理；`skip` 只写新文件，不备份未改动文件。
- 网络下载 / git fetch 受离线影响时任务失败并保留详情，可重试；令牌只进入 libgit2 内存凭据，不进入 URL、日志、任务消息或磁盘。

## 测试清单

- **integrations 单测 / 集成**：`check_repository` 覆盖已最新、远端领先、本地领先、分叉；`sync_repository` 既有脏工作区 / 分叉 / fast-forward 用例保持通过；ZIP 安装覆盖裸模组、顶层模组目录、多模组归档、缺 `About`、越界条目跳过、`abort` / `skip` / `overwrite` 冲突处理、覆盖备份与失败回滚。
- **HTTP E2E**：401；只读 409；无 Git 模组 / 非 Git id 400；并发 `git-check` / `git-update` 409；本地 bare origin fixture 上检查 → 更新 → 重扫推事件；ZIP URL（wiremock）与原始字节上传、文件名 / 魔数非法 400、冲突 `zip_conflict` detail、成功重扫与事件；响应与任务 detail 不含临时目录路径。
- **前端**：`api.test.ts` / `mockApi.test.ts` 覆盖新端点；`gitUpdate` / `zipInstall` 纯函数单测覆盖状态分组、禁用原因与文件名校验；组件交互（禁用态、二次确认、取消不请求、成功后刷新）随现有测试方式验证；`npm test`、`npm run check`、`npm run build` 绿。
- **门禁**：`make check-fast`、`make check`、`make ui`；文档变更跑 `make doc-lint` / `make constraint-check` / `make adr-check`。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | `check_repository`、`POST /api/git/check`、`POST /api/git/update`、任务 detail / 互斥 / 重扫、前端 Git 更新弹窗与入口、类型 / mock / i18n、规格书 | 中（网络与脏工作区 / 分叉边界） |
| **P1** | ZIP 布局识别与冲突策略、`POST /api/mods/install-zip` 与上传端点、备份回滚、前端安装 ZIP 弹窗与入口、类型 / mock / i18n、规格书 | 中（归档布局与覆盖回滚） |

## 后果

- **正向**：补齐 P4 的本地 Git 更新与 ZIP 安装两条主链路；Git 更新只用 fast-forward 且不碰本地改动；ZIP 覆盖有备份可回退；不新增依赖、配置或数据库 schema。
- **负向**：新增两个弹窗与四个端点，Git 检查 / 更新为串行任务，仓库多时耗时；ZIP 上传受 64 MiB 请求体限制，超大归档需改用 URL。
- **风险与缓解**：libgit2 在 Windows 上对本地 `file://` 与凭据行为需用离线 fixture 固定；ZIP 覆盖部分失败用整批备份 + 回滚测试兜底；本地文件选择依赖浏览器 `File` 读取，桌面壳与浏览器模式行为一致。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/integrations/src/git/sync.rs`、`crates/server/src/git.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/tools/GitUpdateDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/gitUpdate.ts` | `crates/server/tests/api_e2e.rs`、`crates/integrations/tests/git_sync.rs`、`apps/desktop/src/lib/gitUpdate.test.ts` | `1ec63f4` |
| P1 | 已落地 | `crates/integrations/src/git/install.rs`、`crates/server/src/mods_zip.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/tools/ZipInstallDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/zipInstall.ts` | `crates/server/tests/api_e2e.rs`、`crates/integrations/tests/git_local.rs`、`apps/desktop/src/lib/zipInstall.test.ts` | `e9bdecc` |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented，P0（`1ec63f4`）与 P1（`e9bdecc`）均已落地。
- 已完成：现状核对与契约草案；P0（`check_repository`、`POST /api/git/check`、`POST /api/git/update`、任务 detail / 互斥 / 重扫、前端 Git 更新弹窗与入口、类型 / mock / i18n、规格书）；P1（ZIP 布局识别与 `abort` / `skip` / `overwrite` 冲突策略、备份与失败回滚、`POST /api/mods/install-zip` 与上传端点、`ZipInstallDialog` / ModsPage 入口、类型 / API / mock / i18n / `zipInstall.ts`、S0006 / S0007 更新）。
- 下一步：为 P4 其余项另起草子 ADR（GitHub Release 模组生命周期、TODDS 首选项、应用更新下载替换），并推进 ADR 0012 P5。
- 已知坑：Git 模组靠 `.git` 目录识别；`sync_repository` 对脏工作区 / 分叉拒绝发生在写工作区前；ZIP lenient 解压会静默跳过越界条目；上传端点使用原始字节而非 multipart，受 64 MiB 限制；`zip_conflict` detail 只含目录名 / 数量；覆盖备份留在 `backups/mods/zip-*` 不自动清理；任务 detail 不得含真实路径；S0006 / S0007 已逼近 32KB 上限，新增契约需同步压缩既有文案；前端暂无组件测试框架，交互门控由纯函数单测与 api / mock 测试覆盖。