# S0022 存档视图

规格编号：S0022
来源代码：`crates/core/src/mods/save_meta.rs`、`crates/server/src/saves.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/lib/saveView.ts`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/components/SavesDialog.svelte`
最后核对：2026-12-18
相关 ADR：ADR 0039（P1）
相关约束：H10、H12、H18、H19

本规格补充 S0006 的 HTTP 端点与 S0007 的前端契约；与既有规格冲突时以本规格为准。F4 导入 / 导出见 S0021。

## 1. 存档前缀解析（`parse_save_meta`）

- `riman_core::SaveMeta = { game_version: Option<String>, mod_ids: Vec<String>, mod_names: Vec<String> }`。
- 输入为 `.rws` 的字节前缀（服务端最多读取 8 MiB = 8388608 字节）；保留 UTF-8 BOM 剥离与合法 UTF-8 快速路径，UTF-16 BOM / XML 控制字符走 `xml::decode` 兜底。
- `quick_xml::Reader` 流式事件解析，不构建树；只处理根 `savegame` 下直接子元素 `meta`，读到 `</meta>` 立即返回，不读取 `<game>` 正文。
- 提取 `meta/gameVersion` 文本（trim 后非空写入，否则 `None`）、`meta/modIds` 与 `meta/modNames`：有子元素时只收直接子级 `<li>` 文本（`modIds` 跳过空项，`modNames` 保留空占位以按下标与 `modIds` 对齐）；无子元素时整段文本 trim 非空作为单项。
- 缺失根 `savegame`、缺失 `meta`、缺失 `modIds`、提前 EOF（包含 8 MiB 截断发生在 `</meta>` 前）或 XML 语法错误返回 `CoreError`；`parse_save_mod_ids` 行为保持不变。

## 2. 存档列表与详情 API（`crates/server/src/saves.rs`）

### `GET /api/saves`

- 目录固定为当前实例 `config_folder` 父目录下的 `Saves/`，不新增设置；无当前实例 / `config_folder` 为空 / 目录不存在或不可读返回 `200 { "available": false, "items": [] }`，不返回 500。
- 仅扫描顶层普通文件 `*.rws`（扩展名不区分大小写）；不递归、不跟随符号链接；跳过目录、元数据读取失败、非 UTF-8 文件名、含 `..` 或路径分隔符 / 非法字符的文件名。
- 每个文件最多读取前 8 MiB 解释为 `SaveMeta`；读取失败、解析失败、缺少 `modIds`、元数据被截断的文件跳过。
- 排序按 `modified_at` 降序、`id` 升序，最多返回 200 条。
- 列表项字段：`{ id, name, colony, modified_at, size, game_version, mod_count }`；`id` 为纯文件名（不含目录），`name` 为去 `.rws` 扩展名的文件名，`colony` 为 `name` 去掉末尾 ` (Permadeath)`，`modified_at` 为 Unix 秒，`size` 为文件字节数，`game_version` 缺失时为 `null`，`mod_count` 为存档 `modIds` 条数。不返回绝对路径。

### `GET /api/saves/detail?id=<filename>`

- `id` 必填且必须为纯 `.rws` 文件名（扩展名不区分大小写）：空、`.`、`..`、含 `..`、`/`、`\`、控制字符或 `: < > " | ? *`、非 `.rws` → `400 invalid_request`。
- 无当前实例 / 目录不可用 / 文件不存在 / 符号链接 / 非普通文件 → `404 not_found`。
- 读取 IO 失败 → `500 internal`；解析失败（元数据损坏、不完整、缺 `modIds` 或超过 8 MiB 仍未到 `</meta>`）→ `422 parse_error`，固定错误消息不含路径。
- 响应为列表项全部字段，加上 `mods`、`active_order`、`extra_active_count`：
  - `mods` 按存档 `modIds` 去重保序（packageId 小写去重，保留首次出现）；每项 `{ package_id, name, path_hash, group, invalid }`。
  - 匹配当前扫描模组按 packageId 不区分大小写：优先有效模组（多个有效时优先当前激活的那个，否则扫描顺序第一个）；仅有无效模组命中 → `group=missing`、`invalid=true`、`path_hash` 为该无效模组；完全未安装 → `group=missing`、`invalid=false`、`path_hash=null`。
  - `name` 优先已安装模组名（有效 / 无效命中均可），否则取存档同下标 `modNames` 非空项，否则 `packageId`；`package_id` 优先已安装模组原始大小写，否则存档原始字符串。
  - `group` 取 `same` / `order_changed` / `disabled` / `missing`：有效命中但未激活 → `disabled`；有效命中且已激活的条目先记为 `same`，再取「存档顺序下的已激活共有模组序列」与「当前激活列表中同集合子序列」整体比较，不一致时全部改为 `order_changed`（不做 LCS / 逐项猜测）；`disabled` 与 `missing` 不参与改写。
  - `active_order` 为所有有效命中条目的 `path_hash`，按存档顺序排列（包含 `disabled` 与 `order_changed`，不含 `missing` / 无效模组）；应用前由前端过滤未知 / 已删除的 `path_hash`。
  - `extra_active_count` 为当前激活列表中未出现在存档有效命中集合的模组数。
