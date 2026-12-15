---
name: implement
description: Use when implementing a confirmed RimSort change. Follow existing patterns, keep the diff minimal, write tests in the same round, keep make check-fast green, and commit to main.
---

# 实现（implement）

## 输入

- 已确认的方案（S1 及以上）或已评审的 ADR（S2）
- `AGENTS.md`、`docs/CONSTRAINTS.md` 中相关的 `H#`
- 相关模块的现有代码与测试

## 步骤

1. **拆步**：S2 按 ADR 的分期（P0 → P1 → P2）推进，每期一个内聚改动。
2. **沿用现有模式**：错误处理、模块划分、命名、测试位置都以邻近代码为准。
3. **最小 diff**：只改与任务相关的行；不顺手重排、重命名或格式化无关代码。
4. **测试同轮**：领域逻辑加单测；HTTP 行为加 `crates/server/tests/api_e2e.rs`；
   CLI 行为加 `crates/cli/tests/cli_e2e.rs`。测试必须隔离 `RIMSORT_HOME`，
   不联网、不访问 Steam / 游戏目录（H14）。
5. **对齐基线**：排序与 XML 写回改动必须跑 golden / round-trip 用例（H7 / H8）。
6. **内环**：每改完跑 `make check-fast`；红了先修根因，不堆代码。
7. **回填**：更新受影响的文档与规格书；S2 同步 ADR 的「落地状态 / 交接」。
8. **提交**：门禁全绿、文档回填后，**同一轮**提交到 `main`。只用 `git add <本次路径>`
   （禁用 `-A`），提交信息按 Conventional Commits + 中文摘要。
   命中 §6.2 的三种例外时停在提交前并写明原因。

## 写入边界

- `crates/**`、`apps/**`、对应测试与 fixture、受影响的 `docs/**`。
- 不修改 `docs/CONSTRAINTS.md` 或 `AGENTS.md` 为自己扩权、放宽流程。
- 不做发布动作：不改版本号、不打 tag、不建 Release。

## 停止条件

- `make check-fast` 全绿；涉及前端时 `make ui` 通过；
- 新增行为有对应测试，或说明为何无法自动化（H14 / H15）；
- 本次改动已提交，或命中例外且写明原因；
- 汇报真实的命令与结果，失败项明确标注、不隐瞒。

## 输出格式

```text
状态：完成 / 部分完成 / 阻塞
改动：<文件与行为>
验证：<命令 + 结果>
提交：<sha，或未提交的原因>
未决：<问题 / 无>
下一步：<具体动作>
```