# ADR 0033: 项目更名为 riman

Status: Implemented
Date: 2026-12-18
Related: ADR 0014（用户数据根）、ADR 0006（GitHub 凭据）、ADR 0024（TODDS 托管安装）、ADR 0027（应用更新）、ADR 0030（实例归档）、ADR 0008（数据兼容）；S0001、S0002、S0011、S0013、S0015
相关约束：H14（仅变量名随更名更新，口径不变）

## 背景

本仓库是 Python 原版 RimSort 的 Rust + Tauri 2 重写工程。仓库目录（`F:\Dev\riman`）与 CNB 远端（`cnb.cool/gkzhou/riman`）已使用 `riman`，而代码、配置、环境变量、打包产物与文档仍大量使用 `RimSort` / `rimsort` / `RIMSORT_*`。继续沿用旧名有两个问题：

- 与 Python 原版 RimSort（`../RimSort`、`F:\StudyCodes\RimSort`）及其上游 GitHub 仓库 `RimSort/*` 同名，用户和贡献者无法区分「riman 的问题」与「Python 原版的问题」；
- 项目身份散落在 20 多种标识里（crate 名、CLI 二进制、桌面壳 productName、Tauri identifier、环境变量、HTTP 头、`window.__RIMAN__` 全局、默认数据根、TODDS 版本标记、keyring 服务名、实例归档清单、localStorage 键、打包产物名、安装目录、CI artifact），只改一半会造成半旧半新的不一致。

