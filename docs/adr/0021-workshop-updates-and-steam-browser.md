# ADR 0021：Workshop 更新面板与 Steam 最小浏览器（ADR 0012 P4 子 ADR 之一）

Status: Implemented
Date: 2026-12-17
Related: ADR 0012（D2 / P4）、ADR 0018（Steam 收尾）、ADR 0019（D5 / D7）、ADR 0020（模组删除）；S0006、S0007

## 背景

ADR 0012 P4 把「Workshop 更新检查与更新面板、Steam 其余（浏览器最小版、验证文件、订阅界面）」列为第 4 批范围，并在 D2 要求新增 HTTP 面、配置字段或持久化格式前另开子 ADR。现状是：

- 更新检查的后端已由 ADR 0018 D7 落地：`POST /api/steam/workshop/check-updates` 把 `ISteamRemoteStorage/GetPublishedFileDetails` 返回的 `time_created` / `time_updated` 写入 `dbs/aux.db` 的 `external_time_created` / `external_time_updated`（`crates/server/src/steam.rs`）；但只返回任务计数与 toast，没有原版 `WorkshopModUpdaterPanel`（`F:\StudyCodes\RimSort-OLD\app\windows\workshop_mod_updater_panel.py`）对应的「可更新模组列表 + 批量更新 / 重新订阅 / 删除」界面。
- 原版判定口径在 `app/utils/mod_utils.py` 的 `filter_eligible_mods_for_update`：只考虑 `SteamWorkshop` / `SteamCmd` 且有 `published_file_id` 的模组；内部时间取目录 mtime 与 ACF `acf_time_updated` 的较大值，外部时间优先 `external_time_updated`、回退 `acf_time_updated`，用于区分「有更新 / 需检查 / 需首次下载」。Rust 侧目前只有 `ModSummary.updated_at = aux.workshop_updated`，没有暴露完整判定。
- 验证文件已由 ADR 0019 D7 的 `POST /api/troubleshoot/apply`（`verify_game_files`）落地；订阅 / 取消订阅 / 重新订阅已由 ADR 0018 D5 / D6 与 ADR 0020 D1 落地，本 ADR 不重复实现。
- 原版 Steam 浏览器依赖 Qt WebEngine 抓取真实页面（`app/utils/steam/steambrowser/browser.py`，800+ 行）；项目约束 H1 / H2 禁止引入内嵌浏览器引擎与前端 UI 框架，因此只做「输入 ID / URL + 打开浏览器 + 复用既有下载 / 合集 / 订阅动作」的最小版。
- P4 其余项（Git / GitHub 生命周期、zip 安装、TODDS 首选项、应用更新下载替换）各自涉及不同的契约与风险，另拆编号递增的子 ADR，避免单个 ADR 过大无法逐项验收。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 范围与拆分 | 本 ADR 只锁定 P4 的两项：Workshop 更新面板（P0）与 Steam 最小浏览器（P1）；Git / GitHub 生命周期、zip 安装、TODDS 首选项、应用更新另开子 ADR；验证文件与订阅入口沿用 ADR 0018 / 0019 / 0020 | ADR 0012 D2 要求先补子 ADR；两项都只围绕现有 Steam 端点与只读列表，能独立验收 | 把 P4 六项塞进一份契约（接口多、评审与回归面过大）；只做界面不做判定（前端无法得到与 Python 一致的资格） | 本文件、`docs/adr/0012-rimsort-parity-roadmap.md` |
| D2 | 可更新判定口径 | 纯函数放 core（`crates/core/src/mods/updates.rs`）：对 `workshop` / `steamcmd` 且带合法数字 `published_file_id` 的模组，`internal_time = max(目录 mtime, acf_time_updated)`（不可读按缺失 0），`external_time = external_time_updated > 0 ? external_time_updated : acf_time_updated`；状态：`external_time == 0` → `needs_check`，`internal_time == 0` → `needs_download`，`external_time > internal_time` → `update_available`，其余不入列表。按 `external_time` 倒序、`id` 升序 | 对齐 Python `filter_eligible_mods_for_update`；判定属领域逻辑（H4）；单一函数供端点与单测复用 | 用 `ModSummary.updated_at` 单一字段直接比较（丢失 ACF / 文件 mtime 内部时间，误报大量可更新）；把判定写进前端（逻辑分叉且无法单测） | `crates/core/src/mods/updates.rs`、`crates/core/src/mods/mod.rs` |
| D3 | 更新列表端点 | 新增只读 `GET /api/steam/workshop/updates` → `WorkshopUpdateList = { items: [{ id, published_file_id, name, package_id?, source, internal_time, external_time, state }] }`。无活动实例 `400 invalid_request`；设置读取用只读方式，缺失 `aux.db` / ACF / 目录按空或 0 降级；不联网、不写盘、不建备份；响应与错误不含路径（H12）；不改既有 `POST /api/steam/workshop/check-updates` | 只读派生视图避免扩展现有 `/api/mods` 的分页与排序契约；原版面板也是只读展示后调用既有动作；H19 要求离线可降级 | 在 `/api/mods` 上新增 `update_state` 字段（扩大列表契约并影响过滤 / 排序 / 性能）；新增服务端缓存表（无必要持久化） | `crates/server/src/steam.rs`、`crates/server/src/lib.rs` |
| D4 | 更新 / 重新订阅 / 删除动作 | 不自建写端点，面板全部复用既有契约：SteamCMD 更新用 `POST /api/steam/download { pfids }`；Steam 客户端更新用 `POST /api/steam/resubscribe { pfids }`（需当前实例 `steam_client_integration=true` 且状态 `steamworks="ready"`）；删除用 `POST /api/mods/delete { action: "delete", ids }`（ADR 0020）。前端操作前二次确认，完成后刷新列表并重新请求更新列表；能力不足时按钮禁用并解释原因 | 复用 ADR 0018 的任务、门控、订阅黑名单与 ADR 0020 的删除备份语义；避免两套入口产生分叉 | 新增 `POST /api/steam/workshop/apply-updates`（重复实现任务与门控）；把多个动作合并成无确认的一键按钮（破坏性与账号订阅变更不可误触） | `apps/desktop/src/components/tools/WorkshopUpdatesDialog.svelte`、`apps/desktop/src/lib/api.ts` |
| D5 | Steam 最小浏览器 | 新增前端弹窗 `SteamBrowserDialog.svelte`，输入纯数字 ID、`https://steamcommunity.com/sharedfiles/filedetails/?id=<id>` 或 `https://steamcommunity.com/workshop/filedetails/?id=<id>`，本地解析规整为 pfid（去重保序；非 `steamcommunity.com` 链接或非法 ID 只提示不请求）。动作：「在浏览器打开」（拼规范 URL 走既有外链打开方式）、「加入下载列表」后调 `POST /api/steam/download`、「导入合集」调 `POST /api/steam/collections/import`、「重新订阅」在 Steam 集成就绪时调 `POST /api/steam/resubscribe`；不新增后端端点、不内嵌 WebView、不抓取 HTML、不请求新域名 | H2 不引入浏览器引擎 / 大型组件；原有安装、合集、下载、订阅端点已齐；最小版覆盖「按 ID 找条目并加入下载 / 合集 / 订阅」主链路 | 直接嵌 Qt WebEngine 等价物或 Tauri webview 内浏览 Steam（体积 / 许可 / 安全面不可接受）；服务端抓取工坊 HTML（依赖页面结构、易失效且触及上游规则） | `apps/desktop/src/components/tools/SteamBrowserDialog.svelte`、`apps/desktop/src/lib/steamUrl.ts` |
| D6 | 前端入口与交互 | 模组页操作栏新增「Workshop 更新」与「Steam 浏览器」两个入口（与现有检查 / Run / 导入导出同区，760 宽度按现有折行规则）；复用现有弹窗 / 确认 / toast 样式与 `i18n` 中英文案，不引入组件库；只读设置可打开只读视图，写动作按既有 409 / 400 提示 | 保持五页导航（ADR 0010）；原版面板入口在模组管理主界面；H2 前端不引入新框架 | 新增一级页或设置页常驻编辑器（信息架构扩张，窄屏拥挤）；只在设置页集成卡片放按钮（与模组批量操作割裂） | `apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` |
| D7 | 不纳入本 ADR | ① 后台定时自动检查更新（沿用现有 `steam_mods_update_check` 的列表加载后检查行为）；② Git / GitHub 生命周期、zip 模组安装、TODDS 首选项、应用更新下载替换；③ 自动更新 / 重订阅调度；④ 内嵌 Steam 网页浏览或页面抓取 | 控制单 ADR 范围；①②③ 属 P4 其他子 ADR 或后续决策 | 借本 ADR 顺手加定时器 / 自动重订阅（引入后台行为与配置字段，需单独评审） | 无 |

