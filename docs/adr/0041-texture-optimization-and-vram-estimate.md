# ADR 0041: 纹理优化增强与显存估算

Status: Implemented
Date: 2026-12-18
Related: `crates/core/src/textures/`、`crates/integrations/src/texture_encode.rs`、`crates/server/src/textures.rs`、`crates/server/src/todds.rs`、`apps/desktop/src/components/tools/TextureConvertDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`docs/specs/0010-image-to-dds.md`、ADR 0023、ADR 0025

## 背景

路线图 0.3 F7 要求：Rust 后端支持 2048 / 1024 / 512 三档最大边长缩放并按缩放后底图重生成 mipmap；扫描活动模组贴图估算显存；写出转换 / 优化清单（生成文件、原文件、时间、来源），按清单回滚并保留原始 PNG；官方内容 / DLC 始终跳过；回滚只删本工具生成且指纹匹配的文件；估算不写成承诺；同步 S0010。

现状：`crates/core/src/textures/mod.rs` 的 `TextureConvertOptions` 无尺寸选项；`crates/integrations/src/texture_encode.rs` 直接按原尺寸编码 DDS、翻转补齐并由 `rusty_dds` 生成 mip 链；`crates/server/src/textures.rs` 的 `publish_dds` 直接覆盖目标 DDS，无逐文件清单；`todds-converted.json` 只有模组级身份指纹；`POST /api/todds/run` 与启动前钩子直接调用外部 TODDS 优化 / 清理，输出集合受预设 / 自定义命令影响；前端 `TextureConvertDialog.svelte` 与 `ModsPage.svelte` 无尺寸上限、显存估算或回滚入口。

本改动新增 HTTP 端点、任务 `kind`、持久化清单并写入模组目录，属 S2；先草案评审再实现。涉及硬约束：H1（包体）、H4（领域逻辑 core）、H5（分层）、H9（原子写）、H10（旧数据只读）、H12（不含绝对路径）、H18（契约 / 测试 / 规格同步）、H19（离线可用）。

## 决策记录

| # | 议题 | 结论 | 被否决项（理由） | 代码落点 |
|---|---|---|---|---|
| D1 | 最大边长选项与后端范围 | `TextureConvertOptions` 增加 `max_edge: Option<u16>`；请求只接受省略 / `null`（默认不缩放）或整数 2048 / 1024 / 512，其他 `400 invalid_request`。仅 `backend = "rust"` 支持；`todds` 携带非空 `max_edge` 在字段校验即 `400`（固定文案「TODDS 后端不支持最大边长缩放，请改用内置 Rust 编码器或关闭缩放」），不建任务不写盘。只缩小不放大 | 让 todds 静默忽略（结果与选项不符）；支持 4096 / 任意值 / 放大（超需求且无收益）；新开缩放端点或 `kind`（与转换暂存清单重复）；外部工具缩放（TODDS 无此能力） | `crates/core/src/textures/mod.rs`、`crates/server/src/textures.rs`、`apps/desktop/src/lib/types.ts` |
| D2 | 缩放尺寸、算法与 mipmap | 长边超限时保比例：`w >= h` 则 `out_w = limit`、`out_h = max(1, (h * limit + w / 2) / w)`，否则对称（整数四舍五入，长边严格等于上限）。顺序固定：解码 RGBA8 → 缩放 → 垂直翻转 + `fix_size` 4 倍数补齐（透明黑零填，规则不变）→ `Auto` alpha 判定 → 从最终底图生成 `mipmaps = true` 的完整 mip 链（false 仅 1 级）→ BC1 / BC7。算法为纯 Rust 可分离面积平均（exact area box filter），先水平后垂直；RGBA 预乘 alpha 做面积加权，输出反预乘并四舍五入回 8 位，alpha 为 0 输出透明黑；不新增图像库 | 最近邻（锯齿）；双线性缩小（欠采样混叠）；Lanczos / bicubic（振铃、成本）；新图像依赖（H1）；调成 2 的幂（改变资源尺寸假设）；沿用旧 mip（与底图不匹配） | `crates/integrations/src/texture_encode.rs`、`crates/core/src/textures/mod.rs`、`crates/server/src/textures.rs` |
| D3 | 显存估算端点与公式 | 只读 `GET /api/textures/estimate`（token / 迁移门禁 / 只读模式可用，不写盘、不联网）。仅扫当前活动且有效、非官方（跳过 `ModType::Ludeon` 与 `ludeon.rimworld*`）模组的 `<mod>/Textures/`（大小写不敏感、递归、不随符号链接）。只解析文件头：PNG IHDR 宽高且 bpp 固定 32；DDS 128 字节头（DX10 再读 20 字节）取宽高与 bpp：BC1 / BC4 = 4，BC2 / BC3 / BC5 / BC6H / BC7 = 8，未压缩取 `RGBBitCount`（8 / 16 / 24 / 32），DX10 常见 RGBA8 / BGRA8 / R10G10B10A2 = 32、RGBA16F = 64、RGBA32F = 128；同目录同名 stem 同时有 `.dds` 与 `.png` 只算 `.dds` 一次；未知 / 损坏 / 非 2D 跳过计入 `skipped_count`。单贴图 `bytes = ceil(w * h * bpp * 1.33 / 8)`（整数 `(w*h*bpp*133 + 799) / 800`，饱和运算）。响应 `{ total_bytes, texture_count, skipped_count, items: [{ id, name, bytes, texture_count }] }`，`items` 只含有可估算贴图的模组，按 `bytes` 降序、`id` 升序；无实例 / 无活动返回零与空数组；单目录不可读跳过 | 塞进 `/api/mods` 每次列表都扫（拖慢 H3）；整图解码（浪费）；PNG 与同名 DDS 双算（虚高）；计入官方 / DLC（用户不能优化，误导）；返回逐文件路径（H12）；把估算写成承诺（不可保证） | `crates/core/src/textures/estimate.rs`、`crates/server/src/textures.rs`、`apps/desktop/src/components/tools/TextureManagerDialog.svelte` |
| D4 | 清单范围、位置与格式 | 清单只由 `POST /api/textures/convert` 产生（rust / todds、含 / 不含缩放均记录）；不记录 `POST /api/todds/run` optimize / clean 与启动前钩子（外部命令输出集合与既有状态不可控，每次启动备份全量贴图不可接受；这些入口仍只更新 `todds-converted.json`）。每个成功写入至少一个文件的任务写一份清单：`<root>/backups/textures/<manifest_id>/manifest.json`（`schema_version: 1`），覆盖前的旧目标保存在同目录 `prior-<index>.bin`；`manifest_id` 形如 `m-<unix_secs>-<task_id>`，仅小写字母 / 数字 / `-`，不落绝对路径。JSON 字段：`{ schema_version, id, created_at, source: "texture_convert", backend, format, max_edge, rolled_back_at, entries[] }`；entry 为 `{ mod_id, source_file（模组内 PNG 相对路径）, target_file（模组内 DDS 相对路径）, sha256（输出内容 64 位小写 hex）, size, width, height, mode: "created" / "overwritten", previous_sha256?, backup_file? }`。`created` 为本次新建；`overwritten` 必须先复制旧目标为 `prior-<index>.bin` 并记 `previous_sha256` / `backup_file`。每成功写回一个文件后原子更新清单（覆盖先备份）；跳过 / 失败文件不入清单；部分失败 / 取消保留已写条目。不新增设置字段 | 记录外部 TODDS（启动前全量备份，耗时 / 空间爆炸且自定义命令可触任意文件）；混入 `todds-converted.json`（模组级与逐文件语义污染）；覆盖不备份（回滚只能删，破坏用户原 DDS）；写绝对路径（H12 且移动失效）；仅内存（重启不能回滚）；FNV / 大小代替 SHA-256（碰撞或同大小误删） | `crates/core/src/textures/manifest.rs`、`crates/core/src/textures/mod.rs`、`crates/server/src/textures.rs`、`crates/core/src/paths.rs`、`crates/core/Cargo.toml` |
| D5 | 清单查询与回滚任务契约 | `GET /api/textures/manifests` 返回 `{ items: [ManifestSummary] }`：`{ id, created_at, source, backend, format, max_edge, file_count, total_bytes, rolled_back_at }`，按 `created_at` 降序、`id` 降序，不含 entries / 路径。`GET /api/textures/manifests/{id}` 返回摘要 + `entries[]`（D4 字段）。`id` 非空、≤ 128、仅 ASCII 小写字母数字与 `-`，非法 400，不存在 404。`POST /api/textures/rollback` body 严格 `{ id: string }`；校验顺序：字段 400 → 只读 409 → 不存在 404 → `rolled_back_at` 非空 409 → 存在未终态 `todds` / `texture_convert` / `texture_rollback` 任务 409。返回 `202 { task_id }`，`kind = "texture_rollback"`；三种任务共用 `try_create_exclusive_task` 互斥组，可取消。终态 `detail = { removed, restored, skipped: [{ id, file, reason }], failed: [{ id, file, reason }] }`，`id` 为模组 `path_hash`、`file` 为目标 DDS 模组内相对路径，不含绝对路径 | 同步回滚接口（大任务阻塞 HTTP、无进度 / 取消）；列表塞全部 entries（载荷线性膨胀）；不回滚互斥（并发改文件）；任意 id 拼目录（路径穿越）；拆单文件回滚端点（复杂化清单状态） | `crates/server/src/textures.rs`、`crates/server/src/lib.rs`、`crates/core/src/textures/manifest.rs`、`apps/desktop/src/lib/api.ts` |
| D6 | 回滚边界、指纹与幂等 | 逐条：① `mod_id` 查当前模组，不存在跳 `mod_missing`；官方跳 `not_allowed`（防御）。② `target_file` 须为 `Textures/` 下安全相对路径（无 `..` / 绝对路径 / 盘符 / 控制字符，各段与目标非符号链接），否则跳 `not_allowed`。③ `created`：目标不存在跳 `missing`（幂等）；SHA-256 不符跳 `modified`；匹配则删目标记 `removed`；绝不动 `source_file` 原始 PNG。④ `overwritten`：目标已等于 `previous_sha256` 跳 `already_restored`；否则目标存在须匹配 `sha256`（或目标缺失），且备份存在且哈希匹配 `previous_sha256`，用同目录临时文件 + rename 沿用 `publish_dds` 原子替换恢复记 `restored`；目标被改跳 `modified`；备份缺失 / 损坏记 `failed` `backup_missing`；IO 错 `io_error`。被删除 / 恢复的模组清除 `todds-converted` 标记。`failed` 为空且处理完则原子写 `rolled_back_at` 并删 `prior-*.bin`（保留 `manifest.json`）；有 `failed` 或取消保持未回滚、保留备份供重试。哈希 / IO 在 `spawn_blocking` 内 | 有 sha 就直接删（不查模组 / 路径 / 符号链接，可被伪造或穿越利用）；覆盖后直接删（原 DDS 丢失）；指纹不符仍删 / 恢复（破坏用户修改）；`modified` 当失败（清单永久无法关闭，安全跳过应可关闭）；失败也写 `rolled_back_at`（不可重试）；删 PNG / Textures 目录 | `crates/core/src/textures/manifest.rs`、`crates/server/src/textures.rs`、`crates/server/src/state.rs`、`crates/server/tests/api_e2e.rs` |
| D7 | 前端入口与交互 | ① `TextureConvertDialog.svelte` 加「最大边长」下拉（不缩放 / 2048 / 1024 / 512）：`todds` 时禁用并提示，切到 todds 重置为 `null`；`rust` 时可用，提交带 `options.max_edge`。② `ModsPage.svelte`「更多」工具菜单新增「纹理与显存」入口，新增 `TextureManagerDialog.svelte`：上半区调估算端点，显示总显存（MiB / GiB，标注「估算」）、逐模组排行、口径说明（仅活动非官方、同名 DDS 优先、`宽×高×bpp×1.33`、跳过数、非承诺）、刷新 / 重试；下半区调清单列表，展开懒加载详情（来源 PNG / 目标 DDS 相对路径、模式、大小），未回滚项提供「回滚」并经 `ConfirmDialog` 二次确认后调 `POST /api/textures/rollback`，toast 并刷新估算与清单，只读模式禁用回滚。任务栏 `texture_rollback` 显示「回滚纹理」。③ `types.ts` 增加 `TextureMaxEdge`、估算 / 清单 / 回滚类型（`TextureRollbackDetail` 并入 `TaskDetail`），`TextureConvertOptions.max_edge`；`api.ts` 增加 `getTextureEstimate`、`listTextureManifests`、`getTextureManifest`、`rollbackTextureManifest`；`mockApi.ts` 同形（示例清单含 created / overwritten，回滚置 `rolled_back_at`）；`zh.ts` / `en.ts` 同步 key | 多个顶栏按钮（拥挤）；估算放列表行或主界面常驻（开销 / 噪声）；打开即加载全部 entries（大载荷）；回滚无确认直接删（风险）；todds 禁用项保留旧值静默发送（400 体验差）；新增设置字段（超需求且需 schema 迁移） | `apps/desktop/src/components/tools/TextureConvertDialog.svelte`、`apps/desktop/src/components/tools/TextureManagerDialog.svelte`、`apps/desktop/src/components/pages/ModsPage.svelte`、`apps/desktop/src/lib/{types,api}.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/lib/i18n/{zh,en}.ts` |
| D8 | 规格、测试与文档同步 | 同步 `S0010`（主契约，≤ 16 KB）、`S0002`（`backups/textures/` 目录）、`S0006` / `S0007`（新增端点 / 前端入口，当前逼近 32 KB，同轮压缩旧表述）、`docs/user-guide.md`（玩家视角说明缩放 / 估算口径 / 回滚）、`docs/roadmap.md` §6 状态。测试覆盖 core / integrations / server E2E / 前端与 `make ui` | 只改代码不更新规格；放宽或删除文档大小校验（H15）；把详细契约塞进已满的 S0006 / S0007（应写 S0010 并在大文件留短引用）；mock 空估算 / 空清单（`?mock=1` 走不通） | `docs/specs/0010-image-to-dds.md`、`docs/specs/0002-data-layout-and-settings.md`、`docs/specs/0006-http-api.md`、`docs/specs/0007-http-api-integrations.md`、`docs/user-guide.md`、`docs/roadmap.md` |

## 不变量

- **I1 缩放**：`max_edge` 只接受 `null` / 2048 / 1024 / 512；`todds` 携带非空值必 400 且不建任务不写盘；只缩不放，源长边 ≤ 上限输出尺寸不变，超过时长边严格等于上限、另一边按比例四舍五入且 ≥ 1；源 PNG 内容与 mtime 不改。
- **I2 mipmap 与顺序**：缩放先于翻转 / 补齐 / `Auto` alpha 判定 / 编码；`mipmaps = true` 从最终底图生成到 1x1 完整链，false 仅 1 级；尺寸确定性跨平台。
- **I3 清单完整**：`texture_convert` 每个成功写回文件在对应清单有且仅有一条 entry（`mod_id`、`source_file`、`target_file`、`sha256`、`size`、`width`、`height`、`mode` 与清单级 `created_at` / `source` / `backend` / `format` / `max_edge`）；跳过 / 失败不入清单；只存相对路径；`POST /api/todds/run` 与启动前钩子不写清单。
- **I4 回滚安全**：只处理当前仍存在的非官方模组的 `Textures/` 下安全相对路径且非符号链接普通文件；`created` 仅指纹匹配才删；`overwritten` 仅当前匹配输出指纹（或缺失）且备份哈希匹配 `previous_sha256` 才恢复；不符跳 `modified` 不删不改；绝不删改 PNG；失败 / 取消不写 `rolled_back_at`，已回滚清单再回滚 409。
- **I5 估算只读**：只读文件头，不写盘不解码整图不联网；只统计活动有效非官方模组的 `Textures/` 内 `.dds` / `.png`，同名 DDS 优先；单贴图 `ceil(w*h*bpp*1.33/8)`，未知 / 损坏只计 `skipped_count`；响应 / 错误不含路径；界面始终标注「估算」；只读模式可用。
- **I6 互斥与隐私**：`todds` / `texture_convert` / `texture_rollback` 未终态时互斥（409）；回滚可取消且部分完成可幂等重试；新响应 / 错误 / 任务消息 / `detail` 只含 `path_hash`、固定错误码、模组内相对路径，无绝对路径 / 凭据 / 正文（H12）；无网络 / 无 TODDS 时 rust 缩放、估算、清单、回滚仍可用（H19）。
- **I7 原子与旧数据**：清单、备份、回滚恢复沿用 `crates/core/src/fs.rs` 原子写 / 同目录临时文件 + rename（H9）；不改 `settings.json`、`ModsConfig.xml`、`aux.db`、`todds-converted.json` schema，旧文件只读兼容（H10）；`backups/textures/` 仅本功能写入，不清理其他备份。

## 接口形状

```json
// POST /api/textures/convert（既有 options 增加 max_edge）
{ "ids": ["<path_hash>"], "options": { "backend": "rust", "format": "auto", "mipmaps": true, "fix_size": true, "overwrite": "skip", "max_edge": 1024 } }

