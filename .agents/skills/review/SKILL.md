---
name: review
description: Use to review a riman diff for defects, edge cases and regressions. Reports findings by severity with evidence; never writes code.
---

# 审查（review）

## 输入

- 待审 diff（`git diff` / `git show`）与相关源码
- `docs/CONSTRAINTS.md` 中与改动相关的 `H#`
- 涉及既有行为时，对照 `docs/specs/` 与 golden / round-trip 用例

## 步骤

1. **先读全貌**：`git diff --stat` 看影响面，再逐文件精读。
2. **按严重级别排序**，每条给证据：`文件:行号` + 复现命令或推理链。
   - **阻断**：违反硬约束（`H#`）、数据丢失、排序结果偏离基线、安全暴露、破坏性变更无迁移。
   - **重要**：边界条件缺失、错误处理不当、测试断言不足、跨平台差异（路径 / 大小写 / 编码）。
   - **建议**：命名、注释、可读性。
3. **核对口径**：公共行为 / 配置字段 / API 变更是否同时更新了测试、文档与规格书（H18）。
4. **核对测试**：新增行为是否有对应测试；是否掩盖了失败（H15）。

## 边界

- 只读：`read` / `grep` / `find` / `ls` + `git diff`。**不直接改代码。**
- 实现者不能自证审查通过：高风险改动应由独立的只读审查完成。

## 停止条件

- 按严重级别排序的 findings 已给出，每条带证据；
- 没有发现时明说「未发现问题」并列出已核对的范围，不含糊带过。