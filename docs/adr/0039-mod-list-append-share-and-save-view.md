# ADR 0039: 列表追加、分享与存档视图

Status: Implemented
Date: 2026-12-18
Related: `crates/core/src/mods/import.rs`、`crates/core/src/mods/save_list.rs`、`crates/server/src/mods_io.rs`、`crates/server/src/mods_compare.rs`、`apps/desktop/src/components/ModListIoDialog.svelte`、`apps/desktop/src/components/RentryDialog.svelte`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`docs/specs/0002-data-layout-and-settings.md`、`docs/specs/0006-http-api.md`、`docs/specs/0007-http-api-integrations.md`、ADR 0012、ADR 0030、ADR 0018、ADR 0024

## 背景

当前列表流转只支持「整体替换」：`POST /api/mods/import` / `POST /api/mods/import/upload` 解析 ModsConfig 或 `.rws` 后调用 `resolve_import`（`crates/core/src/mods/import.rs:52`），再用结果**替换**内存激活顺序（`crates/server/src/mods_io.rs:136`）；`GET /api/mods/export` 只生成 `ModsConfig.xml` 文本（`crates/server/src/mods_io.rs:153`）。Steam 合集导入已经有「追加未激活成员」语义（`crates/server/src/steam.rs:614`），Rentry 导入则会导出带工坊链接的远程报告（`crates/server/src/rentry.rs:126`），但两者都不适合离线复制一份可读、可追加的清单：用 ModsConfig 导入会丢掉用户现有激活顺序，用 Rentry 又需要联网与账号。

存档侧目前只有 `GET /api/mods` 里对「最新一个存档」的布尔 / 计数差异提示（`crates/server/src/mods_compare.rs:77`，ADR 0030 D6）；用户无法在界面看到 `Saves/` 下有哪些存档、每个存档用了哪些模组，也不能按某个历史存档把当时的模组集恢复进内存列表。现有 `parse_save_mod_ids` 已经按事件流读取 `<savegame><meta><modIds>` 并在读完即停（`crates/core/src/mods/save_list.rs:12`），可以直接复用为有界的元数据读取，而不需要解析数百 MB 的 `<game>` 正文。

