# ADR 0006: Git 与 GitHub 集成——libgit2 做本地操作，REST 只做必要的六件事

Status: Implemented
Date: 2026-12-15
Related: ADR 0005、ADR 0008；Python 原版 `app/utils/git_utils.py`、`app/utils/git_worker.py`、`app/utils/github/provider.py`、`app/utils/github/installer.py`、`app/utils/github/updater.py`

## 背景

Python 版把 Git 与 GitHub 能力用于四件事：从仓库安装 / 更新模组、克隆与同步数据库仓库、
向数据库仓库提 PR、检查应用自身更新。实现上同时依赖 `pygit2`（libgit2 绑定）与 `PyGithub`（REST 封装），
并在 `app/utils/pygit2_loader.py` 里专门处理 libgit2 的 TLS 证书路径问题（上游 issue #2234）。

迁移时的关键约束：**用户的仓库凭据不能因为换语言而丢**，也**不能把 token 写进新文件**。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | Git 实现 | `git2`（libgit2 绑定），与 Python 版同源，行为差异最小 | 复刻现有 clone / pull / commit / push 语义 | 调 `git` CLI：依赖用户装 Git，输出解析脆弱 | `crates/integrations/src/git/mod.rs` |
| D2 | GitHub API | 直接用 `reqwest` 封装 6 个端点：release 列表、release 详情、仓库信息、分支、提交、PR 创建 | 只用到少量端点，不值得引入完整 SDK | `octocrab`：依赖树大、版本节奏不受控 | `crates/integrations/src/github/mod.rs` |
| D3 | Token 存储 | 迁移期仍读 `settings.json` 的 `github_token`；首次启动提示迁移到系统凭据库（`keyring`），迁移成功后清空该字段 | 不打断老用户；长期不落明文 | ① 直接强制 keychain：无 keyring 的 Linux 环境会阻断；② 永远明文：违反 H12 | `crates/integrations/src/secret.rs` |
| D4 | 凭据使用 | 仅用于 `https://github.com` 请求；不随日志、错误、崩溃报告输出；UI 只显示掩码 | H12 | 把 token 拼进 clone URL：会进入 `.git/config` 与进程列表 | `crates/integrations/src/github/auth.rs` |
| D5 | 数据库仓库同步 | `fetch` → 比较 → 有本地未提交改动则拒绝 `pull` 并提示；不做隐式 merge / rebase | 用户手改的库不能被静默覆盖 | 自动 stash + pull + pop：冲突时状态更难解释 | `crates/integrations/src/git/sync.rs` |
| D6 | 模组仓库安装 | clone 到临时目录 → 校验含 `About/About.xml` → 移入目标目录 | 避免半克隆目录被当成模组 | 直接 clone 到最终目录：失败留下坏目录 | `crates/integrations/src/git/install.rs` |
| D7 | 应用更新 | 读 GitHub Releases 最新 tag → 下载资产 → 校验 sha256 → 交给平台安装器（Windows 退出后替换，Linux AppImage 自替换） | 与现有发布流程一致 | 自建更新服务：多一套运维 | `crates/integrations/src/update.rs` |
| D8 | 网络失败 | 所有操作可取消、超时可配；失败保留现状并给出可读原因（DNS / 证书 / 认证 / 冲突） | 用户需要知道「是网络还是权限」 | 统一报「操作失败」：无法自助排查 | `crates/integrations/src/git/error.rs` |

## 不变量

- **I1 凭据不落盘（新文件）**：除迁移期的旧字段外，token 不出现在任何仓库文件、日志、URL、进程参数中。
- **I2 工作树不被破坏**：任何同步失败后，本地文件内容与操作前一致。
- **I3 可取消**：长操作（clone / fetch）响应取消请求，不留半成品目录。
- **I4 认证失败可区分**：401 / 403 / 私钥口令错误分别映射为不同错误码。

## 方案

### 端点清单

| 用途 | 方法 | 路径 |
|---|---|---|
| 最新 release | GET | `/repos/{owner}/{repo}/releases/latest` |
| release 列表 | GET | `/repos/{owner}/{repo}/releases` |
| 仓库信息 | GET | `/repos/{owner}/{repo}` |
| 分支列表 | GET | `/repos/{owner}/{repo}/branches` |
| 创建分支 / 提交 | POST / PUT | `/repos/{owner}/{repo}/git/refs`、`/contents/{path}` |
| 创建 PR | POST | `/repos/{owner}/{repo}/pulls` |

