# ADR 0034: 应用更新源切换为 CNB 自有发布页

Status: Implemented
日期：2026-12-18
相关 ADR：ADR 0027（应用更新下载与桌面壳安装交接）、ADR 0033（项目更名为 riman）
相关规格：S0013、S0007
相关约束：H4、H5、H12、H14、H19（口径沿用：外部请求限速退避、无网络降级；不改 H 台账）

## 背景

- ADR 0033 D5 把「应用更新源仍沿用既有 GitHub release 仓库 `RimSort/RimSort`」列为更名边界，留待单独方案切换。
- 用户明确要求更新源改用 CNB 自有源：`cnb.cool/gkzhou/riman`（仓库 remote 已在该地址）。
- 现状：`crates/server/src/github.rs` 与 `crates/server/src/app_update.rs` 用 `GitHubClient` 调
  GitHub REST `GET /repos/{owner}/{repo}/releases/latest`，按 GitHub release JSON 取资产，要求 `digest` 为
  `sha256:<hex>`；公开端点 `POST /api/github/update/check`、`POST /api/github/update/download` 与设置字段
  `github_update_check_enabled` 已固化在 S0007 / S0013 与前端 `IntegrationsPanel.svelte`。
- CNB 平台实测（2026-12-18，本机 PowerShell / curl 对 `cnb.cool` 与公开仓库样本验证）：
  - OpenAPI（`https://api.cnb.cool/swagger.json`）全部 release 端点（`/{repo}/-/releases/latest`、
    `/{repo}/-/releases/tags/{tag}`、`/{repo}/-/releases/download/{tag}/{filename}` 等）要求
    `Authorization: Bearer <访问令牌>`（权限 `repo-release:r`）；匿名访问一律 401（公开仓库也 401），
    不能作为免配置的客户端更新检查接口。
  - 公开仓库的匿名 Web 路由可用：`GET https://cnb.cool/{org}/{repo}/-/releases/latest` 307 到
    `/{org}/{repo}/-/releases/tag/{tag}`；详情页 SSR 内嵌
    `<script id="__NEXT_DATA__" type="application/json">`，其中
    `props.pageProps.releasesDetailData.release` 含 `tagRef`（`refs/tags/<tag>`）、`title`、`body`、
    `isPrerelease`、`isDraft`、`publishedAt` 与 `assets[{ name, path, sizeInByte, hashAlgo, hashValue }]`
    （`hashAlgo` 为 `sha256` 时 `hashValue` 即 64 位十六进制摘要）；`tagName` 同时在 `props.pageProps.tagName`。
  - 资产 `path` 指向 `/{org}/{repo}/-/releases/download/{tag}/{filename}`，匿名 GET 返回 302 到
    `asset.cnb.cool` 的有时效签名地址；匿名 HEAD 返回 200 与 `Content-Length`。
  - `gkzhou/riman` 当前为私有仓库：匿名访问发布页 / git 路由返回 404 / 401，匿名更新检查会得到 404。

## 决策记录

