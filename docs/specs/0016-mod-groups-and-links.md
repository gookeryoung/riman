# S0016 模组分组与联动

规格编号：S0016
来源代码：`crates/core/src/aux_db/mod.rs`、`crates/server/src/mods_groups.rs`、`crates/server/src/mods_view.rs`、`crates/server/src/api.rs`、`apps/desktop/src/lib/stores/groups.svelte.ts`、`apps/desktop/src/components/GroupsDialog.svelte`
最后核对：2026-12-18（ADR 0031 / ADR 0032 / ADR 0035）
相关 ADR：ADR 0031、ADR 0032、ADR 0035、ADR 0028
相关约束：H3、H4、H5、H7、H8、H9、H10、H12、H14、H18

## 1. aux.db 新表（Rust 附加，ADR 0031 D2）

`aux.db` 追加三张表（`CREATE TABLE IF NOT EXISTS`，旧库可写打开时自动补建；只读打开不建表）；不改 Python 版 `auxiliary_metadata` / `mod_tags` / `tags_table`。

| 表 | 列 | 约束 |
|---|---|---|
| `mod_groups` | `id` `name` `color_hex` `sort_order` | `id` 自增主键；`name` 唯一（去空白后原样，区分大小写）；`color_hex` 为 `#rrggbb` 或 NULL；`sort_order` 默认 0 |
| `mod_group_members` | `path` `group_id` | `path` 主键（外键 → `auxiliary_metadata.path`），单属：一个模组最多一行；`group_id` 外键 → `mod_groups.id` |
| `mod_links` | `link_id` `path` | `path` 主键（外键 → `auxiliary_metadata.path`），单属；每个 `link_id` 成员数恒 ≥ 2 |

索引：`idx_mod_group_members_group(group_id)`、`idx_mod_links_link(link_id)`。

不变量与清理：

- 删除模组（`AuxStore::delete(path)`）同时删除 `mod_group_members` / `mod_links` 中该 `path` 的行；若某 `link_id` 剩余成员 < 2，整集删除；空分组保留。
- 写成员前 `ensure_row(path)` 建 `auxiliary_metadata` 行以满足外键。
- 官方内容（`source = "expansion"`，本体 Core 与 DLC）不入组、不联动。

## 2. HTTP 端点（`crates/server/src/mods_groups.rs`）

写端点先检查 `settings_health().read_only` → `409 conflict`；token 鉴权与现有受保护端点一致（H11）。

| 端点 | 请求体 | 响应 / 校验 |
|---|---|---|
| `GET /api/groups` | — | `{ items: [{ id, name, color, sort_order, count }] }`，按 `sort_order, id`；`count` 只计当前扫描到的模组；`aux.db` 缺失时 `items: []` |
| `POST /api/groups` | `{ name, color? }` | 返回 item；`name` trim 后 1–40 字符、无控制字符且不重名（400）；`color` 为 `#rrggbb` 或 null（400）；`sort_order` 取 `max + 1` |
| `PATCH /api/groups/{id}` | `{ name?, color? }`（至少一个字段） | 返回 item；未知 id `404`；重名 `400`；空 patch `400` |
| `DELETE /api/groups/{id}` | — | `{ deleted: true }`；成员归属随之删除；未知 id `404` |
| `PUT /api/groups/order` | `{ ids: number[] }` | 按 `ids` 顺序重排 `sort_order = 0..n-1`；未列出的现存组按原相对顺序追加在后；未知 id `404`；重复 id / 非整数 `400` |
| `POST /api/mods/group` | `{ ids: path_hash[], group_id }`（`group_id` = 组 id 或 null） | `{ updated }`；`updated` = 本次处理的去重有效 id 数（`group_id` 为 null 时一律删除归属，幂等）；`ids` 为空 `400`；任一 `path_hash` 不存在或为官方内容 `400`；`group_id` 不存在 `404` |
| `GET /api/mod-links` | — | `{ items: [{ link_id, ids: path_hash[] }] }`（只列当前扫描到的模组，按 `link_id` 排序，集合内 `ids` 按 `path_hash` 排序）；`aux.db` 缺失时 `items: []` |
| `POST /api/mod-links` | `{ ids: path_hash[] }` | `{ items }`（最新联动集列表）；去重后少于 2 个 400；含未知 / 官方 id 400；已在其他集合的成员并入同一集合并保留最小的既有 `link_id`，原集合剩余 < 2 则清除 |
| `POST /api/mod-links/unlink` | `{ ids: path_hash[] }` | `{ items }`；解除所选；含未知 id `400`；剩余成员 < 2 的集合清除 |

标签管理端点（ADR 0032 D7，同样先过只读 409 守卫）：

