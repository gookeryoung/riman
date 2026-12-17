# ADR 0019：日志工具——ACF 读取、文件搜索与排查（ADR 0012 P3 子 ADR）

- 日期：2026-12-17
Status: Implemented（2026-12-17，P0–P2 已落地）
- 父 ADR：ADR 0012（D2 / D3 / D5 / P3）、ADR 0010
- 相关规格：S0006、S0007
- 相关约束：H2、H4、H5、H11、H12、H14、H18

## 背景

ADR 0012 把「日志 / 搜索 / 排查」列为 P3，并规定新增对外 HTTP 面、配置字段或持久化格式前必须补子 ADR（D2）；页面归属固定在日志页二级标签（D3）。当前日志页只有 `Player.log` 尾部分析与导出，Python 原版的 ACF Log Reader、File Search、Player.log 增强与 Troubleshooting 尚未进入 Rust 版。本 ADR 锁定 P3 的契约与分期，先落地只读、低风险的 ACF 读取与文件搜索（P0）。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 信息架构 | 日志页提供二级标签：`Player.log` / `ACF 读取器` / `文件搜索` / `问题排查`；复用现有页壳与 `.segmented`，不新增一级导航。P0 只开放前三个标签，问题排查在 P2 接入 | ADR 0012 D3 已定；760 宽度下侧栏五页不变 | 新增「工具」一级页（改动 ADR 0010）；照搬 Python 独立顶层 tab（信息架构重复） | `apps/desktop/src/components/pages/LogPage.svelte`、`apps/desktop/src/components/tools/AcfReaderTab.svelte`、`apps/desktop/src/components/tools/FileSearchTab.svelte` |
| D2 | ACF 读取契约 | 新增 `GET /api/logs/acf` → `AcfLogReport = { items: AcfEntry[], sources: AcfSourceStatus[] }`。来源为当前实例的 SteamCMD ACF（`<steamcmd_install_path>/steamapps/workshop/appworkshop_294100.acf`，空值回落 `<root>/instances/<实例名>`）与 Steam 客户端 ACF（由实例 `workshop_folder` 上两级推导 `appworkshop_294100.acf`）；两者按 pfid 合并，`sources` 记录 `steamcmd` / `steam` 是否可读、条目数与无路径错误。`AcfEntry = { pfid, sources[], name?, authors[], package_id?, mod_id?, folder_token?, active, valid, time_updated?, size?, manifest_id?, workshop_url }`：按 `published_file_id` 或目录名匹配已扫模组，名称 / 作者 / packageId 来自 About；找不到模组时 `name = null`、其余为空，不报错。`sources` 不存在的文件不算错误；解析失败只回固定文案「ACF 解析失败」，不回显路径 | Python `AcfLogReader` 同源双 ACF；`integrations::steam::acf::AcfWorkshop` 已能解析 `WorkshopItemsInstalled`；H12 要求接口不暴露绝对路径 | 前端读 ACF 文件（绕过回环鉴权与路径隔离）；只读 SteamCMD 单一来源（漏掉 Steam 客户端下载的条目）；回显 IO 错误原文（泄露用户目录） | `crates/server/src/log_tools.rs`、`crates/server/src/lib.rs`、`crates/integrations/src/steam/acf.rs` |
| D3 | 文件搜索契约 | 新增 `POST /api/search/files`，body 严格字段：`query`（去空白后 1–256 字符）、`scope`（`active` / `inactive` / `all` / `configs`，缺省 `all`）、`case_sensitive` / `use_regex` / `xml_only` / `skip_translations` / `skip_git` / `skip_source` / `skip_textures`（布尔，缺省 `false / false / true / true / true / true / true`）、`limit`（1–500，缺省 200）。响应 `FileSearchReport = { results: FileSearchHit[], scanned_files, skipped_files, truncated, took_ms }`；`FileSearchHit = { root_id, root_name, relative_path, file_name, line_number, preview, file_token, folder_token }`，`root_id` 是模组 `path_hash` 或 `"configs"`，`relative_path` 用 `/` 分隔且绝不下发绝对路径，`preview` 走 `rimsort_core::logs::scrub_paths` 脱敏并截断到 400 字符。每个文件最多 1 条命中（首个匹配行），达到 `limit` 立即停止并置 `truncated = true`。单个文件 > 2 MiB 或前 8 KiB 含 NUL 视为二进制并跳过，计入 `skipped_files`；不跟随符号链接，跳过 `skip_*` 对应目录名（`Languages` / `.git` / `Source` / `Textures`）。`xml_only = true` 只扫 `.xml` | Python `FileSearch` 的范围 / 选项与跳过规则；结果上限、跳过二进制与 token 打开是 ADR 0012 P3 验收项；领域判定放 core（H4） | 在 server 或前端递归扫盘（领域逻辑越层 / 绕过路径隔离）；返回绝对路径或原始文件内容（H12）；同步 HTTP 无限扫描（用 `limit` 与文件大小上限收敛） | `crates/core/src/search.rs`、`crates/server/src/log_tools.rs`、`crates/server/src/lib.rs` |
| D4 | 正则口径 | 搜索支持不新增第三方依赖的受限正则子集：字面量、`.`、字符类 `[...]` / `[^...]`（含范围与 `\d\w\s\D\W\S`）、量词 `*` / `+` / `?`、分组 `(...)`、选择符（竖线）、行锚点 `^` / `$`；忽略非贪婪后缀 `?`。匹配以行为单位、非锚定时为子串匹配；`case_sensitive = false` 时 ASCII 及 Unicode 单字符小写折叠。不支持反向引用、环视、`{m,n}` 计数；非法模式在起扫描前 `400 invalid_request`，不泄露内部错误栈 | 项目新增第三方依赖需先评审（AGENTS §7），而 Python 常用示例（标签、版本号、函数名）都落在该子集内；不引入回溯风险 | 直接引入 `regex` crate（新增依赖与二进制体积）；静默忽略非法正则（用户误以为已按正则搜索）；支持完整方言（本批收益不足） | `crates/core/src/search.rs` |
| D5 | 文件打开 token | `AppState` 维护进程内一次性 token → 已校验路径映射（上限 4096，超过时清空重建；扫描结果 / 实例变化时清空）。ACF 条目的 `folder_token` 指向模组目录；文件搜索每个命中的 `file_token` 指向命中文件、`folder_token` 指向其父目录。新增 `POST /api/files/open`，body 严格 `{ token, reveal? }`（`reveal` 缺省 `false`）：token 不存在 / 已失效 `404 not_found`；`reveal = true` 时在系统文件管理器中定位文件，目录或 `reveal = false + 目录` 直接打开目录，文件则用系统默认程序打开。前端不接触、不回传任何绝对路径；打开动作经 `integrations::shell::open_path` 调用系统命令，测试通过 `AppState::set_open_path_handler` 注入捕获器（H14） | ADR 0012 P3「用 token 打开」；H12 + 现有 `path_hash` 脱敏模式；H5 子进程只放 integrations | 前端拼 `root_id + relative_path` 传回打开（可被伪造穿越）；直接暴露绝对路径给 webview；在 server 里内联平台命令（违反 H5 且难测） | `crates/server/src/state.rs`、`crates/server/src/log_tools.rs`、`crates/integrations/src/shell.rs` |
| D6 | P1 Player.log 增强 | 仅改前端与 core 判定，不新增端点 / 配置 / 持久化：日志页支持自动轮询刷新（每 2 秒，标签不可见或用户关闭时暂停）、行书签（行号存 `localStorage`，按日志文件大小 / 修改时间失效）、按模组过滤（从 About 名称 / packageId 生成候选，匹配日志行文本）、保留现有搜索 / 分类 / 导出 | ADR 0012 P3 要求「Player.log 监视 / 书签 / 模组过滤」；复用现有 `GET /api/logs/player`，避免新增配置 schema | 引入文件系统 watcher 后端（跨平台依赖与 SSE 事件复杂度高，轮询在本地足够）；书签写 `settings.json`（改 schema 且属个人 UI 偏好） | `apps/desktop/src/components/tools/LogTab.svelte`、`apps/desktop/src/lib/stores/logs.svelte.ts` |
| D7 | P2 问题排查契约 | 新增 `GET /api/troubleshoot/audit`（只读）→ `TroubleshootReport = { checks: [{ key, status, count?, detail? }] }`，检查实例路径、`ModsConfig.xml` 可读性、SteamCMD depotcache 是否存在、Workshop 孤儿目录数、ACF 是否可读；只回状态 / 计数 / 固定说明，不回路径。新增 `POST /api/troubleshoot/apply`，body 严格 `{ action, confirm }`，`action` 取 `clear_depotcache` / `cleanup_orphans` / `reset_mods_config` / `verify_game_files` / `clear_mods`，`confirm` 必须为 `true`（否则 `400`）；设置只读 `409`；每个动作执行前在 `backups/troubleshoot/` 或既有 `backups/` 下保留可恢复备份（复用 `integrations::steam::acf_ops`、`core::backups`），成功返回 `200 + { action, message, detail? }`（长任务返回 `202 + task_id`）。所有破坏性动作必须在前端二次确认并展示影响范围；「删除游戏目录 / Steam 库修复」不进入本批默认动作 | ADR 0012 P3 验收「排查动作有确认与备份」；底层已有 `clear_depot_cache`、`cleanup_orphaned_items`、`purge_mods` 等实现；危险动作先小步收敛 | 直接删除游戏 / 模组文件无备份（不可恢复）；把破坏性动作做成无确认快捷按钮；在排查页重复实现 Steam 修复逻辑 | `crates/server/src/troubleshoot.rs`、`crates/integrations/src/steam/acf_ops.rs`、`apps/desktop/src/components/tools/TroubleshootTab.svelte` |

