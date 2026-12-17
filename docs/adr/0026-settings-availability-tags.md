# ADR 0026: 设置页路径与数据库来源可用性标签与持久化

Status: Implemented
Date: 2026-12-17
Related: ADR 0015（外部库在线更新）、ADR 0016（规则与数据库工具）、ADR 0025（TODDS 已转换标签）；S0002、S0006、S0007
相关约束：H4、H5、H9、H12、H14、H18、H19

## 背景

设置页的「RimWorld 路径」与「数据库来源」目前只展示可编辑配置，不告诉用户这些路径 / 来源当前是否可用：

- 路径字段（`game_folder` / `config_folder` / `local_folder` / `workshop_folder`）在 `PATCH /api/instance` 时才校验，保存后目录被移动、删除或缺少可执行文件 / `ModsConfig.xml` 时设置页没有任何提示（`crates/server/src/instance_paths.rs`、`crates/server/src/api.rs`）。
- 数据库来源的 `external_*` 配置在 `PATCH /api/settings` 时只做形状校验，不检查本地文件是否存在、URL / Git 仓库是否可访问（`crates/server/src/api.rs`、S0002 §3.2）；用户只能在更新数据库失败后才发现配置不可用。
- 现状没有任何持久化的检测结果，重启后无法展示上次检测状态。

需求：在设置页为路径与数据库来源标明「可用 / 不可用 / 可访问 / 不可访问」等状态标签，并把最近一次检测结果持久化。新增持久化文件与 HTTP 端点属于持久化格式与对外 API 变更，按 `AGENTS.md` §3 定级为 S2，以本 ADR 固化契约。

