# ADR 0008: 数据目录与配置迁移——原地兼容、先备份、可回滚

Status: Implemented（2026-12-15，P0–P2 全部落地）
Date: 2026-12-15
Related: `docs/specs/0002-data-layout-and-settings.md`、ADR 0002、ADR 0004；Python 原版 `app/utils/app_info.py`、`app/models/settings.py`、`app/models/instance.py`

## 背景

Python 版用 `platformdirs` 决定数据目录，并在启动时创建全套子目录（`app/utils/app_info.py:117-161`）：

- Windows：`%LOCALAPPDATA%\RimSort`（`platformdirs` 的 `user_data_dir` 在 Windows 上是本地目录，不是漫游 `%APPDATA%`）
- Linux：`~/.local/share/RimSort`

目录内包含 `settings.json`、`dbs/`、`modlists/`、`themes/`、`backups/`、`browser/` 与 `instances/<名字>/`。
`settings.json` 有近百个字段（`app/models/settings.py`），其中 `instances` 字典保存每个实例的游戏目录、
配置目录、本地模组目录、SteamCMD 路径与启动参数。

迁移的第一原则：**用户不应该因为换版本而重新配置一遍**；第二原则：**任何自动迁移都必须可撤销**。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 目录名 | **已被 ADR 0014 取代**：默认根改为 `~/.rimsort-rs`（Windows `%USERPROFILE%\.rimsort-rs`），`RimSort` 旧目录仅作为只读迁移来源 | 用户要求统一可备份的用户根目录（ADR 0014）；旧目录继续只读保留，不破坏 Python 版数据（H10） | 沿用 `RimSort` 旧名：三平台路径分裂；自动迁移/改名旧目录：违反 H10 | `crates/core/src/paths.rs`、`docs/adr/0014-user-data-root.md` |
| D2 | 配置文件 | 仍为 `settings.json`；新增 `schema_version`（整数）；保留全部旧字段名 | 字段名是用户脚本与文档的引用锚点（S0002） | 改成 TOML / 数据库：破坏所有外部引用 | `crates/core/src/settings/mod.rs` |
| D3 | 读取策略 | 先备份 → 只读解析 → 补默认值 → 写回；未知字段原样保留 | 未知字段可能是旧版或未来版写的 | 严格 schema 校验：一次版本错位就无法启动 | `crates/core/src/settings/migrate.rs` |
| D4 | 备份 | 首次迁移前复制到 `backups/settings/settings-<ts>.json`，保留最近 10 份 | 可回滚（I2） | 只在内存里留副本：进程崩溃即丢 | `crates/core/src/settings/backup.rs` |
| D5 | 失败策略 | 迁移失败 → 不写回、以只读模式启动、顶部横幅提示「配置未能迁移，原因…」+ 打开备份目录 | 静默重置会毁掉用户配置 | 失败即重置为默认：不可接受 | `crates/server/src/routes/bootstrap.rs` |
| D6 | 并发 | 单实例锁（`instances.lock`）；检测到已有实例时提示并退出 | 两个进程同时写 `ModsConfig.xml` 会互相覆盖 | 无锁：用户双击两次就复现 | `crates/core/src/paths.rs` |
| D7 | 旧版共存 | **已被 ADR 0014 取代**：与 Python 版数据分叉（Rust 版只读写新根，迁移只读复制旧根，旧根留给 Python 版）；临时继续用旧根可设 `RIMSORT_HOME=<旧根>`，仍不允许两版同时运行 | 迁移需要只读保护旧根且 Rust 版 schema 需独立演进（ADR 0014 D7） | 继续共用目录双向同步：两端 schema 与字段互相覆盖 | `docs/development.md`、`docs/adr/0014-user-data-root.md` |
| D8 | 实例目录 | `instances/<名字>/` 结构与字段名不变；`instance_folder_override` 继续生效 | 已有实例可直接打开 | 换布局 + 迁移：收益为零 | `crates/core/src/instances/mod.rs` |
| D9 | 导出 / 导入 | 提供 `rimsort settings export <file>` 与 `import <file>`（JSON，含 schema_version） | 用户换机 / 排障需要 | 只靠手工复制：容易漏 dbs | `crates/cli/src/cmd/settings.rs` |
| D10 | Rust 独有的界面偏好 | 单独放数据根 `ui-prefs.json`（`theme` / `show_tags`）；不进 `settings.json` | Python 版保存设置时只写自己认识的字段，塞进 `settings.json` 的值会被旧版抹掉；`settings.json` 只留与 Python 逐字同名的字段 | 往 `settings.json` 追加 Rust 字段：两版交替运行丢值 | `crates/core/src/settings/ui_prefs.rs` |