| 编号 | 决策 | 理由 | 否决的方案 |
|---|---|---|---|
| D1 | 发布源改为 CNB 自有仓库 `gkzhou/riman`（组织 / 仓库常量集中在 `crates/server/src/github.rs`） | 用户指定使用 CNB 自有源；发布与代码同仓，tag 即版本 | 继续沿用 `RimSort/RimSort`（与项目身份脱节）；改用 GitHub 自有仓库（用户已选 CNB） |
| D2 | 新增 `riman_integrations::cnb::CnbReleaseClient`，匿名读取 CNB 公开发布页：`GET {base}/{org}/{repo}/-/releases/latest` 跟随 307 到 `/-/releases/tag/{tag}`，解析 `__NEXT_DATA__` 的 `props.pageProps.releasesDetailData.release` 映射到现有 `Release` / `ReleaseAsset` | OpenAPI 必须令牌，不能要求每个桌面用户申请 CNB token；发布页与下载路由公开可读；复用现有 `Release` 模型与 `select_asset` / 版本比较逻辑 | 调 CNB OpenAPI（需要用户配置 CNB 访问令牌，增加新设置 / 密钥存储 / UI，且默认不可用）；用 `git ls-remote` 查 tag（需要 git 可执行文件与仓库公开，拿不到摘要）；用 `api.cnb.cool` 匿名（稳定 401） |
| D3 | 摘要取资产 `hashAlgo=sha256` 且 `hashValue` 非空拼成 `sha256:<hex>`；其它算法 / 空值视为无摘要（`update.missing_digest`）；下载地址取资产 `path`（`/-/releases/download/{tag}/{filename}`），客户端跟随 302 到 `asset.cnb.cool` 签名地址 | 保留 ADR 0027 / S0013 的「必须有 sha256 摘要、100 MiB 上限、`.part` 原子替换」不变量；页面已提供每个资产的 sha256 与大小 | 跳过摘要校验（破坏供应链校验不变量）；硬编码 `latest/download/{name}`（拿不到摘要与大小，且不等于当前 release 资产清单） |
| D4 | 契约与命名边界：HTTP 端点路径 `/api/github/update/check`、`/api/github/update/download`、设置字段 `github_update_check_enabled`、任务 kind `app-update`、成功 / 失败 detail 结构与前端调用保持兼容；错误码前缀从 `github.*` 改为 `cnb.*`（`CnbError::code()`），失败固定中文文案改述为 CNB；检查 / 下载不再解析或发送 GitHub token | 端点与设置字段是已发布 API / 配置 schema，改名破坏客户端与已有配置；错误码在 S0013 内定义、前端不按它分支，改前缀避免把 CNB 失败误标成 GitHub | 新增 `/api/cnb/*` 端点并迁移前端（破坏 S0006 / S0007 / S0013 契约，需改 mock / types）；继续用 `github.*` 错误码（错误归因失真） |
| D5 | 状态注入与测试：`AppState` 新增 `cnb_base`（默认 `https://cnb.cool/`，`set_cnb_base` 供测试指向回环 stub）；E2E stub 模拟 307 → 详情页 HTML → 下载字节；integrations 新增 `cnb_mock` 覆盖解析 / 重定向 / 重试 / 校验 | 与现有 `github_base` / `rentry_base` 注入模式一致，测试不联网（H14） | 测试直连 cnb.cool（违反 H14，且私有仓库下不可测） |
| D6 | 仓库公开是前置条件：CNB 匿名发布页与附件下载只对公开仓库可用；`gkzhou/riman` 私有期间匿名 404 按无发布处理（检查 `available=false`；下载任务 `cnb.not_found` 固定文案）。本次不新增 CNB 访问令牌配置，私有仓库场景另立 ADR | 不引入新的密钥设置与授权流程；公开分发应用本就要求发布仓库可公开读取 | 内置一次性 / 个人令牌（H12 风险，泄露即失效）；自动抓取 CNB cookie（不可靠且涉凭据） |

## 不变量

- **I1** 只提示最新稳定版：`isPrerelease=false`、`isDraft=false` 且 tag 比当前版本新（沿用 ADR 0027 / S0013）。
- **I2** 缺 sha256 摘要、摘要不符、超过 100 MiB、取消都不得写入 `PreparedUpdate`，`.part` 不残留。
- **I3** 更新请求不携带任何凭据；错误与任务消息不含本机路径、原始 HTML、响应体或 token（H12）。
- **I4** HTTP 端点、设置 schema、任务 `kind` 与 detail 结构不变；失败码前缀改为 `cnb.*`（其余 `update.*` 不变）。
- **I5** 外部请求限速 + 退避重试；无网络或响应异常降级为 `502 upstream_error` / 固定失败文案，不影响应用其它功能（H19）。

## 方案

### 集成层（`crates/integrations/src/cnb.rs`）

- `CnbError`：`Unauthorized` / `Forbidden` / `NotFound` / `RateLimited` / `Server` / `Network` / `Decode` /
  `Validation` / `Io` / `Cancelled` / `Unexpected`，`code()` 为 `cnb.*`。