同时设置页「数据库来源配置」的 `<select class="settings-input">` 下拉框文字与箭头重合：`apps/desktop/src/app.css` 的 `.settings-input, .text-input { padding: 0 9px; }` 选择器优先级高于全局 `select { padding-right: 24px; }`（箭头定位在 `right 7px center`），右侧箭头位被覆盖成 9px。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 总体方案与持久化文件 | 新增独立快照文件 `<root>/availability.json`（UTF-8 JSON，`schema_version = 1`，`paths` / `sources` 两组记录），每条只存配置指纹（`stable_hash`）、状态码、原因码、Unix 秒 `checked_at`；不落绝对路径、URL 或仓库地址 | 与 `settings.json` / `todds-converted.json` 语义分离；指纹可判断记录是否仍对应当前配置；不落配置值满足 H12 与 S0001 对外零路径口径 | 写进 `settings.json`（污染配置 schema 与 PATCH 白名单、迁移牵连）；放 `cache/`（ADR 0014 full 迁移会跳过 `cache/`，重启 / 迁移后丢失）；记录明文路径 / URL（泄露到磁盘与日志风险，违 H12）；不持久化只放内存（重启后标签丢失） | `crates/core/src/availability.rs`、`crates/core/src/paths.rs` |
| D2 | HTTP 契约与新鲜度 | 新增受保护端点 `GET /api/settings/availability`（只读快照，不联网）与 `POST /api/settings/availability/check`（重新检测、落盘并返回）。GET 按当前设置现算指纹：记录缺失、指纹失配或上次写入的 `unknown` 一律返回 `state="unknown"`；任一条目未检测 / 失配或 `now - checked_at > 60s`（`AVAILABILITY_TTL_SECS = 60`）时 `stale=true`。POST 在进程内互斥锁下串行执行，检测完成后整文件原子写 `availability.json`（H9），返回 `stale=false` | 页面打开只读磁盘、不触发联网；过期 / 改配置由 `stale` 驱动前端自动重检；GET 不写盘便于只读诊断；POST 串行避免并发探测与交错写盘 | 在 GET 里直接探测并写盘（打开页面即联网，违背只读语义且延迟不可控）；不做 TTL 只按指纹（目录 / 远端状态变化后标签永久陈旧）；前端直接发 /api/settings 后自行探测（探测逻辑分散、重复请求不受控）；把 `unknown` 落盘（混淆「未检测」与真实结果） | `crates/server/src/settings_availability.rs`、`crates/server/src/lib.rs`、`crates/server/src/state.rs` |
| D3 | 状态与原因码 | 状态 5 值：`available` / `unavailable` / `disabled` / `unset` / `unknown`。路径原因：`not_absolute` / `dir_missing` / `no_executable` / `no_mods_config` / `not_mods_subdir`；来源原因：`missing_file` / `unreadable_file` / `invalid_url` / `invalid_repo` / `invalid_source` / `not_found` / `forbidden` / `rate_limited` / `http_error` / `timeout` / `unreachable`。路径判定与 `PATCH /api/instance` 校验同口径（绝对路径、目录存在、`has_rimworld_executable`、`ModsConfig.xml`、`local_folder == <game_folder>/Mods`；`workshop_folder` 仅查目录存在；空值 `unset`）。五库来源统一按配置字段评估：空 → `unset`；`Disabled` → `disabled`；`Configured file path`（含历史写法 `Configured Path`）查文件存在 / 可打开；`Configured URL` 先 `validate_download_url` + `external_repo_dir_name(repo)` 再 HTTP 探测；`Configured git repository` 先 `validate_git_repo_url` + `external_repo_dir_name` 再 Git 探测；其他 → `invalid_source`。`steam` 同样按配置字段评估，不因实际更新走 Steam WebAPI 而特殊处理 | 与保存校验、更新前校验（ADR 0015 / 0016、`resolve_external_db_source`）一致，标签与真实可用性不冲突；原因码稳定、可由前端翻译，不携带路径 / 响应体 | 只给布尔可用 / 不可用（无法解释失败原因）；返回原始错误文本（泄露路径与 URL，违 H12）；`steam` 配置 `Configured URL` 时跳过探测（与用户看到的字段不一致）；把 `Disabled` 标成 `unavailable`（禁用是用户选择不是故障） | `crates/core/src/availability.rs`、`crates/server/src/settings_availability.rs` |
| D4 | 探测实现与限速 | `crates/integrations/src/availability.rs` 提供 `ProbeClient`：单次超时 5 s、连接超时 ≤ 3 s、重定向上限 5；全局限速 `TokenBucket` 4 req/s（突发 4）；429 / 5xx 按 `Retry-After`（未给则 200 ms，上限 2 s）退避后最多重试一次；GET 拿到状态码后立刻 drop 响应体不下载内容。状态码映射：2xx / 3xx 可达，404 / 410 → `not_found`，401 / 403 → `forbidden`，429 → `rate_limited`，其他非 2xx → `http_error`；超时 → `timeout`，其余网络错误 → `unreachable`。Git 探测：本地路径 / `file://` 用 `git2::Repository::open` 校验（失败 `not_found`）；`git@host:path` 转为 `https://host/path` 与 `http(s)` 一样走 HTTP 探测。探测通过 `AppState` 的可注入函数执行，默认走 `ProbeClient`，测试注入假实现（H14） | 轻量可达性检查不拉大文件；限速与退避满足 H19；`git2::Repository::open` 不联网即可校验本地仓库；可注入让 E2E 不访问真实网络 | HEAD 请求（部分仓库 / 服务端不支持，易误判）；完整下载或 `git ls-remote`（超时与流量不可控，H19 风险）；不做限速并发探测五库（突发请求易触发 429）；测试直连外网（违 H14） | `crates/integrations/src/availability.rs`、`crates/server/src/state.rs` |
| D5 | 前端标签与刷新时机 | 设置页「路径」与「数据库来源」分组展示标签：路径显示「可用 / 不可用」、来源显示「可访问 / 不可访问」，通用状态显示「已禁用 / 未设置 / 未检测 / 检测中…」；`title` 与不可用行下方展示原因文案。进入这两个分组、切换实例、连接就绪时 GET 快照，`stale=true` 自动 POST 重检；两处都提供「重新检测」按钮；保存成功后强制重检一次；请求在途复用同一 Promise，强检加入在途队列之后；失败以行内提示展示，不阻塞页面 | 页面打开即有标签且不会每次切换重复探测；「重新检测」满足用户主动刷新；复用请求避免 effect 与按钮并发打请求 | 每次进入页面无条件 POST（无谓联网）；只在保存后检测（打开页面看不到状态）；用全局 toast 报检测失败（重检属辅助信息，行内提示更贴近标签）；后端定时轮询探测（引入后台服务，违反 AGENTS.md §7） | `apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/lib/i18n/{zh,en}.ts`、`apps/desktop/src/lib/dev/mockApi.ts` |
| D6 | 下拉框文字与箭头重合 | `apps/desktop/src/app.css` 在 `.settings-input, .text-input { padding: 0 9px; }` 之后增加 `select.settings-input { padding-right: 24px; }`，用更高优先级把右侧内边距恢复为全局 `select` 的箭头预留值 | 根因是 `.settings-input` 覆盖了 `select` 的 `padding-right: 24px`，箭头固定在 `right 7px center`（宽度 10px）；只改该组合选择器即可同时修复设置页来源下拉框与 `DbBuilderTab.svelte` 中同类的 `select.settings-input`，不影响文本输入框 | 把 `.settings-input` 改回 `padding: 0 9px` 以外的影响全局写法（会波及普通文本输入）；给每个 select 加内联样式或单独 class（遗漏 DbBuilderTab、重复维护）；把箭头改成背景定位覆盖文字（不解决内边距，仍重叠） | `apps/desktop/src/app.css` |
| D7 | 降级与隐私 | 状态文件不存在按空快照；JSON 损坏 / 顶层非对象 / `schema_version != 1` 按空快照降级并记 warning，`GET` 不报错；单条非法（缺指纹 / 状态为 `unknown` / 类型不符）逐条忽略。POST 落盘失败只记 warning，仍返回本次检测报告。响应与日志只含状态码、原因码与时间戳，不含路径 / URL / 响应体 | 坏文件不阻断设置页与启动诊断；写失败不把已完成的检测结果丢掉；H12 要求日志与响应不泄露配置值 | 状态文件损坏返回 500（影响设置页可用性）；写失败返回错误覆盖检测结果（用户看不到本次标签变化）；日志打印失败 URL（H12） | `crates/core/src/availability.rs`、`crates/server/src/settings_availability.rs` |

