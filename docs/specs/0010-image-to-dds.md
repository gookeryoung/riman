# S0010 图片转 DDS 契约（模组 PNG 纹理批量转换、显存估算与清单回滚）

规格编号：S0010
来源代码：`crates/core/src/textures/{mod,state,manifest,estimate}.rs`、`crates/integrations/src/todds.rs`、`crates/integrations/src/texture_encode.rs`、`crates/server/src/textures.rs`、`apps/desktop/src/components/tools/{TextureConvertDialog,TextureManagerDialog}.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/{types,api,textureManifest}.ts`
最后核对：2026-12-18
相关 ADR：ADR 0001、ADR 0023、ADR 0041
相关约束：H1、H4、H5、H9、H10、H11、H12、H18、H19

`POST /api/textures/convert` 用于把选中已扫描模组 `Textures/` 目录下的 PNG 批量转换为同目录同名 DDS；`GET /api/textures/estimate` 估算活动模组显存；`GET /api/textures/manifests`、`GET /api/textures/manifests/{id}` 与 `POST /api/textures/rollback` 查询 / 回滚转换清单。只处理已扫描模组，不提供任意本地图片 / 单张转换 / 上传入口。端点沿用 S0006 约定：要求 `X-Riman-Token`，成功返回 `202 + { task_id }` 或 `200 + 结果`，错误体为 `{ code, message, details }`。

## 转换：请求与响应

- body 严格 `{ ids: string[], options?: { backend?, format?, mipmaps?, fix_size?, overwrite?, max_edge? } }`；`ids` 为已扫描模组 `path_hash` 列表（字符串、非空、去重保序），未知字段或类型不符 `400 invalid_request`。传入本地文件 / 目录路径、文件名或不存在的 id 一律按未知 id `404 not_found` 处理，不读取该路径；请求体不接受文件内容或上传字段。
- `options` 缺省 `{ backend: "todds", format: "auto", mipmaps: true, fix_size: true, overwrite: "skip", max_edge: null }`。
- `backend` 只接受 `todds` / `rust`，默认 `todds`（保持 P0 行为兼容）：`todds` 使用外部 TODDS；`rust` 使用内置纯 Rust BCn 编码器，不依赖 TODDS。
- `format` 只接受 `auto` / `bc1` / `bc7`（两种后端均不支持 BC3）；`overwrite` 只接受 `skip` / `overwrite` / `rename`；`mipmaps` / `fix_size` 必须为布尔值。
- `max_edge` 只接受省略 / `null`（默认不缩放）或整数 `2048` / `1024` / `512`，其他值 `400 invalid_request`；仅 `backend = "rust"` 支持。`todds` 携带非空 `max_edge` 在字段校验即 `400`，固定文案「TODDS 后端不支持最大边长缩放，请改用内置 Rust 编码器或关闭缩放」，不建任务、不写盘（ADR 0041 D1）。
- 校验顺序（拒绝均不建任务、不建暂存目录、不写目标）：字段 / 选项 `400 invalid_request` → 设置只读 `409 conflict` → 后端可用性 `400 invalid_request`（仅 `backend = todds` 检查 TODDS 可执行文件；`rust` 始终可用）→ 任一 id 不存在 `404 not_found` → 已有未终态 `todds` / `texture_convert` / `texture_rollback` 任务 `409 conflict`。
- 官方内容（`ModType::Ludeon` 或 `ludeon.rimworld*`）跳过并记 `skipped`（`{ id, file: "", reason: "official_expansion" }`）；无可转换 PNG、全部跳过（含目标已存在且 `overwrite = skip`）或全为官方内容不算错误：任务立即 `succeeded`（`converted = 0`，保留 `skipped`，`failed = []`）。
- 成功返回 `202 { task_id }`，任务 `kind = "texture_convert"`，与 `kind = "todds"` / `texture_rollback` 互斥，可经 `POST /api/tasks/{id}/cancel` 取消。

## 转换规则

