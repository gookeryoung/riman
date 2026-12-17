# ADR 0023: 模组 PNG 纹理批量转 DDS（图片转 DDS）

Status: Implemented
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
| D1 | 整体方案与编码后端 | P0 复用现有 TODDS 外部编码器；P1 新增可选的纯 Rust 内置后端（`png 0.18.1` 解码 + `rusty_dds 0.11.6` 仅 `encode` feature），由 `options.backend` 选择，默认仍为 `todds` | TODDS 已是项目集成后端；纯 Rust 后端无外部二进制依赖，BC1 写 legacy `DXT1`、BC7 写 `DX10`，mipmap / 翻转 / 补齐与 TODDS 口径一致。依赖评审：`png 0.18.1`（MIT OR Apache-2.0，MSRV 1.73）只做解码；`rusty_dds 0.11.6`（MIT，MSRV 1.73）关闭默认 features 仅开 `encode`（不含 `simd` / `decode` / `astc`，crate 内 `forbid(unsafe_code)`）；release CLI 二进制实测增加约 353 KiB（18,082,304 → 18,443,776 字节），无新增系统库 | 不引入 `texture-compressor 0.2.4` / `rustbcx 0.9.0` / `jflib-img-dds 0.2.2`（MSRV 1.98 / 1.100 / 1.98 超出 H17 的 1.90）；不引入 `texpresso 2.0.2`（只有 BC1–BC5，无 BC7）；不引入 `intel_tex_2` / `ctt-*`（依赖 C/C++ / ISPC，不是纯 Rust 且违反 H6 方向）；不采用 `primase-texcodec`（GPL-3.0-or-later）；不自行重写 BCn 编码器（算法与验证成本高） | `crates/integrations/src/texture_encode.rs` |
| D2 | 输出格式与选项口径 | `options.format` 只接受 `auto / bc1 / bc7`：TODDS 侧 `auto` 映射 `-f BC1 -af BC7`（沿用现有 `optimized` 预设），`bc1` 映射 `-f BC1 -af BC1`（丢弃 alpha），`bc7` 映射 `-f BC7 -af BC7`。`mipmaps` 默认 `true`，关闭时传 `-nm`；`fix_size` 默认 `true`，开启时传 `-fs`（补齐到 4 的倍数）。始终带 `-o`（隔离暂存目录内覆盖）、`-vf`（RimWorld 垂直翻转）、`-p`、`-t`。不提供 `bc3`。`rust` 后端保持同口径：`auto` 在补齐后检查 alpha（全 255 用 BC1，否则 BC7）、`bc1` 丢弃 alpha、`bc7` 固定 BC7；`mipmaps` 生成到 1x1 的完整链，`fix_size` 零填充透明黑补齐到 4 的倍数 | TODDS 真实能力只有 BC1 / BC7；选项口径与现有 preset 对齐，避免用户设置不可能生效的 BC3 / power-of-two；两种后端对同一选项含义一致 | 提供 `bc3`（TODDS 不支持，会被静默当成未知格式）；把 `-fs` 写成「2 的幂」（与 TODDS 实际语义不符）；把 `-vf` 做成关闭项（RimWorld 纹理方向会错） | `crates/core/src/textures/mod.rs`、`crates/integrations/src/todds.rs`（`convert_command_args`）、`crates/integrations/src/texture_encode.rs` |
| D3 | 领域规则（core） | core 新增 `textures` 模块：`DdsFormat` / `OverwritePolicy` / `TextureConvertOptions` / `plan_mod_textures(mod_id, root, options) -> ModTexturePlan { files[{id,file,source,target}], skipped[{id,file,reason}] }`。只扫描 `<模组>/Textures/`（目录名大小写不敏感）内扩展名为 PNG 的文件；`About/Preview.png` 与根目录其他 PNG 不参与；不跟随符号链接（目录 / 文件都忽略）；目标为同目录同名 `.dds`；`overwrite=skip` 遇已存在目标跳过 `exists`，`overwrite` 覆盖，`rename` 依次尝试 `stem_1.dds`、`stem_2.dds`…；目标是符号链接或目录时跳过 `not_allowed` | H4 要求领域规则在 core 且可单测；RimWorld 只从 `Textures/` 加载纹理，限定范围避免误转 `About/Preview.png`、文档截图或源码素材；规划结果 `file` 是模组内相对路径（`/` 分隔） | 扫描整个模组目录所有 PNG（会转预览图 / 文档图）；跟随符号链接（可能越界读写）；在 server 里拼路径规则（违反 H4 / H5 且难测）；支持任意本地目录 / 上传文件或独立任意图片入口（超出只处理已扫描模组的范围，不提供） | `crates/core/src/textures/mod.rs`、`crates/core/src/lib.rs` |
| D4 | HTTP 契约与任务语义 | 新增 `POST /api/textures/convert`：body 严格 `{ ids: string[]（去重、非空）, options?: { backend?, format?, mipmaps?, fix_size?, overwrite? } }`，未知字段 / 类型不符 / 非法枚举一律 `400 invalid_request`。`backend` 取 `todds`（默认，保持 P0 兼容）或 `rust`（内置纯 Rust 编码器，无需 TODDS）。校验顺序：字段 → 设置只读 `409 conflict` → 后端可用性 `400`（仅 `todds` 检查 TODDS）→ 未知 id `404 not_found` → 已有未终态 `todds` / `texture_convert` 任务 `409`。官方内容（`ModType::Ludeon` 或 `ludeon.rimworld*` 包）默认跳过并记入 `skipped`（`{ id, file: "", reason: "official_expansion" }`）；没有可转换 PNG 或全部候选被跳过（如目标 DDS 已存在且 `overwrite = skip`）不报错，仍创建任务并立即 `succeeded`（`converted = 0`，保留 `skipped` 明细，不创建暂存目录、不调用编码后端）。成功返回 `202 + { task_id }`，任务 `kind = "texture_convert"`，与 `todds` 互斥（`try_create_exclusive_task`），取消复用 `/api/tasks/{id}/cancel`。终态 `detail = { converted, skipped[{id,file,reason}], failed[{id,file,reason}] }`（`skipped` 原因码 `exists` / `not_allowed` / `official_expansion`，`failed` 原因码 `encode_failed` / `io_error`），`message` 与 `detail` 不含真实绝对路径 | 批量选中模组一次提交、一次任务与事件推送；门控在写盘前完成；官方内容不可修改；默认跳过官方 DLC 与全部已跳过/无可转换项，避免把无操作当报错；`rust` 后端消除对 TODDS 的硬依赖，默认 `todds` 保持 P0 行为；H12 要求零路径泄露 | 新增独立状态端点 `/api/textures/status`（与 `/api/todds/status` 重复）；返回绝对路径或编码器原始输出尾部（可能带路径）；允许与 `todds` 同时运行（同时改同一批纹理，冲突）；任一官方内容或全部候选被跳过即 `400`；缺省改成 `rust`（会改变 P0 已有调用方的编码后端与输出细节） | `crates/server/src/textures.rs`、`crates/server/src/lib.rs`、`crates/server/src/todds.rs` |
| D5 | 暂存与写回 | 任务开始时在 `<root>/cache/texture-convert/<task_id>/` 建立隔离暂存目录。`todds` 后端：把每个待转换 PNG 复制为 `jobs/<index>/texture.png`，TXT 路径列表写暂存目录后交给 TODDS；成功后检查 `jobs/<index>/texture.dds`，通过同目录临时文件 + rename 原子替换到目标（覆盖模式先移除旧目标）；watcher 每 150ms 轮询 `task_is_active` 触发取消并杀掉子进程。`rust` 后端：不复制源 PNG（只读），逐文件编码到 `jobs/<index>/texture.dds`（单张边长 ≤ 16384、像素 ≤ 64M），经同一 `publish_dds` 原子写回；每个文件开始前与写回前检查 `task_is_active`。两种后端在任务成功 / 失败 / 取消后都清理暂存目录 | 避免编码器直接写模组目录产生半成品；固定暂存文件名规避同名 / 中文 / 空格路径差异；失败与取消不污染源目录，源 PNG 永不修改；限制异常大图避免内存耗尽 | 直接让 TODDS 或 Rust 编码器对模组目录原地转换（无法统一处理 skip / rename / 原子写，取消可能留半成品）；把路径列表写 `<root>/cache/todds.txt`（与普通 TODDS 任务共享路径有竞争）；为了取消而给 Rust 后端增加子进程（没必要，检查点足够） | `crates/server/src/textures.rs`、`crates/integrations/src/texture_encode.rs` |
| D6 | 前端入口与交互 | `ModsPage.svelte` 顶部操作栏在「删除模组」左侧新增「图片转 DDS」按钮（选中 ≥ 1 个模组且非只读 / 非阻塞时可用），打开 `TextureConvertDialog.svelte`：展示已选数量（说明文案注明官方内容 / DLC 默认跳过），启动时调 `/api/todds/status` 探测能力；TODDS 可用时默认选 `todds`，不可用时自动切到 `rust` 并允许提交（手动切回 `todds` 才禁用并提示配置方式）；提供编码后端（TODDS / 内置 Rust）、格式（自动 / BC1 / BC7）、目标 DDS 存在时（跳过 / 覆盖 / 另存为 _1、_2…）、生成 mipmap、尺寸补齐到 4 的倍数五个选项；提交调 `runTextureConvert`，成功后 toast「已提交图片转 DDS 任务」并关闭；失败在对话框内展示服务端错误。任务类型显示为「图片转 DDS」。不新增设置字段（选项随请求体提交） | 与现有工具弹窗（`WorkshopUpdatesDialog` 等）风格一致，H2 不引入组件库；TODDS 不可用不再阻断转换；不污染 `settings.json` schema | 直接把转换选项写进设置（需迁移 / 摘要 / PATCH 白名单，超出按需转换）；每个选项拆成独立顶栏按钮（拥挤）；复用集成页 TODDS 卡片（无法按选中模组提交）；提供任意本地图片文件选择器 / 拖拽 / 上传入口（改变为非模组图片工具，超出范围） | `apps/desktop/src/components/tools/TextureConvertDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/{zh,en}.ts` |
| D7 | P1 增强范围与进度 | P1 实现「纯 Rust 后端 + 逐文件进度」：`rust` 后端逐文件读取源 PNG（只读）、编码到隔离暂存目录后原子写回；每个文件开始时任务 `progress = 10 + done * 80 / total`（10…90）并显示 `正在转换纹理 i/N：<模组内相对路径>`，终态 `100`；取消通过检查 `task_is_active` 在写回前中止（无子进程）。转换预览本轮不实施 | 逐文件进度能直接复用现有任务事件与底部任务栏，不需要新端点 / 新 `detail` 字段；避免大图预览带来的内存、格式与 UI 复杂度；进度消息只含相对路径，满足 H12 | 转换预览（需额外解码回 PNG / 前端缩略图与缓存，超出当前需求）；为进度新增 SSE 专有事件或改变终态 `detail` 形态（破坏 P0 兼容）；对 TODDS 原始 stdout 做逐文件解析（输出格式不稳定且可能带路径） | `crates/server/src/textures.rs`、`crates/integrations/src/texture_encode.rs`、`apps/desktop/src/components/tools/TextureConvertDialog.svelte` |

