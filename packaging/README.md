# packaging：随包资产

本目录放**会被打进分发产物**的文件：安装器资产、便携版说明、许可与图标以外的随包文本。
终端用户会直接看到它们，所以这里的东西按产品文案的标准写，不按构建脚本的标准写。

| 路径 | 用途 | 谁使用 |
|---|---|---|
| `windows/portable/README.txt` | 便携 zip 里的使用说明（启动、数据目录、卸载、许可） | `scripts/package.mjs` 打进 `riman-<版本>-windows-<arch>-portable.zip` |
| `windows/steam_api64.dll` | Steamworks SDK 运行库（来自 `steamworks-sys 0.13.0` win64 redistributable，ADR 0024）；桌面壳通过 `tauri.windows.conf.json` 随 NSIS 安装到 exe 同目录，便携 zip 一并带上 | 链接了 `steamworks` 特性的 Windows 桌面构建与 Steamworks 一次性子进程 |

约定：

- **构建工具不放这里**：`scripts/` 才是工具目录；本目录只被读取与拷贝（`AGENTS.md` §4）。
- 便携 zip 里的 `LICENSE.txt` 由脚本从仓库根 `LICENSE.md` 拷入，不在这里保留副本，避免两份许可文本漂移。
- 改这里的文案等于改用户看到的东西：同步 `docs/development.md` 的打包章节，并在发布冒烟清单里核对。
- Windows 安装包的安装模式在 `apps/desktop/src-tauri/tauri.conf.json` 的 `bundle.windows.nsis.installMode`
  设为 `perMachine`（装到 `%ProgramFiles%\riman`，需管理员）。不能改回 Tauri 默认的 `currentUser`：
  安装目录与用户数据根分离；默认数据根为 `%USERPROFILE%\.riman`，旧根 `%USERPROFILE%\.rimsort-rs`
  与 Python 版目录 `%LOCALAPPDATA%\RimSort` 作为只读迁移来源（S0002 §1 / ADR 0014 / ADR 0033）。
- 便携版说明需同步数据根变化：默认 `~/.riman`（Windows `%USERPROFILE%\.riman`），首次启动检测到
  旧根（`%USERPROFILE%\.rimsort-rs` 或 `%LOCALAPPDATA%\RimSort`）时由向导确认迁移或全新开始；
  `RIMAN_HOME=<旧目录>` 可继续使用旧数据不迁移。