- 只读取 `<模组>/Textures/`（目录名大小写不敏感）内的 PNG；`About/Preview.png`、模组根目录其他 PNG 与非 PNG 文件不参与；不跟随符号链接（目录 / 文件都忽略）。
- 目标为源 PNG 同目录同名 `.dds`。`overwrite = skip` 遇已存在目标记 `skipped[].reason = "exists"`；`overwrite` 覆盖并先备份旧目标；`rename` 依次尝试 `stem_1.dds`、`stem_2.dds`…（最多 1000 个，兜底 `stem_new.dds`）。目标是符号链接或目录时记 `skipped[].reason = "not_allowed"`。
- 已转换标记（ADR 0025）：本次该模组成功写回 `converted >= 1` 且无 `failed` 条目时写入 `<root>/todds-converted.json`（任务因其他模组失败仍标记成功模组）；仅 skipped / `converted = 0` / 有 failed 不改已有记录；官方内容永不标记；标记写回先于任务终态更新。
- 任务开始后在 `<root>/cache/texture-convert/<task_id>/` 建立隔离暂存目录，成功 / 失败 / 取消都清理。`backend = todds`：每个待转换 PNG 复制为 `jobs/<index>/texture.png`，TXT 路径列表写暂存目录后交给 TODDS（`-f BC1 -af BC7` / `BC1+BC1` / `BC7+BC7`、`-o -vf`、可选 `-fs`、关闭 mipmap 时 `-nm`、`-p -t <list>`）；成功后检查 `jobs/<index>/texture.dds`，再通过同目录临时文件 + rename 原子替换到目标。`backend = rust`：源 PNG 只读（不复制、不修改），逐文件用 `png` 解码为 RGBA8 →（若有 `max_edge` 且长边超限）面积平均缩放 → 垂直翻转（对应 `-vf`）→ `fix_size` 补齐到 4 的倍数（右侧 / 底部零填充透明黑，与 TODDS 一致）→ 解析实际格式（`auto` 在补齐后检查 alpha：全部 255 为 BC1，任一不足 255 为 BC7；`bc1` 丢弃 alpha；`bc7` 固定 BC7）→ 从最终底图生成到 1x1 的完整 mipmap 链（关闭时仅 1 级）→ 写暂存 `jobs/<index>/texture.dds` → 通过同目录临时文件 + rename 原子替换到目标。`rust` 后端 BC1 写 legacy `DXT1` 头、BC7 写 `DX10` 头（`DXGI_FORMAT_BC7_UNORM`）；单张 PNG 限制边长 ≤ 16384 且像素数 ≤ 64M，超出记 `encode_failed`。源 PNG 永不修改；取消由任务循环在逐文件起点与写回前检查 `task_is_active`，取消后不再写回新目标（无子进程可杀）。
- `max_edge` 缩放（ADR 0041 D2）：只缩小不放大，源长边 ≤ 上限不重采样；超限时保比例，`w >= h` 取 `out_w = max_edge`、`out_h = max(1, (h * max_edge + w / 2) / w)`，竖图对称（整数四舍五入，长边严格等于上限）。算法为纯 Rust 可分离面积平均（先水平后垂直），RGBA 预乘 alpha 加权、输出反预乘并四舍五入回 8 位，alpha 为 0 输出透明黑；`fix_size` 补齐可能让短边略大于按比例值，长边仍等于 `max_edge`。
- 逐文件进度（`rust` 后端）：每个文件开始前更新任务 `progress = 10 + done * 80 / total`（10…90）与消息 `正在转换纹理 i/N：<模组内相对路径>`，终态 `100`；消息只含模组内相对路径，不含真实绝对路径（H12）。`todds` 后端保持阶段式进度（准备 / 调用 TODDS / 写回）。
- 终态 `detail = { converted, skipped: [{ id, file, reason }], failed: [{ id, file, reason }] }`：`id` 为模组 `path_hash`，`file` 为模组内相对路径（`/` 分隔；模组级跳过条目 `file = ""`），`skipped[].reason` 取 `exists` / `not_allowed` / `official_expansion`，`failed[].reason` 取 `encode_failed` / `io_error`。`converted` 为成功写回文件数；有 `failed` 时任务状态为 `failed`，其余成功文件保留并计入 `converted`；全部成功时状态 `succeeded / progress = 100`。无待转换文件（`jobs` 为空）时任务直接 `succeeded / progress = 100`，`converted = 0`、`failed = []`，不创建暂存目录、不调用 TODDS。
- 成功消息：无跳过时为 `图片转 DDS 完成：N 个文件`，有跳过时为 `图片转 DDS 完成：N 个文件（跳过 M 个）`（`M` 为 `skipped` 条目数，含官方内容模组级条目）；无待转换文件且 `skipped` 为空时消息为 `所选模组没有可转换的 PNG 纹理（仅处理 Textures/ 目录下的 PNG）`，无待转换文件且 `skipped` 非空时为 `图片转 DDS 完成：0 个文件（跳过 M 个）`（存在 `exists` / `not_allowed` 跳过时追加 `，目标 DDS 已存在或不可覆盖，可调整覆盖策略`）。失败消息不含 TODDS 原始输出尾部，只保留固定原因或退出码。`message` 与 `detail` 不含真实绝对路径（H12）。

## 转换清单与回滚（ADR 0041 D4–D6）

