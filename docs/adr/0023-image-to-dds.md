# ADR 0023: 模组 PNG 纹理批量转 DDS（图片转 DDS）

Status: Accepted
Date: 2026-12-17
Related: ADR 0001（TODDS 集成）、ADR 0020；S0006、S0007、S0010

## 背景

RimSort 已集成外部 `todds` 做整批纹理优化 / 清理（`crates/integrations/src/todds.rs`、`crates/server/src/todds.rs`：`optimize` 预设 `-f BC1 -af BC7 -vf -fs -ss Textures`），但用户无法只把选中的已订阅模组中尚未优化的 PNG 纹理按需转成 `.dds`，也缺少输出格式 / mipmap / 覆盖策略的选择。Python 原版同样只有整批 optimize / clean 与孤儿 `.dds` 清理，没有单模组按需转换入口。

按 `todds` 官方 README（`https://raw.githubusercontent.com/todds-encoder/todds/master/README.md`）核对实际能力：

- 输入只支持 PNG；位置参数可以是单个 PNG、包含 PNG 的目录，或逐行列出 PNG / 目录的 TXT 路径列表（路径列表输入时 DDS 写在输入 PNG 旁边，忽略 output 参数）。
- `-f / --format` 只支持 `BC7`（缺省）、`BC1`、`PNG`，**没有 BC3**；`-af / --alpha-format` 缺省同 `-f`。
- `-nm / --no-mipmaps` 关闭 mipmap；`-fs / --fix-size` 把宽高补齐到下一个 **4 的倍数**（不是 2 的幂）；`-vf / --vflip` 垂直翻转（RimWorld 纹理需要）；`-o / --overwrite`、`-on / --overwrite-new` 控制覆盖；`-p / -t / -v / -dr / -cl` 为进度 / 计时 / 详细 / 试运行 / 清理。