- 列表与详情均为只读：不写 `.rws`、不改其 mtime、不写 `ModsConfig.xml`（H10）。

## 3. 前端

- `types.ts`：`SaveListItem`、`SaveListResponse`、`SaveModGroup`、`SaveModItem`、`SaveDetail`；`api.ts` 新增 `listSaves()`（`GET /api/saves`）与 `getSaveDetail(id)`（`GET /api/saves/detail?id=<encodeURIComponent(id)>`）；`mockApi.ts` 提供同形演示数据。
- `SavesDialog.svelte`（模组页操作栏「存档」入口，Esc 关闭）：
  - 打开时调用列表接口，展示存档名 / 殖民地 / 修改时间 / 大小 / 模组数 / 游戏版本；加载失败可刷新重试；`available=false` 展示目录不可用说明，空列表展示空态说明。
  - 点击行展开并调用详情接口（再次点击收起）；失败展示错误与重试；分组顺序固定 `same → disabled → missing → order_changed`，组内保持服务端存档顺序（`saveView.ts` 的 `groupSaveMods`）；`invalid` 条目显示「无效模组」标记。
  - 「按此存档启用」先弹 `ConfirmDialog`（说明只改内存、不写回存档、不自动保存、可撤销），确认后调用 `mods.applySaveOrder(detail.active_order)`；只读模式禁用该按钮并显示说明；应用成功后提示手动保存；结果区分未变化 / 已应用 / 已过滤已删除项（stale）。
- `ModsStore.applySaveOrder(order)`（返回 `{ ok, stale, changed }`）：
  - 先 `fetchSnapshot()` 取当前全量已知 id 与激活顺序，过滤未知 / 已删除 id，`stale` 表示过滤前后数量不同；
  - 过滤后与当前激活顺序相同时直接返回 `{ ok: true, stale, changed: false }`，不写列表、不压撤销栈；
  - 否则压入一步撤销（`pushUndo`，沿用 50 步撤销栈）→ `setActive` → `dirty=true` → 清空 `details` 缓存 → `refreshAll()` → `onChanged` → 状态栏提示保存 → 返回 `{ ok: true, stale, changed: true }`；
  - 失败时设置错误状态并 toast，`refreshAll()` 后返回 `{ ok: false, stale: false, changed: false }`；
  - 不写 `.rws`、不调用自动保存 / 整理，只适用于当前激活列表的后续手动保存。
- 只读模式：列表与详情仍可用；「按此存档启用」禁用；存档视图完全本地，不触发网络 / Steam 请求（H19）。

## 4. 隐私与错误口径

- 列表、详情、错误响应与页面均不包含绝对路径、日志正文或凭据；错误消息只给固定原因与非法字段说明（H12）。
- 错误码：`400 invalid_request`（缺少 / 非法 `id`）、`404 not_found`（无实例 / 存档不存在）、`422 parse_error`（元数据损坏或超限）、`500 internal`（读取失败）。

## 5. 测试

- 领域：`crates/core/src/mods/save_meta.rs` 单测（只读 meta 即可停在损坏 `<game>` 前、空列表 / 直接文本 / 缺 modNames、UTF-16 与控制字符、截断 / 缺 modIds / 根错误）。
- 服务端：`crates/server/src/saves.rs` 单测（非法 id 与殖民地名推导、四组分类与子序列一致）、`crates/server/tests/api_e2e.rs`（列表排序 / 跳过损坏 / 超 8 MiB / 非 rws / 子目录 / 非法文件名；响应无绝对路径；`.rws` 字节与 mtime 和 ModsConfig 不变；详情四组 / active_order / extra_active_count；400 / 404 / 422；`available=false`）。
- 前端：`apps/desktop/src/lib/api.test.ts`（URL 与编码）、`apps/desktop/src/lib/dev/mockApi.test.ts`（同形数据与 404）、`apps/desktop/src/lib/saveView.test.ts`（分组顺序与组内保序）、`apps/desktop/src/lib/stores/mods.test.ts`（单次 setActive / 撤销 / dirty / 清缓存 / stale / changed=false）。