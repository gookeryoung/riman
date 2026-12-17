# ADR 0025: TODDS 已转换标签与结果持久化

Status: Implemented
Date: 2026-12-17
Related: ADR 0001（TODDS 集成）、ADR 0014（数据根与迁移）、ADR 0020（模组删除）、ADR 0021（工坊更新）、ADR 0022（ZIP / Git 安装）、ADR 0023（图片转 DDS）、ADR 0024（TODDS 工具）；S0002、S0006、S0007、S0009、S0010、S0011
相关约束：H2、H3、H4、H5、H9、H14、H18

## 背景

TODDS 转换模组纹理后目前没有持久化的“已转换”状态，用户无法从列表分辨哪些模组已完成纹理转换：

- `POST /api/textures/convert` 在逐文件写回 DDS 后只把 `converted / skipped / failed` 写入任务终态 `detail`（`crates/server/src/textures.rs:374-409`），结果随任务记录过期而丢失，模组列表也没有对应字段。
- `POST /api/todds/run` 的 `optimize`（`crates/server/src/todds.rs:355-432`）与启动前钩子 `run_for_launch`（`crates/server/src/todds.rs:468-533`）同样只更新任务终态，不记录哪些目标模组已被 TODDS 处理。
- `ModSummary` / `ModDetail`（`crates/server/src/mods_view.rs:20-72`）没有转换状态字段，`summarize`（`crates/server/src/mods_view.rs:412-445`）也没有该输入。
- 应用内存在多条会更新 / 重装模组目录的入口：删除（`crates/server/src/mods_delete.rs`）、ZIP 安装（`crates/server/src/mods_zip.rs`）、Git 安装与更新（`crates/server/src/git.rs`）、SteamCMD 下载与订阅任务（`crates/server/src/steam.rs`）；外部 Steam 客户端也可能直接改写工坊目录。

需求：已由 TODDS 转换完成的模组给出可见标签并持久化结果，重启后仍保留；模组发生更新或重新安装后标签失效，避免把旧模组的转换状态误标到新内容上。