- `CnbConfig` / `CnbReleaseClient`：默认 `base_url = https://cnb.cool/`、超时 30 s（下载 300 s）、
  最小请求间隔 250 ms、最多 3 次重试（429 尊重 `Retry-After`、上限等待 5 s；5xx / 网络指数退避）。
  跟随最多 10 次重定向；不设置任何认证头。
- `latest_release(org, repo)`：`GET {base}/{org}/{repo}/-/releases/latest`；404 → `Ok(None)`；
  最终 URL 不是 `/{org}/{repo}/-/releases/tag/<tag>` → `Ok(None)`（无发布降级）；
  否则读取 HTML（上限 4 MiB），提取 `id="__NEXT_DATA__"` 脚本 JSON，解析
  `props.pageProps.releasesDetailData.release`：
  - `tag_name`：`tagRef` 去 `refs/tags/` → `pageProps.tagName` → URL 段；
  - `name` / `body` / `published_at` / `prerelease` / `draft` 分别取 `title` / `body` / `publishedAt` /
    `isPrerelease` / `isDraft`；
  - 资产：`name` 必填；下载 URL 取 `path`（相对路径按 `base_url` 解析，缺省拼
    `/{org}/{repo}/-/releases/download/{tag}/{name}`）；`size` 取 `sizeInByte`；
    `digest` 仅在 `hashAlgo=sha256` 且 `hashValue` 非空时生成 `sha256:<hex>`。
  - 缺 `__NEXT_DATA__` / `pageProps` / `release` 详情或 JSON 非法 → `cnb.decode`。
- `download(url, destination, cancel)`：流式写文件，分片可取消；跟随 302 到签名地址（不发送凭据）。

### 更新流程（`crates/integrations/src/update.rs`）

- `UpdateError::GitHub(#[from] GitHubError)` 改为 `UpdateError::Cnb(#[from] CnbError)`；其余 `update.*` 错误不变。
- `check_for_app_update` / `download_and_prepare` 的客户端参数改为 `&CnbReleaseClient`；
  稳定版过滤、版本比较、`select_asset`、100 MiB 上限、sha256 校验与 `.part` 原子替换逻辑不动。

### 服务端（`crates/server/src/{github.rs,app_update.rs,state.rs}`）

- `UPDATE_OWNER = "gkzhou"`、`UPDATE_REPO = "riman"`；`check_update` 与 `download` 改用
  `state.cnb_base()` 构造 `CnbReleaseClient`（`update_release_client`，超时 15 s），不再解析 / 注入 GitHub token。
- `AppState` 新增 `cnb_base: RwLock<String>`，默认 `https://cnb.cool/`，提供 `set_cnb_base` / `cnb_base`。
- `api_error_from_cnb`：`Validation` → `400`，`Cancelled` → `409`，其余 → `502 upstream_error`。
- `UpdateFailure::from_cnb_error` 固定中文文案：`cnb.unauthorized` / `cnb.forbidden`「CNB 拒绝访问，请确认发布仓库可公开访问」、
  `cnb.rate_limited`「CNB 请求触发限流，请稍后重试」、`cnb.not_found`「未找到可用的版本发布信息」、
  `cnb.network` / `cnb.server` / `cnb.unexpected`「连接 CNB 失败，请检查网络后重试」、
  `cnb.decode` / `cnb.validation`「CNB 返回的更新信息无效」、`cnb.io`「写入安装包缓存失败」、`cnb.cancelled`「已取消」。
- 关闭更新检查的提示改为「已关闭更新检查（设置项 github_update_check_enabled）」；前端 i18n
  `integrations.github.update.disabled` 改为「已关闭更新检查」/「Update check is disabled」。

### 文档与测试

