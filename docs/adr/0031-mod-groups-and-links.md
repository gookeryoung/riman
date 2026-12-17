# ADR 0031: 模组分组与联动数据模型

Status: Implemented
Date: 2026-12-17
Related: ADR 0004（数据库格式）、ADR 0014（数据根与迁移）、ADR 0028（`github_mods` 附加表先例）、ADR 0030（分隔线方案）、ADR 0032（交互实现）；S0004、S0006、S0016
相关约束：H3、H4、H5、H7、H8、H9、H10、H12、H14、H18

## 背景

对齐 RimCrow（原名 RimModManager）的 `group` 与 `interlocked mods` 便捷能力。当前用户组织能力只有 `aux.db` 里的三条（`crates/core/src/aux_db/mod.rs:67-108`）：

- 每模组单色 `auxiliary_metadata.color_hex`；
- 多对多标签 `mod_tags` / `tags_table`（`replace_tags` 规范化后写入）；
- 备注 `user_notes`。

缺口：

- 没有「分组」实体：无法表达「一个模组属于某个组、组有颜色与顺序」这种单属关系；标签是多对多的，不能替代。
- 没有「联动」概念：拖拽已支持多选成块（`apps/desktop/src/lib/dnd/session.ts:128-140` 的 `moveWithin`），但「拖动一个带走一组」没有数据承载。
- 查询契约没有分组过滤 / 排序：`ListQuery`（`crates/server/src/mods_view.rs:329-360`）只有 `tags` / `tag_mode` / `include_no_tags` / `todds`；`ModSummary`（`crates/server/src/mods_view.rs:21-46`）只有 `color` / `tags`。

