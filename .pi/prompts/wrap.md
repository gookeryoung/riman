---
description: 收工：门禁 + 文档回填 + 提交 main
---
按 `AGENTS.md` §6 / §8 / §10 收尾：**在 `main` 上提交本次改动**（Conventional Commits + 中文摘要，
只 `git add` 本次任务相关路径，禁用 `-A`），发版仍由人工执行。

1. 按改动级别跑到全绿：`make check-fast` → `make check`；动前端再加 `make ui`。
   汇报真实命令与结果，失败项明确标注。
2. 文档回填：
   - 用户可见变化 → 更新 `README.md` / `docs/`；
   - 涉及对外 API / 配置 / 持久化格式 → 补或更新 ADR 的「落地状态 / 交接」，并同步规格书；
   - 新增硬约束 → 登记到 `docs/CONSTRAINTS.md`（须人工确认）。
3. 跑 `make doc-lint` 与 `make constraint-check` 确认文档没漂。
4. 清理调试代码、临时脚本、调试输出；确认没提交构建产物或密钥。
5. 报告：改动文件、门禁逐条结论、未做项 / 已知风险。

红线：不执行 `git push --force`、不打 tag、不改版本号、不跑发布脚本。