## 不变量

- **I1 先校验后写盘**：所有 `400 / 404 / 409` 拒绝都发生在建任务、创建暂存目录与写目标之前；批量任务内单个文件失败只进 `failed`，不阻断同批其他条目。
- **I2 只改 `Textures/` 下的 PNG 派生 DDS**：只读取 `<模组>/Textures/` 内非符号链接的 PNG，只写同目录同名 `.dds`（或 `rename` 策略的 `stem_N.dds`）；`About/Preview.png`、根目录 PNG 与符号链接不参与；官方内容默认跳过（记入 `skipped`，`reason = official_expansion`，`file = ""`），永不扫描或改写。
- **I3 领域逻辑在 core**：格式 / 后端 / 覆盖枚举、扫描范围、目标命名与跳过规则在 `crates/core/src/textures/mod.rs`；server 只做协议校验、门控、暂存、调用 TODDS 或内置编码器与写回（H4 / H5）。
- **I4 路径零泄露**：请求、响应、错误消息、任务 `message` 与 `detail` 都不含真实绝对路径；`detail` 只出现模组 `path_hash` 与模组内相对路径，逐文件进度消息只出现模组内相对路径（H12）。
- **I5 隔离与清理**：TODDS 只接触 `<root>/cache/texture-convert/<task_id>/` 内的暂存副本；内置编码器只读源 PNG、输出也只写该暂存目录再由 server 原子写回；无论成功、失败或取消，任务结束后该目录都被删除；源 PNG 永不被修改。
- **I6 任务互斥**：`texture_convert` 与 `todds` 任务任一未终态时，二者都不能再启动新任务（`409 conflict`）。
- **I7 仅处理已扫描模组**：入口只接受已扫描模组的 `path_hash`（`ids`），作用域限于这些模组的 `Textures/`；不接受任意本地文件 / 目录路径、单张图片或浏览器上传。传入非模组 id 的路径一律按未知 id `404 not_found` 处理且不读取该路径；产品不提供独立的任意图片转换入口。