新增持久化表、HTTP 端点与 `ModSummary` / `ModQuery` 字段属于持久化格式与对外 API 变更，按 `AGENTS.md` §3 定级为 S2；用户已确认按本方案实施。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 概念分层：分组 / 标签 / 颜色 / 联动 | **分组** = 单选归属（一个模组最多属一个组）、有序、带颜色，用于归类、筛选、批量操作与折叠视图；**标签**保持多对多；**颜色**保持模组自有优先、行着色在无自有色时回退分组色；**联动** = 独立于分组的成员集合（无序、无名称），只表达「整块拖动」的原子单位 | 「归类」与「拖动原子」是正交诉求：大分组默认整组拖动会误伤；分组上给「将本组设为联动」快捷动作即可打通 | 把分组做成特殊标签（多对多 + 无序，无法表达单属与组顺序，筛选语义混合）；联动强制绑定到分组（大组拖动不可控）；分组多属（归属不唯一，折叠/批量语义含糊） | `crates/core/src/aux_db/mod.rs`、`apps/desktop/src/lib/stores/groups.svelte.ts` |
| D2 | 持久化位置与表结构 | `aux.db` 新增 3 张 Rust 专属表（仿 `github_mods` 先例，**不改 Python 建的三张表**）：`mod_groups(id INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT, name VARCHAR NOT NULL UNIQUE, color_hex VARCHAR, sort_order INTEGER NOT NULL DEFAULT 0)`、`mod_group_members(path VARCHAR NOT NULL PRIMARY KEY REFERENCES auxiliary_metadata(path), group_id INTEGER NOT NULL REFERENCES mod_groups(id))`、`mod_links(link_id INTEGER NOT NULL, path VARCHAR NOT NULL PRIMARY KEY REFERENCES auxiliary_metadata(path))`；加索引 `idx_mod_group_members_group(group_id)`、`idx_mod_links_link(link_id)`。写成员前 `ensure_row(path)`（满足外键）；`AuxStore::delete(path)` 同步删 `mod_group_members` 与 `mod_links` 并清理只剩 1 个成员的联动集 | aux.db 已有按模组路径保存的用户元数据（标签/颜色/备注），生命周期与删除清理一致；`github_mods` 已验证在 Python 表之外加表可互读（S0014）；写路径沿用单写者 + WAL（ADR 0004 D7 / H9） | 改 `auxiliary_metadata` 加列（破坏与 Python 版逐列一致，H10）；独立 JSON 状态文件（多一份状态与并发写、删除/迁移清理分散）；放进 `settings.json`（不是设置且膨胀配置） | `crates/core/src/aux_db/mod.rs` |
| D3 | 分组 API | `GET /api/groups` → `{ items: [{ id, name, color, sort_order, count }] }`（按 `sort_order, id`，`count` = 成员数）；`POST /api/groups { name, color? }` → item；`PATCH /api/groups/{id} { name?, color? }` → item；`DELETE /api/groups/{id}` → `{ deleted: true }`（成员随之解除归属）；`PUT /api/groups/order { ids: number[] }` → `{ items }`；`POST /api/mods/group { ids: path_hash[], group_id }`（`group_id` 为组 id 或 null）→ `{ updated }` | 与现有 REST / JSON 风格一致（S0006）；写操作沿用 `patch_mod_aux` 的只读 409 守卫；校验：`name` 去空白后 1–40 字符且唯一（重名 400）、`color` 为 `#rrggbb` 或 null、未知分组 404、未知 `path_hash` 400、空 `ids` 400；`order` 只接受现存 id（未知 id 404、重复 id 400，未列出的现存组按原相对顺序追加在后）；`updated` = 本次处理的去重有效 id 数 | 把分组写进 `PATCH /api/mods/{id}/aux`（多选设组要 N 次请求且分组自身 CRUD 无处安放）；另起批量 RPC 通道（偏离现有风格） | `crates/server/src/mods_groups.rs`、`crates/server/src/lib.rs` |
| D4 | 联动 API | `GET /api/mod-links` → `{ items: [{ link_id, ids: path_hash[] }] }`（只列当前扫描到的模组，按 `link_id` 排序）；`POST /api/mod-links { ids }`：把所选合并为一个联动集（去重后有效成员不足 2 个 400；已在其他集合的成员被并入同一集合，原集合剩余成员不足 2 个时自动清除）；`POST /api/mod-links/unlink { ids }` → `{ items }`：解除所选，剩余成员不足 2 个的集合自动清除；含未知 `path_hash` 400 | 联动只需要「集合」语义，不需要命名/排序；服务端保证「每个模组最多属一个联动集、每个联动集成员 ≥ 2」 | 给联动集起名/加色（与分组职责重叠）；联动只在前端内存维护（刷新/重启/切换实例丢失） | `crates/server/src/mods_groups.rs`、`crates/core/src/aux_db/mod.rs` |
| D5 | 官方内容排除 | 来源 `expansion`（本体 Core 与 DLC）的模组不参与分组与联动：`POST /api/mods/group` 与 `POST /api/mod-links` 入参含官方模组时返回 400（`invalid_request`），不写入任何行 | 官方条目加载位置受游戏约束，整块拖动无意义且易把 Core 挤离首位 | 静默跳过（调用方以为生效）；允许入组/联动（与拖动语义冲突） | `crates/server/src/mods_groups.rs` |
| D6 | 列表契约扩展 | `ModSummary`（`ModDetail` 继承）新增 `group_id` 与 `link_id`（均为组 / 联动集数字 id 或 null）；`GET /api/mods` 新增 `group` 查询参数：缺省 = 不过滤，`ungrouped` = 未分组，正整数 = 该组 id（其余值 400）；`sort` 新增 `group`（按组 `sort_order` 升序，未分组排最后，组内并列沿用现有 name tie-break）；每次列表请求一次性读 `mod_group_members` 与 `mod_links` 全表建映射 | 前端行渲染 / 筛选 / 排序只需要摘要字段，不额外发请求；成员表 ≤ 模组数，一次读入比逐行查 SQLite 省往返，满足 H3 | 前端另拉 `/api/groups` 自己 join（分页后仍需全量映射，服务端 `group` 过滤无法实现）；新增 `sort=group_name`（与 `sort_order` 二义） | `crates/server/src/mods_view.rs`、`crates/server/src/api.rs` |
| D7 | 与排序（H7）及 ModsConfig（H8）的边界 | 分组 / 联动 / 颜色 / 标签都是 aux 用户数据：**不写入 `ModsConfig.xml`，不参与 `POST /api/sort` 的排序算法与任何规则计算**；自动排序可能把同一联动集拆开，前端只提示「松散」并提供显式「聚拢联动组」，不自动改顺序 | H7 排序必须与 Python 基线逐条一致；H8 写回保真；显式聚拢走现有 `POST /api/mods/active`，由用户触发 | 让排序把联动集当原子（排序结果依赖 aux 内容，破坏可复现性与基线一致）；排序后自动聚拢（可能违反规则推导出的顺序且用户不知情） | `crates/server/src/api.rs`、`apps/desktop/src/lib/stores/mods.svelte.ts` |

## 不变量

