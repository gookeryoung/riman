import { describe, expect, it } from "vitest";

import type { CheckReport, ModDiagnosticItem } from "../types";
import {
  DIAGNOSTIC_KINDS,
  DIAGNOSTIC_META,
  diagnosticItemsFromReport,
  issueFlagsFromItems,
  issueKindsOf,
} from "./diagnostics";

describe("行内诊断映射 (ADR 0040 D2)", () => {
  it("固定顺序与徽标元数据覆盖四类问题", () => {
    expect(DIAGNOSTIC_KINDS).toEqual([
      "missing_dependency",
      "load_order",
      "duplicate",
      "version_mismatch",
    ]);
    expect(DIAGNOSTIC_KINDS.map((kind) => DIAGNOSTIC_META[kind].icon)).toEqual([
      "layers",
      "sort",
      "copy",
      "refresh",
    ]);
    expect(DIAGNOSTIC_KINDS.every((kind) => DIAGNOSTIC_META[kind].labelKey.includes(kind))).toBe(
      true,
    );
  });

  it("合并重复 id 并忽略未知问题码，按固定顺序输出徽标", () => {
    const items: ModDiagnosticItem[] = [
      { id: "a", kinds: ["version_mismatch", "bogus" as never] },
      { id: "a", kinds: ["missing_dependency", "version_mismatch"] },
      { id: "", kinds: ["duplicate"] },
      { id: "b", kinds: ["duplicate"] },
    ];
    const flags = issueFlagsFromItems(items);
    expect(Object.keys(flags).sort()).toEqual(["a", "b"]);
    expect(issueKindsOf(flags.a)).toEqual(["missing_dependency", "version_mismatch"]);
    expect(issueKindsOf(flags.b)).toEqual(["duplicate"]);
    expect(issueKindsOf(undefined)).toEqual([]);
  });

  it("从检查报告归并四类标记：缺失依赖 / 顺序违规标 owner，重复标双方，排除 use_this_instead", () => {
    const report: CheckReport = {
      active_mods: 2,
      inactive_mods: 2,
      total_issues: 5,
      error_count: 1,
      warning_count: 4,
      info_count: 0,
      game_version: "1.5",
      missing_dependencies: [
        {
          owner_id: "owner",
          owner_name: "Owner",
          owner_package_id: "owner.mod",
          owner_active: true,
          declared_package_id: "missing.mod",
          declared_name: null,
          kind: "not_installed",
          resolved_id: null,
          resolved_name: null,
          resolved_package_id: null,
        },
      ],
      incompatibilities: [],
      load_order_violations: [
        {
          owner_id: "ordered",
          owner_name: "Ordered",
          owner_package_id: "ordered.mod",
          target_id: "lib",
          target_name: "Lib",
          target_package_id: "lib.mod",
          kind: "load_after",
        },
      ],
      invalid_mods: [],
      duplicate_packages: [
        {
          package_id: "dup.mod",
          kept_id: "kept",
          kept_name: "Kept",
          kept_active: true,
          duplicate_id: "dup",
          duplicate_name: "Dup",
          duplicate_active: false,
        },
      ],
      cycles: [],
      unknown_active_paths: 0,
      version_issues: [
        {
          id: "old",
          name: "Old",
          package_id: "old.mod",
          active: false,
          code: "version_mismatch",
          supported_versions: ["1.4"],
        },
        {
          id: "legacy",
          name: "Legacy",
          package_id: "legacy.mod",
          active: false,
          code: "use_this_instead",
          supported_versions: ["1.4"],
        },
      ],
      config_issues: [],
    };

    const items = diagnosticItemsFromReport(report);
    expect(items.map((item) => item.id)).toEqual(["dup", "kept", "old", "ordered", "owner"]);
    expect(items.find((item) => item.id === "owner")?.kinds).toEqual(["missing_dependency"]);
    expect(items.find((item) => item.id === "ordered")?.kinds).toEqual(["load_order"]);
    expect(items.find((item) => item.id === "kept")?.kinds).toEqual(["duplicate"]);
    expect(items.find((item) => item.id === "dup")?.kinds).toEqual(["duplicate"]);
    expect(items.find((item) => item.id === "old")?.kinds).toEqual(["version_mismatch"]);
    expect(items.some((item) => item.id === "legacy")).toBe(false);
  });
});