路线图 0.3 的 F4 / F5 要求：导入支持追加、导出可分享文本并让未安装项接入现有订阅 / SteamCMD 入口；存档视图只读扫描 `Saves/`，按当前列表分组并可「按此存档启用」，复用现有内存修改、撤销与保存提示。H10（不写旧存档 / 不外泄路径）、H12（响应与错误不含绝对路径和凭据）、H18（契约变更同步规格与测试）、H19（无网络 / 无 Steam 时降级可用）是硬约束。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 分享载体与整体范围 | F4 / F5 只做**纯文本分享清单 + 现有导入端点 `mode` 扩展 + 本地只读存档视图**；不引入 `.rml`、模组包 ZIP、云短链或新的原生依赖 | 文本可直接贴到聊天 / 论坛并在离线环境导入；不触碰模组再分发与许可证问题；符合 H1 体积约束与 H13 离线原则 | `.rml` / ZIP 模组包（体积膨胀、第三方模组再分发与更新冲突，还要新增压缩依赖）；云端短链（默认联网与隐私风险）；只扩 Rentry（需要外网和账号，离线不可用） | 新 `crates/core/src/mods/share_list.rs`、`crates/core/src/mods/save_meta.rs`、`crates/server/src/saves.rs` |
| D2 | 导入 `mode` 契约与默认值 | JSON `POST /api/mods/import` 增加可选 `mode`（`replace` 或 `append`），上传 `POST /api/mods/import/upload` 增加同名查询参数；缺省 `replace`，其他值 `400 invalid_request`。`replace` 完全沿用现行为；`append` 保留现有激活顺序，按导入列表顺序把**未激活且有效**的已匹配模组追加到末尾；已激活的计入 `already_active`，无效的计入 `skipped`，未安装的计入 `missing`。响应保留 `active / inactive / missing / skipped / changed` 原字段与语义，新增 `mode`、`appended`（append 新增的 `path_hash`）、`already_active`（append 时已激活的 `path_hash`）、`missing_items`；替换模式下 `appended / already_active` 为空数组 | 旧客户端不传 `mode` 时行为不变；追加只影响末尾且幂等；响应只增字段，旧 JSON 解析忽略多出的键 | 把默认改成 `append`（破坏旧客户端「导入即替换」预期）；新建 `/api/mods/import/append` 双端点（校验与响应形状分叉）；append 重新排序已有活动项（丢失用户当前顺序）；append 把重复项再去重写回 `active`（无必要写操作） | `crates/server/src/mods_io.rs`、`crates/core/src/mods/import.rs`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/types.ts` |
| D3 | 分享清单格式与解析 | `GET /api/mods/export` 增加可选查询 `format=modsconfig` 或 `format=share`，缺省 `modsconfig` 与现有 `{ content }` 完全不变。`share` 输出 UTF-8 文本，首行 `# riman-share-list v1`，每个激活模组一行，以 `-` 开头并用竖线分隔三列：`name`、`packageId`、`workshop`；第三列为 `https://steamcommunity.com/sharedfiles/filedetails/?id=<pfid>` 或 `-`（没有工坊编号）。名称中的反斜杠与竖线用反斜杠转义，换行 / 回车替换为空格；只导出带 packageId 的模组，保持当前激活顺序。导入新增 `format: "share"`（JSON 与上传均支持，可与 `mode` 组合）：按行解析，跳过 BOM / CRLF / 空行 / `#` 注释；第三列接受完整工坊 URL 或纯数字 id；没有任何有效 packageId 返回 `400`。Rentry 导入 / 上传保持不变 | 人类可读、可复制、可离线往返；缺失项的工坊 id 与名称随行携带，才能接一键订阅；无新增依赖 | JSON 分享格式（粘贴可读性差、手工编辑易坏）；只导出 `packageId` 列表（丢失名称与工坊 id，无法定位缺失项）；分享文本里塞完整 `ModsConfig.xml`（不可读且带入与分享无关的本地字段） | `crates/core/src/mods/share_list.rs`、`crates/server/src/mods_io.rs`、`apps/desktop/src/components/ModListIoDialog.svelte` |
| D4 | 缺失项与订阅 / 下载入口 | `ModListImportResult.missing` 仍为去重 packageId 数组；新增 `missing_items: [{ package_id, name, published_file_id }]`，无名称 / 工坊编号时为 `null`（`share` 格式优先用行内的 name 与 pfid）。前端 `ModListIoDialog` 对 `published_file_id` 非空的缺失项提供：打开工坊链接、Steamworks「订阅」（沿用 `steamStatus.refreshIfNeeded()` 门控 + `ConfirmDialog` + `POST /api/steam/subscribe`）、SteamCMD「下载」（复用 `POST /api/steam/download`，未配置或失败沿用现有错误提示）。批量订阅只针对有 pfid 的项去重发起；无 pfid 的项只显示 packageId / 名称与手动订阅提示。离线、未编译 Steamworks、Steam 未运行或未就绪时按钮禁用并给出既有原因提示（H19）；订阅 / 下载成功或失败都不自动改激活列表，用户可重新导入或继续操作 | 复用已落地的 Steamworks / SteamCMD 任务、黑名单、确认流与错误模型；不在导入请求里隐式联网或写盘（H13）；没有 pfid 时不猜测 | 导入接口自动发起订阅 / 下载（隐式网络和外部写操作）；只返回 pfid 字符串（前端无法展示名称与对应 packageId）；用 packageId 猜工坊 id（可能订错模组）；本阶段查外部库补全（留作 P1 可选） | `crates/server/src/mods_io.rs`、`apps/desktop/src/components/ModListIoDialog.svelte`、`apps/desktop/src/lib/steamSubscriptions.ts` |
| D5 | 存档扫描范围、接口与有界解析 | 新增只读 `GET /api/saves` 与 `GET /api/saves/detail?id=<filename>`。目录固定取当前实例 `config_folder` 的父目录下 `Saves/`（与现有 `mods_compare` / 启动备份推导一致，不新增设置字段）。列表只扫顶层 `*.rws`，不递归、不跟随符号链接，按 `modified_at` 降序、文件名升序，最多 200 条；返回 `{ available, items: [{ id, name, colony, modified_at, size, game_version, mod_count }] }`。元数据解析扩展 `parse_save_mod_ids` 为流式 `parse_save_meta`：只读到 `<savegame><meta>` 结束或 8 MiB 上限，不读 `<game>` 正文；失败 / 超限 / 非 UTF-8 文件名跳过，Saves 不存在或不可读返回 `available=false, items=[]`（不 500）。`id` 为纯文件名，含路径分隔符、`..`、非 `.rws` 返回 `400`；文件不存在 `404`；元数据损坏 / 超过上限 `422`。`name` 取文件名去扩展名；`colony` 取去扩展名并去掉 RimWorld ` (Permadeath)` 后缀（`<meta>` 不存独立殖民地名，不深读 `<game>` 阵营区，避免列表扫描大正文）；两者都不返回绝对路径（H12 / H10） | `<meta>` 位于存档首部，前缀读取让数百 MB 存档也能安全列出；推导路径与既有代码一致；跳过损坏文件而不是让整个列表失败；文件名已足以在 RimWorld 默认命名下展示殖民地 | 新增 `saves_folder` 设置字段（增加配置 schema、迁移与多实例不一致）；全量解析 `<game>` 找玩家阵营名（大存档慢且不稳定）；递归扫描子目录 / 跟随符号链接（越权与重复）；把绝对路径放响应（违反 H12） | `crates/core/src/mods/save_meta.rs`、`crates/core/src/mods/save_list.rs`、`crates/server/src/saves.rs`、`crates/server/src/lib.rs` |
| D6 | 存档详情分组口径 | `GET /api/saves/detail` 返回存档元数据、`mods` 列表（按存档 `modIds` 去重保序）、`active_order`（可应用的有效 `path_hash` 顺序）与 `extra_active_count`。每个 `mod` 有 `{ package_id, name, path_hash, group, invalid }`，`group` 取值 `same` / `order_changed` / `disabled` / `missing`：未安装（含仅有无效模组）→ `missing`；已安装有效但未激活 → `disabled`；已激活的存档共有模组，若其「存档顺序子序列」与当前激活列表中同集合子序列完全一致 → `same`，否则全部归 `order_changed`（不做 LCS / 逐项移动猜测）。`name` 优先取已安装模组名，否则取存档 `<modNames>`，再否则取 packageId；`extra_active_count` 为当前激活但存档未包含的模组数。UI 按 `same → disabled → missing → order_changed` 四组展示，组内保持存档顺序 | 四组互斥且可被 E2E 断言；顺序不同时整体标出而不是误导性地只标某一项；`active_order` 直接对应「按此存档启用」且与存档 `modIds` 顺序一致；列表与后续导出顺序保持一致 | 用 LCS 找「最小移动集合」（多解且解释成本高）；把顺序不同拆成每项单独判断（整体顺序信息失真）；把未安装折叠进 disabled（看不到缺什么）；按当前激活位置重排而不是按存档顺序 | `crates/server/src/saves.rs`、`crates/core/src/mods/save_meta.rs`、`apps/desktop/src/components/SavesDialog.svelte` |
| D7 | 「按此存档启用」与撤销 | 不新增服务端写端点：detail 返回的 `active_order` 由前端 `ModsStore.applySaveOrder(order)` 应用，流程与 F2 修复计划一致：`fetchSnapshot()` 过滤已删除 / 未知 id（有过滤提示重新选择存档）→ `pushUndo(current.active)` → `POST /api/mods/active` → `dirty=true` → 清详情缓存 → `refreshAll()` → `onChanged?.()`，并提示「已更新内存列表，点击保存写入 ModsConfig.xml」。不写 `.rws`、不自动写 `ModsConfig.xml`、不自动启动游戏；读取失败 / 只读模式禁用按钮；最多 50 步撤销可恢复（复用现有撤销栈） | 复用现有内存变更、撤销与未保存提示，与 F2 的 `applyFixPlan` 同一边界；不引入第二套写路径；未保存前用户可撤销 | 新增 `POST /api/saves/apply` 直接改服务端内存（绕过前端撤销栈，且与现有 `setActive` 双入口）；自动保存 ModsConfig（高风险且违背现有导入口径）；写回 `.rws`（H10） | `apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/components/SavesDialog.svelte`、`crates/server/src/saves.rs` |
| D8 | 隐私、只读与离线降级 | 分享清单、存档列表 / 详情与错误消息只含文件名、packageId、名称、工坊编号与计数，不含绝对路径、日志正文或凭据（H12）；`Saves/` 下不创建目录、不改文件与 mtime（H10）；分享导入导出与存档视图完全离线可用；缺失项的订阅 / 下载只在用户点击且既有能力就绪时调用（H19），失败沿用现有 toast / 状态提示，不阻塞列表 | 与现有只读接口、错误脱敏和 Steam 门控口径一致；离线是本项目硬约束 | 列表返回存档绝对路径或正文片段；打开视图时预取缺失项订阅；读取存档时顺手修复 XML（越权写盘） | `crates/server/src/saves.rs`、`crates/server/src/mods_io.rs`、`apps/desktop/src/components/ModListIoDialog.svelte`、`apps/desktop/src/components/SavesDialog.svelte` |

