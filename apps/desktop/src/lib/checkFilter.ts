import type {
  CheckDependencyIssue,
  CheckIncompatibilityIssue,
  CheckReport,
  CheckSeverity,
} from "./types";

/** 检查弹窗的七个问题类别（与卡片顺序一致，ADR 0040 D6）。 */
export const CHECK_CATEGORIES = [
  "version",
  "dependency",
  "compatibility",
  "load_order",
  "integrity",
  "duplicate",
  "configuration",
] as const;

export type CheckCategory = (typeof CHECK_CATEGORIES)[number];
export type CheckSeverityFilter = "all" | CheckSeverity;
export type CheckCategoryFilter = "all" | CheckCategory;

export interface CheckFilter {
  severity: CheckSeverityFilter;
  category: CheckCategoryFilter;
}

export const DEFAULT_CHECK_FILTER: CheckFilter = { severity: "all", category: "all" };

/** 与 CheckDialog 逐项严重度口径一致的缺失依赖严重度。 */
export function missingDependencySeverity(issue: CheckDependencyIssue): CheckSeverity {
  return issue.kind === "not_active" || issue.owner_active ? "error" : "warning";
}

/** 与 CheckDialog 逐项严重度口径一致的不兼容严重度。 */
export function incompatibilitySeverity(issue: CheckIncompatibilityIssue): CheckSeverity {
  return issue.both_active ? "error" : "warning";
}

export function isCheckFilterActive(filter: CheckFilter): boolean {
  return filter.severity !== "all" || filter.category !== "all";
}

/** 筛选后的空报告（未加载完成时占位；不含任何问题）。 */
export function emptyCheckReport(): CheckReport {
  return {
    active_mods: 0,
    inactive_mods: 0,
    total_issues: 0,
    error_count: 0,
    warning_count: 0,
    info_count: 0,
    game_version: null,
    missing_dependencies: [],
    incompatibilities: [],
    load_order_violations: [],
    invalid_mods: [],
    duplicate_packages: [],
    cycles: [],
    unknown_active_paths: 0,
    version_issues: [],
    config_issues: [],
  };
}

/**
 * 只过滤报告内容，不改原始报告、修复计划与完整性勾选集合。
 * 返回的新报告保留模组计数与游戏版本，各问题数组只含匹配项，计数按可见项重算。
 */
export function filterCheckReport(report: CheckReport, filter: CheckFilter): CheckReport {
  if (filter.severity === "all" && filter.category === "all") return report;
  const category = filter.category;
  const matches = (severity: CheckSeverity): boolean =>
    filter.severity === "all" || filter.severity === severity;
  const categoryOn = (target: CheckCategory): boolean =>
    category === "all" || category === target;

  const version_issues =
    categoryOn("version") && matches("warning") ? report.version_issues : [];
  const missing_dependencies = categoryOn("dependency")
    ? report.missing_dependencies.filter((issue) => matches(missingDependencySeverity(issue)))
    : [];
  const cycles = categoryOn("dependency") && matches("error") ? report.cycles : [];
  const incompatibilities = categoryOn("compatibility")
    ? report.incompatibilities.filter((issue) => matches(incompatibilitySeverity(issue)))
    : [];
  const load_order_violations =
    categoryOn("load_order") && matches("warning") ? report.load_order_violations : [];
  const invalid_mods = categoryOn("integrity") && matches("error") ? report.invalid_mods : [];
  const duplicate_packages =
    categoryOn("duplicate") && matches("warning") ? report.duplicate_packages : [];
  const config_issues = categoryOn("configuration")
    ? report.config_issues.filter((issue) => matches(issue.severity))
    : [];
  const unknown_active_paths =
    categoryOn("configuration") && matches("warning") ? report.unknown_active_paths : 0;

  const error_count =
    missing_dependencies.filter((issue) => missingDependencySeverity(issue) === "error").length +
    cycles.length +
    incompatibilities.filter((issue) => incompatibilitySeverity(issue) === "error").length +
    invalid_mods.length +
    config_issues.filter((issue) => issue.severity === "error").length;
  const warning_count =
    version_issues.length +
    missing_dependencies.filter((issue) => missingDependencySeverity(issue) === "warning").length +
    incompatibilities.filter((issue) => incompatibilitySeverity(issue) === "warning").length +
    load_order_violations.length +
    duplicate_packages.length +
    config_issues.filter((issue) => issue.severity === "warning").length +
    (unknown_active_paths > 0 ? 1 : 0);
  const info_count = config_issues.filter((issue) => issue.severity === "info").length;

  return {
    active_mods: report.active_mods,
    inactive_mods: report.inactive_mods,
    total_issues: error_count + warning_count + info_count,
    error_count,
    warning_count,
    info_count,
    game_version: report.game_version,
    missing_dependencies,
    incompatibilities,
    load_order_violations,
    invalid_mods,
    duplicate_packages,
    cycles,
    unknown_active_paths,
    version_issues,
    config_issues,
  };
}