- **I1 组织信息不影响排序与 ModsConfig**：`ModsConfig.xml` 序列化与 `rimsort_core::sort` 的输入不出现分组/联动字段；`sort_golden` 结果与是否配置分组/联动无关。
- **I2 单属与阈值**：一个模组最多属一个分组、最多属一个联动集；`mod_links` 中每个 `link_id` 的成员数恒 ≥ 2；删除模组或解除联动后不残留成员行。
- **I3 Python 表零改动**：`auxiliary_metadata` / `mod_tags` / `tags_table` 的列定义与写入语义不因本 ADR 改变；新表只是 Rust 附加表。
- **I4 官方内容不可入组/联动**：来源 `expansion` 的 `path_hash` 不出现在 `mod_group_members` / `mod_links`。
- **I5 零真实路径下发**：新端点与 `ModSummary` 新增字段只出现 `path_hash` / `group_id` / `link_id` / 名称 / 颜色 / 计数；表内 `path` 只在 server 内部使用（S0001 §9）。
- **I6 领域逻辑在 core**：建表、CRUD、不变量与删除清理在 `crates/core/src/aux_db/`；server 只做参数校验、`path_hash` 映射与响应装配（H4 / H5）。
- **I7 读取降级**：`aux.db` 不存在 / 打不开时 `GET /api/mods` 的 `group_id` / `link_id` 回落 `null`、`GET /api/groups` 与 `GET /api/mod-links` 返回空列表，不使列表请求失败（与现有 `AuxView` 降级一致，ADR 0016 I2）。

## 方案

### 数据模型

`aux.db` 追加建表（`SCHEMA` 常量，`CREATE TABLE IF NOT EXISTS`，旧库打开时自动补建；只读打开不建表）：

```sql
CREATE TABLE IF NOT EXISTS mod_groups (
    id INTEGER NOT NULL PRIMARY KEY AUTOINCREMENT,
    name VARCHAR NOT NULL UNIQUE,
    color_hex VARCHAR,
    sort_order INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS mod_group_members (
    path VARCHAR NOT NULL PRIMARY KEY,
    group_id INTEGER NOT NULL,
    FOREIGN KEY(path) REFERENCES auxiliary_metadata (path),
    FOREIGN KEY(group_id) REFERENCES mod_groups (id)
);
CREATE TABLE IF NOT EXISTS mod_links (
    link_id INTEGER NOT NULL,
    path VARCHAR NOT NULL PRIMARY KEY,
    FOREIGN KEY(path) REFERENCES auxiliary_metadata (path)
);
CREATE INDEX IF NOT EXISTS idx_mod_group_members_group ON mod_group_members (group_id);
CREATE INDEX IF NOT EXISTS idx_mod_links_link ON mod_links (link_id);
```

`AuxStore` 新增方法（均在 `crates/core/src/aux_db/`）：分组 `groups`、`create_group`、`update_group`、`delete_group`、`reorder_groups`、`set_mod_group`、`group_memberships`；联动 `mod_links`、`link_mods`、`unlink_mods`；标签管理 `tag_refs`、`rename_tag`、`delete_tag`（供 ADR 0032 D7 的 `/api/tags*` 端点）。

### 接口与前端

- 端点见 D3 / D4，新模块 `crates/server/src/mods_groups.rs`；写端点先判 `state.settings_health().read_only` → 409。
- `GET /api/mods` 的 `ModSummary` 增加 `group_id`、`link_id`；`ModQuery` 增加 `group`（`null` / `"ungrouped"` / 组 id）与 `SortKey` 的 `group`；`encodeModQuery` 同步（`apps/desktop/src/lib/api.ts`）。
- 前端类型 `ModGroup` / `ModGroupItem` / `ModLinkSet` 与 store 方法见 ADR 0032；规格书新增 S0016（`docs/specs/0016-mod-groups-and-links.md`），并在 S0004 §5 指向 S0016。

### 兼容与迁移

- 仅新增表与响应字段：不修改 `settings.json`、`ui-prefs.json`、`ModsConfig.xml` 与 Python 三张表的 schema；旧前端忽略新字段即可工作。
- 迁移（ADR 0014）：`aux.db` 随数据根整体复制，新表自动跟随；无需额外迁移步骤。
- 回滚：删除三张新表（或忽略）即可回到无分组/联动状态，无数据迁移。
- 规格书同步：新增 S0016；S0004 §5 增加指向；S0006/S0007 已接近 32 KB 上限，新增契约集中在 S0016，不回填大段。

### 边界与例外

