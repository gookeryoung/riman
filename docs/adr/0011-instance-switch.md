# ADR 0011: 实例列表与运行时切换

Status: Implemented
Date: 2026-12-16
Related: ADR 0009、ADR 0008、`docs/specs/0001-architecture.md`、`docs/specs/0002-data-layout-and-settings.md`；`crates/server/src/instance.rs`、`crates/server/src/api.rs`、`apps/desktop/src/components/ShellHeader.svelte`、`apps/desktop/src/lib/stores/app.svelte.ts`

## 背景

ADR 0009 P1 的冒烟清单第 3 项要求「切换实例 → 保存 / 恢复模组列表」：两个实例互不影响，切回后列表与激活状态和切换前一致。此前 server 只在启动时按 `settings.json` 的当前实例装配一次，并只有 `GET|PATCH /api/instance` 修改当前实例的 4 个路径字段，没有实例列表与切换接口；用户要换实例只能改 `settings.json` 后重启，前端也没有切换入口。ADR 0009 交接明确把这一项标为「需按新功能另行定级」。

## 决策

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 实例列表 | 新增 `GET /api/instances`，返回 `InstanceList = { current, items: [{ name, current }] }`；`items` 保持 `settings.json` 的 `instances` 键序，只回名字与当前标记，不回路径 | 页头下拉只需要名字；路径仍由 `GET /api/instance` 单独读取，避免扩宽既有契约 | 在 `/api/bootstrap` 里塞实例数组（bootstrap 职责膨胀、切换后还要整包刷新）；返回全量 `InstancePaths`（把 4 个路径字段复制到列表响应，泄露面变大且冗余） | `crates/server/src/instance.rs`（`list` / `InstanceList`）、`crates/server/src/api.rs`（`list_instances`） |
| D2 | 切换语义 | 新增 `POST /api/instances/switch`，body 只接受 `{ "name": string }`（非空、去首尾空白）；名字未知 `404 not_found`；名字等于当前实例时按该实例重扫、不重复写设置 | 切换 = 清空内存列表 + 按目标实例重新装配；幂等便于前端重试 | 接受路径或配置对象（调用方要拼绝对路径，易错）；只在内存切换不持久化（重启丢） | `crates/server/src/instance.rs`（`switch`）、`crates/server/src/api.rs`（`switch_instance`） |
| D3 | 落盘与内存替换 | 要切换时把 `current_instance` 与 `current_instance_path`（`instances/<name>` 目录）经 `SettingsStore::save_with_backup` 写回 `settings.json`（写前备份到 `backups/settings/`）；随后复用启动同一套 `bootstrap_instance` 扫描目标实例的 `local_folder` / `workshop_folder` 并按 `ModsConfig.xml` 还原激活顺序（未知 packageId 忽略并告警），整份替换 `state` 的模组 / 激活顺序 / 实例，再广播 `mods_changed`；**不写** `ModsConfig.xml`，保存仍走 `/api/sort/apply`（作用于切换后的当前实例） | 保证「切回后列表与激活状态和切换前一致」；不让切换产生任何模组文件副作用；保存时自然写到新实例的 `config_folder` | 切换时顺手执行一次排序或写回（副作用不可预期，且用户可能只是想看看）；保留旧列表做合并（两个实例互相污染） | `crates/server/src/instance.rs`、`crates/server/src/api.rs`、`crates/server/src/lib.rs`（路由） |
| D4 | 失败与并发护栏 | 请求体非法 / 多字段 / 类型不符 `400 invalid_request`；设置只读 `409 conflict`；有活动中的 `sort` 或 `apply` 任务 `409 conflict`（避免排序 / 写回结果覆盖刚换上的新列表）；未知实例 `404 not_found` | 排序与写回是毫秒级任务，等一个任务结束再切很简单；只读模式禁止写设置与现有接口一致 | 排队懒切换（状态复杂、还要处理任务失败）；允许与写回并发（旧列表的写回可能落到新实例的 `ModsConfig.xml`） | `crates/server/src/api.rs`（`switch_instance`） |
| D5 | 前端入口与未保存保护 | 页头在实例数 > 1 时把实例名显示为下拉（≤ 1 时仍为静态文本）；有未保存改动（`mods.dirty`）时禁止切换并弹提示，不自动保存也不自动丢弃；切换成功后清空详情选择、重置未保存标记，重拉 `bootstrap` 与两个列表；设置页路径表单随当前实例名变化重读 4 个路径字段；`?mock=1` 演示提供两个实例 | 切换会整份替换列表，未保存改动无损恢复成本高；页头是实例名的既有位置，不加新页面 / 新弹窗 | 切换前自动保存（会在用户不知情时改写旧实例配置）；新增实例管理弹窗做克隆 / 备份 / 恢复（超出本 ADR 范围，留给 S0005 验收矩阵 #17） | `apps/desktop/src/components/ShellHeader.svelte`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/lib/stores/app.svelte.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/mockApi.ts` |

## 后果

