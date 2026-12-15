---
description: 门禁自愈：只修根因，不绕过（RimSort）
---
先定位再修，只报告：根因一句话 + 修法 + 验证命令与结论。

- 先跑 `make check-fast` 拿准确失败点；环境可疑时跑 `make doctor` 排除工具链问题。
- 只改代码 / 测试 / 文档修根因。
- **禁止**：`#[ignore]`、注释掉断言、删除失败用例、放宽阈值、`git commit --no-verify`、
  在 CI 里加重试把红变绿。
- 修完重跑 `make check-fast`，再按改动级别跑 `make check` / `make ui`。
- 前端 lint / 类型错不要用 `any` 或 `@ts-expect-error` 绕过（除非就地注释说明原因）。
- 本机绿 / CI 红时先查环境差异（工具链版本、平台、Steam 可用性），不要先改断言。

红了就修，不隐瞒；修不了就明说卡在哪。