## 不变量

- **I1 幂等**：同一份配置重复迁移，结果一致（第二次运行不产生新备份、不改内容）。
- **I2 可回滚**：迁移前必有备份，且备份能在不启动新版本的情况下手工还原。
- **I3 不删用户文件**：迁移只增不删；清理类操作必须显式触发并二次确认。
- **I4 未知字段存活**：保存后，原有未知字段仍在。

## 方案

### 目录布局（保持不变）

| 路径 | 内容 |
|---|---|
| `settings.json` | 全局设置（含 `instances` 字典） |
| `ui-prefs.json` | Rust 独有的界面偏好（`theme` / `show_tags`，D10；Python 版不读写） |
| `dbs/` | 元数据库与辅助库（见 S0004） |
| `modlists/` | 用户保存的模组列表 |
| `themes/` | 用户主题 |
| `backups/settings/` | 设置备份 |
| `backups/saves/` | 存档备份 |
| `backups/rimsort_installation/` | 安装目录备份 |
| `instances/<名字>/` | 实例工作区（SteamCMD 内容、临时文件） |
| `browser/` | 内置浏览器 profile（新版可能不再使用） |

### 迁移步骤

1. 解析 `RIMSORT_HOME`（若有）→ 否则按平台标准目录。
2. 若 `settings.json` 不存在：按默认值创建，`schema_version = 1`。
3. 若存在：读原文 → 备份 → 按 `schema_version` 依次执行迁移函数 → 合并未知字段 → 原子写回。
4. 迁移函数只做「补默认值 / 改形状」，不做破坏性删除；删除类变更必须走 ADR。
5. 失败：记录错误、保持只读、暴露 `GET /api/settings/health` 供 UI 展示。

### 字段映射（首版）

| 旧字段 | 新字段 | 处理 |
|---|---|---|
| 全部现有字段 | 同名保留 | 直接读取 |
| `steam_apikey` | 同名 | 保留明文（Steam key 非账号凭据），UI 掩码显示 |
| `github_token` | 同名 + keyring | 迁移到系统凭据库后置空（ADR 0006 D3） |
| 新增 | `schema_version` | 整数，首版为 1 |

### 兼容与迁移

- 与 Python 版共存：**ADR 0014 起改为数据分叉**——迁移只读复制旧目录并改写根内路径，之后 Rust 版只读写
  `~/.rimsort-rs`，Python 版继续用旧目录；D2–D6、D8–D10 的 `settings.json` 字段与 schema 兼容策略仍有效。
- 旧版回滚：停新版 → 删除或改名 `~/.rimsort-rs`（或设 `RIMSORT_HOME=<旧目录>`）→ 旧版或新版立即使用旧目录
  （旧目录未被修改）。

### 边界与例外

- 路径含非 ASCII：全程 `PathBuf`，不做字符串拼接。
- 只读介质 / 权限不足：进入只读模式，禁用写操作并提示。
- 配置里指向不存在的目录：保留字段，启动时标红但不重置。

## 测试清单

- 单测：默认值补齐、未知字段保留、幂等、`schema_version` 递增。
- 失败注入：只读目录、磁盘满、损坏 JSON → 断言不写回且错误可读。
- 兼容：用真实的 Python 版 `settings.json`（脱敏）跑迁移，再由 Python 版读回。
- 手动：备份目录生成、还原流程、单实例锁。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 路径解析、设置读写、备份、单实例锁 | 中 |
| **P1** | 迁移框架 + 字段映射 + 只读降级 | 中 |
| **P2** | export / import、健康检查端点 | 低 |

## 后果

