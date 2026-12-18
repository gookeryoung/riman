# riman（Rust + Tauri）

riman 是 RimWorld 的跨平台模组管理器，使用 **Rust + Tauri 2 + Svelte 5** 构建：领域层 Rust，内嵌本地 HTTP 服务，桌面壳 Tauri，界面 Svelte 5 + TS。

当前仓库已完成 P0–P4 代码主体（Rust 工作区、内嵌 HTTP 面、Svelte 5 界面与 Tauri 2 壳都已落地），
P5 正在收口（实例生命周期、设置扩面与模组分组见 ADR 0030–0032）。设计目标是
**行为稳定 + 分发变轻 + 领域可测**：排序规则与数据库格式保持既有契约，旧版数据通过迁移向导沿用，
不需要重新配置。

## 下载

当前版本：[v0.1.1](https://cnb.cool/gkzhou/riman/-/releases/tag/v0.1.1)（发布说明见 [docs/releases/v0.1.1.md](docs/releases/v0.1.1.md)）。
v0.1.1 是更名前发布的最后一个版本，各平台产物仍使用当时的名称，可在发布页获取；
自下一版本起产物统一命名为 `riman-<版本>-…`（ADR 0033）。

## 先读哪几份

| 想了解 | 读这里 |
|---|---|
| 工作规则与定级流程 | `AGENTS.md` |
| 为什么这么设计 | `docs/adr/`（0001–0033） |
| 现在的格式 / 字段 / 阈值 | `docs/specs/`（S0001–S0017） |
| 怎么跑起来 | `docs/development.md` |
| 迁移阶段与验收 | `docs/specs/0005-migration-roadmap.md` |

## 快速开始

```bash
make doctor        # 工具链体检
make preflight     # 开工体检（环境 + 脏工作区 + 快速门禁）
make check         # 完整门禁（含测试，P0 起生效）
```

前端（演示数据，不需要 server）：

```bash
cd apps/desktop
npm install
npm run dev
# 打开 http://localhost:1420/?mock=1
```

## 结构

| 路径 | 内容 |
|---|---|
| `crates/core` | 领域层：模组、XML、排序、数据库、配置、路径 |
| `crates/integrations` | Steam / SteamCMD / ACF、GitHub、git、TODDS |
| `crates/server` | 本地 HTTP + SSE（只绑回环） |
| `crates/cli` | `riman` 命令行 |
| `apps/desktop` | Svelte 5 界面 + Tauri 2 壳 |
| `docs` | ADR、规格书、指南 |

## 状态

| 项 | 状态 |
|---|---|
| agent 规则与角色卡 | 已迁移 |
| 工程门禁（文档 / 约束 / ADR / 依赖方向 / fmt / clippy） | 已就位 |
| 架构与迁移决策 | ADR 0002 / 0006 已实现；ADR 0001 落地 P0–P2（P3 起步）、ADR 0004 / 0007 / 0008 已接受并落地 P0–P2；ADR 0005 已实现（P0/P1/P2 全部落地）；ADR 0003 已接受；ADR 0009 已接受，P0 / P2 已落地、P1 在 Windows 上实证（Linux 待首个 tag）；ADR 0011 / 0012 / 0013 已接受，ADR 0012 的 P0（排序 / 扫描选项、排序警告、aux 编辑）与 P1（启动 / 备份 / 导入导出 / 设置分组）已落地，ADR 0013 的 P0（排序警告仅覆盖活动模组、`GET /api/check` 全量模组检查与界面检查按钮）已落地 |
| 交付与发布 | 版本单一来源（`VERSION`）+ Windows / Linux 打包脚本 + tag 触发的 `release.yml`；v0.1.0 实测 Windows NSIS 5.3 MB / 便携 zip 7.2 MB、Linux deb 7.26 MB；性能基准与 20% 回归门禁（`make bench-check`）；冒烟清单与灰度 / 回退流程见 `docs/releases/`，首个版本说明见 [docs/releases/v0.1.0.md](docs/releases/v0.1.0.md)（Windows 冒烟记录见 `docs/releases/smoke-2026-12-16-windows.md`） |
| Rust 工作区 | P0–P2 已落地（core 读取链 + ModsConfig 保真写回 + server 回环面/排序任务/SSE/五库 `/api/dbs`/`/api/rules` 读写/`/api/logs/player` 日志分析/`/api/dbs/update` 本地元数据更新/`/api/sort/apply` + 实例装配 + CLI `serve`/`sort` + Steam WebAPI/ACF/SteamCMD 适配 + Git/GitHub 集成 + 设置读写与 0→1 迁移；ADR 0012 P0 接入 5 个排序 / 扫描设置开关、脱敏排序警告 `Task.detail` 与 `PATCH /api/mods/{id}/aux`；P1 新增 `POST /api/launch`、`POST /api/mods/import` / `GET /api/mods/export`、`max_backups` 轮转与 `clear_moves_dlc` 清除语义；ADR 0013 P0 新增只读 `GET /api/check` 检查活动 + 未活动模组，排序警告仅覆盖活动模组） |
| 桌面壳与界面 | Svelte 界面 P0/P1/P2 已落地（列表 / 详情 / 拖拽 / 筛选 / 设置 / 规则编辑器 / 数据库 / 日志分析，`?mock=1` 演示）；Tauri 2 壳已建并接实例（读 `settings.json`、扫描内置 DLC（`<game_folder>/Data`）+ 本地 + 创意工坊、按 `ModsConfig.xml` 还原激活顺序，内嵌 server + token 注入）；server 已提供 `/api/rules`、`/api/logs/player` 与 `/api/dbs/update`；排序设置开关、排序警告面板与详情抽屉 aux 元数据编辑已接通；模组页新增「检查」按钮与检查弹窗（依赖 / 不兼容 / 加载顺序 / 循环 / 无效条目 / 重复 packageId）、Run 按钮与「导入 / 导出」弹窗（ModsConfig / `.rws` 导入、导出复制 / 原生保存对话框（默认 `~/.riman/modlists`，浏览器回退下载）、Steam 合集入口），设置页按排序 / 启动 / 备份分组；模组列表头在「已选 N 个」右侧按所选模组汇总显示警告 / 错误数量徽标 |

## 兼容与迁移

首次启动时如检测到旧版数据目录，会通过迁移向导只读复制到新的默认数据根 `~/.riman`；
旧目录不被修改或删除，也可以选择全新开始。数据布局与迁移口径见
[docs/specs/0002-data-layout-and-settings.md](docs/specs/0002-data-layout-and-settings.md)。

## 许可

GPL-3.0，全文见 `LICENSE.md`。