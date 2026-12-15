---
name: env
description: 'Use when maintaining RimSort build/CI/dev environment: .github/, .ide/, scripts/, docs/development.md. Keep them reproducible and mutually consistent.'
---

# 环境（env）

## 写入范围

`.github/workflows/`、`.ide/`、`scripts/`、`packaging/`、`docs/development.md`

## 步骤

1. **改环境必须三处同步**：`.github/workflows/` / `.ide/Dockerfile` / `docs/development.md`，
   任一处改动都要同步其余，保持容器、CI 与本地初始化行为一致。
2. **脚本要能两边跑**：Windows（Git Bash）与 Linux 都可执行；不写死平台路径。
3. **幂等**：初始化脚本重跑应跳过已完成步骤，`--force` 才强制重装。
4. **不削弱校验**：不为了让流水线变绿而跳过检查、放宽阈值或注释断言。
5. **`packaging/` 是运行时资产，不是构建工具**：它只被 `scripts/` 拷进分发包、由终端用户执行，
   不要当工具目录改，也不要并入 `scripts/`。
6. **平台差异只在一处**：Windows 走 WebView2（系统自带），Linux 需要 `webkit2gtk-4.1`、
   `libayatana-appindicator3`、`librsvg2`、`patchelf`，macOS 需要 Xcode CLT；新增依赖同时改
   `.ide/Dockerfile` 与 `docs/development.md`。

## 需要先问人

- 修改 CI runner 规格、镜像、发布流水线或缓存策略；
- 新增第三方依赖（尤其是 > 1 MB 或带系统库 / 原生库的）；
- 绑定非回环地址、新增外部网络请求域名、引入后台服务。

## 停止条件

- 环境配置可复现，且 `make doctor` 与 `make dev` 在目标平台上通过；
- 文档已同步，验证命令与真实结果已汇报。