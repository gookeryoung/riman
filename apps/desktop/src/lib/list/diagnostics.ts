import type {
  CheckReport,
  ModDiagnosticItem,
  ModDiagnosticsResponse,
  ModIssueFlags,
  ModIssueKind,
} from "../types";

/** 行内诊断徽标的固定顺序（ADR 0040 D2 / D3）。 */
export const DIAGNOSTIC_KINDS: readonly ModIssueKind[] = [
  "missing_dependency",
  "load_order",
  "duplicate",
  "version_mismatch",
];

export interface DiagnosticBadgeMeta {
  icon: "layers" | "sort" | "copy" | "refresh";
  labelKey: string;
}

/** 四类徽标的图标与 i18n key；与固定顺序一一对应。 */
export const DIAGNOSTIC_META: Record<ModIssueKind, DiagnosticBadgeMeta> = {
  missing_dependency: { icon: "layers", labelKey: "list.issue.missing_dependency" },
  load_order: { icon: "sort", labelKey: "list.issue.load_order" },
  duplicate: { icon: "copy", labelKey: "list.issue.duplicate" },
  version_mismatch: { icon: "refresh", labelKey: "list.issue.version_mismatch" },
};

export function emptyIssueFlags(): ModIssueFlags {
  return {
    missing_dependency: false,
    load_order: false,
    duplicate: false,
    version_mismatch: false,
  };
}

/**
 * 把 `/api/mods/diagnostics` 的条目编码为 `id → flags` 索引。
 * 重复 id 取并集；未知问题码忽略。
 */
export function issueFlagsFromItems(
  items: readonly ModDiagnosticItem[],
): Record<string, ModIssueFlags> {
  const out: Record<string, ModIssueFlags> = {};
  for (const item of items) {
    if (!item.id) continue;
    const flags = out[item.id] ?? emptyIssueFlags();
    for (const kind of item.kinds) {
      if (kind in flags) flags[kind] = true;
    }
    out[item.id] = flags;
  }
  return out;
}

/** 从未知结构较宽的响应合并（保持供测试与 mock 使用）。 */
export function issueFlagsFromResponse(
  response: ModDiagnosticsResponse,
): Record<string, ModIssueFlags> {
  return issueFlagsFromItems(response.items);
}

/** 按固定顺序列出某模组命中的徽标种类。 */
export function issueKindsOf(flags: ModIssueFlags | undefined): ModIssueKind[] {
  if (!flags) return [];
  return DIAGNOSTIC_KINDS.filter((kind) => flags[kind]);
}

/**
 * 与 server `mod_diagnostics::diagnostics_from_view` 相同的归并规则：
 * 缺失依赖标 owner、顺序违规标 owner、重复标 kept 与 duplicate 双方、
 * 版本不匹配仅 `version_mismatch`（排除 `use_this_instead`）。供 `?mock=1` 使用。
 */
export function diagnosticItemsFromReport(report: CheckReport): ModDiagnosticItem[] {
  const map = new Map<string, Set<ModIssueKind>>();
  const mark = (id: string | null | undefined, kind: ModIssueKind) => {
    if (!id) return;
    const current = map.get(id) ?? new Set<ModIssueKind>();
    current.add(kind);
    map.set(id, current);
  };
  for (const issue of report.missing_dependencies) mark(issue.owner_id, "missing_dependency");
  for (const issue of report.load_order_violations) mark(issue.owner_id, "load_order");
  for (const issue of report.duplicate_packages) {
    mark(issue.kept_id, "duplicate");
    mark(issue.duplicate_id, "duplicate");
  }
  for (const issue of report.version_issues) {
    if (issue.code === "version_mismatch") mark(issue.id, "version_mismatch");
  }
  return [...map.entries()]
    .sort(([left], [right]) => left.localeCompare(right))
    .map(([id, kinds]) => ({
      id,
      kinds: DIAGNOSTIC_KINDS.filter((kind) => kinds.has(kind)),
    }));
}