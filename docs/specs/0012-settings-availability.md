# S0012 设置页路径与数据库来源可用性

规格编号：S0012
来源代码：`crates/core/src/availability.rs`、`crates/core/src/paths.rs`、`crates/integrations/src/availability.rs`、`crates/server/src/settings_availability.rs`、`crates/server/src/state.rs`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/app.css`、`apps/desktop/src/lib/format.ts`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts`
最后核对：2026-12-17
相关 ADR：ADR 0015、ADR 0016、ADR 0026
相关约束：H4、H5、H9、H12、H14、H18、H19

设置页的「RimWorld 路径」与「数据库来源」用标签显示最近一次检测结果，并把快照持久化到 `<root>/availability.json`；来源下拉框 `.settings-input` 在 `select` 上保留 24px 右内边距，避免文字与箭头重合。

## 持久化数据

`<root>/availability.json`（UTF-8 JSON，`schema_version = 1`，原子写，ADR 0026）：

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

- `paths` 固定四键：`game_folder`、`config_folder`、`local_folder`、`workshop_folder`，共用当前实例四路径联合指纹（各字段 trim 后拼接 16 位 `stable_hash`）。
- `sources` 固定五键：`steam`、`community_rules`、`no_version_warning`、`use_this_instead`、`rimworld_versions`，各用该组来源类型 / 文件 / URL / 仓库四字段联合指纹。
- 每条记录只有 `fingerprint`、`state`、可选 `reason`、Unix 秒 `checked_at`（u64）；不落绝对路径、URL 或仓库地址（H12 / I1）。
- 状态 5 值：`available` / `unavailable` / `disabled` / `unset` / `unknown`（`unknown` 只在响应出现，不落盘）。
- 文件不存在按空快照；JSON 损坏、顶层非对象、`schema_version != 1` 按空快照降级并记 warning；单条非法（缺指纹、类型不符、状态 `unknown`）逐条忽略。
- 迁移：`full` 随数据根复制，`config` 不复制（ADR 0014）。

## HTTP 契约

两个端点位于 `ready_only` 受保护路由（需 token，设置只读仍可用，迁移态被门禁拦截 `409`）。

- `GET /api/settings/availability`：只读快照与当前设置，不联网、不写盘。响应
  `AvailabilityReport = { checked_at: number | null, stale: boolean, paths: Record<PathAvailabilityKey, AvailabilityItem>, sources: Record<MetadataSourceId, AvailabilityItem> }`，
  `AvailabilityItem = { state, reason: string | null, checked_at: number | null }`。
  当前配置指纹失配或记录缺失时该条目为 `state="unknown"`、`reason=null`、`checked_at=null` 且 `stale=true`；
  记录存在但 `now - checked_at > 60`（`AVAILABILITY_TTL_SECS`）时 `stale=true`，保留最近已知状态；
  `checked_at` 取已知条目最大 `checked_at`，全未知为 `null`。读取设置或当前实例失败返回 `500 internal_error`。
- `POST /api/settings/availability/check`：body 忽略（可传 `{}`）；进程内互斥锁串行重检全部四项路径与五库来源，原子写 `availability.json` 后返回同一 `AvailabilityReport`（`stale=false`）；写盘失败只记 warning，不影响响应。

### 判定与原因码

路径：空 → `unset`；非绝对路径 → `unavailable` / `not_absolute`；目录不存在 → `dir_missing`；
`game_folder` 需含当前平台 RimWorld 可执行文件（`has_rimworld_executable`，否则 `no_executable`）；
`config_folder` 需含 `ModsConfig.xml`（否则 `no_mods_config`）；
`local_folder` 需为已存在的 `<game_folder>/Mods`（`same_path`，否则 `not_mods_subdir`）；
`workshop_folder` 仅检查目录存在。

来源（五库统一按配置字段评估，`steam` 不因更新走 Steam WebAPI 特殊处理）：空 → `unset`；
`Disabled` → `disabled`；`Configured file path`（含历史写法 `Configured Path`）检查文件存在并可打开
（`missing_file` / `unreadable_file`）；`Configured URL` 先 `validate_download_url`（失败 `invalid_url`）
与 `external_repo_dir_name(repo)`（失败 `invalid_repo`）再 HTTP 探测；`Configured git repository` 先
`validate_git_repo_url` 与 `external_repo_dir_name`（失败 `invalid_repo`）再 Git 探测；其他 → `invalid_source`。

探测（`crates/integrations/src/availability.rs` `ProbeClient`，可经 `AppState` 注入替身）：单次超时 5 s、
连接超时 ≤ 3 s、重定向上限 5；全局 `TokenBucket` 4 req/s（突发 4）；429 / 5xx 按 `Retry-After`
（未给 200 ms，上限 2 s）退避后最多重试一次；GET 拿到状态码后立刻丢弃响应体。状态映射：
2xx / 3xx `available`；404 / 410 `not_found`；401 / 403 `forbidden`；429 `rate_limited`；其他非 2xx
`http_error`；超时 `timeout`；其他网络错误 `unreachable`。Git 本地路径 / `file://` 用
`git2::Repository::open` 校验（失败 `not_found`）；`git@host:path` 转 `https://host/path` 走 HTTP 探测。

## 前端行为

- 类型：`AvailabilityState`、`PathAvailabilityKey`、`MetadataSourceId`、`AvailabilityItem`、`SettingsAvailability`；`api.ts` 提供 `getSettingsAvailability` / `checkSettingsAvailability`，`mockApi.ts` 同形模拟并在配置变动后失效快照。
- `SettingsPage.svelte`：路径标签行 `.settings-label-row` 与来源卡片头 `.settings-card-head` 渲染 `.availability-tag`（`ok` / `bad` / `muted` / `pending`）；路径显示「可用 / 不可用」，来源显示「可访问 / 不可访问」，通用状态「已禁用 / 未设置 / 未检测 / 检测中…」；不可用 / 不可访问时在字段或卡片下显示原因文案，`title` 同步原因 / 状态说明。
- 检测时机：进入「路径」或「数据库来源」分组、切换实例、连接就绪时 GET 快照；`stale=true` 自动 POST 重检；两处均有「重新检测」按钮；保存成功后强制重检；请求在途复用同一 Promise（强检排队在在途请求之后）；检测失败以行内 `.settings-warning` 提示，不用全局 toast。
- 检测时间：两处分组均以 `.availability-checked` 显示「上次检测：YYYY/MM/DD HH:mm:ss」（`AvailabilityReport.checked_at`，精确到秒，`formatUnixSeconds`）；从未检测时显示「尚未检测」。不新增后端保存后自动检测（前端保存成功已强制重检）。
- 样式（`apps/desktop/src/app.css`）：`.availability-tag` 四种状态、`.settings-label-row`、`.settings-card-actions`、`.settings-availability-bar`、`.availability-reason`、`.availability-error`；`select.settings-input { padding-right: 24px; }` 用更高优先级覆盖 `.settings-input { padding: 0 9px; }`，恢复全局 `select` 的箭头预留宽度（同时修复 `DbBuilderTab.svelte` 中同类下拉框）。
- i18n：`settings.availability.*`、`settings.paths.tag.*`、`settings.sources.tag.*` 与 16 个原因码文案；`settings.desc.sources` 同步说明检测时机与持久化。