/** 加载耗时历史（ADR 0042 F9）的纯展示与检测工具。 */

/** 与 core 解析器一致的完成界标（不区分大小写）。 */
export const LOAD_COMPLETE_MARKERS = [
  "main menu loaded",
  "loading finished",
  "startup complete",
] as const;

export const LOAD_HISTORY_PAGE_SIZE = 50;

/** 日志里是否已出现启动完成界标（用于轮询检测到变化后决定是否 sync）。 */
export function hasLoadCompleteMarker(
  lines: readonly { text: string }[],
): boolean {
  return lines.some((line) => {
    const lowered = line.text.toLowerCase();
    return LOAD_COMPLETE_MARKERS.some((marker) => lowered.includes(marker));
  });
}

/** 耗时展示：1 秒以下按毫秒，否则按秒保留一位小数。 */
export function formatDurationMs(ms: number): string {
  if (!Number.isFinite(ms)) return "—";
  const abs = Math.abs(ms);
  if (abs < 1000) return `${Math.round(ms)} ms`;
  return `${(ms / 1000).toFixed(1)} s`;
}

/** 带符号的耗时差（相邻记录变化、估算增减）。 */
export function formatSignedMs(ms: number): string {
  if (!Number.isFinite(ms)) return "—";
  if (ms === 0) return "0 ms";
  return `${ms > 0 ? "+" : "-"}${formatDurationMs(Math.abs(ms))}`;
}

/** 把耗时序列映射为 SVG polyline 的 points（无第三方图表依赖）。 */
export function trendPoints(
  values: readonly number[],
  width = 520,
  height = 120,
  padding = 8,
): string {
  if (values.length === 0) return "";
  const finite = values.map((value) => (Number.isFinite(value) ? value : 0));
  const min = Math.min(...finite);
  const max = Math.max(...finite);
  const span = max - min;
  const innerWidth = Math.max(1, width - padding * 2);
  const innerHeight = Math.max(1, height - padding * 2);
  const step = finite.length > 1 ? innerWidth / (finite.length - 1) : 0;
  return finite
    .map((value, index) => {
      const x =
        finite.length > 1 ? padding + index * step : padding + innerWidth / 2;
      const ratio = span > 0 ? (value - min) / span : 0.5;
      const y = padding + (1 - ratio) * innerHeight;
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");
}