同时，Python 原版仍是行为基线（H7 / H10），其原仓库路径、平台数据目录、上游数据源仓库不能被「顺手」改名；已经发布的 v0.1.0 / v0.1.1 发布记录与 ADR 0001–0032 是历史证据，也不应改写。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 产品与包标识 | 品牌统一小写 `riman`；Rust crate 改为 `riman-core` / `riman-integrations` / `riman-server` / `riman-cli` / `riman-steamworks-ffi` / `riman-desktop`；CLI 二进制 `riman`，桌面壳可执行文件 `riman-desktop`（Windows `riman-desktop.exe`）；Tauri `productName = "riman"`、`identifier = "com.riman.desktop"`、窗口标题 `riman` | 与目录名、CNB 仓库名、命令行习惯一致；CLI `riman.exe` 与桌面壳 bin `riman-desktop.exe` 在 Windows 大小写不敏感下不撞名 | 保留 RimSort 兼容别名或双名（两套身份长期漂移）；首字母大写 `Riman`（与仓库与 CLI 命名不统一） | `Cargo.toml`、`crates/*/Cargo.toml`、`crates/cli/Cargo.toml`（`[[bin]] name = "riman"`）、`apps/desktop/src-tauri/Cargo.toml`、`tauri.conf.json`、`package.json` |
| D2 | 环境变量、协议与前端键 | 环境变量统一 `RIMAN_*`：`RIMAN_HOME`、`RIMAN_DEV`、`RIMAN_PORT`、`RIMAN_STEAM_API_KEY`、`RIMAN_STEAMCMD`、`RIMAN_TODDS`、`RIMAN_GITHUB_TOKEN`、`RIMAN_STEAMWORKS_RESULT`、`RIMAN_STEAMWORKS_WORKER`、`RIMAN_PLAYER_LOG`；脚本变量 `RIMAN_NODE`。HTTP 头 `X-Riman-Token`（小写 `x-riman-token`）；webview 注入全局 `window.__RIMAN__`；localStorage 键 `riman.theme` / `riman.settings.section` / `riman.log.bookmarks.v1` / `riman.log.auto_refresh` | 单一前缀便于文档与测试断言；HTTP 头 / window 全局是项目自己的协议，必须与产品名一致 | 旧 `RIMSORT_*` 保留回退（两套变量并存，优先级与排障口径变复杂；v0.x 更名窗口一次性切换，迁移靠数据根向导而非环境变量）；localStorage 读旧键（Tauri identifier 变化后 webview 存储本就分目录，收益低） | `crates/core/src/paths.rs`、`crates/server/src/token.rs`、`apps/desktop/src/lib/api.ts`、`runtime.ts`、`theme.svelte.ts`、`SettingsPage.svelte`、`logs.svelte.ts`、`scripts/make.sh` |
| D3 | 默认数据根与迁移来源 | 默认数据根改为 `<home>/.riman`（Windows `%USERPROFILE%\.riman`）；迁移暂存/锁为 `<home>/.riman.migrating` / `<home>/.riman.migrate.lock`。旧 Rust 默认根 `<home>/.rimsort-rs` 与 Python 版平台目录一起列入 `Paths::legacy_roots()` 作为只读迁移来源；不自动迁移、不修改、不删除旧根，显式 `RIMAN_HOME` / `RIMAN_DEV=1` / `--data-dir` 仍不做旧根探测 | 沿用 ADR 0014 的三态启动与只读复制模型；`.rimsort-rs` 是 0.1.x 用户的实际数据所在，必须可被首次启动探测并进入迁移向导，否则升级会像「数据全丢」 | 继续沿用 `.rimsort-rs`（默认根与新名不一致，长期误导）；启动时静默自动迁移（违反 ADR 0014 的不自动写盘与用户确认）；移动或删除旧根（违反 H10） | `crates/core/src/paths.rs`、`crates/core/src/migration.rs`、`apps/desktop/src/lib/i18n/*.ts`、`packaging/windows/portable/README.txt` |
| D4 | 持久状态只读兼容 | 除 D3 旧根外，三处旧标识在「新值不存在」时只读回退：TODDS 版本标记新写 `.riman-version`、读回退 `.rimsort-version`；系统凭据库服务名新用 `riman.github`、读回退 `rimsort.github`（明文迁移时检查两个服务，避免覆盖旧凭据）；实例归档清单新写 `riman-instance.json`、恢复可读 `rimsort-instance.json`。数据根内 `backups/rimsort_installation/` 是 Python 版共用布局名，保留不改；`settings.json`、数据库格式与 schema 不变 | 老用户升级后不应被要求重新配置 token、重新安装 TODDS 或无法恢复旧归档；新写入只写新名，避免继续扩散旧名 | 只认新名（升级即丢 keyring token / 托管 TODDS 被当作未安装 / 旧实例 ZIP 无法恢复）；把旧数据自动改名成新名（修改用户数据且破坏回退） | `crates/integrations/src/todds_install.rs`、`crates/integrations/src/secret.rs`、`crates/integrations/src/github/auth.rs`、`crates/server/src/instance_lifecycle.rs` |
| D5 | 外部引用与更新源边界 | 以下保持原名不改：Python 原版路径（`../RimSort`、`F:\StudyCodes\RimSort`）、Python 版平台数据目录（`%LOCALAPPDATA%\RimSort`、`$XDG_DATA_HOME/RimSort`、`~/.local/share/RimSort`、`~/Library/Application Support/RimSort`）、上游 GitHub 仓库与数据源（`github.com/RimSort/Community-Rules-Database`、`RimSort/Steam-Workshop-Database`、`RimSort/RimSort` 的 Rentry 模板图片 URL）。应用更新源仍沿用既有 GitHub release 仓库 `RimSort/RimSort`（riman 尚无同构 GitHub 发布仓）；HTTP User-Agent 改为 `riman/<版本> (+https://cnb.cool/gkzhou/riman)`；Rentry 报告署名改 `Created with riman` | 这些是外部事实或行为基线，改名会破坏数据源更新、外链与兼容；更新源切换需要单独方案，不能顺手把请求发到不存在的仓库 | 把上游仓库 / 数据 URL 批量替换为 `riman`（不存在的仓库，数据更新直接失效）；同时切更新源到 CNB（CNB Release 无同构 GitHub API，扩大改动面） | `crates/core/src/settings/mod.rs`、`crates/integrations/src/http.rs`、`crates/server/src/github.rs`、`crates/server/src/rentry.rs`、`crates/server/src/todds.rs` |
| D6 | 打包、安装与 CI | 产物名 `riman-<版本>-<os>-<arch>[-setup].<ext>`；Windows NSIS 仍 `perMachine` 装到 `%ProgramFiles%\riman`；便携说明启动 `riman-desktop.exe`；`release.yml` artifact `riman-<target>`；脚本临时目录 / 测试目录前缀 `riman-*`。已发布的 v0.1.0 / v0.1.1 产物名与历史冒烟记录不改，README 明示下一版本起改用新名 | 打包名与安装路径是用户可见项目身份；历史 tag 的资产名不可篡改 | 重命名已发布的历史产物或重打 tag（篡改发布历史）；保留旧安装目录（新装与旧装并排混淆） | `scripts/package.mjs`、`scripts/tests/*.mjs`、`.github/workflows/release.yml`、`packaging/README.md`、`README.md`、`docs/development.md` |
| D7 | 文档与历史记录 | 现行文档统一改 `riman`：`README.md`、`AGENTS.md`、`docs/CONSTRAINTS.md`（H14 只换变量名 `RIMAN_HOME`，口径不变）、`docs/development.md`、`docs/specs/0001–0017`、`docs/releases/README.md`、`docs/benchmarks/README.md`、`packaging/README.md`、`.agents/`、`.pi/`、`.ide/`、`Makefile` 注释。历史记录保留原样：ADR 0001–0032、`docs/releases/v0.1.0.md` / `v0.1.1.md`、`smoke-2026-*.md` 以及 `smoke-checklist.md` 已有记录行；本 ADR 为分界，明确旧名仅作为历史快照或 D4 / D5 兼容引用 | ADR 与发布记录是当时的决策与验收证据，改写会破坏可追溯性；现行文档必须与新代码一致 | 批量改写历史 ADR 与发布记录（篡改证据）；只改 README 不改 specs / AGENTS（规格与代码脱节，违反 H18） | `docs/`、`README.md`、`AGENTS.md`、`docs/specs/`、`docs/releases/`、`docs/adr/0033-rename-to-riman.md` |
| D8 | 用户可见文案 | 应用标题、迁移向导、Rentry 文案、错误提示中的产品名改 `riman`；明确指 Python 旧版的「旧版 RimSort」文案保留（Steam API Key 导入说明）；旧版设置导入逻辑随 D3 的 `legacy_roots()` 自然支持旧 `.rimsort-rs` 设置 | 用户需要知道「从哪个旧版导入」；旧版品牌名不是 riman | 把所有含 RimSort 的文案一律替换（「旧版 RimSort」变病句，且屏蔽真实旧版来源） | `apps/desktop/src/lib/i18n/zh.ts`、`en.ts`、`apps/desktop/src-tauri/src/main.rs`、`crates/core/src/error.rs`、`crates/server/src/api.rs` |

