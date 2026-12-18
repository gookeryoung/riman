import { describe, expect, it } from "vitest";

import {
  FIX_PLAN_CATEGORIES,
  fixPlanActionCategory,
  fixPlanActionKey,
} from "./fixPlan";
import type { FixPlanAction } from "./types";

describe("修复计划筛选辅助 (ADR 0037 P1)", () => {
  it("动作类别与类别固定顺序对应", () => {
    expect(FIX_PLAN_CATEGORIES).toEqual(["dependency", "duplicate", "load_order"]);
    expect(
      fixPlanActionCategory({
        kind: "enable",
        id: "a",
        package_id: "dep.mod",
        name: "Dep",
        reason: "missing_dependency",
        owner_id: "o",
        owner_package_id: "owner.mod",
      }),
    ).toBe("dependency");
    expect(
      fixPlanActionCategory({
        kind: "disable",
        id: "a",
        package_id: "dup.mod",
        name: "Dup",
        reason: "duplicate",
      }),
    ).toBe("duplicate");
    expect(
      fixPlanActionCategory({
        kind: "replace",
        from_id: "a",
        to_id: "b",
        package_id: "dup.mod",
        name: "Dup",
        reason: "duplicate_canonical",
      }),
    ).toBe("duplicate");
    expect(fixPlanActionCategory({ kind: "reorder", moved: 2, reason: "load_order" })).toBe(
      "load_order",
    );
  });

  it("动作 key 与后端 exclude 口径一致", () => {
    const actions: FixPlanAction[] = [
      {
        kind: "enable",
        id: "mod-b",
        package_id: " Author.B ",
        name: "B",
        reason: "missing_dependency",
        owner_id: "mod-a",
        owner_package_id: "author.a",
      },
      {
        kind: "disable",
        id: "mod-dup",
        package_id: "author.dup",
        name: "Dup",
        reason: "duplicate",
      },
      {
        kind: "replace",
        from_id: "mod-dup2",
        to_id: "mod-canon",
        package_id: "author.dup",
        name: "Dup 2",
        reason: "duplicate_canonical",
      },
      { kind: "reorder", moved: 3, reason: "load_order" },
    ];
    expect(actions.map(fixPlanActionKey)).toEqual([
      "enable:author.b",
      "disable:mod-dup",
      "replace:mod-dup2",
      "reorder",
    ]);
  });
});