新增持久化文件与 `ModSummary` 字段属于持久化格式与对外 API 变更，按 `AGENTS.md` §3 定级为 S2，先以本 ADR 固化契约，评审通过后再实施。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 总体方案 | 新增独立状态文件 `<root>/todds-converted.json` 保存已转换模组记录；读取列表 / 详情时用“模组当前指纹 = 记录指纹”判定 `todds_converted`；`ModSummary` 增加布尔字段，前端列表徽标与详情 chip 展示 | 状态与用户标签 / 设置解耦；列表请求只做一次内存查表 + 每模组一次浅层元数据校验，不递归扫描纹理树，满足 H3 | 写入 `aux.db` 用户标签（污染用户标签、受 `show_tags` 开关与标签筛选影响、需改 Python 兼容库）；每次列表实时扫描 `Textures/` 判断 DDS（重目录拖慢列表，且无法区分作者自带 DDS 与 TODDS 转换结果）；放 `cache/`（ADR 0014 full 迁移会跳过 `cache/`，迁移后状态丢失） | `crates/core/src/textures/state.rs`、`crates/core/src/paths.rs`、`crates/server/src/mods_view.rs`、`crates/server/src/api.rs` |
| D2 | 持久化格式与读写口径 | `<root>/todds-converted.json`（UTF-8 JSON）：`{ "schema_version": 1, "mods": { "<path_hash>": { "package_id", "published_file_id"?, "fingerprint", "converted_at" } } }`。`converted_at` 为 unix 秒（仅信息）；`package_id` 小写，`published_file_id` 可省略 / `null`。状态在 `AppState` 持有内存副本并串行写入，变更后整文件 `fs::atomic_write`；启动加载失败 / `schema_version != 1` / 单条字段非法按空状态或忽略该条降级并记 warning；写失败只记 warning，不回滚转换 / 删除 / 安装操作、不影响 HTTP 响应 | 与 `settings.json` / `ui-prefs.json` / `aux.db` 语义分离；原子写满足 H9；文件不存绝对路径，只存 `path_hash`、`package_id`、`pfid` 与哈希（对齐 S0001 §9 不落真实路径）；坏文件不使 `GET /api/mods` 失败 | 新建 `aux.db` 表 / 列（破坏与 Python 版逐列一致）；放进 `settings.json` / `ui-prefs.json`（不是设置 / 界面偏好，且会膨胀配置并牵连 PATCH 白名单与迁移）；条目内写绝对路径（违反 S0001 §9 的对外零路径口径） | `crates/core/src/textures/state.rs`、`crates/core/src/paths.rs`、`crates/server/src/state.rs` |
| D3 | 指纹与失效判定 | `fingerprint` 为 64 位 FNV-1a 的 16 位十六进制串（与 `path_hash` 同一稳定哈希风格），输入依次为：小写 `package_id`、trim 后的 `published_file_id`（无为空串）、模组根目录 `mtime_ns`、`About/About.xml` 的存在标记 + 文件长度 + `mtime_ns`（大小写不敏感定位，缺失记固定值）。`GET /api/mods` / `GET /api/mods/{id}` 现算指纹并与记录比对，`package_id` 或指纹不一致即视为未转换（`todds_converted = false`），读取不写盘；陈旧记录不主动 GC，在同 `path_hash` 再次标记时覆盖或在主动清除时移除。TODDS 只写 `Textures/` 子目录，不改模组根目录与 `About.xml` 元数据，转换完成后记录的指纹在使用期间保持稳定 | 与现有工坊更新判定使用目录 mtime 的思路一致（`crates/core/src/mods/updates.rs`）；只做 `symlink_metadata` 级浅校验，避免递归全树；记录的是转换完成后的状态，避免 TODDS 自身写入触发失效 | 递归全树哈希 / 记录文件清单（转换过的模组纹理文件多，每次列表不可接受，违反 H3 预算）；只比较 `About.xml` 内容（更新只替换贴图 / dll 时无法发现，且每次列表读文件）；完全不做指纹、只靠入口钩子（外部 Steam 客户端更新、手工重装无法覆盖） | `crates/core/src/textures/state.rs`、`crates/server/src/mods_view.rs` |
| D4 | 主动清除（更新 / 重装 / 撤销转换） | 仅在操作成功后清除：`POST /api/mods/delete` 的 `deleted`（任意动作的 `path_hash`，含 `delete_dds_only`——DDS 被删除后不再是已转换）；`POST /api/mods/install-zip` 与 upload 的 `installed`（按 `local_folder/<最终目录名>` 计算 `path_hash`，覆盖安装等同重新安装）；`POST /api/git/install` 的目标目录 `path_hash` 与 `POST /api/git/update` 中结果为 `Updated` 的条目（`UpToDate` / `Ahead` / 失败不动）；`POST /api/steam/download` 的 `report.completed` 中 pfid（按记录与当前模组的 `published_file_id` 匹配，`failed` / 取消不动）；`POST /api/steam/{subscribe,unsubscribe,resubscribe}` 任务成功后对目标 pfid 匹配的模组清除；`POST /api/todds/run { action: "clean" }` 成功且非试运行对目标命中的模组清除 | 所有应用内会改写 / 移除模组目录的入口都显式失效；成功才清，失败 / 取消保留原记录；`clean` 会删除 DDS，必须同步撤销标记 | 只依赖指纹（Steam 更新若只替换深层文件且不动根目录 / `About.xml` 元数据会漏判）；只在删除时清除（覆盖安装、Git fast-forward、SteamCMD 重下都会把旧标记带到新内容上）；在操作提交前先清除（操作失败会误删有效标记） | `crates/server/src/mods_delete.rs`、`crates/server/src/mods_zip.rs`、`crates/server/src/git.rs`、`crates/server/src/steam.rs`、`crates/server/src/todds.rs` |
| D5 | 标记触发（何时算“TODDS 已转完成”） | 三处成功且非试运行的转换写标记：① `POST /api/textures/convert` 写回阶段按 `job.id` 归并，模组本次 `converted >= 1` 且 `failed == 0` 时标记（任务因其他模组失败而整体 `failed` 也照常标记成功模组；本次 `converted == 0` 或该模组有 `failed` 时不动已有记录）；② `POST /api/todds/run` `action = optimize` 成功且 `todds_dry_run = false`，对目标命中的当前扫描模组标记：模组路径等于任一目标或位于目标目录之下（`todds_active_mods_target = false` 时目标是本地 / 创意工坊根目录，路径比较在 Windows 按小写归一），且非官方内容（`ModType::Ludeon` 或 `package_id` 前缀 `ludeon.rimworld`，大小写不敏感）且 `Textures/` 下至少 1 个 PNG；③ 启动前钩子 `run_for_launch` optimize 成功且非试运行，规则同 ②。自定义预设按 optimize 同样处理；标记写回先于任务终态 `update_task*`；失败 / 取消 / 试运行不改状态 | 覆盖全部 TODDS 转换入口；无 PNG 的模组 TODDS 不会产生转换结果，不标记；官方内容不可改，永不标记；沿用 `/api/textures/convert` 的官方判定与 `plan_mod_textures` 的 `Textures/` PNG 扫描口径 | 只要 TODDS 退出码为 0 就给目标列表全部模组打标（无 PNG / 官方内容也被误标）；对 `optimize` 逐个扫描 DDS 产物验证（额外遍历纹理树，且作者自带 DDS 会误判）；`clean` / 试运行也标记（语义相反 / 未实际写盘） | `crates/server/src/textures.rs`、`crates/server/src/todds.rs`、`crates/core/src/textures/mod.rs`、`crates/core/src/textures/state.rs` |
| D6 | HTTP 契约与刷新 | `ModSummary` 新增 `todds_converted: boolean`（总是序列化，默认 `false`）；`ModDetail` 通过 `#[serde(flatten)]` 继承，`GET /api/mods` 与 `GET /api/mods/{id}` 用同一状态快照与指纹判定。不新增端点、任务 kind 或任务 `detail` 字段；状态写回在转换 / clean 任务终态更新之前完成，前端既有 `onTaskFinished → mods.refreshAll()` 即可刷新徽标，不新增 SSE 事件 | 最小 API 增量，旧客户端可忽略新字段；前端已有任务结束刷新链路（`apps/desktop/src/App.svelte:100-109`）；不改变转换任务既有 `detail` 契约（S0010） | 新增 `GET /api/todds/converted` 独立端点（多一次请求与状态一致性处理）；在转换任务 `detail` 里新增字段让前端自行维护（刷新 / 重启后丢失）；新增 `mods_changed` 事件（转换不改变模组列表成员，现有刷新已覆盖） | `crates/server/src/mods_view.rs`、`crates/server/src/api.rs`、`apps/desktop/src/lib/types.ts` |
| D7 | 前端标签展示 | `ModRow.svelte` 的 `.row-badges` 在 `todds_converted = true` 时显示紧凑徽标 `TODDS`（`title` 为“TODDS 已转换（模组更新或重新安装后自动失效）”），不受 `show_tags` 开关控制；`DetailDrawer.svelte` 的 `.detail-chip-row` 显示 chip “TODDS 已转换”；i18n（`zh.ts` / `en.ts`）补充文案；`mockApi.ts` 的类型与 mock 数据补字段，mock 转换 / 删除同步维护该布尔值 | 页面已有 `badge` / `tag-chip` 样式，无新依赖、不扩大 H2 包体预算；列表标签需始终可见，不能依赖默认关闭的用户标签显示开关；详情 chip 与现有来源 / 状态 chip 同区 | 写进 `aux.db` 用户标签靠 `show_tags` 展示（默认关闭且可被用户删除 / 编辑）；新增按转换状态筛选 / 排序 / 设置开关（本需求只要可见标签，避免扩大 P0 表面）；新做独立图标或组件库（违反 H2） | `apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/components/DetailDrawer.svelte`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/{zh,en}.ts` |

## 不变量

- **I1 零真实路径落盘 / 下发**：状态文件与 HTTP 字段只出现 `path_hash`、`package_id`、`published_file_id`、哈希、unix 秒与来源枚举，不含绝对路径或目录名；`ModSummary` / `ModDetail` 只新增布尔值、转换时间与来源。
- **I2 状态降级不伤主流程**：状态文件缺失 / 损坏 / 不可写只记 warning；`GET /api/mods` 不因状态读取失败报错，转换 / 删除 / 安装 / 下载的响应与磁盘结果不因状态写失败回滚。
- **I3 只有成功且非试运行的转换新增标记**：TODDS 失败 / 取消 / 试运行不改状态；清理由 `clean` 成功且非试运行或主动清除触发。
- **I4 更新 / 重装必失效**：应用内删除、覆盖安装、Git fast-forward、SteamCMD 下载 / 订阅变更、`clean` 成功后清除对应记录；外部更新 / 手工重装由指纹不匹配判为未转换。
- **I5 官方内容永不标记**：`ModType::Ludeon` 或 `package_id` 前缀 `ludeon.rimworld`（大小写不敏感）的模组不写记录。
- **I6 读取不写盘**：`GET /api/mods` 与 `GET /api/mods/{id}` 不创建、不修改状态文件。
- **I7 领域逻辑在 core**：状态结构、JSON 兼容解析、指纹计算、官方判定、`Textures/` PNG 判定在 `crates/core/src/textures/`；server 只做触发时机、持久化调度与响应字段装配（H4 / H5）。

## 方案

### 数据模型

`<root>/todds-converted.json`：

```json
{
  "schema_version": 1,
  "mods": {
    "6f1c0a5b2d3e4f50": {
      "package_id": "author.mod",
      "published_file_id": "1234567890",
      "fingerprint": "9a8b7c6d5e4f3021",
      "converted_at": 1790000000,
      "source": "texture_convert"
    }
  }
}
```

- `mods` 缺失 / 空对象等价于无记录；`published_file_id` 缺省与 `null` 等价。
- 单条记录缺少必填字段（`package_id` / `fingerprint`）或类型不符时忽略该条；顶层非对象、`schema_version != 1` 或 JSON 解析失败按空状态处理并记 warning。
- 判定只用 `package_id` 与 `fingerprint`；`converted_at` 与 `source`（`texture_convert` / `todds_optimize` / `launch_hook`，旧记录省略视为 `null`）仅保留信息。

### 接口与前端

- `GET /api/mods`：每个 `ModSummary` 增加 `todds_converted: boolean`、`todds_converted_at: number | null` 与 `todds_converted_source: string | null`（P1）；`GET /api/mods/{path_hash}`：`ModDetail` 继承同字段，判定口径一致。列表支持 `todds` 筛选（`all` / `converted` / `unconverted`）与 `sort=todds_converted`（按 `todds_converted_at` 排序，未转换视为 0）。
- 前端：`ModRow.svelte` 徽标 `TODDS`、`DetailDrawer.svelte` chip “TODDS 已转换”及转换时间 / 来源信息行、`FilterCard.svelte` 转换状态筛选 chip 与分段控件、`ModList.svelte` 排序项，`mockApi.ts` 同步维护 mock 状态与筛选 / 排序。

### 兼容与迁移

- 仅新增状态文件与 `ModSummary` 布尔字段：不修改 `settings.json`、`ui-prefs.json`、`aux.db` 或 `ModsConfig.xml` 的 schema；旧前端忽略新字段即可工作。
- 迁移（ADR 0014）：`full` 模式原样复制数据根下该文件（不在 `cache` / `logs` / `browser` 排除列表，也不是 `instances.lock`）；`config` 模式不复制（机器本地派生状态）。实施时在 S0002 文件表补一行。
- 回滚：删除 `<root>/todds-converted.json` 即可回到“无任何已转换标签”的状态，无数据迁移。
- 规格书同步：S0002（数据文件）、S0006（`ModSummary.todds_converted`）、S0009（删除清除）、S0010（转换标记规则）、S0011（TODDS optimize / clean / 启动前钩子标记与清除）、S0007（更新 / 安装 / 下载清除语义）。

### 边界与例外

- 转换任务中某模组只有 `skipped`（如 `exists`）导致 `converted = 0`：不改已有记录（既不新标记，也不清除旧标记）。
- 转换任务中某模组既有成功写回又有失败条目：不新增标记，已有记录保持不变。
- 批量 `optimize` 目标目录不存在 / 被过滤时不影响其他目标；只处理当前扫描列表中路径命中的有效目录。
- `clean` 对目标命中的扫描模组一律清除记录（不要求该模组仍有 PNG）；`clean` 失败 / 取消 / 试运行不清。
- 外部（Steam 客户端 / 手工）更新若只替换深层文件且不改变模组根目录 `mtime`、`About/About.xml` 元数据或 `published_file_id`，指纹可能无法感知而保留标签；应用内所有更新 / 重装入口均已主动清除。这是避免递归全树扫描的已知边界。
- 多实例共享同一数据根：记录按绝对路径派生的 `path_hash` 区分，不同实例的模组互不影响；切换实例不清理记录。
- 写入失败：内存状态继续生效（本次进程内标签仍可见），下次状态变更整文件重写时自然重试落盘；日志只记告警，不含路径（H12）。

## 测试清单

- core 单测：`crates/core/src/textures/state.rs`（JSON round-trip、`schema_version` / 非法条目 / 损坏文件降级、指纹随 `package_id` / `pfid` / 根目录或 `About.xml` 元数据变化、官方判定、`Textures/` PNG 判定）。
- HTTP E2E：`crates/server/tests/api_e2e.rs`（`texture_convert` 成功后模组 `todds_converted = true` 且详情一致、重新加载 `AppState` 后仍为 true；仅 skipped / 有 failed 不标记；`todds` optimize 标记有 PNG 的目标模组、跳过官方内容与无 PNG 模组、目录型目标；`clean` 清除；`todds_dry_run = true` 不改状态；launch 钩子成功标记；删除各动作、ZIP 覆盖安装、Git `Updated` / `UpToDate`、SteamCMD 下载 stub 成功后清除；修改 `About/About.xml` 元数据 / 根目录 mtime 后指纹失配回落 `false`；损坏状态文件不影响 `GET /api/mods`）。
- 前端：`apps/desktop/src/lib/dev/mockApi.test.ts`、`apps/desktop/src/lib/api.test.ts`；`make ui`。
- 手动验证：`make check`、`make ui`；在 Windows 本机用假 TODDS 验证标记出现、重启保留与更新 / 重装后消失。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 状态文件与 core 模型 / 指纹 / 官方与 PNG 判定；`AppState` 状态持有与原子持久化；三处转换标记与各处更新 / 重装 / 删除 / `clean` 清除；`ModSummary.todds_converted` 与前端徽标 / 详情 chip / mock / i18n；规格书与测试 | 中（涉及持久化格式、列表字段与多条更新入口；靠原子写、成功才改状态、指纹兜底与坏文件降级收敛） |
| **P1** | 记录转换来源与转换时间展示、按转换状态筛选 / 排序；按需评估 | 低 |

## 后果

- **正向**：列表与详情可一眼区分已由 TODDS 转换的模组；结果跨重启持久；模组更新 / 重装后自动失效，避免对新内容误标；无新依赖，列表开销仅为每模组一次浅层元数据校验。
- **负向**：新增一个数据根文件与 `ModSummary` 字段；所有模组更新 / 重装 / 删除入口都需调用清除逻辑，后续新增此类端点要同步接入；外部深层文件改动可能无法触发失效。
- **风险与缓解**：指纹误判导致误标时可由 `clean`、重装或删除状态文件恢复；状态文件损坏按空降级且下次写入重建；多个异步任务并发写状态由 `AppState` 串行化 + 原子写避免交错损坏（H9）；测试全部使用临时 `RIMSORT_HOME` 与假 TODDS，不联网、不访问真实游戏目录（H14）。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/textures/state.rs`、`crates/core/src/hash.rs`、`crates/core/src/lib.rs`、`crates/core/src/paths.rs`、`crates/core/src/mods/mod.rs`、`crates/core/src/mods/scan.rs`、`crates/core/src/textures/mod.rs`、`crates/server/src/state.rs`、`crates/server/src/mods_view.rs`、`crates/server/src/api.rs`、`crates/server/src/textures.rs`、`crates/server/src/todds.rs`、`crates/server/src/mods_delete.rs`、`crates/server/src/mods_zip.rs`、`crates/server/src/git.rs`、`crates/server/src/steam.rs`、`apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/components/DetailDrawer.svelte`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/fixtures.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`、`apps/desktop/src/lib/stores/mods.test.ts`、`apps/desktop/src/lib/stores/selection.test.ts`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` | `crates/core/src/textures/state.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/dev/mockApi.test.ts` | `0c1ed3e` / `2ad2065` / `556dbc7` |
| P1 | 已落地 | `crates/core/src/textures/state.rs`、`crates/core/src/lib.rs`、`crates/server/src/state.rs`、`crates/server/src/mods_view.rs`、`crates/server/src/api.rs`、`crates/server/src/textures.rs`、`crates/server/src/todds.rs`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/stores/mods.svelte.ts`、`apps/desktop/src/components/FilterCard.svelte`、`apps/desktop/src/lib/list/ModList.svelte`、`apps/desktop/src/components/DetailDrawer.svelte`、`apps/desktop/src/lib/dev/fixtures.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/zh.ts`、`apps/desktop/src/lib/i18n/en.ts` | `crates/core/src/textures/state.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`、`apps/desktop/src/lib/stores/mods.test.ts`、`npm test -- --run`（166 passed）、`make check`、`make ui` | `5be5091` |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented，P0（`0c1ed3e` / `2ad2065` / `556dbc7`）与 P1（`5be5091`）已落地
- 已完成：P0 D1–D7 落地（core 状态 / 指纹 / 原子写，server 三处标记与全部清除入口，`ModSummary.todds_converted`，前端徽标 / 详情 chip / mock / i18n，S0002 / S0006 / S0007 / S0009 / S0010 / S0011 回填，core 单测 + E2E + mockApi 测试）；P1 记录来源枚举 `texture_convert` / `todds_optimize` / `launch_hook` 与 `todds_converted_at`，详情页展示时间 / 来源，列表支持 `todds` 筛选（`all` / `converted` / `unconverted`）与 `sort=todds_converted`，S0006 同步并压缩冗词保持 ≤ 32 KB
- 下一步：无未落地分期；新契约继续维护在 S0006 / S0009–S0012
- 已知坑：S0007 / S0006 已接近 32 KB 上限，后续回填先拆文件或转引 S0009–S0012；`todds` 筛选在 `mockApi` 与 server 两处实现都要同步；筛选参数缺省 `all`，旧客户端不传保持兼容