## 不变量

- **I1 项目身份只用 `riman`**：代码、配置、产物与现行文档不再新增 `rimsort*` 项目标识；仓库里残留的 `RimSort` / `rimsort` 仅允许出现在 D4 兼容常量、D5 外部引用与 D7 历史快照中。
- **I2 默认数据根是 `<home>/.riman`**：`RIMAN_HOME` 可覆盖；旧根 `~/.rimsort-rs` 与 Python 平台目录只作为只读迁移来源，不被自动迁移、移动或删除。
- **I3 持久状态新写新名、旧名只读兼容**：TODDS 版本标记、keyring 服务名、实例归档清单在新值不存在时必须能读旧值；新写入只写新名。
- **I4 外部上游不被重命名**：Python 原版路径 / 平台数据目录 / 上游 GitHub 仓库与数据源 URL 保持原样。
- **I5 旧 Rust 根进入迁移门禁**：默认根首次启动且 `.riman/settings.json` 不存在、`.rimsort-rs/settings.json` 存在时进入 `migration_required`；显式 `RIMAN_HOME` / `RIMAN_DEV=1` 不探测旧根。

## 方案

### 标识映射总表

| 类别 | 旧 | 新 |
|---|---|---|
| crate | `rimsort-core` / `rimsort-integrations` / `rimsort-server` / `rimsort-cli` / `rimsort-steamworks-ffi` / `rimsort-desktop` | `riman-*` |
| 二进制 | `rimsort`（CLI）、`rimsort-desktop`（桌面壳） | `riman`、`riman-desktop` |
| 环境变量 | `RIMSORT_*` | `RIMAN_*` |
| HTTP 头 | `X-RimSort-Token` / `x-rimsort-token` | `X-Riman-Token` / `x-riman-token` |
| webview 全局 | `window.__RIMSORT__` | `window.__RIMAN__` |
| Tauri | productName `RimSort`、identifier `com.rimsort.desktop` | `riman`、`com.riman.desktop` |
| 默认数据根 | `~/.rimsort-rs` | `~/.riman` |
| 迁移暂存 / 锁 | `~/.rimsort-rs.migrating` / `.migrate.lock` | `~/.riman.migrating` / `.migrate.lock` |
| TODDS 版本标记 | `.rimsort-version` | `.riman-version`（旧只读） |
| keyring 服务名 | `rimsort.github` | `riman.github`（旧只读） |
| 实例归档清单 | `rimsort-instance.json` | `riman-instance.json`（旧只读） |
| localStorage | `rimsort.*` | `riman.*` |
| 打包产物 | `RimSort-<ver>-...` | `riman-<ver>-...` |
| Windows 安装目录 | `%ProgramFiles%\RimSort` | `%ProgramFiles%\riman` |
| UA | `RimSort/<ver> (+https://github.com/RimSort/RimSort)` | `riman/<ver> (+https://cnb.cool/gkzhou/riman)` |
| 保留 | `backups/rimsort_installation/`、Python 原版路径与平台数据目录、`github.com/RimSort/*` 上游仓库与数据 URL、应用更新源 `RimSort/RimSort` | 不变 |