## 不变量

- **I1 零真实配置值落盘 / 下发**：`availability.json` 与两个端点响应只出现指纹（16 位 `stable_hash`）、状态码、原因码与 Unix 秒时间戳，不含路径、URL、仓库地址或响应体。
- **I2 GET 不联网不写盘**：`GET /api/settings/availability` 只读 `availability.json` 与当前设置计算报告，不创建 / 修改文件，不发网络请求。
- **I3 检测结果原子落盘**：`POST /api/settings/availability/check` 串行执行并以 `atomic_write` 整文件覆盖 `availability.json`；`unknown` 不写入状态文件；写失败只记 warning，不影响响应。
- **I4 配置变动必失效、过期必标 stale**：当前实例四路径联合指纹或单库来源四字段联合指纹与记录不一致时，该条目返回 `state="unknown"` 且 `stale=true`；`now - checked_at > 60s` 时 `stale=true`（保留最近已知状态）。
- **I5 探测轻量且受控**：探测请求受全局限速（4 req/s，突发 4）与 5 s 超时约束，429 / 5xx 最多重试一次；不读取响应体；本地 Git 不联网；测试不访问真实网络或游戏目录（H14 / H19）。
- **I6 来源口径与更新 / 保存校验一致**：路径与来源判定复用 core / server 既有校验函数（`has_rimworld_executable`、`same_path`、`validate_download_url`、`validate_git_repo_url`、`external_repo_dir_name`），五个来源统一按配置字段评估。
- **I7 领域逻辑在 core**：快照模型、指纹、JSON 兼容解析与原子写在 `crates/core/src/availability.rs`；网络探测在 `crates/integrations/src/availability.rs`；server 只做配置读取、调度、限速调用与响应装配（H4 / H5）。
- **I8 下拉框不重合**：`select.settings-input` 的右内边距不小于全局 `select` 箭头预留值（24px），文字与箭头不重叠。

## 方案

### 数据模型

`<root>/availability.json`：

```json
{
  "schema_version": 1,
  "paths": {
    "game_folder": { "fingerprint": "6f1c0a5b2d3e4f50", "state": "available", "checked_at": 1790000000 },
    "config_folder": { "fingerprint": "6f1c0a5b2d3e4f50", "state": "unavailable", "reason": "no_mods_config", "checked_at": 1790000000 }
  },
  "sources": {
    "steam": { "fingerprint": "9a8b7c6d5e4f3021", "state": "available", "checked_at": 1790000000 },
    "community_rules": { "fingerprint": "abcdef0123456789", "state": "unavailable", "reason": "timeout", "checked_at": 1790000000 }
  }
}
```

