# S0015 实例生命周期与受管归档

规格编号：S0015
来源代码：`crates/server/src/instance_lifecycle.rs`、`crates/server/src/lib.rs`、`apps/desktop/src/components/InstancesSettingsSection.svelte`、`apps/desktop/src/lib/api.ts`
最后核对：2026-12-17（ADR 0030 P0）
相关 ADR：ADR 0030、ADR 0011、ADR 0008
相关约束：H7、H10、H12、H14、H15、H18、H19

## 1. HTTP 端点

写操作均为受保护 JSON 端点，返回 `202 + { task_id }`，任务 kind=`instance`，不自动切换当前实例；
设置只读或存在未终态任务（`sort` / `apply` / `launch` / `git-install` / `zip-install` / `github-mod` / `instance`）时直接 `409`。

| 端点 | 请求体 | 成功 detail / 说明 |
|---|---|---|
| `POST /api/instances` | `{ name, clone_from?, copy_local_mods?, copy_workshop? }` | `{ action: "create" 或 "clone", name }`；无 `clone_from` 创建空白实例到 `<数据根>/instances/<name>/{InstanceData/Config, Mods}`；有 `clone_from` 克隆源实例配置到新工作区 `InstanceData/Config`，`local_folder` 指向新工作区 `Mods`，`copy_local_mods` 默认 `true` 复制源本地模组，`copy_workshop` 默认 `false`（关闭时沿用源实例 workshop 路径，开启时复制到新工作区 `Workshop`）；`game_folder` 继承源值，`steamcmd_install_path` 按新名重算，`instance_folder_override` 清空；不复制游戏安装目录 |
| `POST /api/instances/{name}/backup` | 无 | `{ action: "backup", name, file }`；写 `<数据根>/backups/instances/<name>-<UTC YYYYMMDD-HHMMSS>.zip`，重名追加 `-2` 等后缀；`file` 仅为文件名 |
| `POST /api/instances/restore` | `{ archive, name?, overwrite? }` | `{ action: "restore", name, cleared_paths }`；`archive` 必须是受管备份目录纯文件名或绝对 `.zip` 路径；目标存在须 `overwrite: true` 且先写 `<name>-pre-restore-<UTC 时间戳>.zip`，再以目录 rename 替换；覆盖当前实例 `409` |
| `DELETE /api/instances/{name}` | 无 | `{ action: "delete", name }`；删除受管工作区与 `settings.instances` 条目；`Default` 与当前实例拒绝 |

只读 / 互斥检查在请求级同步返回 `409`；请求体只接受白名单字段，未知字段 `400`。

## 2. 校验与保护规则

- 实例名：trim 后非空、≤ 64 字符，拒绝 `.` / `..`、`/` `\`、`: * ? " < > |`、控制字符与保留名 `Default`（大小写不敏感）；`clone_from` 允许 `Default`，源不存在 `404`，目标重名（大小写不敏感）`409`。
- 备份 / 删除：实例不存在 `404`；删除 `Default` 返回 `400 invalid_request`，删除当前实例 `409`。
- 恢复：`archive` 必须为 `.zip`，且为受管备份目录纯文件名或绝对路径，文件不存在 `400 invalid_request`；目标存在且 `overwrite` 非 `true` 返回 `409`；覆盖当前实例 `409`。
- 仅操作 `<数据根>/instances/<name>` 与受管备份目录；绝不删除 `game_folder` / `config_folder` / `local_folder` / `workshop_folder` 指向的外部目录。工作区先改名（`.replace-<task_id>` / `.deleting-<task_id>`）再走 `SettingsStore::save_with_backup`，失败回滚目录名；新建保存设置失败也回滚删除新目录。

## 3. 归档格式与安全上限

- ZIP 根含 `rimsort-instance.json`（`{ "schema_version": 1, "name": string, "instance": object }`，`instance` 为现有实例模型字段）与 `workspace/`（实例工作区内容）；跳过符号链接 / 非普通文件。
- 备份任务使用 64 KiB 块复制、写入并响应取消；条目 / 字节上限 200000 / 8 GiB。恢复经 `rimsort_integrations::archive::extract_zip_strict` 解压到 `<数据根>/instances/.restore-<task_id>/extracted`，拒绝越界路径、符号链接、设备文件与超限归档。
- 恢复校验 manifest 的 `schema_version = 1`、`name` 合法、`instance` 为对象；`Instance::from_map` 恢复元数据后强制改写 `name`、清空 `instance_folder_override`，把前缀为旧工作区 `<数据根>/instances/<manifest_name>` 的 `config_folder` / `local_folder` / `workshop_folder` / `steamcmd_install_path` 改写到新目标目录；`game_folder` / `config_folder` / `local_folder` / `workshop_folder` 不存在则清空并统计 `cleared_paths`。
- 失败任务 detail `{ action, code }`，错误码取 `instance.invalid_name` / `instance.conflict` / `instance.not_found` / `instance.invalid_archive` / `instance.io` / `instance.cancelled`；所有响应、任务 message / detail 不含绝对路径（H12）。

## 4. 前端「实例管理」分组

- 设置页 `instances` 分组（`InstancesSettingsSection.svelte`）显示实例列表与当前 / Default 标记，提供克隆、备份、删除、新建空白 / 克隆、恢复入口；只读时写按钮禁用，Default 与当前实例删除按钮禁用。
- 操作前 `window.confirm`；提交后按现有 400ms 轮询 `listTasks()` 至终态，成功刷新实例列表并在底部状态栏显示任务 message（备份预填文件名、恢复汇总清空路径数），失败显示固定错误消息。
- API 客户端新增 `createInstance` / `backupInstance` / `restoreInstance` / `deleteInstance`，返回 `TaskRef`；路径参数用 `encodeURIComponent`；mock 提供同等校验与任务结果。