### 兼容与迁移

- 旧 Rust 0.1.x 用户升级：默认根 `.riman` 未初始化且 `.rimsort-rs/settings.json` 存在 → 启动三态进入 `migration_required`，桌面端向导或 `riman data migrate --from <旧根>` 复制并改写路径；旧根保持完整。`Paths::legacy_roots()` 同时保留 Python 平台目录。
- 回退：新根 `.riman` 内 `settings.json` 与数据库 schema 未变；回退到更名前旧版时设 `RIMSORT_HOME=<新根>`（或把新根复制到旧根），旧版即可读取新数据（见 `docs/releases/README.md` §3）。
- 环境变量不做旧名回退：升级后须改用 `RIMAN_*`；文档与脚本同步更新。旧 `RIMSORT_*` 不会被误读成新变量。
- 更名前 localStorage 偏好不回读（主题 / 设置分组 / 日志书签回到默认，影响低）。

### 边界与例外

- 应用更新源仍指向既有 GitHub 仓库 `RimSort/RimSort`；riman 的 GitHub 发布仓确定后另开 ADR / 变更切换。
- Rentry 模板图片仍引用上游仓库 URL（无新的托管地址，离线或上游删图会失效）。
- `backups/rimsort_installation/` 沿用旧名，保持与 Python 版数据布局可对照。
- 历史 ADR 0014 中的默认根 `~/.rimsort-rs`、`RIMSORT_HOME` 等名字由本 ADR 部分取代；其数据布局、只读迁移与不变量继续有效。
- 历史 ADR 0001–0032 与 v0.1.x 发布 / 冒烟记录不改写，文中旧名视为当时的产品名。

## 测试清单