- `paths` 固定四个键：`game_folder`、`config_folder`、`local_folder`、`workshop_folder`，共用当前实例四路径联合指纹（各字段 trim 后拼接 `stable_hash`）。
- `sources` 固定五个键：`steam`、`community_rules`、`no_version_warning`、`use_this_instead`、`rimworld_versions`，各用该组来源类型 / 文件 / URL / 仓库四字段联合指纹。
- `reason` 省略或 `null` 表示无原因；`checked_at` 为 Unix 秒（u64）。`state = "unknown"` 的记录不落盘，读取时遇到跳过。

### 接口

- `GET /api/settings/availability` → `200 + AvailabilityReport = { checked_at: number | null, stale: boolean, paths: Record<PathAvailabilityKey, AvailabilityItem>, sources: Record<MetadataSourceId, AvailabilityItem> }`，`AvailabilityItem = { state, reason: string | null, checked_at: number | null }`。
- `POST /api/settings/availability/check`：body 忽略（可传 `{}`），重新检测全部路径与五库来源，原子写 `<root>/availability.json` 后返回同一 `AvailabilityReport`（`stale=false`）。
- 两个端点位于 `ready_only` 受保护路由（需 token；设置只读时也可用；迁移态被门禁拦截 `409`）。读取设置或当前实例失败返回 `500 internal_error`。
- 前端类型：`AvailabilityState`、`PathAvailabilityKey`、`MetadataSourceId`、`AvailabilityItem`、`SettingsAvailability`；`api.ts` 增加 `getSettingsAvailability` / `checkSettingsAvailability`，`mockApi.ts` 同形模拟并在配置变动后失效快照。

### 前端

- `SettingsPage.svelte`：路径标签行 `.settings-label-row` 与来源卡片头 `.settings-card-head` 显示 `.availability-tag`（`ok` / `bad` / `muted` / `pending`）；不可用 / 不可访问时在对应字段 / 卡片下显示原因文案；路径卡片头与来源顶部条提供「重新检测」按钮；来源顶部条显示检测说明与错误提示。
- i18n：新增 `settings.availability.*` 与 `settings.paths.tag.*` / `settings.sources.tag.*`，并同步 `settings.desc.sources` 说明。
- 样式：`apps/desktop/src/app.css` 新增 `.settings-label-row`、`.settings-card-actions`、`.availability-tag` 四种状态、`.settings-availability-bar`、`.availability-reason`、`.availability-error`；新增 `select.settings-input { padding-right: 24px; }` 修复下拉框重合。

### 兼容与迁移

- 仅新增数据根文件与两个 HTTP 端点，不修改 `settings.json`、`ui-prefs.json`、`aux.db` 或 `instances` schema；旧前端忽略新端点即可工作。
- 迁移（ADR 0014）：`full` 模式按普通根文件复制 `availability.json`（不在 `cache` / `logs` / `browser` 排除列表）；`config` 模式不复制（机器本地派生状态，重检即可恢复）。
- 回滚：删除 `<root>/availability.json` 即回到全部未检测状态，无数据迁移。
- 规格书同步：S0002（数据文件）、S0006（端点与响应契约）、S0007（设置页前端行为）。

### 边界与例外

- 空路径 / 空来源类型 → `unset`（不标红）；`Disabled` → `disabled`（中性标签）；`unknown` 只在未检测、配置已变更或坏文件降级时出现。
- 路径为相对路径 → `unavailable` + `not_absolute`；目录不存在统一 `dir_missing`；`local_folder` 仅当 `<game_folder>/Mods` 已存在且 `same_path` 才可用，`game_folder` 为空时也判 `not_mods_subdir`。
- 来源为 `Configured URL` 时同时校验 URL 与仓库目录名：URL 非法优先报 `invalid_url`，仓库非法报 `invalid_repo`，两者都合法才发起 HTTP 探测；`Configured git repository` 的 `file://` 或本地路径探测失败统一 `not_found`。
- 多个来源并发探测由 `join_all` 汇总，仍共用 `ProbeClient` 的令牌桶；探测函数可注入，测试用 `state.set_availability_probe` 或回环 stub（H14）。
- 保存设置 / 路径后后端不主动检测；由前端在保存成功时强制调用 check（其他客户端保存后 GET 会因指纹失配得到 `unknown` + `stale`）。
- 快照写入失败（磁盘满 / 权限）不回滚本次响应；下次 check 重试覆盖。
- 不新增后台定时探测或启动时自动探测，避免引入后台服务与启动延迟。

## 测试清单

