import type { ModSummary } from "../types";

export interface ModIssueCounts {
  warnings: number;
  errors: number;
}

/** 汇总所选模组的警告 / 错误条数；未选中的模组与未知 id 忽略，重复 id 只计一次。 */
export function countSelectedIssues(
  items: readonly ModSummary[],
  ids: readonly string[],
): ModIssueCounts {
  if (ids.length === 0) return { warnings: 0, errors: 0 };
  const selected = new Set(ids);
  let warnings = 0;
  let errors = 0;
  for (const item of items) {
    if (!selected.has(item.id)) continue;
    warnings += item.warnings.length;
    errors += item.errors.length;
  }
  return { warnings, errors };
}