新增对外 HTTP 端点、任务 `kind` 与写入模组目录的文件操作属于 S2 变更，按 `AGENTS.md` §3 与 `docs/adr/README.md` 先定契约再实现（ADR 0022 已被 ZIP / Git 更新占用，本决策使用 0023）。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 整体方案与编码后端 | P0 复用现有 TODDS 外部编码器，不重写 BCn 编码器；纯 Rust 编码器（如 `image` + `ddsfile` + BCn crate）只作为后续可替换后端 | TODDS 已是项目集成后端，能处理 BC1 / BC7 / mipmap / alpha / 尺寸补齐；P0 先打通完整链路、控制依赖与包体 | 自研 / 引入 BCn crate 编码（需新增依赖与算法验证，超出 P0）；直接整批 optimize 冒充单图转换（无法按需选模组与选项） | `crates/integrations/src/todds.rs` |
| D2 | 输出格式与选项口径 | `options.format` 只接受 `auto / bc1 / bc7`：`auto` 映射 `-f BC1 -af BC7`（沿用现有 `optimized` 预设），`bc1` 映射 `-f BC1 -af BC1`（丢弃 alpha），`bc7` 映射 `-f BC7 -af BC7`。`mipmaps` 默认 `true`，关闭时传 `-nm`；`fix_size` 默认 `true`，开启时传 `-fs`（补齐到 4 的倍数）。始终带 `-o`（隔离暂存目录内覆盖）、`-vf`（RimWorld 垂直翻转）、`-p`、`-t`。不提供 `bc3` | TODDS 真实能力只有 BC1 / BC7；选项口径与现有 preset 对齐，避免用户设置不可能生效的 BC3 / power-of-two | 提供 `bc3`（TODDS 不支持，会被静默当成未知格式）；把 `-fs` 写成「2 的幂」（与 TODDS 实际语义不符）；把 `-vf` 做成关闭项（RimWorld 纹理方向会错） | `crates/core/src/textures/mod.rs`、`crates/integrations/src/todds.rs`（`convert_command_args`） |
| D3 | 领域规则（core） | core 新增 `textures` 模块：`DdsFormat` / `OverwritePolicy` / `TextureConvertOptions` / `plan_mod_textures(mod_id, root, options) -> ModTexturePlan { files[{id,file,source,target}], skipped[{id,file,reason}] }`。只扫描 `<模组>/Textures/`（目录名大小写不敏感）内扩展名为 PNG 的文件；`About/Preview.png` 与根目录其他 PNG 不参与；不跟随符号链接（目录 / 文件都忽略）；目标为同目录同名 `.dds`；`overwrite=skip` 遇已存在目标跳过 `exists`，`overwrite` 覆盖，`rename` 依次尝试 `stem_1.dds`、`stem_2.dds`…；目标是符号链接或目录时跳过 `not_allowed` | H4 要求领域规则在 core 且可单测；RimWorld 只从 `Textures/` 加载纹理，限定范围避免误转 `About/Preview.png`、文档截图或源码素材；规划结果 `file` 是模组内相对路径（`/` 分隔） | 扫描整个模组目录所有 PNG（会转预览图 / 文档图）；跟随符号链接（可能越界读写）；在 server 里拼路径规则（违反 H4 / H5 且难测）；支持任意本地目录 / 上传文件或独立任意图片入口（超出只处理已扫描模组的范围，不提供） | `crates/core/src/textures/mod.rs`、`crates/core/src/lib.rs` |
| D4 | HTTP 契约与任务语义 | 新增 `POST /api/textures/convert`：body 严格 `{ ids: string[]（去重、非空）, options?: { format?, mipmaps?, fix_size?, overwrite? } }`，未知字段 / 类型不符 / 非法枚举一律 `400 invalid_request`。校验顺序：字段 → 设置只读 `409 conflict` → TODDS 不可用 `400` → 未知 id `404 not_found` → 已有未终态 `todds` / `texture_convert` 任务 `409`。官方内容（`ModType::Ludeon` 或 `ludeon.rimworld*` 包）默认跳过并记入 `skipped`（`{ id, file: "", reason: "official_expansion" }`）；没有可转换 PNG 或全部候选被跳过（如目标 DDS 已存在且 `overwrite = skip`）不报错，仍创建任务并立即 `succeeded`（`converted = 0`，保留 `skipped` 明细，不创建暂存目录、不调用 TODDS）。成功返回 `202 + { task_id }`，任务 `kind = "texture_convert"`，与 `todds` 互斥（`try_create_exclusive_task`），取消复用 `/api/tasks/{id}/cancel`。终态 `detail = { converted, skipped[{id,file,reason}], failed[{id,file,reason}] }`（`skipped` 原因码 `exists` / `not_allowed` / `official_expansion`，`failed` 原因码 `encode_failed` / `io_error`），`message` 与 `detail` 不含真实绝对路径 | 批量选中模组一次提交、一次任务与事件推送；门控在写盘前完成；官方内容不可修改；默认跳过官方 DLC 与全部已跳过/无可转换项，避免把无操作当报错；复用现有 TODDS 能力探测 `/api/todds/status`，不新增重复端点；H12 要求零路径泄露 | 新增独立状态端点 `/api/textures/status`（与 `/api/todds/status` 重复）；返回绝对路径或 TODDS 原始输出尾部（可能带路径）；允许与 `todds` 同时运行（同时改同一批纹理，冲突）；任一官方内容或全部候选被跳过即 `400`（用户选中本体 / DLC 或重复转换时整批报错） | `crates/server/src/textures.rs`、`crates/server/src/lib.rs`、`crates/server/src/todds.rs` |
| D5 | 暂存与写回 | 任务开始时在 `<root>/cache/texture-convert/<task_id>/` 建立隔离暂存目录：把每个待转换 PNG 复制为 `jobs/<index>/texture.png`，TXT 路径列表写暂存目录后交给 TODDS；成功后检查 `jobs/<index>/texture.dds`，通过同目录临时文件 + rename 原子替换到目标（覆盖模式先移除旧目标）；任务成功 / 失败 / 取消都清理暂存目录；watcher 每 150ms 轮询 `task_is_active` 触发取消并杀掉子进程 | 避免 TODDS 直接写模组目录产生半成品；固定暂存文件名规避同名 / 中文 / 空格路径差异；失败与取消不污染源目录，源 PNG 永不修改 | 直接让 TODDS 对模组目录原地转换（无法统一处理 skip / rename / 原子写，取消可能留半成品）；把路径列表写 `<root>/cache/todds.txt`（与普通 TODDS 任务共享路径有竞争） | `crates/server/src/textures.rs` |
| D6 | 前端入口与交互 | `ModsPage.svelte` 顶部操作栏在「删除模组」左侧新增「图片转 DDS」按钮（选中 ≥ 1 个模组且非只读 / 非阻塞时可用），打开 `TextureConvertDialog.svelte`：展示已选数量（说明文案注明官方内容 / DLC 默认跳过），启动时调 `/api/todds/status` 探测能力（不可用则禁用提交并提示配置方式）；提供格式（自动 / BC1 / BC7）、目标 DDS 存在时（跳过 / 覆盖 / 另存为 _1、_2…）、生成 mipmap、尺寸补齐到 4 的倍数四个选项；提交调 `runTextureConvert`，成功后 toast「已提交图片转 DDS 任务」并关闭；失败在对话框内展示服务端错误。任务类型显示为「图片转 DDS」。不新增设置字段（选项随请求体提交） | 与现有工具弹窗（`WorkshopUpdatesDialog` 等）风格一致，H2 不引入组件库；P0 不依赖原生文件选择器；不污染 `settings.json` schema | 直接把转换选项写进设置（需迁移 / 摘要 / PATCH 白名单，超出按需转换）；每个选项拆成独立顶栏按钮（拥挤）；复用集成页 TODDS 卡片（无法按选中模组提交）；提供任意本地图片文件选择器 / 拖拽 / 上传入口（改变为非模组图片工具，超出范围） | `apps/desktop/src/components/tools/TextureConvertDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/{zh,en}.ts` |