## 不变量

- **I1 路径零泄露**：`/api/logs/acf`、`/api/search/files`、`/api/files/open` 的请求与响应、错误消息、任务文案都不含真实绝对路径；打开文件只认服务端签发的 token。
- **I2 只读优先**：P0 的 ACF 读取与文件搜索不写任何文件、不改设置；token 只在内存；`POST /api/files/open` 只拉起系统查看器。
- **I3 上限收敛**：搜索最多返回 `limit`（≤ 500）条，单文件 ≤ 2 MiB 且跳过二进制，正则非法或 query 空在扫描前拒绝。
- **I4 领域逻辑在 core**：范围枚举、选项默认值、跳过目录、匹配、预览截断与脱敏在 `crates/core/src/search.rs`；server 只做协议、路径 token 与装配。
- **I5 测试离线**：core 单测用临时目录 fixture；server E2E 用临时 ACF / 模组目录与注入的打开处理器，不访问真实 Steam / 游戏目录（H14）。

## 分期与验收

| 期 | 范围 | 验收标准 |
|---|---|---|
| P0 | `GET /api/logs/acf`、`POST /api/search/files`、`POST /api/files/open`；日志页二级标签；ACF 读取表（搜索 / 按下载时间排序 / 活跃标记 / 工坊链接 / 打开目录 / CSV 导出）与文件搜索表单 + 结果打开 | 同一 ACF 样本解析条目与 Python 一致；搜索已测范围 / 大小写 / 正则子集 / XML-only / 跳过目录 / 结果上限 / 跳过二进制 / 预览脱敏；打开 token 可用且失效返回 404；`make check` 与 `make ui` 绿 |
| P1 | Player.log 自动刷新、书签、模组过滤 | 轮询可关闭且隐藏页不刷；书签刷新后保留且可按行跳转；模组过滤只显示匹配行；现有日志测试不回归 |
| P2 | 问题排查审计与动作（确认 + 备份） | 审计只读；每个动作缺 `confirm` 拒绝、只读模式 409、执行前有备份；前端二次确认后展示结果 |

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/search.rs`、`crates/integrations/src/shell.rs`、`crates/server/src/log_tools.rs`、`crates/server/src/state.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/pages/LogPage.svelte`、`apps/desktop/src/components/tools/AcfReaderTab.svelte`、`apps/desktop/src/components/tools/FileSearchTab.svelte` | `crates/core/src/search.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts` | `b2096b3` |
| P1 | 已落地 | `apps/desktop/src/components/tools/LogTab.svelte`、`apps/desktop/src/lib/logs.ts`、`apps/desktop/src/lib/stores/logs.svelte.ts`、`apps/desktop/src/lib/ui/Icon.svelte` | `apps/desktop/src/lib/logs.test.ts` | `c4023d2` |
| P2 | 已落地 | `crates/core/src/settings/mod.rs`、`crates/integrations/src/shell.rs`、`crates/server/src/troubleshoot.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/pages/LogPage.svelte`、`apps/desktop/src/components/tools/TroubleshootTab.svelte` | `crates/core/tests/settings_io.rs`、`crates/integrations/src/shell.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts` | `aa3953c` |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented；P0 已落地（`b2096b3`），P1 已落地（`c4023d2`），P2 已落地（`aa3953c`）。
- 下一步：ADR 0012 P3 全部收尾；后续按 ADR 0012 D2 为 P4 / P5 补子 ADR。
- 已知坑：ACF 来源路径取实例设置而不是 `AppState::steam_base()`（后者是 WebAPI 根地址）；Steam 客户端 ACF 位于 `workshop_folder` 上两级；文件搜索 token 映射需在扫描结果或实例变化时清空；正则匹配按行处理，预览截断前先脱敏；排查审计读设置必须用 `SettingsStore::load_read_only()`，避免只读审计写 `settings.json` 或备份；`POST /api/troubleshoot/apply` 所有动作先写 `backups/troubleshoot/` 再执行，`verify_game_files` 经注入 opener 测试、E2E 不触发真实 Steam。