- 新增本 ADR；更新 S0013、S0007 与 ADR 0033 交接；不改 CONSTRAINTS H 条目口径。
- `crates/integrations/src/cnb.rs` 单测：页面解析、tag / 资产回退、非 sha256 摘要忽略、缺 `__NEXT_DATA__` 报错、slug 校验。
- `crates/integrations/tests/cnb_mock.rs`：307 → 详情页解析、404 / 非详情页降级、解析失败报错、
  只提示更新的稳定版（含预发布忽略）、500 退避重试、下载 302 跟随 + sha256 校验 / 摘要不符 / 缺摘要、请求无 `Authorization`。
- `crates/server/tests/api_e2e.rs`：app-update stub 改为 CNB 发布页（307 → 详情页 HTML → 下载路由），
  `set_github_base` 改为 `set_cnb_base`；检查 / 下载 / 缺摘要 / 摘要不符 / 不支持安装器 / 超限 / 取消 / 单飞全部保留。

## 测试清单

- `cargo test -p riman-integrations --lib cnb::`
- `cargo test -p riman-integrations --test cnb_mock`
- `cargo test -p riman-integrations`
- `cargo test -p riman-server --test api_e2e github_update`
- `make check-fast`、`make check`、`make ui`、`apps/desktop` 下 `npm test`

## 后果

- 正向：应用更新与代码 / 发布同仓（CNB），不再引用外部 `RimSort/RimSort` 发布源；更新请求不需要任何凭据；
  摘要与大小仍来自发布页，校验不变量不变；端点与配置兼容。
- 负向 / 风险：
  - 解析依赖 CNB 发布详情页的 Next.js `__NEXT_DATA__` SSR 结构；页面改版会返回 `cnb.decode`
    （`502 upstream_error` / 固定失败文案），不会误报可更新。后续可改用 CNB OpenAPI（见 D6 另立 ADR）。
  - `gkzhou/riman` 当前为私有仓库时匿名检查得到 404 → `available=false`；**面向用户发布前需将仓库设为公开**，
    并把完整安装包资产挂到 CNB Release（`riman-<版本>-<os>-<arch>[-setup].<ext>`，由 `scripts/package.mjs` 产物上传）。
  - CNB 下载 302 到 `asset.cnb.cool` 有时效签名地址：每次下载任务都从发布页重新取 `path` 并跟随重定向，不缓存签名 URL。
  - CNB 发布页地址 `cnb.cool` 与签名下载域名 `asset.cnb.cool` 成为新的外部依赖域（与 `github.com`、`rentry.co` 同类）。
  - 失败码前缀从 `github.*` 变 `cnb.*`：如有外部脚本匹配旧码需同步调整（仓内前端 / 测试已同步）。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/integrations/src/cnb.rs`、`crates/integrations/src/update.rs`、`crates/server/src/github.rs`、`crates/server/src/app_update.rs`、`crates/server/src/state.rs` | `crates/integrations/src/cnb.rs`、`crates/integrations/tests/cnb_mock.rs`、`crates/server/tests/api_e2e.rs` | 1e875b3 |
| P1 | 已落地 | `docs/adr/0034-cnb-update-source.md`、`docs/specs/0013-app-update.md`、`docs/specs/0007-http-api-integrations.md`、`docs/adr/0033-rename-to-riman.md`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` | `make check-fast`、`make check` | 1e875b3 |

## 交接（会话结束更新）

- 当前阶段：Implemented，P0 / P1 均已落地并通过门禁（2026-12-18）。
- 已完成：CNB 公开发布页客户端与更新适配、服务端接线与状态注入、单测 / mock / E2E、规格书与 ADR 0033 / 0034 更新、i18n 关闭提示文案。
- 下一步：把 `gkzhou/riman` 设为公开仓库；在 CNB 创建标记为 latest 的 Release 并上传各平台安装包（含 sha256）；真实发布页冒烟一次 `POST /api/github/update/check`；如后续必须支持私有仓库，另立 ADR 设计 CNB 访问令牌配置。
- 已知坑：CNB 详情页解析依赖 `__NEXT_DATA__`；私有仓库匿名 404 会表现为「无更新」；下载 302 目标为 `asset.cnb.cool`；`docs/specs/0013-app-update.md` 与 ADR 0027 中旧 GitHub 源表述由本 ADR 取代。