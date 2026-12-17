# S0010 图片转 DDS 契约（模组 PNG 纹理批量转换）

规格编号：S0010
来源代码：`crates/core/src/textures/mod.rs`、`crates/integrations/src/todds.rs`、`crates/integrations/src/texture_encode.rs`、`crates/server/src/textures.rs`、`apps/desktop/src/components/tools/TextureConvertDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/types.ts`
最后核对：2026-12-17
相关 ADR：ADR 0001、ADR 0023
相关约束：H2、H4、H5、H11、H12、H19

`POST /api/textures/convert` 用于把选中已扫描模组 `Textures/` 目录下的 PNG 批量转换为同目录同名 DDS。只处理已扫描模组，不提供任意本地图片 / 单张转换 / 上传入口。端点沿用 S0006 约定：要求 `X-RimSort-Token`，成功返回 `202 + { task_id }`，错误体为 `{ code, message, details }`。

## 请求与响应

- body 严格 `{ ids: string[], options?: { backend?, format?, mipmaps?, fix_size?, overwrite? } }`；`ids` 为已扫描模组 `path_hash` 列表（字符串、非空、去重保序），未知字段或类型不符 `400 invalid_request`。传入本地文件 / 目录路径、文件名或不存在的 id 一律按未知 id `404 not_found` 处理，不读取该路径；请求体不接受文件内容或上传字段。
- `options` 缺省 `{ backend: "todds", format: "auto", mipmaps: true, fix_size: true, overwrite: "skip" }`。
- `backend` 只接受 `todds` / `rust`，默认 `todds`（保持 P0 行为兼容）：`todds` 使用外部 TODDS；`rust` 使用内置纯 Rust BCn 编码器，不依赖 TODDS。
- `format` 只接受 `auto` / `bc1` / `bc7`（两种后端均不支持 BC3）；`overwrite` 只接受 `skip` / `overwrite` / `rename`；`mipmaps` / `fix_size` 必须为布尔值。
- 校验顺序（所有拒绝都不创建任务、不创建暂存目录、不写目标）：字段 / 选项 `400 invalid_request` → 设置只读 `409 conflict` → 后端可用性 `400 invalid_request`（仅 `backend = todds` 检查 TODDS 可执行文件；`rust` 始终可用）→ 任一 id 不存在 `404 not_found` → 已有未终态 `todds` / `texture_convert` 任务 `409 conflict`。
- 官方内容（`ModType::Ludeon` 或 `ludeon.rimworld*` 包）跳过并记入 `skipped`（`{ id, file: "", reason: "official_expansion" }`）；没有可转换 PNG、全部候选被跳过（如目标 DDS 已存在且 `overwrite = skip`）或所选全部为官方内容都不算错误：仍创建任务并立即以 `succeeded` 结束（`converted = 0`，保留 `skipped` 明细，`failed = []`）。
- 成功返回 `202 { task_id }`，任务 `kind = "texture_convert"`，与 `kind = "todds"` 互斥，可经 `POST /api/tasks/{id}/cancel` 取消。

## 转换规则