## 不变量

- **I1 只读判定**：`GET /api/steam/workshop/updates` 不写任何文件、不建备份、不联网；设置读取不得触发设置归一化写盘（复用 `SettingsStore::load_read_only()`）。
- **I2 单一判定源**：可更新状态只由 `crates/core/src/mods/updates.rs` 的纯函数计算；前端不重新判定，只用 `state` 展示与分组。
- **I3 路径零泄露**：新端点响应、错误消息与前端文案不含真实绝对路径（H12）；只回 `path_hash`、名称、pfid、时间与固定状态码。
- **I4 写动作复用**：下载 / 重新订阅 / 删除只调用既有端点，门控顺序、任务类型、只读限制与备份语义不变；任何写动作前端先二次确认，取消不发起请求。
- **I5 最小浏览器边界**：不新增 HTTP 端点、配置字段或持久化；不嵌入浏览器引擎，不抓取工坊 HTML；上游输入只接受 Steam 社区规范 URL 或纯数字 ID。
- **I6 测试离线**：core 单测覆盖判定状态表；server E2E 用临时实例 / 模组 / ACF / aux fixture 且不访问 Steam；前端 API 与组件测试使用 mock。

## 方案

### 接口与数据流

1. `POST /api/steam/workshop/check-updates`（已有）更新 `aux.db` 的外部时间后，前端调用 `GET /api/steam/workshop/updates` 获取可操作列表。
2. 更新列表端点按当前实例扫描结果读取每个 Workshop / SteamCMD 模组的 `published_file_id`、目录 mtime、ACF 条目 `time_updated` 与 aux 的 `external_time_updated`，调用 core 纯函数分类并过滤掉已最新 / 非 Workshop 条目。
3. 面板选中条目后按模式提交：SteamCMD 模式收集 pfid 调 `/api/steam/download`；Steam 客户端模式调 `/api/steam/resubscribe`；删除调 `/api/mods/delete`。任务完成或操作成功后重新拉取更新列表与模组列表。
4. 最小浏览器只在前端解析输入与累积下载 pfid，分别复用 `/api/steam/download`、`/api/steam/collections/import`、`/api/steam/resubscribe`；打开链接使用系统默认浏览器（沿用既有外链行为）。