### 凭据解析顺序

1. 系统凭据库（`keyring`，服务名 `rimsort.github`，账户名 = 用户名）。
2. `settings.json` 的 `github_token`（迁移期兼容）。
3. 环境变量 `RIMSORT_GITHUB_TOKEN`（CI / 高级用户）。

三处都没有 → 只读功能可用，写操作入口置灰并提示。

### 兼容与迁移

- 旧 token 迁移：首次成功写入 keyring 后，把 `settings.json` 中的 `github_token` 置空并写 `token_migrated_at`。
- 迁移失败（无 keyring 后端）：保留原字段，UI 标注「明文存储」。

### 边界与例外

- 私有仓库：支持 token；SSH 凭据交给系统 `ssh-agent`，不自建密钥管理。
- 浅克隆：默认 `depth=1`，需要历史时由用户显式选择完整克隆。libgit2 的本地 `file` 传输不支持
  shallow，此时自动回退为完整克隆（`CloneOutcome::shallow = false`），不把本地仓库源判死。
- 仓库体积超限（> 2 GB）：拒绝并提示改用 SteamCMD / 手动安装。

## 测试清单

- 单测：URL 构造、错误码映射、凭据解析顺序、token 掩码。
- 集成：本地 bare 仓库做 clone / commit / push（`file://`），不访问网络。
- Mock：GitHub REST 200 / 401 / 403 / 404 / 速率限制。
- 手动：真实 token 拉一次 release 列表；对测试仓库提一次 PR（用一次性分支）。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | git2 基础操作 + 错误映射 + 本地 bare 仓库测试 | 中 |
| **P1** | GitHub REST + 更新检查 + token 迁移 | 中 |
| **P2** | PR 流程、私有仓库、浅克隆策略 | 中 |

## 后果