- 只读取 `<模组>/Textures/`（目录名大小写不敏感）内的 PNG；`About/Preview.png`、模组根目录其他 PNG 与非 PNG 文件不参与；不跟随符号链接（目录 / 文件都忽略）。
- 目标为源 PNG 同目录同名 `.dds`。`overwrite = skip` 遇已存在目标记 `skipped[].reason = "exists"`；`overwrite` 覆盖；`rename` 依次尝试 `stem_1.dds`、`stem_2.dds`…（最多 1000 个，兜底 `stem_new.dds`）。目标是符号链接或目录时记 `skipped[].reason = "not_allowed"`。
- 已转换标记（ADR 0025）：本次该模组成功写回 `converted >= 1` 且无 `failed` 条目时写入 `<root>/todds-converted.json`（任务因其他模组失败仍标记成功模组）；仅 skipped / `converted = 0` / 有 failed 不改已有记录；官方内容永不标记；标记写回先于任务终态更新。
- 任务开始后在 `<root>/cache/texture-convert/<task_id>/` 建立隔离暂存目录，成功 / 失败 / 取消都清理。`backend = todds`：每个待转换 PNG 复制为 `jobs/<index>/texture.png`，TXT 路径列表写暂存目录后交给 TODDS（`-f BC1 -af BC7` / `BC1+BC1` / `BC7+BC7`、`-o -vf`、可选 `-fs`、关闭 mipmap 时 `-nm`、`-p -t <list>`）；成功后检查 `jobs/<index>/texture.dds`，再通过同目录临时文件 + rename 原子替换到目标。`backend = rust`：源 PNG 只读（不复制、不修改），逐文件用 `png` 解码为 RGBA8 → 垂直翻转（对应 `-vf`）→ `fix_size` 补齐到 4 的倍数（右侧 / 底部零填充透明黑，与 TODDS 一致）→ 解析实际格式（`auto` 在补齐后检查 alpha：全部 255 为 BC1，任一不足 255 为 BC7；`bc1` 丢弃 alpha；`bc7` 固定 BC7）→ 生成到 1x1 的完整 mipmap 链（关闭时仅 1 级）→ 写暂存 `jobs/<index>/texture.dds` → 通过同目录临时文件 + rename 原子替换到目标。`rust` 后端 BC1 写 legacy `DXT1` 头、BC7 写 `DX10` 头（`DXGI_FORMAT_BC7_UNORM`）；单张 PNG 限制边长 ≤ 16384 且像素数 ≤ 64M，超出记 `encode_failed`。源 PNG 永不修改；取消由任务循环在逐文件起点与写回前检查 `task_is_active`，取消后不再写回新目标（无子进程可杀）。
- 逐文件进度（`rust` 后端）：每个文件开始前更新任务 `progress = 10 + done * 80 / total`（10…90）与消息 `正在转换纹理 i/N：<模组内相对路径>`，终态 `100`；消息只含模组内相对路径，不含真实绝对路径（H12）。`todds` 后端保持阶段式进度（准备 / 调用 TODDS / 写回）。
- 终态 `detail = { converted, skipped: [{ id, file, reason }], failed: [{ id, file, reason }] }`：`id` 为模组 `path_hash`，`file` 为模组内相对路径（`/` 分隔；模组级跳过条目 `file = ""`），`skipped[].reason` 取 `exists` / `not_allowed` / `official_expansion`，`failed[].reason` 取 `encode_failed` / `io_error`。官方内容（`ModType::Ludeon` 或 `ludeon.rimworld*` 包）默认跳过，不扫描、不写盘，每个官方模组记一条 `skipped`（`reason = "official_expansion"`）。`converted` 为成功写回文件数；有 `failed` 时任务状态为 `failed`，其余成功文件保留并计入 `converted`；全部成功时状态 `succeeded / progress = 100`。无待转换文件（`jobs` 为空）时任务直接 `succeeded / progress = 100`，`converted = 0`、`failed = []`，不创建暂存目录、不调用 TODDS。
- 成功消息：无跳过时为 `图片转 DDS 完成：N 个文件`，有跳过时为 `图片转 DDS 完成：N 个文件（跳过 M 个）`（`M` 为 `skipped` 条目数，含官方内容模组级条目）；无待转换文件且 `skipped` 为空时消息为 `所选模组没有可转换的 PNG 纹理（仅处理 Textures/ 目录下的 PNG）`，无待转换文件且 `skipped` 非空时为 `图片转 DDS 完成：0 个文件（跳过 M 个）`（存在 `exists` / `not_allowed` 跳过时追加 `，目标 DDS 已存在或不可覆盖，可调整覆盖策略`）。失败消息不含 TODDS 原始输出尾部，只保留固定原因或退出码。`message` 与 `detail` 不含真实绝对路径（H12）。

## 错误与门控

- `backend = todds`（含默认缺省）时 TODDS 路径来自 `rimsort serve --todds <路径>`、环境变量 `RIMSORT_TODDS` 或随包目录；不可用文案不回显可执行文件路径。`backend = rust` 不检查 TODDS。
- 依赖口径（ADR 0023 P1 评审）：`png 0.18.1`（MIT OR Apache-2.0，MSRV 1.73）只做 PNG 解码；`rusty_dds 0.11.6`（MIT，MSRV 1.73）关闭默认 features 仅开 `encode`（不启用 `simd` / `decode` / `astc`，crate 内 `forbid(unsafe_code)`）；测试单独用 `decode` feature 做 DDS 往返断言，不进生产构建。
- 任务执行中取消后，`/api/tasks` 中保持 `cancelled`，消息 `已取消`，目标目录不产生新 `.dds`。
- 选项不写入 `settings.json`，不新增设置字段与单独的状态端点；前端能力探测复用 `GET /api/todds/status`。
- 写入目标失败只影响该文件：`failed[].reason = "io_error"`，不中断同批其他文件。

## 前端契约

- `ModsPage.svelte` 顶部操作栏的「更多」菜单提供「图片转 DDS」入口：选中 ≥ 1 个模组、非只读、无运行中任务时可用（否则置灰并给出 `no_selection` / `readonly` 提示）。入口只存在于模组页，不提供任意图片操作入口；弹窗无文件选择器、拖拽或上传，仅处理请求传入的已扫描模组。
- `TextureConvertDialog.svelte`：打开时调用 `GET /api/todds/status`，加载中显示提示；`available = false` 时自动把编码后端切到 `rust`（仍可提交），若用户手动切回 `todds` 则禁用提交并提示用 `--todds` / `RIMSORT_TODDS` 配置；说明文案注明官方内容（本体 / DLC）默认跳过；表单含编码后端（`todds` / `rust`）、格式（`auto` / `bc1` / `bc7`）、目标 DDS 存在时（`skip` / `overwrite` / `rename`）、生成 mipmap、尺寸补齐到 4 的倍数五个选项；提交调用 `runTextureConvert`（`POST /api/textures/convert`，体含 `options.backend`），成功 toast「已提交图片转 DDS 任务」并关闭，失败在对话框内展示服务端错误。
- 类型（`types.ts`）：`TextureConvertBackend`、`TextureConvertFormat`、`TextureOverwritePolicy`、`TextureConvertOptions`、`TextureConvertRequest`、`TextureConvertEntry`、`TextureConvertDetail`（并入 `TaskDetail`）；任务 `kind = "texture_convert"` 的显示名为「图片转 DDS」。`api.ts` 新增 `runTextureConvert`，`mockApi.ts` 提供同形校验（含 `backend`）与任务模拟。
- 中文 / 英文 i18n 文案位于 `apps/desktop/src/lib/i18n/{zh,en}.ts` 的 `mods.texture_convert.*` 与 `task.kind.texture_convert`。