### 兼容与迁移

无破坏性变更：不修改 `settings.json`、`aux.db` schema 或既有端点响应；只新增只读端点与前端弹窗 / 入口。旧客户端忽略新端点即可。

### 边界与例外

- 无活动实例 `400 invalid_request`；实例存在但 `aux.db` / ACF / 目录缺失时仍返回 200，列表为空或按可用时间降级（缺外部时间为 `needs_check`，缺内部时间为 `needs_download`）。
- `published_file_id` 不是纯数字或模组已无效时跳过该条目；目录 mtime 读取失败按 0 处理。
- 更新动作不自动提升激活顺序或写 `ModsConfig.xml`；SteamCMD 下载进行中已有未终态任务返回既有 `409`，面板提示稍后重试。
- Steam 集成未开启 / Steamworks 未就绪时「用 Steam 更新 / 重新订阅」禁用并显示原因；SteamCMD 未配置或不可执行时下载按钮禁用。
- 最小浏览器输入非 `sharedfiles` / `workshop` 的社区链接（如个人主页、搜索页）只作为「在浏览器打开」链接，不解析 pfid，也不触发下载；解析结果去重保序。

## 测试清单

- **core 单测**：判定状态表覆盖外部新于内部、仅内部时间、仅外部时间、两侧缺失、已最新、非 Workshop / 缺 pfid 被排除、按外部时间倒序与 id 稳定排序。
- **HTTP E2E**：`GET /api/steam/workshop/updates` 在临时实例 fixture 下返回预期条目与状态；缺失 aux / ACF 降级；只读设置仍可读取；响应不含临时目录路径；未带 token `401`；无活动实例 `400`；调用前后磁盘无新增文件或备份。
- **前端**：`api.test.ts` / `mockApi` 覆盖新端点与两类弹窗动作；`steamUrl` 解析单测覆盖裸 ID、`sharedfiles` / `workshop` URL、非法主机与非数字 ID；组件测试覆盖禁用态、二次确认、取消不请求、成功后刷新。
- **门禁**：实现阶段按 L2 跑 `make check` + `make ui`；文档变更跑 `make doc-lint` / `make constraint-check` / `make adr-check`。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | core 可更新判定、`GET /api/steam/workshop/updates`、更新面板与既有下载 / 重新订阅 / 删除动作接线、类型 / mock / i18n | 中（内部时间口径易与 Python 偏差） |
| **P1** | `steamUrl` 解析、Steam 最小浏览器弹窗、打开外链与复用下载 / 合集 / 订阅动作 | 低 |

