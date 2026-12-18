import type { FixPlanAction, FixPlanCategory } from "./types";

/** 修复计划可开关的检查类别（固定顺序，ADR 0037 P1）。 */
export const FIX_PLAN_CATEGORIES: readonly FixPlanCategory[] = [
  "dependency",
  "duplicate",
  "load_order",
];

/** 动作所属的检查类别；与 `POST /api/check/fix-plan` 的 `categories` 取值一致。 */
export function fixPlanActionCategory(action: FixPlanAction): FixPlanCategory {
  switch (action.kind) {
    case "enable":
      return "dependency";
    case "disable":
    case "replace":
      return "duplicate";
    case "reorder":
      return "load_order";
  }
}

/** 动作的稳定 key；与 `POST /api/check/fix-plan` 的 `exclude` 取值一致。 */
export function fixPlanActionKey(action: FixPlanAction): string {
  switch (action.kind) {
    case "enable":
      return `enable:${action.package_id.trim().toLowerCase()}`;
    case "disable":
      return `disable:${action.id}`;
    case "replace":
      return `replace:${action.from_id}`;
    case "reorder":
      return "reorder";
  }
}