## 方案

### 接口与数据模型

`POST /api/textures/convert`：

```json
{
  "ids": ["<path_hash>"],
  "options": {
    "backend": "todds | rust",
    "format": "auto | bc1 | bc7",
    "mipmaps": true,
    "fix_size": true,
    "overwrite": "skip | overwrite | rename"
  }
}
```

- `options` 可省略，缺省值为 `{ backend: "todds", format: "auto", mipmaps: true, fix_size: true, overwrite: "skip" }`。
- `202` 响应：`{ "task_id": "task-000001" }`。
- 任务 `kind = "texture_convert"`；终态 `detail = { converted: number, skipped: [{ id, file, reason }], failed: [{ id, file, reason }] }`（与 P0 同形）。
- 错误码沿用 `invalid_request`（400）/ `not_found`（404）/ `conflict`（409）；不新增错误码。

### 兼容与迁移

默认 `backend = "todds"`，P0 的请求体、响应、任务 `detail` 与 TODDS 行为保持兼容；`backend = "rust"` 是显式可选项，不修改 `settings.json`、`aux.db` 或 `ModsConfig.xml` schema。既有 `/api/todds/run` 仅增加与 `texture_convert` 的互斥检查，单任务行为不变。

### 边界与例外

- 模组没有 `Textures/` 目录或目录内没有 PNG：批量请求中没有可转换 PNG 时不报错，任务直接 `succeeded / progress = 100`、`converted = 0`；若 `skipped` 为空消息为 `所选模组没有可转换的 PNG 纹理（仅处理 Textures/ 目录下的 PNG）`，否则为 `图片转 DDS 完成：0 个文件（跳过 M 个）`；部分模组没有 PNG 时静默跳过（它们不产生条目）。
- 目标 `.dds` 已存在：`skip` 记 `skipped[].reason = "exists"`；若所有候选都被跳过，任务直接 `succeeded`（`converted = 0`，消息 `图片转 DDS 完成：0 个文件（跳过 M 个，目标 DDS 已存在或不可覆盖，可调整覆盖策略）`，不创建暂存目录、不调用 TODDS），由用户在弹窗调整覆盖策略后重试；`overwrite` 原子覆盖；`rename` 取第一个不存在的 `stem_N.dds`（最多尝试 1000 个，兜底 `stem_new.dds`）。
- 目标是符号链接 / 目录，或 TODDS 未生成暂存 DDS：记 `failed`（`not_allowed` / `encode_failed` / `io_error`），任务终态 `failed` 但其余成功文件保留并计入 `converted`。
- 取消：`/api/tasks/{id}/cancel` 把任务置为 `cancelled`；`todds` 后端由 watcher 触发 `CancelToken` 杀掉子进程；`rust` 后端在下一个文件起点或写回前发现 `task_is_active = false` 即退出（不写回当前暂存结果）；两种后端都清理暂存目录，取消后不产生新的目标 `.dds`（取消前已写回的文件保留）。
- 只读模式、未知 id、与已有 TODDS / 转换任务冲突均在建任务前拒绝；`backend = todds`（含默认缺省）时 TODDS 未配置 / 可执行文件不存在在建任务前 `400`，`backend = rust` 跳过该门控且始终可用。官方内容（本体 / DLC）默认跳过并记入 `skipped`，不阻断同批其他模组；所选全部为官方内容时同样创建任务并立即 `succeeded`（`converted = 0`、`skipped` 保留官方条目），不报错。
- `rust` 后端边界：PNG 解码失败或尺寸超过 16384 / 64M 像素记 `failed.reason = encode_failed`，读写失败记 `io_error`，错误文案固定且不含路径；BC1 写 legacy `DXT1` 头，BC7 写 `DX10`（`DXGI_FORMAT_BC7_UNORM`）；`auto` 的 alpha 判定在补齐之后（透明补齐像素也会触发 BC7，与 TODDS 一致）。转换预览本轮未实施，仅提供 `rust` 后端逐文件进度（任务消息含相对路径）。
- 本功能只处理已扫描模组：不接受任意本地路径、单张图片选择或浏览器上传，也不提供独立的任意图片转换入口；`ids` 里的路径 / 文件名只按未知 id 拒绝。