## 后果

- **正向**：补齐 P4 中风险最低、复用面最大的 Steam 两项；判定口径进入 core 可单测；不改 schema / 配置，回滚只涉及前端与只读端点；为后续 Git / GitHub、TODDS、应用更新子 ADR 留出清晰边界。
- **负向**：新增一个只读端点与两个弹窗组件，前端状态与入口增多；最小浏览器不嵌入页面，用户查看详情仍需切到系统浏览器。
- **风险与缓解**：内部时间依赖目录 mtime 与 ACF，测试用 fixture 固定时间并对比 Python 口径；更新动作依赖长任务，面板需处理 409 / 任务失败与刷新；打开外链在不同壳环境的行为沿用现有 `AcfReaderTab` 方式并在实现阶段实测。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/mods/updates.rs`、`crates/server/src/steam.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/tools/WorkshopUpdatesDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/workshopUpdates.ts` | `crates/core/src/mods/updates.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/workshopUpdates.test.ts` | `f582ca8` |
| P1 | 已落地 | `apps/desktop/src/lib/steamUrl.ts`、`apps/desktop/src/components/tools/SteamBrowserDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` | `apps/desktop/src/lib/steamUrl.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | `13d5084` |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented，P0（`f582ca8`）与 P1（`13d5084`）均已落地。
- 已完成：范围拆分与契约草案；P0 可更新判定纯函数、`GET /api/steam/workshop/updates`、更新面板与既有下载 / 重新订阅 / 删除接线、类型 / mock / i18n 与规格书；P1 `steamUrl` 本地解析（裸 ID / `sharedfiles` / `workshop`，去重保序、非法拒绝、其他社区链接仅外链打开）、`SteamBrowserDialog`（打开外链、累积下载列表、合集导入、重新订阅，写动作二次确认，能力不足 / 只读禁用并解释原因）、ModsPage 入口与中英文案、S0007 更新。
- 下一步：为 P4 其余项另起草子 ADR（Git / GitHub 生命周期与 zip 安装、TODDS 首选项、应用更新下载替换），并推进 ADR 0012 P5。
- 已知坑：内部时间需取目录 mtime 与 ACF `acf_time_updated` 较大值，外部时间优先 aux `external_time_updated` 再回退 ACF；`ModSummary.updated_at` 只是 aux 字段，不能单独用于判定；只读端点读设置须用 `SettingsStore::load_read_only()`；既有下载 / 重新订阅任务运行中会返回 409，面板需提示并允许重试；最小浏览器不要新增加载 Steam 网页的后端请求；合集导入依赖当前输入恰好解析出一个无拒绝 / 无外链的 pfid；前端暂无组件测试框架，交互门控由纯函数单测与 api / mock 测试覆盖。