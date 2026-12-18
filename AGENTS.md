# AGENTS.md — riman (Rust + Tauri) 仓库工作规则

本文件约束本仓库全部 agent 与开发者。优先级（高 → 低）：平台与系统安全规则 > 用户当轮明确指令 > 本文件 > 个人偏好与全局 agent 配置。

| 想知道 | 读哪里 |
| --- | --- |
| 硬约束完整口径（`H#`） | `docs/CONSTRAINTS.md` |
| 某个决策为什么这么定、否决了什么 | `docs/adr/README.md`、`docs/adr/NNNN-*.md` |
| 当前格式 / 矩阵 / 阈值 | `docs/specs/`（按 `S` 编号检索） |
| 角色操作卡 | `.agents/skills/{plan,implement,review,env,release}/SKILL.md` |
| 架构全貌 | `docs/specs/0001-architecture.md` |
| 开发环境与命令 | `docs/development.md` |
| 安装与使用（面向玩家） | `README.md`、`docs/user-guide.md` |
| 迁移路线与验收 | `docs/specs/0005-migration-roadmap.md` |

同一规则只在一个文件维护，别处只写摘要 + `H#`；三类文档不混写：**ADR 记决策、规格书记现状、指南记用法**。

---

## 1. 项目是什么（30 秒）

riman 是 RimWorld 的跨平台模组管理器。本仓库采用 **Rust + Tauri 2** 构建：领域层 Rust，桌面壳 Tauri，界面 Svelte 5 + TS。

三条不可破坏的约束：**安装包 ≤ 25 MB（H1）· 2000 模组扫描 ≤ 2 s / 排序 ≤ 300 ms（H3）· 排序契约与 golden 语料一致（H7）**。

本项目 **不做**：训练 / 云端同步 / 移动端 / 账号体系 / 自研 Steam 协议；不要以「顺手」为由引入这些方向。

---

## 2. 开工顺序

1. 读本文件，按 §3 定级，再决定要不要写 ADR。
2. **按需读取，不整读大文件**：约束按 `H#` 检索；ADR / 规格书先 `ls` / `grep -l` 定位后只读相关小节。
3. 跑 `make preflight`；有红先修基线，不把红带进新改动。
4. 触碰任一 `H#` 前先核口径；S2 先出 ADR，等人工确认再写码。
5. 改既有行为前先读 `docs/specs/` 与对应测试，不按文件名猜行为。

**以源码、`Cargo.toml`、CI 与实际命令输出为准**，规格书只是快照。

---

## 3. 定级：先定性，再选流程

### 3.1 需求级（S）

| 级别 | 判定 | 产物 | 人工卡点 |
| --- | --- | --- | --- |
| **S0 小改** | bug 修复、文案 / 样式微调、单点改动；不动 API / 配置 schema / 持久化格式 | 无 | 意图确认 |
| **S1 常规功能** | 跨 2+ crate，多约束但无架构分叉 | 方案写入任务描述 | 方案确认 |
| **S2 重大项** | API / 配置 schema / 持久化 / 排序口径变更、数据迁移、架构分叉 | ADR（`docs/adr/`） | 方案评审 |

改了对外格式 / 矩阵 / 阈值（配置文件字段、数据库 schema、目录布局、排序规则、性能预算）必须**同轮**更新规格书；代码改了规格书没改是缺陷。拿不准升一级；实现中发现设计分叉，S1 升 S2 补 ADR。

### 3.2 门禁级（L，按改动路径）

| 级别 | 范围 | 必跑 |
| --- | --- | --- |
| **L0 文档** | 仅 `*.md` | `make doc-lint` + `make constraint-check` + `make adr-check` |
| **L1 配置** | `Makefile`、`scripts/`、`.cnb.yml`、`.github/`、`.ide/`、`Cargo.lock`、前端配置 | `make check-fast` |
| **L2 代码** | `crates/`、`apps/` | `make check`；动前端加 `make ui` |

混合改动按最高级。门禁红了只修根因：禁 `#[ignore]`、注释断言、放宽阈值、`--no-verify`（H15）。

---

## 4. 目录职责与可改动边界