- 清单只由 `POST /api/textures/convert` 产生（rust / todds、含 / 不含缩放均记录）；`POST /api/todds/run` 与启动前钩子不写清单。每个成功写入至少一个文件的任务写一份 `<root>/backups/textures/<manifest_id>/manifest.json`（`schema_version: 1`）；`manifest_id` 为 `m-<unix_secs>-<task_id>`，仅小写字母 / 数字 / `-`，不落绝对路径。覆盖旧目标前复制为同目录 `prior-<index>.bin`。
- 清单 JSON：`{ schema_version, id, created_at, source: "texture_convert", backend, format, max_edge, rolled_back_at, entries[] }`；entry 为 `{ mod_id, source_file, target_file, sha256, size, width, height, mode: "created" | "overwritten", previous_sha256?, backup_file? }`。`source_file` / `target_file` 为模组内 `/` 分隔相对路径；`sha256` 为输出内容 64 位小写 hex。每成功写回一个文件后原子更新清单（覆盖先备份），跳过 / 失败不入清单，部分失败 / 取消保留已写条目；无成功条目不保留清单目录；清单保存失败任务记 `failed`。
- `GET /api/textures/manifests` → `{ items: [{ id, created_at, source, backend, format, max_edge, file_count, total_bytes, rolled_back_at }] }`，按 `created_at` 降序、`id` 降序，不含 entries / 路径；损坏清单按空历史降级。
- `GET /api/textures/manifests/{id}` → 摘要 + `entries[]`；`id` 非空、≤ 128、仅 ASCII 小写字母数字与 `-`，非法 `400`，不存在 `404`。
- `POST /api/textures/rollback` body 严格 `{ id: string }`；校验顺序：字段 `400` → 只读 `409` → 不存在 `404` → `rolled_back_at` 非空 `409` → 未终态 `todds` / `texture_convert` / `texture_rollback` 任务 `409`。返回 `202 { task_id }`，`kind = "texture_rollback"`，可取消；终态 `detail = { removed, restored, skipped: [{ id, file, reason }], failed: [{ id, file, reason }] }`（`id` 为模组 `path_hash`，`file` 为目标 DDS 模组内相对路径；`skipped.reason` 取 `mod_missing` / `not_allowed` / `modified` / `missing` / `already_restored`，`failed.reason` 取 `backup_missing` / `io_error`）。`failed` 为空为 `succeeded`，非空为 `failed`，取消为 `cancelled`。
- 回滚逐条：① `mod_id` 查不到当前模组跳 `mod_missing`；官方跳 `not_allowed`。② `target_file` 须为 `Textures/` 下安全相对路径（无 `..` / 绝对路径 / 盘符 / 反斜杠 / 控制字符，各段与目标非符号链接），否则跳 `not_allowed`。③ `created`：目标不存在跳 `missing`；SHA-256 不符跳 `modified`；匹配则删目标记 `removed`。④ `overwritten`：目标已等于 `previous_sha256` 跳 `already_restored`；否则目标存在须匹配输出指纹（或缺失），且备份存在并匹配 `previous_sha256`，同目录临时文件 + rename 原子恢复记 `restored`；目标被改跳 `modified`；备份缺失 / 损坏记 `failed` `backup_missing`；IO 错记 `io_error`。被删除 / 恢复的模组清除 `todds-converted` 标记；绝不删改 PNG。`failed` 为空且处理完才原子写 `rolled_back_at` 并删 `prior-*.bin`（保留 `manifest.json`）；有 `failed` 或取消保持未回滚并保留备份供重试。
- 错误码沿用 `invalid_request` / `not_found` / `conflict`，消息固定中文且不回显路径 / 文件名；清单、备份与回滚响应 / 日志不含真实绝对路径（H12）。

## 显存估算（ADR 0041 D3）

- `GET /api/textures/estimate` 只读（token / 迁移门禁 / 只读模式可用，不写盘、不联网）：仅扫当前活动且有效、非官方（跳过 `ModType::Ludeon` 与 `ludeon.rimworld*`）模组的 `<mod>/Textures/`（大小写不敏感、递归、不随符号链接）。
- 只解析文件头：PNG IHDR 宽高且 bpp 固定 32；DDS 128 字节头（DX10 再读 20 字节）取宽高与 bpp：BC1 / BC4 = 4，BC2 / BC3 / BC5 / BC6H / BC7 = 8，未压缩取 `RGBBitCount`（8 / 16 / 24 / 32），DX10 常见 RGBA8 / BGRA8 / R10G10B10A2 = 32、RGBA16F = 64、RGBA32F = 128。同目录同名 stem 同时有 `.dds` 与 `.png` 只算 `.dds` 一次；未知 / 损坏 / 非 2D 计入 `skipped_count`；单目录不可读跳过。
- 单贴图字节 `(w * h * bpp * 133 + 799) / 800`（`ceil(w*h*bpp*1.33/8)`，饱和运算）。响应 `{ total_bytes, texture_count, skipped_count, items: [{ id, name, bytes, texture_count }] }`，`items` 只含有可估算贴图的模组，按 `bytes` 降序、`id` 升序；无实例 / 无活动返回零与空数组。估算不写成承诺，界面始终标注「估算」与口径说明。

