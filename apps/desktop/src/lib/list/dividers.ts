import type { ModDivider, ModSummary } from "../types";

/** 活动列表渲染行：模组与分隔线共用固定行高的虚拟列表。 */
export type ActiveDisplayRow =
  | { kind: "mod"; mod: ModSummary; index: number }
  | { kind: "divider"; divider: ModDivider };

/**
 * 把分隔线插入活动列表展示顺序：`after = null` 在列表最前，否则跟在其指向的
 * 模组后面；指向已不在当前激活列表（或筛选结果）的分隔线仍展示在最前，避免丢失。
 */
export function activeDisplayRows(
  items: readonly ModSummary[],
  dividers: readonly ModDivider[],
): ActiveDisplayRow[] {
  const rows: ActiveDisplayRow[] = [];
  const byAfter = new Map<string, ModDivider[]>();
  const present = new Set(items.map((item) => item.id));
  for (const divider of dividers) {
    if (divider.after === null || !present.has(divider.after)) {
      rows.push({ kind: "divider", divider });
    } else {
      const group = byAfter.get(divider.after);
      if (group) group.push(divider);
      else byAfter.set(divider.after, [divider]);
    }
  }
  items.forEach((mod, index) => {
    rows.push({ kind: "mod", mod, index });
    for (const divider of byAfter.get(mod.id) ?? []) {
      rows.push({ kind: "divider", divider });
    }
  });
  return rows;
}