## 测试清单

- core 单测：`crates/core/src/textures/mod.rs`（格式 / 策略 / 后端解析；只收 `Textures/` 下 PNG 并忽略 `About/Preview.png`；无 `Textures/` 为空计划；skip / overwrite / rename 目标命名；unix 符号链接跳过）。
- integrations 单测：`crates/integrations/src/todds.rs`（`convert_command_args`：Auto / BC7 / BC1 与 `-fs` / `-nm` 组合）；`crates/integrations/src/texture_encode.rs`（Auto 不透明 → legacy `DXT1` + 垂直翻转；Auto 含 alpha → BC7 `DX10`；BC1 丢弃 alpha；`fix_size` 透明补齐与补齐后 alpha 判定；mipmap 完整链；非 4 倍数不补齐可编码；RGB PNG 转 RGBA；坏 PNG 错误不含路径）。
- HTTP E2E：`crates/server/tests/api_e2e.rs`（`texture_convert_*`：选中模组转换与任务 detail / 参数 / 暂存清理；skip / overwrite / rename 策略；请求与选项校验（含 `options.backend` 非法值）、未知 id、`backend = rust` 无 TODDS 真实 PNG 转换与坏 PNG `encode_failed` / 覆盖重试；官方内容单独选择与混选默认跳过（0 文件任务成功）、无纹理（0 文件任务成功）、全部目标已存在被跳过（0 文件任务成功）、只读、TODDS 不可用仅门控默认 / `todds` 后端；与 `todds` 互斥及取消清理暂存）；`crates/server/src/textures.rs` 单测（Rust 逐文件进度区间 10…90）。
- 前端：`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts`（含 `backend` 透传与 mock 校验）；`make ui`。
- 手动验证：`make check`、`make ui`；在 Windows 本机用真实 / 假 TODDS 验证转换弹窗与任务结果，`backend = rust` 在无 TODDS 环境验证真实转换。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 选中模组 `Textures/` 内 PNG 批量转 DDS：core 规划规则、TODDS 参数 / 执行适配、`POST /api/textures/convert` + `texture_convert` 任务、前端按钮与转换对话框、测试与文档 | 中（写入模组目录 + 外部进程，靠 `Textures/` 限定、暂存隔离、先校验后写盘与原子替换收敛） |
| **P1** | 可选纯 Rust BCn 编码后端替换 TODDS；转换预览或逐文件进度（仍仅作用于选中模组的 `Textures/`，不扩展任意图片入口）。已落地：纯 Rust 后端（BC1/BC7）+ `rust` 后端逐文件进度；转换预览未实施 | 中（依赖评审已完成：`png` + `rusty_dds` 均纯 Rust、MSRV 1.73、MIT/Apache 许可，仅 `encode` feature，无 `unsafe`） |

