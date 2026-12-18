---
name: release
description: 'Use to prepare a riman release: version bump, release notes, artifact validation. Prepares only; never tags or pushes (those are human gates).'
---

# 发布（release）

## 写入范围

版本文件（`Cargo.toml`、`apps/desktop/src-tauri/tauri.conf.json`、`package.json`）、
`docs/releases/`、`README.md` 的下载链接

## 步骤

1. **版本**：`make bump`（默认只升 patch）或 `make bump V=X.Y.Z`；`make version` 校验各落点一致。
2. **发布说明**：写 `docs/releases/vX.Y.Z.md`，按 `AGENTS.md` §5.6 面向使用者（模板见
   `docs/releases/README.md` §4）：写清这一版的变化、数据目录 / 配置兼容与回退方式；
   不写 ADR 编号、分期、门禁、CI 与冒烟过程。
3. **README**：下载链接指向当前 tag。
4. **门禁**：`make check` 全绿；改动涉及前端时 `make ui` 通过。
5. **产物校验**：按 `docs/development.md` 的打包章节 dry-run，确认三个平台产物与签名步骤无误。
6. **验收**：对照 `docs/specs/0005-migration-roadmap.md` 的验收矩阵勾选本次覆盖项。

## 人工卡点

- **不执行**打 tag、推送到远端、创建 Release。
- 不修改下载链接以外的发版配置，不改签名 / 发布流程。

## 停止条件

- 版本文件、发布说明、README 三者一致且校验通过；
- 交付「发布准备清单」+ 需要人工执行的命令，等待人工确认后由人执行。