- 分组名唯一性按去空白后的原样字符串比较（SQLite 默认 BINARY，区分大小写）；前端展示不做大小写折叠。
- `GET /api/groups` 的 `count` 只计当前扫描到的模组（与列表过滤口径一致）。
- `POST /api/mods/group` 全部 `ids` 必须存在（含官方模组会被 400 拒绝），不做部分成功；`group_id = null` 一律删除归属（幂等）；响应 `updated` = 本次处理的去重有效 id 数（设组与清空同一口径）。
- `POST /api/mod-links` 中重复 id 先去重；若已有成员属于某联动集，其他成员并入该集（取最小的既有 `link_id`），被并空的集合清除。
- 删除模组（`AuxStore::delete`）后，若某联动集只剩 1 个成员则整集清除；分组本身不自动删除（空组保留，用户可手动删）。
- 外部（Python 版 / 手工）读写 `aux.db` 时不会认识新表；不影响其读写旧表。
- 写失败沿用 `DbError` → HTTP 500；日志不含模组路径（H12）。

## 测试清单

- core 单测：`crates/core/src/aux_db/mod.rs` 的 `#[cfg(test)]`（建表幂等、分组 CRUD / 重名 / 排序、批量设组 / 清空、联动合并 / 解除 / 单成员自动清除、删除模组清理、标签改名 / 合并 / 删除、旧库补表）。
- HTTP E2E：`crates/server/tests/groups_e2e.rs`（独立测试文件：分组 CRUD 与校验 400/404/409、批量设组、`group` 过滤与 `sort=group`、联动建立/合并/解除、`ModSummary.group_id/link_id`、官方模组 400、只读 409、标签管理）。
- 前端：`apps/desktop/src/lib/dev/mockApi.test.ts`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/stores/mods.test.ts`；`make ui`。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | `aux.db` 三张新表与 `AuxStore` 方法；分组 CRUD / 批量设组端点；`ModSummary.group_id`、`ModQuery.group`、`SortKey::group`；S0016；core 单测 + E2E | 中（新表与列表契约，旧库补表与降级需测到） |
| **P1** | 联动端点（`GET /api/mod-links`、`POST /api/mod-links`、`POST /api/mod-links/unlink`）；`ModSummary.link_id` | 低 |

## 后果

- **正向**：获得与 RimCrow 对齐的分组与联动数据承载；组/联动仅落在 aux.db，不碰 ModsConfig 与排序口径；列表只多两个可空字段与两个查询参数。
- **负向**：aux.db 多三张表，`AuxStore` 与 `mods_view` 复杂度上升；Python 版看不到分组数据（正常降级）；后续新增模组删除/清理入口需继续经过 `AuxStore::delete`。
- **风险与缓解**：新表名与 Python 已有表不冲突（`mod_groups` / `mod_group_members` / `mod_links` 均为新名）；旧库只读打开不建表，写路径 `CREATE TABLE IF NOT EXISTS` 幂等；测试用临时 `RIMSORT_HOME` 与临时 `aux.db`（H14）。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/aux_db/mod.rs`、`crates/server/src/mods_groups.rs`、`crates/server/src/mods_view.rs`、`crates/server/src/api.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/fixtures.ts`、`apps/desktop/src/lib/dev/mockApi.ts` | `crates/core/src/aux_db/mod.rs`、`crates/server/tests/groups_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | b2be4d9、c41812e、81bfc12 |
| P1 | 已落地 | `crates/core/src/aux_db/mod.rs`、`crates/server/src/mods_groups.rs`、`crates/server/src/lib.rs`、`crates/server/src/mods_view.rs`、`apps/desktop/src/lib/stores/groups.svelte.ts`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/components/DragLayer.svelte` | `crates/core/src/aux_db/mod.rs`、`crates/server/tests/groups_e2e.rs`、`apps/desktop/src/lib/stores/mods.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | c41812e、81bfc12 |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented，P0 与 P1 均已落地并通过门禁
- 已完成：D1–D7 与 I1–I7；`aux.db` 三张新表与 `AuxStore` 方法、分组 / 联动 / 标签管理端点、`ModSummary.group_id/link_id` 与 `group` 过滤 / `sort=group`、S0016 规格
- 下一步：无未完成项；后续若新增删除模组的入口，继续经由 `AuxStore::delete` 清理成员与只剩 1 个成员的联动集
- 已知坑：S0006 / S0007 已无空间，新契约集中在 S0016；`ModSummary` 两个新字段在 fixture 与测试里的每个字面量都要补齐（TS 严格模式）；`groups_e2e` 里 `ids` 预期按 `path_hash` 字典序排