## 错误与门控

- `backend = todds`（含默认缺省）时 TODDS 路径来自 `riman serve --todds <路径>`、环境变量 `RIMAN_TODDS` 或随包目录；不可用文案不回显可执行文件路径。`backend = rust` 不检查 TODDS。
- 依赖口径（ADR 0023 P1 评审）：`png 0.18.1`（MIT OR Apache-2.0，MSRV 1.73）只做 PNG 解码；`rusty_dds 0.11.6`（MIT，MSRV 1.73）关闭默认 features 仅开 `encode`（不启用 `simd` / `decode` / `astc`，crate 内 `forbid(unsafe_code)`）；测试单独用 `decode` feature 做 DDS 往返断言，不进生产构建。`sha2 0.10` 复用现有锁包实现 SHA-256（纯 Rust）。
- 任务执行中取消后，`/api/tasks` 中保持 `cancelled`，消息 `已取消`，目标目录不产生新 `.dds`。
- 选项不写入 `settings.json`，不新增设置字段与单独的状态端点；前端能力探测复用 `GET /api/todds/status`。
- 写入目标失败只影响该文件：`failed[].reason = "io_error"`，不中断同批其他文件；只读模式禁止转换与回滚，估算与清单只读可用。

## 前端契约

- `ModsPage.svelte` 顶部「更多」菜单提供「图片转 DDS」与「纹理与显存」入口：前者需选中 ≥ 1 模组、非只读、无运行中任务（否则置灰并提示 `no_selection` / `readonly`）；入口仅在模组页，弹窗无文件选择器 / 拖拽 / 上传，只处理请求传入的已扫描模组。
- `TextureConvertDialog.svelte`：打开时调用 `GET /api/todds/status`；`available = false` 时自动切到 `rust`（仍可提交），手动切回 `todds` 则禁用提交并提示用 `--todds` / `RIMAN_TODDS` 配置；说明注明官方内容（本体 / DLC）默认跳过；表单含编码后端、格式、最大边长（不缩放 / 2048 / 1024 / 512；`todds` 时禁用并提示，切到 `todds` 重置为 `null`）、目标存在时策略（`skip` / `overwrite` / `rename`）、mipmap、尺寸补齐；提交调用 `runTextureConvert`（体含 `options.backend` / `options.max_edge`），成功 toast「已提交图片转 DDS 任务」并关闭，失败在对话框内展示错误。
- `TextureManagerDialog.svelte`（「纹理与显存」）：上半区调 `GET /api/textures/estimate`，显示估算总显存（`formatBytes`，标注「估算」）、贴图数 / 跳过数、逐模组排行与口径说明，含刷新 / 重试；下半区调 `GET /api/textures/manifests`，展开时懒加载详情（来源 PNG → 目标 DDS 相对路径、模式、尺寸、大小），未回滚项提供「回滚」并经 `ConfirmDialog` 二次确认后调 `rollbackTextureManifest`，等待任务终态后 toast 并刷新估算与清单；只读禁用回滚。
- 类型（`types.ts`）：`TextureConvertBackend`、`TextureConvertFormat`、`TextureOverwritePolicy`、`TextureMaxEdge`、`TextureConvertOptions`（含 `max_edge`）、`TextureConvertRequest`、`TextureConvertEntry`、`TextureConvertDetail`、`TextureEstimateItem`、`TextureEstimateResponse`、`TextureManifestEntry`、`TextureManifestMode`、`TextureManifestSummary`、`TextureManifestListResponse`、`TextureManifestDetail`、`TextureRollbackEntry`、`TextureRollbackDetail`（并入 `TaskDetail`）、`TextureRollbackRequest`；`texture_convert` 显示「图片转 DDS」，`texture_rollback` 显示「回滚纹理」。`api.ts` 提供 `runTextureConvert`、`getTextureEstimate`、`listTextureManifests`、`getTextureManifest`、`rollbackTextureManifest`；`mockApi.ts` 同形模拟（示例清单含 `created` / `overwritten`，回滚置 `rolled_back_at`）；辅助逻辑在 `textureManifest.ts`。
- 中文 / 英文文案位于 `apps/desktop/src/lib/i18n/{zh,en}.ts` 的 `mods.texture_convert.*`、`mods.texture_manager.*` 与 `task.kind.texture_convert` / `task.kind.texture_rollback`。