## 不变量

- **I1 旧契约不变**：不传 `mode` 的导入等价于 `replace`；不传 `format` 的导出仍返回 `ModsConfig.xml` 文本；原响应字段 `active / inactive / missing / skipped / changed` 语义不变，非法 `mode` / `format` 一律 `400 invalid_request`。
- **I2 追加保序幂等**：`append` 只把导入列表中未激活且有效的已匹配模组按导入顺序追加到现有激活顺序末尾；不删除、不重排已有激活项；重复导入同一列表第二次 `appended` 为空且 `changed=false`。
- **I3 分享清单可逆且最小**：`share` 导出顺序与当前激活顺序一致；每个带 packageId 的激活模组恰好一行；名称转义可被解析器还原；解析结果中的 packageId 顺序与导出输入一致；不包含本地绝对路径、SQLite 数据或凭据；导出与导入分享清单不发起网络请求。
- **I4 缺失项可溯源**：`missing_items` 与 `missing` 一一对应对应去重 packageId；`published_file_id` 只来自分享清单显式携带的合法数字工坊 id 或既有结果字段，不通过猜测生成。
- **I5 存档只读与有界**：`GET /api/saves`、`GET /api/saves/detail` 与「按此存档启用」都不修改 `Saves/` 下任何文件，也不自动写 `ModsConfig.xml`；单个存档只读取前缀至 `<meta>` 结束或 8 MiB，不读取 `<game>` 正文；`id` 永远匹配纯文件名，响应与错误不含绝对路径。
- **I6 分组互斥与顺序**：存档 `mods` 按存档 `modIds` 去重保序，四组互斥；`same` 与 `order_changed` 由共有激活模组子序列是否相等决定；`active_order` 等于存档顺序中有效已匹配模组的 `path_hash` 序列。
- **I7 离线降级**：无网络或无 Steam 时，列表导入 / 导出（含 share）、存档列表 / 详情 / 按存档启用均可用；缺失项的订阅 / 下载仅在能力就绪时可用，否则按钮禁用并解释原因，不崩溃。

