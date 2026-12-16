# 数据根迁移冒烟记录（ADR 0014，2026-12-16）

环境：Windows 本机；旧数据目录 `C:\Users\zhou\AppData\Local\RimSort`；当前默认根 `~/.rimsort-rs`
尚未创建。为不改动真实用户数据，冒烟把 `RIMSORT_HOME` 指向临时目录作为迁移目标，旧根只读使用。

## 输入规模

真实旧目录包含 `backups/saves` 约 22.5 GB、`instances` 约 1.6 GB、`dbs` 约 50 MB，
合计约 24 GB。`full` 模式会复制全部用户数据；本次实机冒烟改用 `config` 模式（约 53 MB），
`full` 模式由 `crates/core/tests/migration.rs` 与 `crates/cli/tests/data_e2e.rs` 覆盖。
在真实 24 GB 数据上执行 `full` 迁移的时间与磁盘占用未做实机测量。

## 冒烟步骤与结果

| 步骤 | 命令 | 结果 |
|---|---|---|
| 1. 计划（不写盘） | `rimsort data migrate --from <旧根> --mode config --dry-run` | 退出码 0；`files 124`、`bytes 52988492`；目标目录未创建 |
| 2. 执行迁移 | `RIMSORT_HOME=<临时目标> rimsort data migrate --from <旧根> --mode config --yes` | 退出码 0；目标根含 `settings.json`、`ui-prefs.json`、`migration.json`、`dbs/`、`modlists/`、`themes/`、`backups/`、`instances/`、`cache/`、`logs/` |
| 3. 状态与清单 | `rimsort data status` / `<目标>/migration.json` | `initialized true`、`migration_required false`、manifest 与输出一致 |
| 4. 路径改写 | 检查目标 `settings.json` | `current_instance_path`、`instances.Default.steamcmd_install_path`、`instances.原版1.6.steamcmd_install_path` 均已改写为临时目标；`external_*_file_path` 因来源为 `Configured URL` 按规则保持原值 |
| 5. 旧根只读 | 迁移前后对比全量文件（路径 / 大小 / mtime）与 `settings.json` SHA-256 | 完全一致，旧根未被创建、改写或删除任何条目 |
| 6. 二次迁移拒绝 | 再次 `rimsort data migrate --from <旧根> --mode config --yes` | 退出码 1；提示「目标数据目录已初始化，拒绝覆盖」 |
| 7. 回滚可用 | `RIMSORT_HOME=<旧根> rimsort version` 与 `rimsort settings export <临时文件>` | 退出码 0；旧根仍可被读取，导出 `schema_version 1`（7065 B）；前后旧根元数据快照仍一致 |

结论：`config` 模式实机冒烟通过；旧根只读、manifest / 路径改写、二次拒绝与回滚读取均符合 ADR 0014。