// GET /api/textures/estimate
{ "total_bytes": 123456789, "texture_count": 420, "skipped_count": 3,
  "items": [{ "id": "<path_hash>", "name": "Example Mod", "bytes": 100000000, "texture_count": 120 }] }

// GET /api/textures/manifests
{ "items": [{ "id": "m-1766000000-task-000012", "created_at": 1766000000, "source": "texture_convert", "backend": "rust", "format": "auto", "max_edge": 1024, "file_count": 12, "total_bytes": 3456789, "rolled_back_at": null }] }

// GET /api/textures/manifests/{id}
{ "id": "m-1766000000-task-000012", "created_at": 1766000000, "source": "texture_convert", "backend": "rust", "format": "auto", "max_edge": 1024, "rolled_back_at": null,
  "entries": [{ "mod_id": "<path_hash>", "source_file": "Textures/Things/Wall.png", "target_file": "Textures/Things/Wall.dds", "sha256": "<64 hex>", "size": 123456, "width": 1024, "height": 1024, "mode": "created" }] }

// POST /api/textures/rollback
{ "id": "m-1766000000-task-000012" }
```

`texture_rollback` 终态 `detail = { removed, restored, skipped: [{ id, file, reason }], failed: [{ id, file, reason }] }`；`skipped.reason` 为 `mod_missing` / `not_allowed` / `modified` / `missing` / `already_restored`，`failed.reason` 为 `backup_missing` / `io_error`；`failed` 为空为 `succeeded`，非空为 `failed`，取消为 `cancelled`。错误码沿用 `invalid_request` / `not_found` / `conflict`，消息固定中文且不回显路径 / 文件名。

## 实现方案

- `crates/core/src/textures/mod.rs`：`TextureMaxEdge`、`TextureConvertOptions.max_edge` 解析校验；规划规则不变（只收 `Textures/` PNG，跳过官方 / 符号链接）。`manifest.rs`：清单模型、`schema_version = 1` 加载 / 保存（损坏文件按空历史降级）、`manifest_id` 校验 / 生成、相对路径安全校验、SHA-256 文件哈希（`sha2 = "0.10"` 已于 `riman-integrations` 使用，锁文件无新包，纯 Rust）。`estimate.rs`：PNG IHDR / DDS 头解析、bpp 映射、公式与按模组汇总，纯函数。server 只做装配、路径拼接、备份 / 恢复与协议（H4 / H5）。
- `crates/integrations/src/texture_encode.rs`：`RustEncodeOptions` / 编码函数接收 `max_edge`；`scaled_dimensions` 纯函数；解码后执行面积缩放，再 `flip_and_pad`、`resolve_format`、mipmap 与编码；回传 `EncodedDdsInfo` 已有尺寸 / 格式 / mip 数。
- `crates/server/src/textures.rs`：`POST /api/textures/convert` 解析 `max_edge` 并拒绝 todds 组合；任务维护清单目录与原子保存，写回前覆盖备份、写回后追加 entry，结束 / 失败 / 取消保存（无成功条目不保留清单目录）。新增 `GET /api/textures/estimate`（`spawn_blocking`，可 `rayon` 并行，只回 `id` / `name` / 数值）、`GET /api/textures/manifests`、`GET /api/textures/manifests/{id}`、`POST /api/textures/rollback`（`texture_rollback` 任务，`spawn_blocking` 逐条处理 / 取消检查点 / 写清单状态）；`crates/server/src/lib.rs` 注册路由；互斥组改为 `["todds", "texture_convert", "texture_rollback"]` 并在三处任务创建统一使用；`crates/core/src/paths.rs` 增加 `textures_backups_dir()`（`<root>/backups/textures`）。不改 TODDS 执行逻辑。
- 前端：`types.ts` / `api.ts` / `mockApi.ts` 按 D7 增加类型、方法与同形 mock；`TextureConvertDialog.svelte` 增加最大边长控件与重置逻辑；新增 `TextureManagerDialog.svelte` 从「更多」菜单进入，估算区含刷新 / 错误重试 / 口径说明，清单区含展开懒加载详情与确认回滚，全量新增 i18n；`TaskBar` 显示新任务类型；不新增设置字段。
- 兼容：省略 `max_edge` 行为不变；`backups/textures/` 为新目录；`full` 迁移随 `backups/` 复制，`config` 迁移不复制（S0002 注明）；旧数据只读兼容。

## 边界与例外

- 缩放：源长边 ≤ `max_edge` 不重采样；损坏 PNG 沿用 `encode_failed`；`fix_size` 补齐可能让短边略大于按比例值，长边仍等于 `max_edge`；不对 `About/Preview.png` 生效；`max_edge` 输出缓冲有界（≤ 上限加补齐），沿用现有 `png` 16384 边 / 64M 像素限制。
- 估算：其他扩展名忽略；PNG 截断 / 非法尺寸跳过；DDS 非法头、未知格式、`depth > 1` 或 cubemap 跳过；`u64` 饱和计算不 panic；官方 / DLC 不返回；无实例 / 无活动返回零。
- 清单：清单保存失败任务记 `failed`（不静默丢记录），已写文件无清单则不在回滚范围；坏 entry 列表加载忽略 / 回滚按 `not_allowed` 跳过，不 500；历史清单不自动删除，列表按时间倒序返回（实现可限制响应条数，不得误删磁盘历史）。
- 回滚：模组更新 / 卸载后按 `mod_missing` / `not_allowed` 跳过；用户改动目标按 `modified` 跳过；备份缺失 / 损坏记 `failed` `backup_missing` 且不动当前目标；取消后已完成条目生效，未处理条目下次靠幂等继续；只改 `Textures/`，不改 `ModsConfig.xml` / `aux.db` / 设置；`todds clean` 删掉目标后回滚按 `missing` 跳过；只读模式禁止转换与回滚，估算与清单只读可用。

## 测试清单

- **core**：`max_edge` 解析与三档校验；缩放尺寸（横 / 竖 / 方 / 不放大 / 最小 1）；清单 JSON round-trip、`schema_version`、坏 entry、`manifest_id` 校验（拒 `/`、`..`、大写、超长）；相对路径安全（`..`、绝对路径、盘符、反斜杠、控制字符）；SHA-256 向量；PNG IHDR / 截断；DDS 头（DXT1 4、DXT5 8、DX10 BC7 8、RGBA8 32、未知跳过）；公式 `ceil(w*h*bpp*133/800)` 与同名 DDS 优先。
- **integrations**：`scaled_dimensions`；面积缩放像素断言（2x2 棋盘到 1x1、预乘透明边缘无黑边、非整数比例、长边等于上限、小于上限不采样）；`max_edge + mipmaps` mip 0 尺寸与完整链；`fix_size`；BC1 / BC7 / Auto 组合。
- **HTTP E2E**（`crates/server/tests/api_e2e.rs`）：rust 2048x1024 缩到 1024x512 并写清单（sha256 / 尺寸 / 模式 / 时间 / 后端 / `max_edge`，源 PNG 字节与 mtime 不变）；todds + `max_edge` 400 且无任务无清单；覆盖预置 DDS 备份并回滚恢复旧字节，新建目标回滚删除，PNG 始终保留；篡改指纹跳 `modified` 且文件保留；删模组 / 伪造路径 / 备份损坏；活动 / 非活动 / 官方混合 fixture 估算仅计活动非官方且响应无绝对路径 / 文件清单，只读模式估算 200；清单列表 / 详情 / 非法 id 400 / 未知 404 / 已回滚 409 / 只读 409 / 无 token 401 / 与 todds、convert 互斥；回滚清除 `todds-converted` 标记。
- **前端**：`api.test.ts` 四个新方法与路径编码、`runTextureConvert` 透传 `max_edge`；`mockApi.test.ts` 估算 / 清单列表详情 / 回滚置 `rolled_back_at` / 未知 404；新增纯辅助模块单测（字节格式化 / 清单状态）；i18n `zh` / `en` 新 key 完整；`make ui` 通过。
- **门禁与手动**：`make check`、`make ui`、`make doc-lint`、`make constraint-check`、`make adr-check`；`?mock=1` 打开「纹理与显存」查看估算 / 清单 / 详情 / 回滚；真实临时实例转换后回滚；760 / 1024 / 1440 三档无横向溢出。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 全部 F7：Rust 后端 `max_edge` 缩放与 mipmap 重生成；`GET /api/textures/estimate` 估算；`texture_convert` 清单落盘与列表 / 详情 / `POST /api/textures/rollback`（互斥任务、指纹安全回滚）；前端最大边长选项与「纹理与显存」弹窗；四层测试；S0010 / S0002 / S0006 / S0007 / 用户指南 / roadmap 同步 | 中：新增清单写盘与删除 / 恢复文件，靠哈希、相对路径白名单、仅 Rust 缩放、原子清单与回滚 E2E 收敛；S0002 / S0006 / S0007 接近大小上限需同轮压缩 |

## 后果

- **正向**：大贴图可缩到 2048 / 1024 / 512 并重生成 mipmap 降显存；活动模组估算与逐模组排行定位贴图大户；清单记录生成文件 / 原文件 / 时间 / 来源，按指纹安全回滚且保留 PNG；覆盖旧 DDS 先备份可恢复，失败 / 取消可幂等重试。
- **负向**：`backups/textures/` 随历史占用根目录空间（覆盖额外保存旧 DDS），清单不自动清理；打开估算弹窗需遍历活动模组 `Textures/` 文件头，大库有扫描耗时；缩放增加一次 RGBA 重采样 CPU / 临时内存；外部 TODDS optimize / clean / 启动前钩子不在清单与回滚范围，用户需知边界。
- **风险与缓解**：误删用户替换的 DDS——SHA-256 不符跳过并记 `modified`；伪造 / 损坏清单——模组重定位 + 官方拒绝 + 相对路径 / 符号链接校验；清单与磁盘不一致——每文件写回后原子保存、失败 / 取消保留已写记录；备份占空间——仅覆盖才备份且清单关闭后清理，界面展示条目 / 大小；估算误差——固定公式 + 「估算」与口径说明 + 未知计入跳过；`sha2` 进 core——复用现有锁包并核对 release 体积（H1）；大规格文件——契约以 S0010 为主并同轮压缩。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/textures/mod.rs`、`crates/core/src/textures/manifest.rs`、`crates/core/src/textures/estimate.rs`、`crates/integrations/src/texture_encode.rs`、`crates/server/src/textures.rs`、`apps/desktop/src/components/tools/TextureConvertDialog.svelte`、`apps/desktop/src/components/tools/TextureManagerDialog.svelte` | `crates/core/src/textures/`、`crates/integrations/src/texture_encode.rs`、`crates/server/tests/api_e2e.rs`、`apps/desktop/src/lib/` | `31f0327` |

