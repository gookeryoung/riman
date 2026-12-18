# S0021 模组列表追加与分享清单

规格编号：S0021
来源代码：`crates/core/src/mods/share_list.rs`、`crates/core/src/mods/import.rs`、`crates/server/src/mods_io.rs`、`apps/desktop/src/lib/types.ts`、`apps/desktop/src/lib/api.ts`、`apps/desktop/src/lib/dev/mockApi.ts`、`apps/desktop/src/components/ModListIoDialog.svelte`
最后核对：2026-12-18
相关 ADR：ADR 0039（P0）
相关约束：H10、H12、H18、H19

本规格补充 S0006 的模组导入 / 导出端点与 S0007 的前端契约；与既有规格冲突时以本规格为准。P1 存档视图另见后续规格更新。

## 1. 导入模式

- `POST /api/mods/import` 的 JSON body：`{ "format": "modsconfig" | "save" | "share", "content": string, "mode"?: "replace" | "append" }`。
- `POST /api/mods/import/upload` 的查询参数：`format=modsconfig|save|share`，可选 `mode=replace|append`；原始字节上限 1 GiB，空 body `400`。
- `mode` 缺省为 `replace`，旧客户端不带 `mode` 的行为不变；非字符串、空字符串或其它取值一律 `400 invalid_request`。
- `replace`：按导入顺序匹配有效模组并替换内存激活列表（去重保序，语义与 ADR 0039 之前一致）。
- `append`：完整保留当前激活列表原有顺序；对每个导入条目按 packageId 不区分大小写匹配（`_steam` 后缀优先 SteamWorkshop 并回退去后缀），已激活项进 `already_active`，未激活且有效项按导入顺序去重追加到末尾；无效匹配进 `skipped`，未匹配进 `missing`；不改变现有激活项的相对顺序。
- 两种模式都只改内存，不写 `ModsConfig.xml`、不读写存档、不触发网络请求；仅当最终激活顺序变化时置 `changed=true` 并推送 `mods_changed`。

响应 `200 ModListImportResult`：

- `active` / `inactive`：`path_hash` 数组；`append` 时 `active` 为追加后的完整激活顺序，`inactive` 为其余已扫模组（扫描顺序）；`replace` 时 `active` 为匹配到的激活项。
- `missing` / `skipped`：去重保序的原始 packageId 字符串数组。
- `changed`：最终激活顺序与导入前不同。
- `mode`：`replace` 或 `append`。
- `appended`：`append` 新增的 `path_hash`（按导入顺序去重）；`replace` 恒为空数组。
- `already_active`：`append` 时已在激活列表中的 `path_hash`（按导入出现顺序去重）；`replace` 恒为空数组。
- `missing_items`：与 `missing` 一一对应的 `{ package_id, name, published_file_id }`；无名称 / 工坊编号时为 `null`。

## 2. 分享清单格式（`format=share`）

纯文本 UTF-8，首行 `# riman-share-list v1`。每个激活模组一行，`-` 开头，用竖线分隔三列：`name`、`packageId`、`workshop`；`workshop` 为 `https://steamcommunity.com/sharedfiles/filedetails/?id=<pfid>` 或 `-`。只导出带 packageId 的激活模组，保持当前激活顺序；名称为空时回落 packageId。名称中的反斜杠写为两个反斜杠、竖线写为反斜杠加竖线，换行 / 回车替换为空格。

解析规则（`format=share` 的 JSON 与 upload 共用）：

- 输入必须是有效 UTF-8；跳过 BOM、CRLF 差异、空行、`#` 开头注释与不符合三列格式的无效行。
- 列切分只认未转义的竖线；反斜杠转义下一字符（`\\` / `\|`）。
- `packageId` 去首尾空白、不区分大小写去重保序；空或含空白视为无效行。
- 第三列接受纯数字 id 或含 `steamcommunity.com` 与 `/sharedfiles/filedetails` 的工坊链接（取查询参数 `id` 的数字），其余写法按无工坊编号处理（`published_file_id=null`）。
- 解析后没有任何有效 packageId → `400 invalid_request`；错误消息不回显原文与路径。
- `modsconfig` / `save` 导入的 `missing_items` 中 `name` 与 `published_file_id` 恒为 `null`（不会联网补全）。

## 3. 导出与前端入口

- `GET /api/mods/export`：不传 `format` 或 `format=modsconfig` 时保持原契约（`200 { content }` 为 ModsConfig.xml 文本，写规范小写 packageId，优先保留实例文件其余字段，不改写磁盘）。`format=share` 返回 `200 { content }` 为上述分享清单文本；其它 `format` 返回 `400 invalid_request`。导出均不改写实例文件。
- `ModListIoDialog` 导入页：格式可选 ModsConfig.xml / `.rws` 存档 / 分享清单；选择文件按 `.xml` / `.rws` / `.txt` 自动切换格式，`.rws` 走原始字节上传，文本类读入文本框。导入方式可选「替换当前列表」/「追加到末尾」，提交时把 `mode` 传给 JSON / 上传接口。结果区按模式展示摘要，`append` 额外展示本次追加数与已在列表数，缺失项展示名称与 packageId。
- 缺失项带 `published_file_id` 时提供：打开工坊页新窗口链接、Steamworks「订阅」（`steamStatus.refreshIfNeeded()` 门控后经 `ConfirmDialog` 调 `POST /api/steam/subscribe`）、SteamCMD「下载」（`steam?.download` 为真时调 `POST /api/steam/download`，沿用 `integrations.steam.download.*` 提示）；缺失项批量订阅只对去重后的 pfid 发起。无 pfid 的缺失项只显示手动查找提示。离线、未编译 Steamworks、Steam 未运行或未就绪时按钮禁用并给出既有原因提示（H19）；订阅 / 下载不改激活列表。
- `ModListIoDialog` 导出页：可选 ModsConfig.xml / 分享清单；分享清单支持复制（剪贴板降级选中文本再复制）与浏览器下载 `riman-share-list.txt`（`text/plain;charset=utf-8`），不改变 ModsConfig.xml 的原生保存行为。
- 只读模式沿用既有口径：导入禁用；导出文本与打开工坊链接仍可用。前端类型 `ModListFormat`、`ModListImportMode`、`ModListExportFormat`、`ModListImportResult`、`ModListImportMissingItem` 定义在 `apps/desktop/src/lib/types.ts`；`api.ts` 与 `mockApi.ts` 同形实现，`api.importModList` / `importModListUpload` 仅在传入 `mode` 时附带参数，`exportModList("modsconfig")` / 不传参不带查询串。

## 4. 兼容与隐私

- 旧客户端不带 `mode` 仍等价于 `replace`，旧响应字段（`active` / `inactive` / `missing` / `skipped` / `changed`）类型与语义不变；新增字段只增不改。
- 响应、错误与分享清单均不包含绝对路径、日志正文或凭据（H12）；存档与实例文件在导入 / 导出过程中保持只读（H10）。