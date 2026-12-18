import { describe, expect, it } from "vitest";

import type { CheckReport } from "./types";
import {
  CHECK_CATEGORIES,
  DEFAULT_CHECK_FILTER,
  emptyCheckReport,
  filterCheckReport,
  incompatibilitySeverity,
  isCheckFilterActive,
  missingDependencySeverity,
} from "./checkFilter";

function report(): CheckReport {
  return {
    active_mods: 3,
    inactive_mods: 2,
    total_issues: 9,
    error_count: 3,
    warning_count: 5,
    info_count: 1,
    game_version: "1.5",
    version_issues: [
      {
        id: "old",
        name: "Old",
        package_id: "old.mod",
        active: false,
        code: "version_mismatch",
        supported_versions: ["1.4"],
      },
    ],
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
      {
        owner_id: "inactive",
        owner_name: "Inactive",
        owner_package_id: "inactive.mod",
        owner_active: false,
        declared_package_id: "missing.mod",
        declared_name: null,
        kind: "not_installed",
        resolved_id: null,
        resolved_name: null,
        resolved_package_id: null,
      },
    ],
    cycles: [
      {
        nodes: [
          { package_id: "a.mod", name: "A", id: "a" },
          { package_id: "b.mod", name: "B", id: "b" },
        ],
      },
    ],
    incompatibilities: [
      {
        left_id: "left",
        left_name: "Left",
        left_package_id: "left.mod",
        left_active: true,
        right_id: "right",
        right_name: "Right",
        right_package_id: "right.mod",
        right_active: true,
        both_active: true,
      },
      {
        left_id: "x",
        left_name: "X",
        left_package_id: "x.mod",
        left_active: true,
        right_id: "y",
        right_name: "Y",
        right_package_id: "y.mod",
        right_active: false,
        both_active: false,
      },
    ],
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
    invalid_mods: [
      {
        id: "broken",
        name: "Broken",
        package_id: null,
        active: false,
        reason: "broken.xml",
      },
    ],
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
    unknown_active_paths: 2,
    config_issues: [
      {
        code: "game_version_unknown",
        severity: "info",
      },
      {
        code: "path_missing",
        severity: "error",
        field: "local_folder",
      },
      {
        code: "unknown_active_package",
        severity: "warning",
        package_id: "ghost.mod",
        count: 1,
      },
    ],
  };
}

describe("检查弹窗筛选 (ADR 0040 D6)", () => {
  it("默认筛选不影响报告，空报告占位与默认值可用", () => {
    const source = report();
    const unfiltered = filterCheckReport(source, DEFAULT_CHECK_FILTER);
    expect(unfiltered).toEqual(source);
    expect(isCheckFilterActive(DEFAULT_CHECK_FILTER)).toBe(false);
    expect(isCheckFilterActive({ severity: "error", category: "all" })).toBe(true);
    expect(isCheckFilterActive({ severity: "all", category: "duplicate" })).toBe(true);
    expect(emptyCheckReport().total_issues).toBe(0);
    expect(CHECK_CATEGORIES).toHaveLength(7);
  });

  it("严重度与类别口径与卡片一致", () => {
    const source = report();
    expect(missingDependencySeverity(source.missing_dependencies[0]!)).toBe("error");
    expect(missingDependencySeverity(source.missing_dependencies[1]!)).toBe("warning");
    expect(incompatibilitySeverity(source.incompatibilities[0]!)).toBe("error");
    expect(incompatibilitySeverity(source.incompatibilities[1]!)).toBe("warning");
  });

  it("按类别只保留对应问题，并按可见项重算计数", () => {
    const source = report();
    const dup = filterCheckReport(source, { severity: "all", category: "duplicate" });
    expect(dup.duplicate_packages).toHaveLength(1);
    expect(dup.version_issues).toEqual([]);
    expect(dup.missing_dependencies).toEqual([]);
    expect(dup.total_issues).toBe(1);
    expect(dup.warning_count).toBe(1);

    const dependency = filterCheckReport(source, { severity: "error", category: "dependency" });
    expect(dependency.missing_dependencies).toHaveLength(1);
    expect(dependency.missing_dependencies[0]?.owner_id).toBe("owner");
    expect(dependency.cycles).toHaveLength(1);
    expect(dependency.total_issues).toBe(2);

    const config = filterCheckReport(source, { severity: "all", category: "configuration" });
    expect(config.config_issues).toHaveLength(3);
    expect(config.unknown_active_paths).toBe(2);
    expect(config.total_issues).toBe(4);
    expect(config.error_count).toBe(1);
    expect(config.warning_count).toBe(2);
    expect(config.info_count).toBe(1);
  });

  it("按严重度筛选跨类别生效，且未知活动路径只在 warning / all 下计入", () => {
    const source = report();
    const errors = filterCheckReport(source, { severity: "error", category: "all" });
    expect(errors.missing_dependencies).toHaveLength(1);
    expect(errors.incompatibilities).toHaveLength(1);
    expect(errors.cycles).toHaveLength(1);
    expect(errors.invalid_mods).toHaveLength(1);
    expect(errors.config_issues).toHaveLength(1);
    expect(errors.version_issues).toEqual([]);
    expect(errors.load_order_violations).toEqual([]);
    expect(errors.duplicate_packages).toEqual([]);
    expect(errors.unknown_active_paths).toBe(0);
    expect(errors.total_issues).toBe(5);
    expect(errors.error_count).toBe(5);

    const infos = filterCheckReport(source, { severity: "info", category: "all" });
    expect(infos.config_issues.map((issue) => issue.code)).toEqual(["game_version_unknown"]);
    expect(infos.total_issues).toBe(1);

    const warnings = filterCheckReport(source, { severity: "warning", category: "configuration" });
    expect(warnings.config_issues.map((issue) => issue.code)).toEqual(["unknown_active_package"]);
    expect(warnings.unknown_active_paths).toBe(2);
    expect(warnings.total_issues).toBe(2);
  });

  it("筛选结果为空时返回 total_issues=0 且不修改原报告", () => {
    const source = report();
    const snapshot = JSON.stringify(source);
    const none = filterCheckReport(source, { severity: "info", category: "integrity" });
    expect(none.total_issues).toBe(0);
    expect(none.missing_dependencies).toEqual([]);
    expect(none.config_issues).toEqual([]);
    expect(JSON.stringify(source)).toBe(snapshot);
  });
});