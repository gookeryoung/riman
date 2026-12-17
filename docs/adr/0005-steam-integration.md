# ADR 0005: Steam 集成——WebAPI 取元数据、SteamCMD 下内容、Steamworks 可选

Status: Implemented
Date: 2026-12-15
Related: `docs/specs/0002-data-layout-and-settings.md`、ADR 0004、ADR 0008；Python 原版 `app/utils/steam/webapi/wrapper.py`、`app/utils/steam/steamcmd/wrapper.py`、`app/utils/steam/steamworks/wrapper.py`、`app/utils/acf_utils.py`

## 背景

Python 版走三条通道：

1. **Steam WebAPI**（HTTP）：`IPublishedFileService/QueryFiles` 拉全量条目、`GetDetails` 批量取详情、`ISteamRemoteStorage/GetCollectionDetails` 展开合集（`webapi/wrapper.py:589`、`:517`、`:829`）；
2. **SteamCMD**（子进程）：下载 / 更新 workshop 内容到指定目录（`steamcmd/wrapper.py`）；
3. **Steamworks 原生库**（ctypes + 多进程）：`SteamworksPy` 取 DLC 依赖、拉起游戏、切换订阅（`steamworks/wrapper.py:237`、`:347`、`:380`）。

第三条是最脆弱的一环：Python 侧要按平台加载不同的 `.dll/.so/.dylib`，还要处理多进程初始化与回调线程。
迁移时如果照搬，会把 ABI、许可证与打包复杂度一起带进 Rust。

## 决策记录

| # | 议题 | 结论 | 依据 | 被否决项（及理由） | 代码落点 |
|---|---|---|---|---|---|
| D1 | 元数据主通道 | WebAPI over HTTPS（`reqwest` + rustls），端点与参数与 Python 版一致 | 无原生依赖，跨平台一致 | 网页抓取：Steam 页面结构变动即失效 | `crates/integrations/src/steam/webapi.rs` |
| D2 | 批量与限流 | `GetDetails` 每批 200 个 pfid；并发 ≤ 4；令牌桶 20 req/s；429/5xx 指数退避（1s 起，最多 3 次） | 避免被限流封 key；H19 | 无节制并发：实测会触发 429 并拖慢整体 | `crates/integrations/src/http/limit.rs` |
| D3 | 内容下载 | SteamCMD 子进程，参数与 Python 版一致：`+login anonymous +workshop_download_item 294100 <id> validate +quit` | 用户已装 SteamCMD 的场景可复用；匿名登录即可 | 自己实现 Steam CDN 下载：协议非公开，维护成本不可控 | `crates/integrations/src/steam/cmd.rs` |
| D4 | Steamworks | **默认不启用**；`feature = "steamworks"` 下才编译，用于 DLC 依赖与订阅切换；缺失时降级 | 去掉 ABI/打包硬依赖，先交付可用版本 | ① 照搬 SteamworksPy：许可证与 ABI 风险；② 完全放弃：DLC 依赖数据会缺一块（可由 WebAPI + 库补） | `crates/integrations/src/steam/steamworks.rs`、`crates/integrations/src/steam/client.rs` |
| D5 | ACF 解析 | 自实现 VDF 解析（嵌套键值 + 引号字符串），只读 `workshopitemsinstalled` 的 `timeupdated` 等字段 | `appworkshop_294100.acf` 提供「上次更新时间」，UI 需要 | 引入通用 VDF crate：只为 5 个字段增加依赖 | `crates/integrations/src/steam/acf.rs` |
| D6 | 游戏启动 | 用 `steam://rungameid/294100` 协议拉起，参数通过 `-quicktest` 等透传；不依赖 Steamworks | 系统已注册协议，跨平台可用 | 直接 exec 游戏二进制：会绕过 Steam DRM 与云存档 | `crates/integrations/src/steam/launch.rs` |
| D7 | 合集导入 | `GetCollectionDetails` 展开 children（含嵌套合集），转成 active mods 追加 | 复刻 `webapi/wrapper.py:123` | 只支持一层：真实合集常嵌套 | `crates/integrations/src/steam/collection.rs` |
| D8 | 缓存 | WebAPI 响应按 pfid 落 `cache/steam/`，带 `fetched_at`；离线时读缓存并标注「可能过期」 | H19：无网可用 | 纯内存缓存：重启即失效，离线体验差 | `crates/integrations/src/steam/cache.rs` |
| D9 | 密钥处理 | API key 从 `settings.json` 读取，只在请求头 / 查询参数中使用；不落日志、不回显到 UI（显示为掩码） | H12 | 存 keychain：Python 版是明文文件，迁移期强制换存储会阻断老用户 | `crates/integrations/src/steam/webapi.rs` |