## 方案

### 数据模型与接口

**导入扩展**（JSON 与 upload 共用）：

```json
// POST /api/mods/import
{ "format": "share", "mode": "append", "content": "# riman-share-list v1\n- Harmony | brrainz.harmony | https://steamcommunity.com/sharedfiles/filedetails/?id=2009463077\n- Local Mod | local.mod | -" }
// POST /api/mods/import/upload?format=share&mode=append
```

响应在旧字段基础上增加：

```json
{
  "active": ["hash-a", "hash-b"],
  "inactive": ["hash-c"],
  "missing": ["missing.mod"],
  "skipped": ["invalid.mod"],
  "changed": true,
  "mode": "append",
  "appended": ["hash-b"],
  "already_active": ["hash-a"],
  "missing_items": [
    { "package_id": "missing.mod", "name": "Missing Mod", "published_file_id": "123456789" }
  ]
}
```

- `mode` 缺省 `replace`；`append` 时 `active` 为追加后的完整激活顺序，`inactive` 为其余已扫模组，`appended` / `already_active` 为 `path_hash`（`appended` 按导入顺序）。
- `format` 支持 `modsconfig / save / share`；`share` 解析器与渲染器集中在 `crates/core/src/mods/share_list.rs`，名称转义为 `\` / `|` / 换行 / 回车，第三列接受工坊 URL 或纯数字 id，重复 packageId 去重保序。
- `GET /api/mods/export`：`format=modsconfig`（缺省）沿用现有响应；`format=share` 返回同一 `{ content }` 形状的分享清单文本，前端导出页按所选格式展示并复制 / 下载为 `.txt`（不强制改原生保存对话框）。

**存档接口**：

```json
// GET /api/saves
{
  "available": true,
  "items": [
    { "id": "MyColony.rws", "name": "MyColony", "colony": "MyColony", "modified_at": 1766000000, "size": 1048576, "game_version": "1.5.4243", "mod_count": 318 }
  ]
}
// GET /api/saves/detail?id=MyColony.rws
{
  "id": "MyColony.rws",
  "name": "MyColony",
  "colony": "MyColony",
  "modified_at": 1766000000,
  "size": 1048576,
  "game_version": "1.5.4243",
  "mod_count": 318,
  "extra_active_count": 2,
  "active_order": ["hash-a", "hash-b"],
  "mods": [
    { "package_id": "brrainz.harmony", "name": "Harmony", "path_hash": "hash-a", "group": "same", "invalid": false },
    { "package_id": "missing.mod", "name": "Missing Mod", "path_hash": null, "group": "missing", "invalid": false }
  ]
}
```

- 列表与详情中的 `mods` 顺序均按存档 `modIds` 去重保序；`active_order` 只包含匹配到当前有效模组的 `path_hash`，按存档顺序排列；不存在的 `path_hash`（详情生成后模组被删除）由前端应用前过滤提示。
- `GET /api/saves` 只读取每个 `.rws` 的 `<meta>` 前缀，最多 200 条；`<meta>` 缺失 `modIds` 或超过 8 MiB 的文件跳过；`available=false` 只用于无当前实例 / `config_folder` 为空或 `Saves/` 不存在 / 不可读。
- `detail` 的错误口径：非法 `id`（路径分隔符、`..`、非 `.rws`、空）`400`；文件不存在 `404`；元数据损坏 / 不完整 / 超限 `422`。

### 前端

- `ModListIoDialog.svelte`：
  - 导入页新增模式单选「替换当前列表 / 追加到末尾」（默认替换）、格式新增「分享清单」，文本 / 文件识别支持 `.txt`；提交时把 `mode` 传给 JSON / 上传接口；结果区按模式显示追加数 / 已激活数，并列出带名称与工坊编号的缺失项；有 pfid 的项提供工坊链接、订阅与 SteamCMD 下载按钮（门控与确认流沿用现有 `steamStatus` / `runSteamSubscription` / `downloadSteam`）。
  - 导出页新增格式切换「ModsConfig.xml / 分享清单」；分享清单以只读文本框展示并复用现有复制降级逻辑，可下载 `.txt`。
- 新 `SavesDialog.svelte`（模组页操作栏「存档」入口）：列表展示存档名 / 殖民地 / 修改时间 / 大小 / 模组数；点击行展开调用 detail，按 `same / disabled / missing / order_changed` 四组展示（组内按存档顺序，展开失败显示错误）；「按此存档启用」弹确认（说明只改内存、可撤销、需手动保存），调用 `mods.applySaveOrder(detail.active_order)`；只读模式禁用按钮；空列表 / 目录不可用给出说明，不报错。
- `ModsStore` 新增 `applySaveOrder(order)`，复用 `fetchSnapshot / pushUndo / setActive / refreshAll`，成功后设置 `dirty` 并提示保存。
- `types.ts` / `api.ts` / `mockApi.ts` / `zh.ts` / `en.ts` 同步类型、方法、mock 与中英文文案。

### 兼容与迁移

- `/api/mods/import` 不传 `mode` 的行为不变；`/api/mods/export` 不传 `format` 的响应不变；新增字段为纯增量，旧客户端忽略。
- 不需要 settings / `aux.db` / `ModsConfig.xml` 格式迁移；不创建新数据目录；`Saves/` 完全只读。
- 回滚：本 ADR 的实现全部是新端点 / 可选参数 / 前端新入口，旧数据与旧客户端不受影响，回退代码即可。

### 边界与例外

- 分享清单没有合法条目（空、只有注释、所有行缺 packageId）→ `400 invalid_request`；无效行跳过不报错，但至少保留一条有效条目才成功。
- `append` 模式下导入列表全部已激活或全部无效 / 缺失：`changed=false`、`appended=[]`，仍返回 `already_active / skipped / missing`。
- `share` 行内的 `published_file_id` 非数字 / 工坊 URL 无 `?id=` 数字 → 该行 pfid 视为 `null`，不影响 packageId 导入；不联网校验。
- `.rws` 文件名含非 UTF-8、路径分隔符或 `..`：跳过 / 拒绝；存档 `<meta>` 缺少 `<modIds>` 或截断：列表跳过，详情 `422 parse_error`。
- 存档 detail 与 apply 之间模组被删除：`applySaveOrder` 先从 `fetchSnapshot()` 过滤未知 id，若过滤后顺序与当前不同则应用并提示；若实际存档文件已被替换 / 删除，仍使用详情快照，不重新读取。
- 只读模式：导入 / 导出（只读文本生成）保持现有口径——导入与「按此存档启用」需要修改内存列表，按现有入口禁用；导出与存档列表 / 详情仍可用。
- 无 Steam / 无 SteamCMD：缺失项的订阅 / 下载按钮禁用并显示原因，不弹出确认框；打开工坊外链仍可用。

## 测试清单

- **领域单测**（`crates/core/src/mods/share_list.rs`、`crates/core/src/mods/import.rs`、`crates/core/src/mods/save_meta.rs`、`crates/core/src/mods/save_list.rs`）：
  - share 清单渲染 / 解析往返：名称含 `|`、`\`、换行、Unicode；工坊 URL 与纯数字 id；缺 pfid；BOM / CRLF / 注释 / 空行；无效行跳过；空清单报错；顺序保持。
  - `append` 语义：保留已有激活顺序、只追加未激活有效项、重复项进 `already_active`、无效进 `skipped`、未安装进 `missing`；第二次同列表 `appended=[]`；`replace` 旧行为逐字段不变。
  - `parse_save_meta`：只读取 `<meta>` 前缀即停；`modIds` + `modNames`；UTF-16 BOM / 控制字符兜底；截断 / 缺字段 / 超限错误；大文件前缀读取不读 `<game>`。
- **HTTP E2E**（`crates/server/tests/api_e2e.rs`）：
  - JSON 与 upload 的 `mode=append`、缺省 `replace`、非法 `mode=merge` `400`；`format=share` 导入追加、缺失项含名称与 pfid、再次导入幂等；`GET /api/mods/export?format=share` 内容/顺序与默认 XML 不受影响；响应对旧字段兼容。
  - 临时实例目录写多个 `.rws`：`GET /api/saves` 排序 / 条数 / 跳过损坏 / `available=false`；响应不含绝对路径；`.rws` 字节与 mtime 在列表 / 详情后不变；`detail` 四组分类、`active_order` 顺序、`extra_active_count`；非法 id `400`、不存在 `404`、损坏 `422`；超 8 MiB meta 截断不拖慢列表。
  - 确认订阅 / 下载门控沿用现有 steam 测试（未就绪不创建任务）。
- **前端单测 / 组件测试**（`apps/desktop`）：`api` 参数与类型、`ModListIoDialog` 模式 / 格式切换、分享文本复制降级、缺失项按钮门控、`SavesDialog` 分组渲染与空态、`ModsStore.applySaveOrder` 推撤销栈 / 置 dirty / 刷新 / 只读禁用；`mockApi` 同形；中英文 i18n key 齐全。
- **手动验证**：`?mock=1` 与真实 server 冒烟：导出一份 share 清单再以 append 导入；按存档启用后撤销恢复原顺序；确认 `ModsConfig.xml` 未自动保存、`.rws` 未被修改。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | F4 列表追加与分享：`mode` 契约与追加解析、share 清单渲染 / 解析、导出 `format=share`、缺失项 `missing_items` 与订阅 / SteamCMD 入口、前端导入导出对话框、测试与规格文档同步 | 中：新增导入字段与文本格式解析，需守旧客户端兼容与转义边界 |
| **P1** | F5 存档视图：流式 `parse_save_meta`、`GET /api/saves` / `detail`、四组分类与 `active_order`、`SavesDialog`、前端撤销 / 保存提示、E2E 与规格文档同步 | 中：大存档前缀解析边界、与现有 `setActive` 撤销栈联动的一致性 |

## 后果

- **正向**：导入不再只能覆盖现有列表；分享清单离线可读、可复制且携带工坊编号，缺失项接入现有订阅 / SteamCMD 能力；用户能看到每个存档用了哪些模组，并安全地按存档恢复内存列表，全程不写存档、可撤销。
- **负向**：纯文本清单不包含模组文件，只列出工坊 / 本地引用；没有工坊编号的本地模组无法一键订阅。`.rws` 的 `<meta>` 不记录独立殖民地名，列表中的「殖民地」按默认保存文件名推导；列表仍需逐个读取存档前缀（上限 8 MiB / 200 条）。
- **风险与缓解**：追加 / 分享格式被手工改坏——解析容错并拒绝空清单；存档前缀解析失败——跳过或返回固定 `422` 错误且不返回路径；详情到应用之间模组变化——应用前过滤未知 id 并由服务端校验；Steam 未就绪——沿用既有门控与降级提示。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/mods/share_list.rs`、`crates/core/src/mods/import.rs`、`crates/core/src/mods/mod.rs`、`crates/core/src/lib.rs`、`crates/server/src/mods_io.rs`、`apps/desktop/src/components/ModListIoDialog.svelte`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts`、`docs/specs/0021-mod-list-share.md` | `crates/core/src/mods/share_list.rs`、`crates/core/src/mods/import.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | `081a791` |
| P1 | 已落地 | `crates/core/src/mods/save_meta.rs`、`crates/server/src/saves.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/SavesDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/saveView.ts`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`docs/specs/0022-save-view.md` | `crates/core/src/mods/save_meta.rs`、`crates/server/src/saves.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/saveView.test.ts`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`、`apps/desktop/src/lib/stores/mods.test.ts` | `de8e85a` |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented（P0 / F4、P1 / F5 均已落地）
- 已完成：P0 F4 列表追加与分享——`ImportMode`（`replace` / `append`）与 `resolve_import_with_mode`、`share_list` 渲染 / 解析与转义、`POST /api/mods/import` / upload 的 `format=share` 与 `mode`、缺失项 `missing_items` 元数据、`GET /api/mods/export?format=share`、`ModListIoDialog` 导入模式 / 分享导出 / 缺失项工坊链接与订阅 / SteamCMD 下载门控、`api.ts` / `mockApi.ts` / 类型 / 中英文案、S0021 规格与用户指南；`make check`、`make ui`、`npm test -- --run`（217 tests）通过
- 已完成：P1 F5 存档视图——`SaveMeta` / `parse_save_meta` 流式前缀解析（不读 `<game>`，UTF-16 / 控制字符兜底）、只读 `GET /api/saves` 与 `/api/saves/detail`（顶层 `.rws`、8 MiB / 200 条上限、四组分类、`active_order`、`extra_active_count`、不含绝对路径）、`SavesDialog` 列表 / 四组详情 / 确认 / 只读禁用 / stale 提示、`ModsStore.applySaveOrder`（过滤未知 id、单步撤销、dirty、清详情缓存、刷新、提示保存）、`saveView.ts` 分组工具、类型 / API / mock / 中英文案、S0022 规格与用户指南；`make check`、`make ui`、`npm test -- --run`（224 tests）通过；实现提交 `de8e85a`
- 下一步：ADR 0039 全部完成；0.3 剩余 F6 列表内诊断与关系高亮、F7 纹理优化增强，按 roadmap §6 分别起草 ADR 后推进（ADR 0036 / 0037 / 0038 的可选 P1 仍未开始）
- 已知坑：导入默认必须保持 `replace`、导出默认必须保持 ModsConfig XML；响应与错误不得出现绝对路径（H12）；`.rws` 只读且只读 `<meta>` 前缀（H10）；存档 `id` 必须按纯文件名严格校验（拒绝 `..` 与路径分隔符），损坏 / 超限详情固定 `422 parse_error` 不回显路径；`applySaveOrder` 只改内存、过滤未知 id 并保留 50 步撤销栈，不自动保存；订阅 / SteamCMD 只走现有门控，离线不得崩溃（H19）；share 名称转义按反斜杠优先顺序处理「竖线 / 反斜杠」