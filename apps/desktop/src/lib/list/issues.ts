import type { ModSummary } from "../types";

export interface ModIssueCounts {
  warnings: number;
  errors: number;
}

/** `ModSummary.warnings` 中「支持的版本与当前游戏版本不一致」的机器码。 */
export const VERSION_MISMATCH_WARNING = "version_mismatch";

/** 是否带版本不匹配警告；列表行与详情抽屉对这类模组用红色提醒。 */
export function hasVersionMismatch(warnings: readonly string[]): boolean {
  return warnings.includes(VERSION_MISMATCH_WARNING);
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