> 状态只取「未开始 / 进行中 / 已落地 / 未采用」。标「已落地」的期必须有真实存在的代码与测试路径。

## 交接（会话结束更新）

- 当前阶段：Implemented（P0 已落地，`31f0327`）
- 已完成：ADR 0041 P0 全部内容——core `max_edge` 校验与清单 / 估算模块、Rust 后端面积平均缩放与 mipmap 重生成、`GET /api/textures/estimate`、转换清单落盘与列表 / 详情、`POST /api/textures/rollback` 互斥任务与指纹安全回滚、前端最大边长选项与「纹理与显存」弹窗、mock / i18n 与单测、服务端 E2E，以及 S0010 / S0002 / S0006 / S0007 / 用户指南 / roadmap 同步；`make check`、`make ui`、`make doc-lint`、`make constraint-check`、`make adr-check` 全通过
- 下一步：按用户指令继续后续 F8 / F9（ADR-F）或 F10 评估
- 已知坑：TODDS 无缩放，`todds + max_edge` 必须 400；缩放必须在翻转 / 补齐 / mipmap 之前；覆盖 DDS 前必须先备份（当前 `publish_dds` 直接移除旧目标）；回滚只删指纹匹配的本工具文件且不动 PNG；官方 / DLC 永不扫描写入；`sha2` 复用已有锁包但要核对 H1 包体；S0002 / S0006 / S0007 已逼近 32768 字节上限，新增契约以 S0010 为主并同轮压缩