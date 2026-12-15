# RimSort（Rust + Tauri）

RimWorld 的跨平台模组管理器，正在从 Python + PySide6 迁移到 **Rust + Tauri 2 + Svelte 5**。

当前仓库处于**规划态**：agent 规则、工程门禁与决策记录已就位，`crates/` 与 `apps/` 尚未建立。
迁移目标不是重做产品，而是**行为保真 + 分发变轻 + 领域可测**：
排序规则、数据库格式、数据目录必须与 Python 版一致，用户不需要重新配置。

## 先读哪几份

| 想了解 | 读这里 |
|---|---|
| 工作规则与定级流程 | `AGENTS.md` |
| 为什么这么设计 | `docs/adr/`（0001–0009） |
| 现在的格式 / 字段 / 阈值 | `docs/specs/`（S0001–S0005） |
| 怎么跑起来 | `docs/development.md` |
| 迁移阶段与验收 | `docs/specs/0005-migration-roadmap.md` |

## 快速开始

```bash
make doctor        # 工具链体检
make preflight     # 开工体检（环境 + 脏工作区 + 快速门禁）
make check         # 完整门禁（含测试，P0 起生效）
```

## 结构

| 路径 | 内容 |
|---|---|
| `crates/core` | 领域层：模组、XML、排序、数据库、配置、路径 |
| `crates/integrations` | Steam / SteamCMD / ACF、GitHub、git、TODDS |
| `crates/server` | 本地 HTTP + SSE（只绑回环） |
| `crates/cli` | `rimsort` 命令行 |
| `apps/desktop` | Svelte 5 界面 + Tauri 2 壳 |
| `docs` | ADR、规格书、指南 |

## 状态

| 项 | 状态 |
|---|---|
| agent 规则与角色卡 | 已迁移 |
| 工程门禁（文档 / 约束 / ADR / fmt / clippy） | 已就位 |
| 架构与迁移决策 | 已起草（Proposed，待评审） |
| Rust 工作区 | 未开始（P0） |
| 桌面壳与界面 | 未开始（P2） |

## 与原版的关系

Python 版仍在原仓库（与本仓同级的 `../RimSort`），是**行为基线**：任何排序、XML 写回、数据库格式的疑问，
以原版实现与真实运行结果为准；规格书只是快照。

## 许可

GPL-3.0，沿用原项目（RimSort）。原许可证文本见 `LICENSE.md`。