## 后果

- **正向**：补齐按选中模组按需转 DDS 的完整链路；默认复用 TODDS，同时提供不依赖外部二进制的纯 Rust 后端；选项与覆盖策略明确；暂存 + 原子写保证失败 / 取消不破坏模组目录；任务明细与逐文件进度便于定位进度 / 跳过 / 失败文件且不泄露路径。
- **负向**：引入 `texture_convert` 任务 kind 与第二个写纹理目录的入口，需要与 `todds` 互斥；转换会把待处理 PNG 复制到暂存目录（TODDS 后端），额外占用一份临时磁盘空间；新增 `png` / `rusty_dds` 依赖使 release CLI 二进制实测增加约 353 KiB（远低于 H1 的 25 MB 上限余量，仍需人工打包核对安装包）；纯 Rust 编码器与 TODDS 是两套实现，BC1/BC7 压缩结果可能存在像素级差异（选项语义、DDS 头格式与方向 / mipmap / alpha 规则一致）。
- **风险与缓解**：TODDS 输出可能含路径，任务失败消息只保留退出码不回显尾部；TODDS 版本不支持 `-nm` / `-fs` 时通过参数单测与启动前可用性提示约束；内置编码器依赖仅开 `encode`、测试才开 `decode`，避免 `simd` / 解码器进入生产构建；异常大图（边长 > 16384 或像素 > 64M）记 `encode_failed`；同名文件覆盖用同目录临时文件 + rename，异常时清理临时文件；P1 未实现转换预览，后续如有需要单开决策。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/textures/mod.rs`、`crates/integrations/src/todds.rs`、`crates/server/src/textures.rs`、`apps/desktop/src/components/tools/TextureConvertDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte` | `crates/core/src/textures/mod.rs`、`crates/integrations/src/todds.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | `a009e59` |
| P1 | 已落地 | `crates/integrations/src/texture_encode.rs`、`crates/core/src/textures/mod.rs`、`crates/server/src/textures.rs`、`apps/desktop/src/components/tools/TextureConvertDialog.svelte` | `crates/integrations/src/texture_encode.rs`、`crates/core/src/textures/mod.rs`、`crates/server/src/textures.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/api.test.ts`、`apps/desktop/src/lib/dev/mockApi.test.ts` | `46cf262` |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。
>
> 范围决定：本功能只处理模组，不提供任意图片操作入口（任意本地图片 / 单张转换 / 浏览器上传均不实施）。