- **正向**：老用户零配置升级；出问题能回退。
- **负向**：迁移框架本身需要长期维护；每次加字段都要考虑旧版本读取行为。
- **风险与缓解**：`instances` 字典的结构变更最容易出问题；P1 用真实多实例配置做样本，并保留原始 JSON 的逐字快照。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/paths.rs`、`crates/core/src/settings/mod.rs`、`crates/core/src/settings/backup.rs` | `crates/core/tests/settings_io.rs` | `e918eaf` |
| P1 | 已落地 | `crates/core/src/settings/migrate.rs`、`crates/core/src/instances/mod.rs` | `crates/core/tests/settings_migrate.rs` | `e918eaf` |
| P2 | 已落地 | `crates/cli/src/cmd/settings.rs`、`crates/server/src/state.rs`、`crates/server/src/api.rs` | `crates/cli/tests/settings_e2e.rs`、`crates/server/tests/api_e2e.rs` | `103fdc7` |

`GET /api/settings/health` 的载荷在 `AppState` 构造时定下（启动读一次），不实时读盘：既符合
「文件是真值、内存是快照」的口径，也避免健康检查本身触发迁移写盘。读取失败时端点仍返回
`200`，用 `status = "error"` + `read_only = true` + `reason` 表达，启动不被坏配置阻断。

> 勘误（2026-12-16，Windows 实机）：Python 版 `PlatformDirs(..., appauthor=False).user_data_dir`
> 在 Windows 上是 `%LOCALAPPDATA%\RimSort`，本文原稿与 S0002 写成 `%APPDATA%` 与事实不符。
> `crates/core/src/paths.rs` 的 Windows 默认根已改为 `LOCALAPPDATA`，否则 D1/D7「与旧版读同一目录」
> 落空（该机 `%LOCALAPPDATA%\RimSort` 里有 Python 版真实配置与 10 份模组列表，`%APPDATA%` 下空无一物）。
> 连带决定：Tauri NSIS 默认 `currentUser` 会装进 `$LOCALAPPDATA\RimSort`，与数据目录同名冲突，
> 安装模式改为 `perMachine`（`%ProgramFiles%\RimSort`，需管理员）；不想装安装包的用户用便携 zip。

`GET /api/settings` / `PATCH /api/settings`（2026-12-16 落地）按上表做字段映射：`locale ↔ language`
（`zh ↔ zh_CN`、`en ↔ en_US`，其他语言读作 `en`）、`show_startup_impact ↔ mod_list_startup_impact`，
`theme` / `show_tags` 写 `ui-prefs.json`（D10）；`PATCH` 改 `settings.json` 前经
`SettingsStore::save_with_backup` 备份，未知字段与键序不变（I4）；只读模式下 `PATCH` 回 `409 conflict`。

实例路径（2026-12-16 落地）走独立接口 `GET|PATCH /api/instance`、`POST /api/instance/autodetect`
（不混进 `PATCH /api/settings`）；启动时对空路径字段做平台自动探测并写回（只填空、写前备份、只读不写），
探测规则见 S0002 §4，端点口径见 S0006。

## 交接（会话结束更新）

- 当前阶段：P0 / P1 / P2 全部落地（P0/P1 `e918eaf`，P2 `103fdc7`）
- 已完成：目录解析与单实例锁（复用既有 `Paths`）、全字段模型、未知字段与键序保留、
  4 空格 JSON、原子写、10 份备份与保留策略、`schema_version` 0→1、旧版扁平字段 → `Default`
  实例、`run_args` 四种历史形态归一化、当前实例失效修复、只读降级、`settings export|import`、
  `GET /api/settings/health`、`GET|PATCH /api/settings`（2026-12-16：`ui-prefs.json` 存 `theme` /
  `show_tags`，改 `settings.json` 前备份；排序任务改读设置快照的 `sorting_algorithm`）、
  `GET|PATCH /api/instance` 与 `POST /api/instance/autodetect`（2026-12-16：实例路径独立接口，
  含启动自动探测写回）
- 下一步：收集 3 份真实 `settings.json`（单实例 / 多实例 / 自定义目录）做回归样本
- 已知坑：旧版顶层 `steamcmd_install_path` 是**父目录**语义（下面还有 `SteamCMD/`、`steam/`），
  不能直接当成实例目录，迁移只保留原字段并给实例补默认目录；类型不符的字段运行时用默认值、
  磁盘原值不动；Python 的 Steam 集成自愈会静默清空 `workshop_folder`，违反 I3，未移植（归 ADR 0005）