| 路径 | 职责 | 约束 |
| --- | --- | --- |
| `crates/core` | 领域层：模组模型、About.xml、排序、规则、数据库、配置、路径 | 不依赖 UI / Tauri / HTTP / 网络（H4）；可单测 |
| `crates/integrations` | Steam WebAPI / SteamCMD / ACF、GitHub、git、TODDS 等外部适配 | 不复制领域规则（H5）；网络与子进程只在这里 |
| `crates/server` | axum HTTP/SSE 面与静态资源 | 只做协议与装配；协议变更补 E2E |
| `crates/cli` | `riman` 命令行（`serve` / `sort` / `build-db` / `db verify`） | 薄封装，不含领域逻辑 |
| `apps/desktop` | Svelte 5 + TS + Vite 界面 | 不引入 UI 框架/组件库（H2）；不进运行时 Node |
| `apps/desktop/src-tauri` | Tauri 壳 | 独立 Cargo 项目（建 workspace 时 exclude），只做窗口、IPC 与更新 |
| `scripts/` | 门禁与构建工具 | 不削弱校验；dry-run 友好 |
| `docs/` | 用户文档与工程文档（分工见 §5.6） | 中文；面向读者；不编造未验证的基准 |
| `packaging/` | 随包脚本与安装器资产 | 终端用户执行，勿并入 `scripts/` |

---

## 5. 行为规范

### 5.1 改动方式

- 最小 diff：只改与任务相关的行，不顺手重排 / 重命名 / 格式化无关代码。
- 沿用现有模式：错误处理、模块划分、命名、测试位置以邻近代码为准。
- 新依赖须说明理由、体积影响、许可证、MSRV；优先复用 workspace 依赖。
- 公共行为 / 配置 / API 变更同轮更新测试、文档与规格书（H18）；破坏性变更先征求意见。
- 用户文档与提交信息用中文；Rust / TS 标识符与注释保持英文。
- **文件名用英文**（docs 用 kebab-case）：中文路径在 Windows 控制台 / `make` / 打包脚本下易乱码。
- 不提交生成物、临时脚本与调试代码。

### 5.2 Rust

- `thiserror` 定义领域错误，`anyhow` 只用于集成与 CLI 边界；非测试代码避免 `unwrap` / `expect`。
- 异步用 tokio；async 上下文里不做阻塞 I/O 或长时 CPU 计算（排序等进 `spawn_blocking`）。
- 日志用 `tracing`；CLI 面向用户的输出可用 `println!`。
- 平台差异用 `cfg(target_os = ...)`，不用字符串拼 shell 命令。
- MSRV 1.90（H17）；`clippy -D warnings` 是门禁（H16）；不用 `unsafe`（H6）。

### 5.3 前端

- Svelte 5 + TS strict；API 类型集中在 `src/lib/types.ts`，新端点先加类型。
- 不新增 UI 组件库、CSS 框架或大图标包（H2）；图标用内联 SVG。
- 改 UI 后跑 `make ui`；760 / 1024 / 1440 三档无横向溢出。

### 5.4 测试

- 领域逻辑加单测；HTTP 行为加 `crates/server/tests/api_e2e.rs`；CLI 行为加 `crates/cli/tests/cli_e2e.rs`。
- 排序、XML 读写必须有 golden / round-trip 用例（H7 / H8）。
- 测试隔离 `RIMAN_HOME`（H14）、不联网 / 不依赖 Steam 与游戏安装、不弱化断言（H15）。

### 5.5 安全与隐私

- 不提交密钥 / 令牌 / 个人路径（H13）；日志与错误不含 API key、token、模组描述正文（H12）。
- 本地服务默认只绑 `127.0.0.1`（H11）；不新增遥测、上报、远程配置。

### 5.6 文档面向读者

- **用户文档**（`README.md`、`docs/user-guide.md`、发布说明）面向 RimWorld 玩家：只写是什么、能做什么、怎么安装与使用、已知问题、兼容与迁移、许可。
- 用户文档**不写开发过程**：阶段 / 分期（P0–P5）、ADR / S / H 编号、提交哈希、crate 与源文件路径、`make` / `cargo` / `npm` 等命令、CI / 门禁 / 冒烟 / 基准记录、内部端点与配置字段名。
- **工程文档**（`docs/adr/`、`docs/specs/`、`docs/development.md`、`docs/CONSTRAINTS.md`、`docs/benchmarks/`、`docs/releases/README.md`、`smoke-*.md`）承载决策、规格、验证与发布流程；历史发布说明与冒烟记录是快照，不改写（ADR 0033 D7）。
- 写用户文档前先问：读者是玩家而不是本仓开发者；这句话能帮玩家用起来或做决定吗？不能就删。