## 不变量

- **I1 可降级**：没有 API key、没有网络、没有 SteamCMD 时，扫描 / 排序 / 手动规则全部可用，只失去「在线元数据与下载」。
- **I2 凭据不外泄**：日志、错误、崩溃报告、HTTP 响应里不出现 API key 原文（H12）。
- **I3 不半写**：下载先落临时目录，校验完成后再移入目标目录。
- **I4 不阻塞**：所有网络与子进程调用异步执行，进度经 SSE 推送。

## 方案

### 端口与数据流

| 场景 | 通道 | 失败回退 |
|---|---|---|
| 单模组详情 | WebAPI `GetDetails` | 本地 `About.xml` + 缓存 |
| 全量库构建 | WebAPI `QueryFiles` 分页 + `GetDetails` 分批 | 中止并保留已有库 |
| 合集导入 | `GetCollectionDetails` | 提示手动粘贴 pfid 列表 |
| 下载 / 更新 mod | SteamCMD | 提示用户在 Steam 客户端订阅 |
| 更新时间展示 | ACF 文件 | 隐藏该列 |
| 启动游戏 | `steam://` 协议 | 提示手动启动 |

### 请求策略

- 重试只针对网络错误与 429/5xx；4xx（除 429）不重试。
- 429 读取 `Retry-After`，无该头则指数退避。
- 单次任务总超时 10 分钟；用户可取消（`CancellationToken`）。

### 兼容与迁移

- 设置字段名不变（`steam_apikey` 等），旧 `settings.json` 直接可用。
- 不迁移 Steam 登录态：Rust 版不读 Steam 客户端凭据。

### 边界与例外

- 同一 pfid 同时存在 Workshop 与本地副本：来源优先级在列表构建阶段处理（S0002）。
- Workshop 条目被作者下架（`unpublished=true`）：标记但不删除本地文件。
- SteamCMD 路径为空：隐藏下载入口，只保留「打开 Steam 客户端」提示。

## 测试清单

- 单测：限流器、退避序列、VDF 解析（嵌套 / 转义引号 / 空值）、合集展开（含嵌套）。
- 离线契约：`webapi` 客户端用 mock server（`wiremock`）覆盖 200 / 429 / 500 / 超时。
- 缓存：命中、过期、损坏缓存文件。
- P2 降级契约：默认关闭、未初始化、非法 pfid、DLC 依赖不伪造空表。
- 手动：真实 key 跑一次 `rimsort build-db --limit 50`，核对库条目字段；启用 `--features steamworks` 后在 Steam 客户端里验证订阅 / 取消订阅 / 重订阅与 DLC 依赖结果。

## 分期

| 期 | 内容 | 风险 |
|---|---|---|
| **P0** | WebAPI 客户端 + 限流 + 缓存 + ACF 解析 | 中 |
| **P1** | SteamCMD 下载与进度、合集导入 | 中 |
| **P2** | 可选 Steamworks（DLC 依赖、订阅切换） | 高（ABI / 打包） |

## 后果

- **正向**：去掉 Python 原生库依赖；无密钥也能完成核心工作。
- **负向**：订阅切换能力晚于 Python 版，P2 前用户需在 Steam 客户端操作。
- **风险与缓解**：SteamCMD 输出格式无版本契约；解析用「关键字 + 正则」并在格式变化时降级为「仅显示原始输出」。

## 落地状态（随实现更新）

| 期 | 状态 | 代码落点 | 测试 | 提交 |
|---|---|---|---|---|
| P0 | 已落地 | `crates/integrations/src/steam/webapi.rs`、`crates/integrations/src/http/client.rs`、`crates/integrations/src/http/limit.rs`、`crates/integrations/src/steam/cache.rs`、`crates/integrations/src/steam/acf.rs` | `crates/integrations/tests/webapi_mock.rs` | `e918eaf`、`6619624` |
| P1 | 已落地 | `crates/integrations/src/steam/cmd.rs`、`crates/integrations/src/steam/collection.rs`、`crates/integrations/src/steam/launch.rs`、`crates/integrations/src/steam/client.rs` | `crates/integrations/tests/steamcmd_parse.rs` | `e918eaf`、`6619624` |
| P2 | 已落地 | `crates/integrations/src/steam/steamworks.rs`、`crates/integrations/src/steam/client.rs`、`crates/steamworks-ffi/src/lib.rs` | `crates/integrations/tests/steamworks.rs` | `670566e`、`a4fcb3d` |
| 建库接线 | 已落地 | `crates/core/src/db/builder.rs`、`crates/server/src/db_build.rs`、`crates/cli/src/cmd/build_db.rs` | `crates/core/src/db/builder.rs`（单测）、`crates/cli/tests/build_db_e2e.rs`、`crates/server/tests/api_e2e.rs` | `061beb2` |
| 下载 / 合集 HTTP 面 | 已落地 | `crates/server/src/steam.rs`、`crates/server/src/state.rs`、`crates/cli/src/main.rs`、`apps/desktop/src-tauri/src/main.rs` | `crates/server/tests/api_e2e.rs`（Steam 6 例）、`crates/server/src/steam.rs`（单测）、`crates/cli/tests/cli_e2e.rs` | `25df476` |