## 交接（会话结束更新）

- 当前阶段：P0 与 P1 均已落地；P1 实现纯 Rust BC1/BC7 后端与逐文件进度，转换预览未实施。
- 已完成：P0（`a009e59`）：core 规划、TODDS 参数与执行适配、`POST /api/textures/convert` 与 `texture_convert` 任务、前端入口与转换对话框、S0010 契约与测试；后续调整：官方内容（本体 / DLC）默认跳过并记入 `skipped`（`reason = official_expansion`，`file = ""`）；没有可转换 PNG、全部候选被跳过或所选全部为官方内容时不再 `400`，创建任务并立即 `succeeded`（`converted = 0`，保留 `skipped` 明细，不调用编码后端）。P1（`46cf262`）：core 增加 `TextureBackend` 与 `options.backend`（默认 `todds`）；integrations 新增 `texture_encode.rs`（`png 0.18.1` + `rusty_dds 0.11.6` 仅 `encode`，BC1 legacy `DXT1` / BC7 `DX10`，翻转 / 4 倍数补齐 / mipmap / Auto alpha 口径，错误零路径）；server 接入 `rust` 后端（无 TODDS 门控、逐文件暂存与原子写回、逐文件进度 10…90、取消检查点、坏图 `encode_failed`）；前端对话框支持后端选择并在 TODDS 不可用时自动切到 `rust`；S0010 同步接口、校验顺序、编码规则与依赖评审。验证：`make check`（含 clippy / 全测试）、`make ui`、`npm test -- --run`（19 文件 166 通过）、`make doc-lint` / `constraint-check` / `adr-check` 通过；release CLI 体积 18,082,304 → 18,443,776 字节（+353 KiB）。
- 下一步：仅按需推进转换预览等后续增强（如有需要另开决策）；不新增任意本地图片 / 上传入口，入口范围固定为已扫描模组的 `Textures/`。
- 已知坑：TODDS 无 BC3、`-fs` 是 4 的倍数不是 2 的幂；Windows `rename` 不能覆盖已存在目标，覆盖模式先移除旧目标；`rust` 后端的 `auto` alpha 判定在 `fix_size` 补齐之后（透明补齐会触发 BC7，与 TODDS 行为一致）；`rusty_dds` 测试开 `decode` feature、生产仅开 `encode`（不要给生产启用 `simd` / `decode`，会破坏 H6 无关性与包体评估）；S0006 / S0007 已接近 32 KB 上限，图片转 DDS 详细契约放在 S0010。