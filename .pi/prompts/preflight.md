---
description: 开工：恢复上下文 + 定级 + 基线检查（RimSort）
argument-hint: "[关键词]"
---
按 `AGENTS.md` §2 / §3 恢复上下文，只做定级与方案，**不要动代码**。

1. 读 `AGENTS.md`；硬约束按编号检索 `docs/CONSTRAINTS.md`，不整读。
2. 找决策背景：`ls docs/adr/` 或 `grep -l "${1:-关键词}" docs/adr/*.md`，命中后只读「决策记录 / 落地状态」。
3. 跑 `make preflight`（环境 + 脏工作区 + 快速门禁）；`PREFLIGHT WARN` 先报基线问题。
4. 给出需求级 S0/S1/S2 与门禁级 L0/L1/L2 各一句理由，列出预计触碰的 `H#`。
5. S2 先出 ADR 草案，等人工评审后再实现。

输出 ≤15 行：定级 + 受影响文件 + 待确认问题。