---

## 6. 协作与提交

### 6.1 角色

五个角色：**规划 · 实现 · 审查 · 环境 · 发布**；写入边界见 `.agents/skills/<role>/SKILL.md`。

- **一个任务只有一个写入者**：并行按路径拆分，禁止两个 agent 同改一个文件。
- 子 agent 只做只读调研或互不重叠的修改；主 agent 负责整合、验证与汇报。
- 实现者不能自证「审查通过」；高风险改动另起只读审查。
- 审查只报问题与证据（`文件:行号`、复现命令），不改代码。
- 发布角色不执行打 tag / 推送 / 创建 Release。

### 6.2 分支与提交

- 提交是默认动作：S0 / S1 门禁全绿、文档回填后，由执行者同一轮提交到 `main`，不再逐次请示。
- 推送按批次：多步改动逐次提交，攒到门禁全绿后一次 `push`。
- 只有三种情况停在提交前：S2 待人工评审、发布动作、工作区有他人在途改动（此时只 `git add` 本次路径）。
- 提交信息用 Conventional Commits + 中文摘要：`feat(core): 增加 About.xml ByVersion 解析`。
- 一个提交只做一件事；重构与功能分开；提交前跑对应级别门禁。

### 6.3 交接格式

```text
状态：完成 / 部分完成 / 阻塞
改动：<文件与行为>
验证：<命令 + 结果>
未决：<问题、假设、风险>
下一步：<具体动作>
```

---

## 7. 需要先问人

- 新增第三方依赖（尤其 > 1 MB 或带系统库 / 原生库的）。
- 修改公共 API、配置 schema、数据库格式、排序口径（同轮同步规格书）。
- 数据迁移、删除文件 / 目录、改变用户可见默认值。
- 修改 CI runner 规格、发布流水线或缓存策略。
- 绑定非回环地址、新增外部请求域名、引入后台服务。
- 许可证 / 签名 / 发布流程变更。

## 8. 绝对禁止

- 提交 `target/`、`node_modules/`、`apps/desktop/dist/`、`dist/`、日志、`.dev/`。
- 改版本号、打 tag、建 Release、跑发布脚本（发布由人工执行）。
- `git push --force`、`git reset --hard`、`git clean -fdx`、`cargo publish`。
- 删除或就地改写旧版用户数据而不给迁移方案（H10）。
- 用 Electron / Python / 云端依赖替代现有方案（H4 / H1）。
- 代码、配置、测试、文档里写密钥 / 令牌；提交 `.env`。
- 在测试 / CI 中访问 Steam、GitHub 或真实游戏目录。
- 改本文件 / `docs/CONSTRAINTS.md` / 规格书为自己扩权（须人工 review，见 §12）。

---

## 9. 命令手册

`make preflight`（开工）· `make check-fast`（内环）· `make check`（提交前）· `make ui`（改前端）。

## 10. 完成定义（DoD）

- [ ] 按 §3.2 跑到对应级别全绿；
- [ ] 新增行为有对应测试，或说明为何无法自动化（H14 / H15）；
- [ ] 改动已提交，或命中 §6.2 例外且写明原因；
- [ ] 用户可见变化已更新 `README.md` / `docs/user-guide.md`（面向使用者，§5.6）；改对外格式 / 端点 / 目录 / 阈值时同轮同步规格书；S2 已回填 ADR 落地状态；
- [ ] 汇报含真实命令与结果，失败项明确标注。

## 11. 环境与配置

- 开发环境、依赖、环境变量与配置优先级见 `docs/development.md`。
- 运行时变量：`RIMAN_HOME`（数据目录覆盖）、`RIMAN_DEV`（开发数据隔离）、`RIMAN_PORT`（serve）、`RUST_LOG`。
- 配置优先级：CLI 参数 > 环境变量 > `settings.json` > 内置默认。

## 12. 修改本文件

- 修改须说明动机与影响范围，并经人工 review；只写可复用约束，不写一次性任务要求。
- 硬约束口径写 `docs/CONSTRAINTS.md`，本文件只留摘要 + `H#`；权限只收紧不放松。