- **正向**：Git 行为与 Python 版同源；token 有了退出明文的路径。
- **负向**：`git2` 引入 libgit2 编译产物，安装包会增大（计入 H1 预算）。
- **风险与缓解**：libgit2 的 TLS 证书路径在不同平台差异大；P0 先做「HTTPS 可用性自检」，失败时给出可操作提示而不是泛化错误。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/integrations/src/git/mod.rs`、`crates/integrations/src/git/error.rs`、`crates/integrations/src/cancel.rs` | `crates/integrations/tests/git_local.rs` | `4107ee3` |
| P1 | 已落地 | `crates/integrations/src/github/mod.rs`、`crates/integrations/src/github/auth.rs`、`crates/integrations/src/secret.rs`、`crates/integrations/src/update.rs` | `crates/integrations/tests/github_mock.rs` | `4107ee3` |
| P2 | 已落地 | `crates/integrations/src/git/sync.rs`、`crates/integrations/src/git/install.rs`、`crates/integrations/src/github/mod.rs` | `crates/integrations/tests/git_sync.rs`、`crates/integrations/tests/git_local.rs` | `4107ee3` |
| HTTP 接线 | 已落地 | `crates/server/src/git.rs`、`crates/server/src/github.rs`、`crates/integrations/src/git/mod.rs`（`parse_repo_url`）、`crates/server/src/state.rs`、`crates/server/src/lib.rs` | `crates/server/tests/api_e2e.rs`（Git / GitHub 5 例）、`crates/integrations/src/git/mod.rs`（URL 解析单测） | `84113f8` |
| HTTP 写面（PR） | 已落地 | `crates/server/src/github.rs`（`POST /api/github/pull-request`）、`crates/server/src/lib.rs`、`apps/desktop/src/lib/types.ts` | `crates/server/tests/api_e2e.rs`（PR 3 例：成功 / 参数与无 token / 上游认证失败）、`crates/server/src/github.rs`（PR 校验 2 例单测） | `4495ae9` |

## 交接（会话结束更新）

- 当前阶段：P0–P2 全部落地（集成层），代码主体在 `4107ee3`（并行批次提交，含
  integrations 全部模块），克隆失败清理见 `4299ff4`；server HTTP 面已接 Git 模组安装、
  GitHub 状态与更新检查（`84113f8`），以及 GitHub PR 写操作（`4495ae9`）
- 已完成：git2 打开 / 克隆 / fetch / pull / push / 提交 / 状态 / 分歧比较；20 类错误码与脱敏；
  可取消与超时；GitHub REST 六类端点、限速与重试、release 资产下载；凭据解析（keyring →
  settings → 环境变量）与明文迁移；数据库仓库 fast-forward 同步；模组 git / zip 安装；
  应用更新检查与 sha256 校验。测试：`cargo test -p rimsort-integrations` 全绿。
  HTTP 接线（`84113f8`）：`GET /api/github/status`（token 只回来源与掩码，`RIMSORT_GITHUB_TOKEN`
  启动快照可被测试覆盖保证 H14）、`POST /api/github/update/check`（无 token 也能走公开接口，
  受 `github_update_check_enabled` 控制，notes 截断 200 字符）、`POST /api/git/install`
  （`kind = git-install` 任务：URL 解析与仓库名校验在 integrations `parse_repo_url`，本地临时目录
  浅克隆 + About 校验后移入实例 `local_folder`，成功重扫并推 `mods_changed`，失败 / 取消不留目标；
  GitHub HTTPS 凭据仅以内存 `BasicCredentials` 提交给 libgit2，不拼进 URL）。
  HTTP 写面（`4495ae9`）：`POST /api/github/pull-request` 复用 integrations
  `GitHubClient::publish_pull_request`，先校验 owner / repo、分支名（含 `owner:branch` fork 头）、
  title（≤256 字符、无控制字符）与相对路径列表（1–100 个、去重），无 token 或参数非法在联网前 `400`；
  流程为查默认分支与分支列表 → 建分支（已存在则继续）→ 逐文件查 sha 并写 contents → 建 PR；
  成功返回 PR 编号 / 链接 / 状态 / 标题，GitHub 上游、认证、限流、5xx 与解析失败映射 `502`，
  422 校验拒绝映射 `400`；token 只进内存请求头，不回显
- 下一步：设置模块在迁移成功后清空 `github_token` 并写 `token_migrated_at`；桌面壳消费
  `PreparedUpdate` 做平台安装（Windows 退出后替换 / AppImage 自替换）；Linux 接 secret-service；
  前端接 GitHub PR 表单 / 发布入口
- 已知坑：本地 `file` 传输不支持 shallow，已自动回退完整克隆；Windows 上 `git2` 默认用
  schannel，企业代理环境可能需显式 CA 配置；`git2` + `reqwest` 的体积计入 H1 预算；
  `/api/git/install` 只接受 URL（含 `file://`），拒绝 URL 内嵌凭据与 Windows 保留目录名，
  目标目录按仓库名落在当前实例 `local_folder` 下，重名不会覆盖（409）；`git-install` 与同 kind
  活动任务互斥，取消为协作式；`server` 的 `git2` 仅 dev-dependency 用于离线 fixture
- 已知差距：没有单独的「HTTPS 可用性自检」接口；TLS / DNS 失败已由 `git.tls` / `git.dns`
  分类并带可操作提示（检查系统证书、代理、DNS），由 UI 在首次失败时展示
- 已知坑（PR HTTP 面）：`publish_pull_request` 的目标分支已存在时不会报错而是复用并覆盖其中同名文件，
  调用方需自行换新分支名；PR 只通过 contents API 提交 UTF-8 文本文件（单请求体上限受 GitHub 限制），
  不处理二进制或大文件；`GitHubConfig` 默认 `allow_loopback_credentials = false`，离线 stub 收不到
  `Authorization` 头，所以 E2E 验证的是请求顺序 / payload、无 token 前置 `400` 与响应 / 错误不泄露 token，
  请求头鉴权由 integrations 单测覆盖；无真实 token 时未对测试仓库实际提 PR
- 未执行：需要真实 token 的「手动拉 release 列表 / 对测试仓库提 PR」两项没有在本轮跑；
  本轮只验证了公开接口更新检查的本地 stub、本地 `file://` 仓库安装与离线 GitHub PR stub，
  未对真实 GitHub 仓库跑安装或提 PR