- **正向**：不重启即可切换实例；`settings.json` 写前有备份；只写目标实例的配置，另一个实例的 `ModsConfig.xml` 不受影响；冒烟第 3 项具备可自动化验证的接口。
- **负向**：多两个 HTTP 端点与一组前端状态；切换期间的 SSE `mods_changed` 与任务事件仍按既有总线广播，客户端需以 `/api/bootstrap` + `/api/mods` 重新对齐。
- **风险与缓解**：切换与任务并发用 409 直接拒绝（见 D4）；切换时未保存改动由前端拦截并在服务端不感知（其他客户端仍可直接调用，属于既有 API 模型）；实例克隆 / 删除 / 备份不在本 ADR 内。

## 测试清单

- 服务端 E2E：`instances_list_and_switch_keep_instance_lists_isolated` 覆盖列表顺序 / 当前标记、切到另一实例后的 bootstrap 计数与活动列表、`settings.json` 落盘与备份、在 Beta 改序并保存只写 Beta 的 `ModsConfig.xml`、切回 Alpha 恢复原激活顺序；`instance_switch_rejects_bad_requests` 覆盖非法 body（6 种）、未知实例 `404`、未来版本设置只读 `409`。
- 前端单元：`api.test.ts` 断言 `GET /api/instances` 与 `POST /api/instances/switch` 的路径 / 方法 / 请求体。
- 类型与构建：`npm run check`、`npm test`、`make ui`、`make check`。
- 无头 UI（Vite 开发模式 + `?mock=1`，无头 Edge）：760 / 1024 / 1440 三档设置页无横向溢出；集成卡片交互；实例下拉切换成功且未保存时被拦截。
- 真实 serve 冒烟：临时 `RIMSORT_HOME` + Alpha / Beta 两实例，验证列表、切换、落盘备份、切回顺序与未知实例 `404`。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 服务端：列表 / 切换 / 写前备份 / 重扫与 `ModsConfig.xml` 恢复 / 护栏与 E2E | 中 |
| **P1** | 前端：页头实例下拉、未保存拦截、切换后刷新、设置页路径联动、演示与契约测试 | 低 |

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/server/src/instance.rs`、`crates/server/src/api.rs`、`crates/server/src/lib.rs` | `crates/server/tests/api_e2e.rs`（`instances_list_and_switch_keep_instance_lists_isolated`、`instance_switch_rejects_bad_requests`）；`cargo test -p rimsort-server --test api_e2e instance`（8 passed） | 2d0851f |
| P1 | 已落地 | `apps/desktop/src/components/ShellHeader.svelte`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/lib/stores/app.svelte.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` | `apps/desktop/src/lib/api.test.ts`（实例列表 / 切换契约）；`npm run check`、`npm test`（80 passed）、`make ui`、`make check` | 2d0851f |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：P0–P1 已落地，ADR 0011 完成；ADR 0009 P1 第 3 项（切换实例保存 / 恢复模组列表）的产品功能缺口已由本 ADR 补齐。
- 已完成：`GET /api/instances`、`POST /api/instances/switch`（落盘备份 + 重扫 + 恢复激活顺序 + `mods_changed`）；页头实例下拉（多实例时）与未保存拦截；切换后重拉 bootstrap / 列表并清空详情选择；设置页路径表单随实例变化重读；mock 两实例与 i18n；S0001 / S0002 / S0005 已同步。
- 未做 / 边界：只做列表与切换，不做实例的克隆 / 删除 / 备份 / 恢复（S0005 验收矩阵 #17 仍在）；不新增 SSE `instance_changed` 事件，沿用 `mods_changed`；切换不写 `ModsConfig.xml`（保存仍走 `/api/sort/apply`，写当前实例）；`GET /api/instances` 在 `settings.json` 读不出（如未来 schema）时返回 `500`，只读横幅仍按 `/api/settings/health` 展示。
- 下一步：六项清单第 3 项已补真机两实例记录（见 `docs/releases/smoke-2026-12-16-windows.md` §13，2026-12-17）；其余属于 ADR 0009 P1 的进游戏确认、Linux 完整桌面与首个 tag。
- 已知坑：切换时 `active_order` 为空（缺 `ModsConfig.xml` 或全禁用）沿用启动语义回落到全部有效模组激活；用 `PATCH /api/instance` 改路径后不会改变 `current_instance`；前端未保存拦截只在 UI 层，其他客户端直接调 API 不会校验 `mods.dirty`。
- 验证（2026-12-16）：`cargo test -p rimsort-server --test api_e2e instance`（8 passed）、`npm run check`（0 errors / 0 warnings）、`npm test`（80 passed）、`make ui`、`make check` 全绿；无头 Edge + Vite 开发模式 `?mock=1`：实例下拉 2 项，切到 Alt 成功、未保存改动后切换被拦截并提示，设置页 4 张集成卡片在 760 / 1024 / 1440 三档 `scrollWidth` 等于视口宽、无横向溢出；真实 `rimsort serve` 临时数据根冒烟：`instances: current=Alpha names=Alpha:True,Beta:False`，切 Beta 后 `bootstrap instance=Beta active=1 total=2`、`settings.current_instance=Beta`、`backups=2`，切回 Alpha 活动顺序 `Alpha.Two,Alpha.One`，未知实例 `404`。