| 端点 | 请求体 | 响应 / 校验 |
|---|---|---|
| `GET /api/tags` | — | `{ items: [{ tag, count }] }`，按 `tag` 排序；`count` 为引用该标签的模组数；`aux.db` 缺失时 `items: []` |
| `POST /api/tags/rename` | `{ from, to }` | `{ renamed }`：`to` 去空白转小写（与 `normalize_tags` 一致），已存在则合并去重引用；`renamed` = 原先挂在 `from` 下的引用数；`from` / `to` 为空 `400`；同名、不存在返回 `renamed: 0` |
| `POST /api/tags/delete` | `{ tag }` | `{ deleted }`：`deleted` = 删除的引用数；`tag` 为空 `400`；不存在返回 `deleted: 0` |

## 3. 列表契约扩展（ADR 0031 D6）

- `ModSummary`（`ModDetail` 经 flatten 继承）新增 `group_id: number | null`（`mod_group_members`）与 `link_id: number | null`（`mod_links`）。每次 `GET /api/mods` 请求按 `aux.db` 一次性读两张成员表建映射；`aux.db` 缺失 / 打不开时两字段回落 `null`（不使列表失败）。
- `GET /api/mods` 新增 `group` 查询参数：缺省 / 空 = 不过滤；`ungrouped` = `group_id IS NULL`；正整数 = 该组 id；其余值 `400 invalid_request`。
- `sort` 新增 `group`：按组 `sort_order` 升序（未分组排最后），并列沿用现有 name tie-break；`desc=true` 反转数值序。
- 分组 / 联动不参与 `POST /api/sort` 计算、不写入 `ModsConfig.xml`（H7 / H8）。

## 4. 前端入口（ADR 0032）

- `groups.svelte.ts`：缓存 `items`（分组）与 `links`（`path_hash → link_id` 映射）；写操作后重拉。
- `GroupsDialog.svelte`：分组新建 / 重命名 / 改色 / 上下移排序 / 删除（确认框）。
- `FilterCard.svelte` 新增分组筛选行（未分组 + 各分组单选 chips、切换筛选、未启用列表的折叠开关、`管理分组` 链接）；标签行新增 `管理标签` 链接。
- `ModsPage.svelte`：页头动作栏在「排序」左侧提供「分组与标签」下拉入口（`管理分组` / `管理标签`）；工具菜单「分组与标签」区与 FilterCard 链接入口保留。
- `ModList.svelte`：模组行右键菜单新增 `管理分组` / `管理标签` 入口（打开对应对话框）；选区非空时 pane-head 显示批量工具条（设组下拉、设为联动、取消联动、启用、停用）；未启用列表折叠后派生 `items` 过滤并提示已折叠数量。
- `ModRow.svelte`：联动徽标（松散时带提示）、分组色（无自有色时作行色条回退）；联动视图下联动徽标显示成员数并隐藏松散样式，行左侧按 `first / middle / last` 渲染连线端点。
- `ModsStore`：`move` 在活动列表内拖动联动成员时扩展到当前活动的联动成员（含筛选隐藏），跨列表（active↔inactive）拖动扩展到联动集两端全部成员并整体进入目标列表（拖到未活动全部停用，拖到活动整块插入活动顺序）；`gatherLink`；`undo` / `redo`（内存态活动顺序，最多 50 步）；`Ctrl/Cmd+Z`、`Ctrl/Cmd+Shift+Z`、`Ctrl+Y`。
- 可切换的联动视图（ADR 0035）：`ModsStore.linkView`（默认关闭、仅内存态）由页头「排序」左侧按钮切换；开启后 `ModList` 派生 `viewItems = groupLinkedItems(items)`，把每个联动集的可见成员聚到首个可见成员位置（成员内保序，未联动项沿用当前排序规则），连续且至少 2 行的联动块在行左侧 gutter 画竖向连线与短横刻度，分隔线锚点临时吸附到块尾；关闭后恢复原顺序。展示顺序与底层 `active.items` 解耦：联动视图下拖拽按展示锚点（`resolveDisplayAnchor`）换算后写回真实活动顺序，并保持联动块内顺序。不改写 `ModsConfig.xml`、不调用排序引擎。
- `TagsDialog.svelte` 与标签端点：`GET /api/tags` → `{ items: [{ tag, count }] }`；`POST /api/tags/rename { from, to }` → `{ renamed }`（`to` 去空白转小写，已存在则合并去重）；`POST /api/tags/delete { tag }` → `{ deleted }`；成功后刷新模组列表并重建 `knownTags`。
- 后端测试：`crates/core/src/aux_db/mod.rs` 单测（`groups_crud_reorder_and_membership`、`links_merge_unlink_and_singleton_cleanup`、`tags_rename_merge_and_delete`）与 `crates/server/tests/groups_e2e.rs`。