## 不变量

- **I1 先校验后写盘**：所有 `400 / 404 / 409` 拒绝都发生在建任务、创建暂存目录与写目标之前；批量任务内单个文件失败只进 `failed`，不阻断同批其他条目。
- **I2 只改 `Textures/` 下的 PNG 派生 DDS**：只读取 `<模组>/Textures/` 内非符号链接的 PNG，只写同目录同名 `.dds`（或 `rename` 策略的 `stem_N.dds`）；`About/Preview.png`、根目录 PNG 与符号链接不参与；官方内容默认跳过（记入 `skipped`，`reason = official_expansion`，`file = ""`），永不扫描或改写。
- **I3 领域逻辑在 core**：格式 / 覆盖枚举、扫描范围、目标命名与跳过规则在 `crates/core/src/textures/mod.rs`；server 只做协议校验、门控、暂存、调用 TODDS 与写回（H4 / H5）。
- **I4 路径零泄露**：请求、响应、错误消息、任务 `message` 与 `detail` 都不含真实绝对路径；`detail` 只出现模组 `path_hash` 与模组内相对路径（H12）。
- **I5 隔离与清理**：TODDS 只接触 `<root>/cache/texture-convert/<task_id>/` 内的暂存副本；无论成功、失败或取消，任务结束后该目录都被删除；源 PNG 永不被修改。
- **I6 任务互斥**：`texture_convert` 与 `todds` 任务任一未终态时，二者都不能再启动新任务（`409 conflict`）。
- **I7 仅处理已扫描模组**：入口只接受已扫描模组的 `path_hash`（`ids`），作用域限于这些模组的 `Textures/`；不接受任意本地文件 / 目录路径、单张图片或浏览器上传。传入非模组 id 的路径一律按未知 id `404 not_found` 处理且不读取该路径；产品不提供独立的任意图片转换入口。

