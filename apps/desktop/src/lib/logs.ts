import type {
  LogFilter,
  LogLevel,
  LogLine,
  LogStats,
  ModSummary,
  PlayerLogReport,
} from "./types";

/** Player.log 的本地分析：分类、统计、过滤、路径脱敏。全部为纯函数。 */

const EXCEPTION = /exception|traceback|^\s*at\s/i;
const ERROR = /\berror\b|\bfailed\b|\bfatal\b|\bcritical\b|\[e\]/i;
const WARNING = /\bwarning\b|\bwarn\b|\bdeprecat(ed|ion)?\b|\[w\]/i;
const KEYBIND = /key binding conflict/i;
const MOD_ISSUE = /\[[^\]]+\].*\b(issue|conflict)\b|mod.*\b(conflict|issue)\b/i;
const INFO = /\b(info|initialized|loaded|starting|started|done|success|complete)\b/i;

export function classifyLine(text: string): LogLevel {
  if (EXCEPTION.test(text)) return "exception";
  if (ERROR.test(text)) return "error";
  if (WARNING.test(text)) return "warning";
  if (KEYBIND.test(text)) return "keybind";
  if (MOD_ISSUE.test(text)) return "mod_issue";
  if (INFO.test(text)) return "info";
  return "other";
}

export function emptyLogStats(): LogStats {
  return {
    total: 0,
    info: 0,
    warning: 0,
    error: 0,
    exception: 0,
    keybind: 0,
    mod_issue: 0,
    other: 0,
  };
}

export function computeLogStats(lines: readonly LogLine[]): LogStats {
  const stats = emptyLogStats();
  for (const line of lines) {
    stats.total += 1;
    stats[line.level] += 1;
  }
  return stats;
}

export function filterLog(
  lines: readonly LogLine[],
  filter: LogFilter,
  query: string,
): LogLine[] {
  const needle = query.trim().toLowerCase();
  return lines.filter((line) => {
    if (filter !== "all" && line.level !== filter) return false;
    return needle ? line.text.toLowerCase().includes(needle) : true;
  });
}

/** 把 C:\... 与 /home/... 之类的绝对路径替换掉，避免把用户目录带进界面。 */
export function scrubPaths(text: string): string {
  return text
    .replace(/[A-Za-z]:\\[^\s"']+/g, "<path>")
    .replace(/\/(?:Users|home|tmp|var|opt)\/[^\s"']+/g, "<path>");
}

export interface HighlightPart {
  text: string;
  match: boolean;
}

/** 搜索词高亮切片；返回文本片段，调用方用普通文本节点渲染，避免 `{@html}`。 */
export function highlightParts(text: string, query: string, limit = 200): HighlightPart[] {
  const needle = query.trim();
  if (!needle) return [{ text: text.slice(0, limit), match: false }];
  const lowerText = text.toLowerCase();
  const lowerNeedle = needle.toLowerCase();
  const parts: HighlightPart[] = [];
  let cursor = 0;
  while (cursor < text.length && parts.length < 800) {
    const index = lowerText.indexOf(lowerNeedle, cursor);
    if (index < 0) break;
    if (index > cursor) parts.push({ text: text.slice(cursor, index), match: false });
    parts.push({ text: text.slice(index, index + needle.length), match: true });
    cursor = index + needle.length;
  }
  if (cursor < text.length) parts.push({ text: text.slice(cursor), match: false });
  return parts;
}

export function logToText(lines: readonly LogLine[]): string {
  return lines.map((line) => `${line.number}\t${scrubPaths(line.text)}`).join("\n");
}

/** 日志文件身份：大小或修改时间变化时，旧书签失效（ADR 0019 D6）。 */
export function logSignature(report: Pick<PlayerLogReport, "size" | "modified_at">): string {
  return `${report.size}:${report.modified_at ?? "none"}`;
}

export function serializeBookmarks(signature: string, lines: readonly number[]): string {
  const normalized = [...new Set(lines)]
    .filter((line) => Number.isInteger(line) && line > 0)
    .sort((left, right) => left - right);
  return JSON.stringify({ signature, lines: normalized });
}

export function parseBookmarks(raw: string | null | undefined, signature: string): number[] {
  if (!raw) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return [];
    const record = parsed as { signature?: unknown; lines?: unknown };
    if (record.signature !== signature || !Array.isArray(record.lines)) return [];
    return [
      ...new Set(
        record.lines.filter(
          (line): line is number => Number.isInteger(line) && (line as number) > 0,
        ),
      ),
    ].sort((left, right) => left - right);
  } catch {
    return [];
  }
}

export interface LogModCandidate {
  key: string;
  label: string;
  needles: string[];
}

/** 从已加载模组的 About 名称 / packageId 生成日志过滤候选。 */
export function buildLogModCandidates(
  mods: readonly Pick<ModSummary, "name" | "package_id">[],
): LogModCandidate[] {
  const byKey = new Map<string, { label: string; needles: Map<string, string> }>();
  for (const mod of mods) {
    const name = mod.name.trim();
    const packageId = mod.package_id.trim();
    if (!name && !packageId) continue;
    const key = (packageId || name).toLowerCase();
    const existing = byKey.get(key);
    const needles = existing?.needles ?? new Map<string, string>();
    for (const value of [name, packageId]) {
      const lowered = value.toLowerCase();
      if (lowered && !needles.has(lowered)) needles.set(lowered, value);
    }
    const labelParts = [name, packageId].filter(
      (value, index, values) => value && values.indexOf(value) === index,
    );
    byKey.set(key, {
      label: labelParts.join(" · ") || name || packageId,
      needles,
    });
  }
  return [...byKey.entries()]
    .map(([key, entry]) => ({
      key,
      label: entry.label,
      needles: [...entry.needles.values()],
    }))
    .sort((left, right) => left.label.localeCompare(right.label, "zh-Hans-CN"));
}

export function filterLogByMod(
  lines: readonly LogLine[],
  candidate: LogModCandidate | null,
): LogLine[] {
  if (!candidate || candidate.needles.length === 0) return [...lines];
  const needles = candidate.needles.map((needle) => needle.toLowerCase());
  return lines.filter((line) => {
    const text = line.text.toLowerCase();
    return needles.some((needle) => text.includes(needle));
  });
}