# 硬约束台账（CONSTRAINTS）

> 全仓硬约束的**唯一编号源**：`AGENTS.md`、`docs/adr/*`、`.agents/skills/*` 引用约束一律写 `H#`，
> 台账外只允许「一句话摘要 + H#」，不复制完整口径。完整口径只在本文件维护一次。
> `make constraint-check` 校验本台账（列头、编号唯一、校验命令存在），并入 `make check-fast`。
> 变更规则：H 条目的新增 / 修改 / 删除属口径变更，**须人工确认**，不得由 agent 自行放宽；
> 删除后编号不复用，在文末「已删除」记一行。
>
> 只登记**已被违反过、或违反代价极高**的约束。想加一条之前先问：它挡住过一次真实事故吗？
> 没有就先不写——台账的价值来自每一条都在承重，不是来自覆盖全面。

## 使用方式

- **开工前对表**：设计若触碰任一 H#，先核对口径再动手。
- **提交前自查**：「校验」列写 `make` 命令的，跑绿；写 `人工:` 的，在收工汇报里标注并等确认。
- **冲突处理**：两条约束冲突从严；硬约束与 ADR 冲突时先改 ADR 与本台账，再写码。

## 分发与性能

| # | 约束 | 校验 | 来源 |
|---|---|---|---|
| H1 | Windows 安装包 ≤ 25 MB；Linux AppImage ≤ 35 MB；数据库、备份、主题一律不进安装包 | `人工:make b 后核对 dist 产物大小` | ADR 0009 I1 |
| H2 | UI bundle ≤ 1.5 MB gzip | `人工:make ui 后核对 dist 体积` | ADR 0007 I2 |
| H3 | 2000 模组：冷扫描 ≤ 2.0 s、单次排序 ≤ 300 ms、冷启动到首屏 ≤ 1.2 s（release，SSD） | `人工:按 docs/specs/0005-migration-roadmap.md 的基准步骤实测` | ADR 0009 I3 |

## 架构边界

| # | 约束 | 校验 | 来源 |
|---|---|---|---|
| H4 | `crates/core` 不依赖 UI / Tauri / HTTP 服务 / 网络栈；领域逻辑须可单测 | `make check-fast` | `AGENTS.md` §4、ADR 0001 I1 |
| H5 | `crates/integrations` 与 `crates/server` 不复制领域逻辑，只做适配与装配；`crates/cli` 只做参数解析 | `人工:审查 diff` | ADR 0001 D6 |
| H6 | 非测试代码不使用 `unsafe`，除任务明确需要并在 PR 说明安全边界 | `make check-fast` | `AGENTS.md` §5.2 |

## 行为保真

| # | 约束 | 校验 | 来源 |
|---|---|---|---|
| H7 | 排序结果必须可复现（同输入同输出、跨平台一致），并与 Python 基线在 golden 语料上逐条一致 | `人工:cargo test -p rimsort-core sort_golden` | ADR 0003 I1 / S0003 |
| H8 | `ModsConfig.xml` 写回保真：`activeMods` 顺序、编码与未知字段不得变化；未编辑写回逐字保留原文，改写列表时条目写规范小写 packageId | `人工:cargo test -p rimsort-core mods_config_roundtrip` | ADR 0002 I1 |
| H9 | 数据库、配置、模组列表的写入必须原子：失败不得损坏旧文件，不得留下半写文件 | `人工:审查 diff` | ADR 0004 I1 |
| H10 | 兼容 Python 版数据目录：只读旧文件，迁移前必须备份，失败可回滚且不静默重置 | `人工:审查 diff` | ADR 0008 I2 |
| H19 | Steam / GitHub 请求必须限速与退避，且无网络或无密钥时功能降级可用而非崩溃 | `人工:审查 diff` | ADR 0005 I1 |

## 安全与隐私

| # | 约束 | 校验 | 来源 |
|---|---|---|---|
| H11 | 本地服务默认只绑定 `127.0.0.1`；改为非回环必须显式配置并告警 | `人工:审查 diff` | ADR 0001 I3 |
| H12 | 日志与错误不含 Steam API key、GitHub token、rentry 授权码等凭据，也不含模组描述正文 | `人工:审查 diff` | `AGENTS.md` §5.5 |
| H13 | 不新增遥测、上报、远程配置；不提交任何密钥、令牌、个人路径 | `人工:审查 diff` | `AGENTS.md` §5.5 |

## 测试

| # | 约束 | 校验 | 来源 |
|---|---|---|---|
| H14 | 测试隔离：设置临时 `RIMSORT_HOME`，不读写真实用户数据目录，不访问 Steam / 游戏安装 | `make check` | ADR 0009 I4 |
| H15 | 不删除、不弱化、不加 `#[ignore]` 使现有断言通过；偶发失败须定位根因 | `人工:审查 diff` | `AGENTS.md` §5.4 |

## 工程门禁

| # | 约束 | 校验 | 来源 |
|---|---|---|---|
| H16 | `cargo clippy --workspace --all-targets -- -D warnings` 是门禁；不用 crate 级 `allow` 掩盖问题 | `make check-fast` | `AGENTS.md` §5.2 |
| H17 | 保持 MSRV 1.90：不使用更新的 std API（CI 只在 1.100 上验证，靠 review 把住） | `人工:审查 diff` | `AGENTS.md` §5.2 |
| H18 | 公共行为、配置字段、数据库格式、排序口径变更须同时更新测试、文档与规格书；破坏性变更先征求确认 | `人工:审查 diff` | `AGENTS.md` §5.1 |

## 已删除

| # | 原因 | 日期 |
|---|---|---|
| — | 暂无 | — |