## 方案

### 接口与数据模型

`POST /api/textures/convert`：

```json
{
  "ids": ["<path_hash>"],
  "options": {
    "format": "auto | bc1 | bc7",
    "mipmaps": true,
    "fix_size": true,
    "overwrite": "skip | overwrite | rename"
  }
}
```

- `options` 可省略，缺省值为 `{ format: "auto", mipmaps: true, fix_size: true, overwrite: "skip" }`。
- `202` 响应：`{ "task_id": "task-000001" }`。
- 任务 `kind = "texture_convert"`；终态 `detail = { converted: number, skipped: [{ id, file, reason }], failed: [{ id, file, reason }] }`。
- 错误码沿用 `invalid_request`（400）/ `not_found`（404）/ `conflict`（409）；不新增错误码。

### 兼容与迁移

无破坏性变更：只新增 core 模块导出、集成层参数拼装函数、一个 HTTP 端点、一个任务 kind 与前端按钮 / 弹窗；不修改 `settings.json`、`aux.db` 或 `ModsConfig.xml` schema。既有 `/api/todds/run` 仅增加与 `texture_convert` 的互斥检查，单任务行为不变。

### 边界与例外

- 模组没有 `Textures/` 目录或目录内没有 PNG：批量请求中没有可转换 PNG 时不报错，任务直接 `succeeded / progress = 100`、`converted = 0`；若 `skipped` 为空消息为 `所选模组没有可转换的 PNG 纹理（仅处理 Textures/ 目录下的 PNG）`，否则为 `图片转 DDS 完成：0 个文件（跳过 M 个）`；部分模组没有 PNG 时静默跳过（它们不产生条目）。
- 目标 `.dds` 已存在：`skip` 记 `skipped[].reason = "exists"`；若所有候选都被跳过，任务直接 `succeeded`（`converted = 0`，消息 `图片转 DDS 完成：0 个文件（跳过 M 个，目标 DDS 已存在或不可覆盖，可调整覆盖策略）`，不创建暂存目录、不调用 TODDS），由用户在弹窗调整覆盖策略后重试；`overwrite` 原子覆盖；`rename` 取第一个不存在的 `stem_N.dds`（最多尝试 1000 个，兜底 `stem_new.dds`）。
- 目标是符号链接 / 目录，或 TODDS 未生成暂存 DDS：记 `failed`（`not_allowed` / `encode_failed` / `io_error`），任务终态 `failed` 但其余成功文件保留并计入 `converted`。
- 取消：`/api/tasks/{id}/cancel` 把任务置为 `cancelled`；watcher 触发 `CancelToken` 杀掉 TODDS 子进程，暂存目录被清理，目标目录不产生新 `.dds`。
- 只读模式、TODDS 未配置 / 可执行文件不存在、未知 id、与已有 TODDS / 转换任务冲突均在建任务前拒绝。官方内容（本体 / DLC）默认跳过并记入 `skipped`，不阻断同批其他模组；所选全部为官方内容时同样创建任务并立即 `succeeded`（`converted = 0`、`skipped` 保留官方条目），不报错。
- 本功能只处理已扫描模组：不接受任意本地路径、单张图片选择或浏览器上传，也不提供独立的任意图片转换入口；`ids` 里的路径 / 文件名只按未知 id 拒绝。

## 测试清单

