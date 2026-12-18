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

/** 按不可变模组数组身份缓存 id → 警告 / 错误计数索引。 */
const issueIndexCache = new WeakMap<
  readonly ModSummary[],
  Map<string, ModIssueCounts>
>();

function issueIndex(items: readonly ModSummary[]): Map<string, ModIssueCounts> {
  const cached = issueIndexCache.get(items);
  if (cached) return cached;
  const index = new Map<string, ModIssueCounts>();
  for (const item of items) {
    const current = index.get(item.id);
    if (current) {
      current.warnings += item.warnings.length;
      current.errors += item.errors.length;
    } else {
      index.set(item.id, {
        warnings: item.warnings.length,
        errors: item.errors.length,
      });
    }
  }
  issueIndexCache.set(items, index);
  return index;
}

/** 汇总所选模组的警告 / 错误条数；未选中的模组与未知 id 忽略，重复 id 只计一次。 */
export function countSelectedIssues(
  items: readonly ModSummary[],
  ids: readonly string[],
): ModIssueCounts {
  if (ids.length === 0) return { warnings: 0, errors: 0 };
  const selected = new Set(ids);
  const index = issueIndex(items);
  let warnings = 0;
  let errors = 0;
  for (const id of selected) {
    const counts = index.get(id);
    if (!counts) continue;
    warnings += counts.warnings;
    errors += counts.errors;
  }
  return { warnings, errors };
}