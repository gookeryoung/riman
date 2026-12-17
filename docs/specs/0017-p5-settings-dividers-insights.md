# S0017 P5 设置扩面、分隔线与只读体验提示

规格编号：S0017
来源代码：`crates/server/src/settings.rs`、`crates/server/src/mods_view.rs`、`crates/server/src/mods_compare.rs`、`crates/server/src/mods_dividers.rs`、`crates/server/src/api.rs`、`crates/server/src/app_update.rs`、`apps/desktop/src/components/pages/SettingsPage.svelte`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/components/DetailDrawer.svelte`、`apps/desktop/src/lib/stores/settings.svelte.ts`
最后核对：2026-12-17
相关 ADR：ADR 0030（D5 / D6 / P1）、ADR 0012（P5）
相关约束：H3、H10、H12、H14、H18

本规格补充 S0002 / S0006 / S0007 / S0013 的 ADR 0030 P1 增量；与既有规格冲突时以本规格为准。

## 1. 设置页九组与 4 个摘要字段

`SettingsPage.svelte` 固定 9 个分组（顺序）：`general`、`appearance`、`sorting`、`launch`、`backup`、`paths`、`instances`、`integrations`、`sources`。`instances` / `integrations` 保持独立分支、不显示通用保存条；其余分组共用底部保存条。

| 分组 | P1 接线内容 |
|---|---|
| `general`（常规） | `include_mod_notes_in_mod_name_filter`、`enable_backup_before_update` |
| `appearance`（外观与语言） | 原 `general` 的 `theme` / `locale` / `mod_type_filter` / `show_tags` / `show_startup_impact`，加 `enable_themes` 与 `color_background_instead_of_text_toggle` |
| 其余 7 组 | 沿用既有字段与交互，不变 |

`SettingsSummary` / `PATCH /api/settings` 仅新增 4 个白名单布尔字段（均与 `settings.json` 同名，不改既有字段名 / 默认值）：

| 字段 | 默认 | 接线行为 |
|---|---|---|
| `color_background_instead_of_text_toggle` | `true` | 模组列表行：开启时颜色铺为行背景（`color-mix` 32% 混色，保留选中 / 悬停态）；关闭时颜色作用于模组名称文字 |
| `include_mod_notes_in_mod_name_filter` | `false` | `GET /api/mods?field=name&query=...`：开启时名称未命中再按 `aux.db` 备注大小写不敏感匹配；其他 `field` 不受影响 |
| `enable_backup_before_update` | `true` | 应用更新任务在下载校验成功、标 `succeeded` 前，把现有 `settings.json`、`ui-prefs.json` 复制到 `backups/app_update/<unix_millis>/`；源文件不改；备份失败仅告警、不阻断交接安装包 |
| `enable_themes` | `true` | 关闭时前端强制应用 `light`（保留 `ui-prefs.json` 的 `theme` 偏好），设置页主题分段与侧栏切换按钮禁用；重新开启后恢复原偏好 |

补充约束：`show_save_comparison_indicators` 沿用既有 `settings.json` 字段，由 server 内部读取，**不进入** `SettingsSummary` / `PATCH` 白名单（PATCH 传该键返回 `400 invalid_request`）；`GET /api/mods?list=active` 是否带 `save_comparison` 由服务启动 / 设置重载时读到的该字段控制。

## 2. 活动列表分隔线（`GET/PUT /api/mods/dividers`）

- `GET /api/mods/dividers` → `200 { items: Divider[] }`，只读，不创建 / 修改设置文件；从 `settings.json` 的 `active_mods_dividers` 读取，逐项容错（非法项跳过），缺字段或空数组返回 `{ items: [] }`。
- `PUT /api/mods/dividers`：body 严格为 `{ "items": Divider[] }`（未知字段 `400`）；成功返回保存后的同形 `{ items }`。
- `Divider = { id: string, label: string, after: string | null }`：
  - `id` 去首尾空白后非空、≤ 128 字符、无控制字符、列表内唯一；
  - `label` ≤ 80 字符、无控制字符（前端另要求非空）；
  - `after` 为 `null`（激活列表最前）或当前激活模组的 `path_hash`；指向非激活 / 不存在项 `400 invalid_request`；
  - `items` 不是数组或项不是对象 / 含未知键 `400 invalid_request`。
- 门控：设置只读 `409 conflict`；存在任意未终态任务 `409 conflict`；校验先于写盘。
- 持久化：写回 `settings.json` 的 `active_mods_dividers`（JSON 对象数组，键固定 `id` / `label` / `after`），经 `SettingsStore::save_with_backup`，保留顶层未知字段与键序；不写 `ModsConfig.xml`，不参与排序 / 导出 / 启动，不改 `active` 顺序。
- 前端：活动列表以固定行高（30px）把分隔线作为可拖拽行插入展示顺序；`after = null` 在顶部，否则跟在其指向模组后，指向不在当前展示列表的分隔线仍在顶部展示不丢失；支持新增（追加到当前激活列表末尾之后）、双击 / 点 ✎ 行内重命名（Enter 保存、Esc 取消）、删除、拖拽放到模组行（`after = 该模组 path_hash`）、分隔线行（放到该分隔线之前）或列表空白（`after = null`）。拖拽模组的落点按可见 `.mod-row` 真实位置换算模组下标。写操作失败弹 toast（含 409 / 400 消息）。

## 3. 翻译缺失只读提示

- 判定在 `crates/server/src/mods_view.rs`：当前 `locale = zh` 且模组不是官方内容（`Ludeon`）时，读 `<mod>/Languages/` 子目录：存在名称小写以 `chinesesimplified` / `chinese (simplified` 开头或等于 `chinese` 的目录视为不缺；目录缺失或无匹配目录为缺失。`locale = en` 视为游戏默认语言，不标缺失。
- `ModSummary.translation_missing: bool` 随列表 / 详情响应下发；只读，不修改模组文件、不自动添加翻译、不回显路径。
- 前端：列表行显示 `缺译` 徽标（hover 说明），详情抽屉顶部显示只读提示卡；mock 夹具含缺失样本。

## 4. 最新存档只读对比

- 仅 `GET /api/mods?list=active` 且内部 `show_save_comparison_indicators = true` 时计算并附 `save_comparison`；其他列表或关闭时不出现该字段。
- 存档目录：当前实例 `config_folder` 的同级 `Saves/`；取修改时间最新的 `.rws`，最多读取前 8 MiB，用现有 `parse_save_mod_ids` 读取 `savegame/meta/modIds/li`；无目录 / 无存档 / 读取解析失败 → 不附对比。
- `SaveComparison = { has_save, differs, missing_in_active, extra_in_active, order_changed, save_mod_count, active_mod_count }`，仅布尔与计数：
  - `missing_in_active`：存档有、激活列表没有的 packageId 去重数；
  - `extra_in_active`：激活列表有、存档没有的 packageId 去重数；
  - `order_changed`：两边共有 packageId 的相对顺序是否不同（大小写不敏感）；
  - `differs = missing_in_active > 0 || extra_in_active > 0 || order_changed`。
- 不写 `.rws`；响应不含存档名与绝对路径。
- 前端：`ModListState.saveComparison` 来自 active 列表响应；差异时活动列表顶部显示只读条：`与最新存档不一致` + 缺失数 / 多出数 / 顺序不同 chip。

## 5. 测试与验收

- 服务端单测：`mods_compare` 缺失 / 多出 / 顺序 / 一致用例；`mods_dividers` 重复 id、超长 label、非法 after；`app_update` 备份 helper。
- 服务端 E2E（`crates/server/tests/api_e2e.rs`）：`p1_settings_fields_persist_and_control_list_insights`（4 字段持久化与重启、备注搜索开关、中文翻译缺失、存档对比与内部开关、第 5 键拒绝）、`p1_dividers_endpoint_validates_and_persists_without_touching_modsconfig`（GET/PUT、非法输入、未知字段保留、只读 409、不写 ModsConfig）。
- 前端：`api.test.ts` 分隔线端点；`mockApi.test.ts` 设置字段 / 对比 / 分隔线 mock 校验；`list/dividers.test.ts` 展示顺序与孤立项；`make ui`、`npm test -- --run`。
- 人工：S0005 #17 手工清单与发布冒烟按 ADR 0030 D7 执行（不含在自动测试内）。