- core 单测：`crates/core/src/textures/mod.rs`（格式 / 策略解析；只收 `Textures/` 下 PNG 并忽略 `About/Preview.png`；无 `Textures/` 为空计划；skip / overwrite / rename 目标命名；unix 符号链接跳过）。
- integrations 单测：`crates/integrations/src/todds.rs`（`convert_command_args`：Auto / BC7 / BC1 与 `-fs` / `-nm` 组合）。
- HTTP E2E：`crates/server/tests/api_e2e.rs`（`texture_convert_*`：选中模组转换与任务 detail / 参数 / 暂存清理；skip / overwrite / rename 策略；请求与选项校验、未知 id、官方内容单独选择与混选默认跳过（0 文件任务成功）、无纹理（0 文件任务成功）、全部目标已存在被跳过（0 文件任务成功）、只读、TODDS 不可用门控；与 `todds` 互斥及取消清理暂存）。
- 前端：`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`；`make ui`。
- 手动验证：`make check`、`make ui`；在 Windows 本机用真实 / 假 TODDS 验证转换弹窗与任务结果。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 选中模组 `Textures/` 内 PNG 批量转 DDS：core 规划规则、TODDS 参数 / 执行适配、`POST /api/textures/convert` + `texture_convert` 任务、前端按钮与转换对话框、测试与文档 | 中（写入模组目录 + 外部进程，靠 `Textures/` 限定、暂存隔离、先校验后写盘与原子替换收敛） |
| **P1** | 可选纯 Rust BCn 编码后端替换 TODDS；转换预览或逐文件进度（仍仅作用于选中模组的 `Textures/`，不扩展任意图片入口） | 中（需额外依赖评审） |

## 后果

- **正向**：补齐按选中模组按需转 DDS 的完整链路；复用 TODDS，不新增 Rust 依赖；选项与覆盖策略明确；暂存 + 原子写保证失败 / 取消不破坏模组目录；任务明细便于定位跳过 / 失败文件且不泄露路径。
- **负向**：引入 `texture_convert` 任务 kind 与第二个写纹理目录的入口，需要与 `todds` 互斥；转换会把待处理 PNG 复制到暂存目录，额外占用一份临时磁盘空间；外部 TODDS 不随包分发的问题仍沿用现有注入方式（`--todds` / `RIMSORT_TODDS` / 随包目录），未配置时前端禁用提交并提示。
- **风险与缓解**：TODDS 输出可能含路径，任务失败消息只保留退出码不回显尾部；TODDS 版本不支持 `-nm` / `-fs` 时通过参数单测与启动前可用性提示约束；同名文件覆盖用同目录临时文件 + rename，异常时清理临时文件。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/textures/mod.rs`、`crates/integrations/src/todds.rs`、`crates/server/src/textures.rs`、`apps/desktop/src/components/tools/TextureConvertDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte` | `crates/core/src/textures/mod.rs`、`crates/integrations/src/todds.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | `a009e59` |
| P1 | 未开始 | 待评估 | 待评估 | — |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。
>
> 范围决定：本功能只处理模组，不提供任意图片操作入口（任意本地图片 / 单张转换 / 浏览器上传均不实施）。

## 交接（会话结束更新）

- 当前阶段：P0 已完成；P1（可选编码后端 / 预览 / 逐文件进度，未开始）
- 已完成：P0 已落地（`a009e59`）：core 规划、TODDS 参数与执行适配、`POST /api/textures/convert` 与 `texture_convert` 任务、前端入口与转换对话框、S0010 契约与测试；`make check`、`make ui` 与文档门禁通过。后续调整：官方内容（本体 / DLC）默认跳过并记入 `skipped`（`reason = official_expansion`，`file = ""`）；没有可转换 PNG、全部候选被跳过或所选全部为官方内容时不再 `400`，创建任务并立即 `succeeded`（`converted = 0`，保留 `skipped` 明细，不调用 TODDS）。
- 下一步：仅按需推进 P1 的可选内部增强；不新增任意本地图片 / 上传入口，入口范围固定为已扫描模组的 `Textures/`。
- 已知坑：TODDS 无 BC3、`-fs` 是 4 的倍数不是 2 的幂；Windows `rename` 不能覆盖已存在目标，覆盖模式先移除旧目标；未配置 TODDS 的环境只验证门控与 mock，不运行真实二进制；S0006 / S0007 已接近 32 KB 上限，图片转 DDS 详细契约放在 S0010。