## 交接（会话结束更新）

- 当前阶段：P0 / P1 / P2 已落地（P0/P1 `e918eaf`、`6619624`；P2 `670566e`、`a4fcb3d`）。P2 的订阅 / 取消订阅 / 重订阅、DLC 安装态查询、`GetAppDependencies` 软依赖查询都已接通；默认发行仍关闭 Steamworks（D4；Windows 桌面发行包自 ADR 0024 D7 起默认启用）。P1 的 SteamCMD 下载与合集导入已接通 server HTTP / CLI / 桌面环境变量注入（`25df476`）。
- 已完成：WebAPI（QueryFiles / GetDetails / GetCollectionDetails）、令牌桶与退避、按 pfid 的缓存、ACF/VDF、SteamCMD 下载与 staging 落盘、嵌套合集展开、`steam://` 启动、建库编排（`QueryFiles` 分页发现 → `GetDetails` 分批 → 缺失子项补拉 → 可选 Steamworks DLC 依赖，`061beb2`）与 CLI `build-db`、server `/api/dbs/update` 全量发现；`GET /api/steam/status`、`POST /api/steam/download`（kind=download 任务、取消 / 同类任务互斥）、`POST /api/steam/collections/import`（展开嵌套合集、已装成员追加到内存激活列表并推 `mods_changed`）、`rimsort serve --steamcmd` 与 `RIMSORT_STEAMCMD`（桌面壳读同一变量）
- 真实冒烟（2026-12-16）：本机 SteamCMD + 公开条目 HugsLib（`818773962`）下载 `succeeded`，落盘含 `About/About.xml`（packageId `UnlimitedHugs.HugsLib`）；首次旧版自更新耗时且输出只有 `Output`，更新后重新启动登录并下载正常。
- P2 的 H6 例外：`GetAppDependencies` 没有 `steamworks 0.13` 安全绑定，新增 `crates/steamworks-ffi` 只封装这一个调用；该 crate 排除出 workspace、只在 `--features steamworks` 时编译，`unsafe_code = "allow"` 仅限此 crate。安全边界：`SteamAPI_SteamUGC_v021()` 判空后再用；回调结构体用 `read_unaligned` 按值复制；不保存任何原生指针；回调句柄在等待期间保持存活。
- P2 打包限制：启用 `feature = "steamworks"` 的发行包仍需把 `steam_api64.dll`（Windows，约 310 KB）放到 exe 旁并遵守 Steamworks SDK 许可；`scripts/package.mjs` 尚未接入这一步。默认发行不启用该 feature，因此 H1 体积不受影响。（ADR 0024 D7 修订：Windows 桌面壳改为默认编译并已把 DLL 纳入构建脚本、NSIS 资源与便携 zip；Linux / macOS 仍默认不启用。）
- 下一步：合集导入使用真实 `steam_apikey` 做一次在线冒烟（本轮仅有本地 stub E2E）；若要发布启用 Steamworks 的变体，再把 DLL 纳入打包与许可声明。
- 已知坑：`GetCollectionDetails` 子项只有 `filetype=2` 才是合集；SteamCMD 输出没有版本契约，解析认不出时降级为原始输出；首次自更新阶段输出全归 `Output`，任务停在 `progress=1`「准备下载 N 个条目」；Windows 旧版自更新曾报重命名 `crashhandler.dll` error 5 并还原，重建新 exe 后再跑成功；默认构建未编译 steamworks 时 `build-db` 的 DLC 依赖跳过并记 warning，启用该特性后 `app_dependencies` 顺序阻塞查询，全量 3 万条很慢，后续再并行 / 只查新增；合集导入只改内存激活列表，需再调 `/api/sort/apply` 才落盘；下载目录 `steamcmd_install_path` 必须是绝对路径（空值回落实例目录）；SteamCMD 可执行文件来自 `--steamcmd` / `RIMSORT_STEAMCMD`，不写 `settings.json`，status 不回显路径或 key