- 领域单测：`crates/core/src/paths.rs`（默认根 `.riman`、`legacy_roots` 含 `.rimsort-rs` 与 Python 目录、迁移暂存 / 锁名）、`crates/core/src/migration.rs`（Windows 前缀大小写匹配）、`crates/integrations/src/todds_install.rs`（旧版本标记回退、新标记优先）、`crates/integrations/src/secret.rs` / `crates/integrations/src/github/auth.rs`（旧 keyring 回退与不覆盖）、`crates/server/src/instance_lifecycle.rs`（旧归档清单回退）。
- CLI E2E：`crates/cli/tests/cli_e2e.rs`（`CARGO_BIN_EXE_riman`、`RIMAN_HOME`）、`crates/cli/tests/data_e2e.rs`（迁移门禁与旧根探测）。
- HTTP / 集成 E2E：`crates/server/tests/api_e2e.rs`、`crates/integrations/tests/github_mock.rs`（`X-Riman-Token` 与更新源外部仓库）。
- 前端：`make ui`（类型检查 + 构建 + vitest），含 mock 数据根 `.riman`、i18n、`X-Riman-Token`。
- 手动验证：`make check-fast`、`make check`、`make ui`、`make dist DRY=1`；全仓 grep 复核残留旧名仅限 D4 / D5 / D7。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | 代码 / 配置 / 脚本 / 打包 / CI 更名与 D3 / D4 只读兼容、测试同步 | 中（默认数据根变动、持久状态兼容） |
| **P1** | 现行文档与规格书更新、ADR 与门禁验收、残留审计 | 低（文档量大，易漏） |

## 后果

- **正向**：项目身份与仓库 / 目录 / 命令行一致，不再与 Python 原版及上游 GitHub 组织混淆；旧用户数据、TODDS 托管、keyring token、实例归档在更名后可继续使用。
- **负向**：默认数据根与安装目录改名，用户升级会见到一次迁移向导；旧 `RIMSORT_*` 环境变量与部分 localStorage 偏好不再生效；应用更新源暂未跟随更名。
- **风险与缓解**：用户忽略迁移向导 → 旧根始终保留且向导为全屏门禁；旧归档 / 凭据读取回退有单测；文档历史与现行边界由本 ADR 明确。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/core/src/paths.rs`、`crates/integrations/src/todds_install.rs`、`crates/integrations/src/secret.rs`、`crates/server/src/instance_lifecycle.rs` | `crates/core/src/paths.rs`、`crates/integrations/src/todds_install.rs`、`crates/server/src/instance_lifecycle.rs` | 88d80d9 |
| P1 | 已落地 | `docs/adr/0033-rename-to-riman.md`、`docs/specs/0002-data-layout-and-settings.md`、`README.md`、`AGENTS.md` | `make doc-lint` | 88d80d9 |

## 交接（会话结束更新）

- 当前阶段：Implemented，P0 / P1 均已落地并通过门禁
- 已完成：全仓代码 / 配置 / 脚本 / 打包 / CI 更名；默认数据根切换与旧根迁移候选、TODDS 版本标记、keyring、实例归档清单的只读兼容；现行文档、规格书与 AGENTS / CONSTRAINTS 更新；`make check`、`make ui`、`cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml`、`make dist DRY=1` 均通过（2026-12-18）
- 下一步：决定是否更新 git remote 为 `cnb.cool/gkzhou/riman.git`、是否将应用更新源切到自有仓库、是否把 Rentry 外链图片迁到自有地址
- 已知坑：应用更新源仍为外部仓库 `RimSort/RimSort`；历史 ADR 0001–0032 与 v0.1.x 发布 / 冒烟记录保留旧名；旧 `RIMSORT_*` 环境变量不再识别（数据迁移走向导 / `riman data migrate`）
- 后续变更（2026-12-18）：Steam API Key 导入文案（`apps/desktop/src/lib/i18n/{zh,en}.ts`）去除旧品牌名，改称「旧版配置」；D8 中保留「旧版 RimSort」文案的口径不再适用，其余不变
- 后续变更（2026-12-18）：应用更新源切换为 CNB 自有仓库公开 Release 页（`cnb.cool/gkzhou/riman`），见 ADR 0034；D5 中「更新源沿用既有 GitHub release 仓库」与交接里「更新源仍为外部仓库」不再适用，其余不变