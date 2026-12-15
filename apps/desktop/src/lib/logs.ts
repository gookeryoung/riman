import type { LogFilter, LogLevel, LogLine, LogStats } from "./types";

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