- core 单测：`crates/core/src/availability.rs`（JSON round-trip 且不含配置值、缺文件 / 坏 JSON / 非对象 / 版本不符降级、坏条目逐条忽略、指纹随任一字段变化且忽略首尾空白）。
- integrations 单测：`crates/integrations/src/availability.rs`（HTTP 2xx / 3xx / 404 / 403 / 500 重试一次 / 429 退避；本地仓库与 `git@host:path` 转换）。
- HTTP E2E：`crates/server/tests/api_e2e.rs`（`settings_availability_checks_paths_sources_and_persists_snapshot`：路径与来源状态、写入后重新读取快照持久生效；`settings_availability_reports_unavailable_path_reasons_and_unset`：空路径 / 相对 / 缺可执行文件 / 缺 ModsConfig / 非 Mods 子目录及禁用 / 非法来源；`settings_availability_probes_configured_url_over_loopback`：回环 stub 验证 URL 探测可达与失败原因）。
- server 单测：`crates/server/src/settings_availability.rs`（路径与来源配置评估）。
- 前端：`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`；`make ui`（svelte-check + vitest + vite build）。
- 手动验证：`make ui` 后打开设置页「路径」「数据库来源」，确认标签显示、修改配置后自动重检、重启后标签仍在，且来源下拉框文字与箭头不重合。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | `availability.json` 与 core 模型 / 指纹 / 原子写；`GET / POST /api/settings/availability[/check]`；ProbeClient 与可注入探测；设置页标签、重新检测、i18n、mock；`select.settings-input` 内边距修复；规格书与测试 | 中（涉及持久化格式、对外端点与网络探测；靠指纹 / TTL / 限速 / 降级口径收敛） |
| **P1** | 设置页显示上次检测时间、保存后后端可选自动检测；按需评估 | 低 |

## 后果

- **正向**：设置页可直接看到路径与数据库来源是否可用 / 可访问及失败原因；检测结果跨重启持久；配置变化自动失效，避免陈旧标签误导；GET 不联网，POST 受控限速；下拉框重合问题一并修复（含 DB Builder）。
- **负向**：新增一个数据根文件与两个受保护端点；设置页打开来源 / 路径分组时可能需要等待一次探测（有独立「检测中…」状态与行内错误降级）；`availability.json` 增加少量磁盘占用。
- **风险与缓解**：远端站点限流或阻塞导致探测慢时，5 s 超时与 4 req/s 限速控制等待上限，失败原因以标签 / 行内文案展示；坏文件按空降级不阻断页面；写失败仅告警并在下次检测重试；测试全部使用临时 `RIMSORT_HOME`、回环 stub 与注入探测，不联网、不访问真实游戏目录（H14）。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/availability.rs`、`crates/core/src/paths.rs`、`crates/core/src/lib.rs`、`crates/integrations/src/availability.rs`、`crates/integrations/src/lib.rs`、`crates/server/src/settings_availability.rs`、`crates/server/src/state.rs`、`crates/server/src/lib.rs`、`crates/server/src/instance_paths.rs`、`crates/server/src/api.rs`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/app.css`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` | `crates/core/src/availability.rs`、`crates/integrations/src/availability.rs`、`crates/server/src/settings_availability.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | `0c1ed3e` / `303fa91` / `2ad2065` / `556dbc7` |
| P1 | 已落地 | `apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/app.css`、`apps/desktop/src/lib/format.ts`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` | `apps/desktop/src/lib/format.test.ts`（`formatUnixSeconds`）、`npm test -- --run`（165 passed）、`make ui`、`make check` | `1f63676` |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented，P0（`0c1ed3e` / `303fa91` / `2ad2065` / `556dbc7`）与 P1（`1f63676`）已落地
- 已完成：D1–D7 落地（core 快照 / 指纹 / 原子写，integrations ProbeClient，server GET / check 端点与可注入探测，前端标签 / 原因 / 重新检测 / mock / i18n，`select.settings-input` 内边距修复，S0002 / S0006 / S0007 / S0012 回填）；P1 在路径 / 来源分组显示上次检测时间（`AvailabilityReport.checked_at`，精确到秒，无记录显示「尚未检测」），保存后重检沿用设置页保存成功后的强制 check（不新增后端自动检测，避免 PATCH 隐式联网与新增设置字段）
- 下一步：无未落地分期；新契约继续维护在 S0012
- 已知坑：工作区存在并行会话在途改动，提交时只应 `git add` 本次路径；真实探测依赖网络（测试必须注入或走回环 stub，H14）；`checked_at` 为 `u64` Unix 秒