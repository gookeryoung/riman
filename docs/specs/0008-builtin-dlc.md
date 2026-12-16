# S0008 内置 DLC 与依赖判定

规格编号：S0008
来源代码：`crates/server/src/instance.rs`、`crates/core/src/mods/about.rs`、`crates/core/src/db/builder.rs`、`apps/desktop/src/lib/list/ModRow.svelte`、`apps/desktop/src/components/DetailDrawer.svelte`
最后核对：2026-12-16（内置 DLC 扫描、活动列表特殊显示与依赖判定已落地）
相关 ADR：ADR 0002、ADR 0013
相关约束：H7、H14

## 1. 扫描与来源

实例装配（启动、实例切换、路径更新重扫）扫描三个根目录：

| 扫描顺序 | 根目录 | `ModType` | API `source` |
| --- | --- | --- | --- |
| 1 | `<game_folder>/Data` 下的每个子目录 | `Ludeon` | `expansion` |
| 2 | `local_folder` | `Local` / `Git` / `SteamCmd` | `local` / `git` / `steamcmd` |
| 3 | `workshop_folder` | `SteamWorkshop` | `workshop` |

- 顺序决定同 packageId 多份副本的优先级：官方 → 本地 → 创意工坊（S0002 §5）。
- `Data` 目录不存在时静默跳过（与空 `local_folder` / `workshop_folder` 一致），不记告警。
- 扫描只读，不修改游戏目录；`Core`、`Royalty`、`Ideology`、`Biotech`、`Anomaly`、`Odyssey`
  与其他模组一样走 `scan_root`，所以内置内容会出现在活动 / 未活动列表里。

## 2. 活动列表映射

`ModsConfig.xml` 的 `activeMods` 映射回扫描路径时，packageId 按 `PackageId::key()`（全小写）
不区分大小写匹配（S0002 §5）：

- 配置里已加载的官方本体 / DLC 进入活动列表，位置与加载顺序保持 `activeMods` 原始顺序；
- 未写进 `activeMods` 的已安装 DLC 留在未活动列表；配置里出现但未安装的条目照旧跳过；
- 写回（`POST /api/sort/apply`、`GET /api/mods/export`）按活动顺序写 packageId，
  条目统一用规范小写（`PackageId::key()`，与 RimWorld 保存格式 / Python 版一致；
  否则游戏的 `ModsConfig.SetActive` 按小写判重会再追加一套小写本体 / DLC）：
  活动列表里的 DLC 会被写入，被用户移出活动列表的 DLC 不会被写入，即「不载入 DLC」。

## 3. 显示

- 官方 About.xml 缺 `<name>` / `<description>` 时回落到内嵌的 `RIMWORLD_DLC_METADATA`
  （显示名如 `RimWorld`、`RimWorld - Anomaly`，描述 `Base game`、`DLC #1`…`DLC #5`）；
  未知 packageId 仍回落为 packageId 原文。
- 列表中 `source = "expansion"` 的模组行加 `official` 样式：强调色渐变底 + 加粗名称 +
  `CORE`（本体，packageId 为 `ludeon.rimworld`）/ `DLC` 徽标（title 用 `list.source.expansion`）；
  详情抽屉的来源标签同样显示 `CORE` / `DLC`。
- 交互上允许用户把 DLC 像普通模组一样停用（双击 / 右键「禁用」/ 拖到未活动列表）后再启用；
  「清除」保留本体与 DLC 的规则见 `apps/desktop/src/lib/clear.ts`（`clear_moves_dlc`）。

## 4. 依赖判定

- 活动模组声明的依赖（含备选 packageId）在活动集合内匹配：DLC 已在活动列表时视为满足，
  不进入 `GET /api/check` 的 `missing_dependencies`，也不进入排序警告。
- DLC 已扫描但不在活动列表：活动模组的依赖报告 `not_active`（`resolved_*` 指向该 DLC），
  提示用户启用；DLC 目录不存在则报告 `not_installed`。
- 详情抽屉的 `dependencies[].present` 以已扫描为准：DLC 已安装（无论是否启用）即 `present = true`
  并带可跳转的 `id`。