---
name: plan
description: Use when a riman change needs to be scoped before any code is written. Locate the problem, propose an approach with risks, and produce a plan. Read-only; never writes files.
---

# 规划（plan）

## 输入

- 用户当轮需求原句
- `AGENTS.md`（工作规则）、`docs/CONSTRAINTS.md`（硬约束，按编号检索）
- 相关源码：先 `grep` / `find` 定位，再 `read` 精读；Rust 侧模块在 `crates/`，行为契约在 `docs/specs/` 与对应测试

## 步骤

1. **定级**（按 `AGENTS.md` §3）：先判需求级 S0 / S1 / S2，再判门禁级 L0 / L1 / L2。
2. **核对约束**：列出本次改动会触碰的 `H#`，逐条确认口径。
3. **读代码定位**：以源码、`Cargo.toml`、CI 配置和实际命令输出为准，不按文件名猜实现。
4. **对行为基线**：涉及排序、XML 读写、数据库格式时，先读对应规格书与 golden / round-trip 用例并记录当前行为作为对照。
5. **出方案**：写清改动范围、关键文件、替代方案与被否决理由、风险、验证命令。
6. **S2 交付 ADR 草案**：方案涉及 API / 配置 schema / 持久化格式 / 排序口径 / 数据迁移时，
   按 `docs/adr/TEMPLATE.md` 起草，等人工评审后再进入实现。

## 只读边界

- 只用 `read` / `grep` / `find` / `ls`，不写任何文件。
- 方案里不编造未验证的基准数据或「已实现」状态。

## 停止条件

- 定级、方案、影响面、验证步骤已给出，等待人工确认；
- 需要写码时交给 `implement` 角色，本角色不越界。