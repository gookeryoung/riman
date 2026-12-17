/** 展示层的小工具：只做格式化与校验，不含业务规则。 */

const BYTE_UNITS = ["B", "KB", "MB", "GB", "TB"] as const;

export function formatBytes(bytes: number | null, locale = "zh-CN"): string {
  if (bytes === null || !Number.isFinite(bytes) || bytes < 0) return "—";
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < BYTE_UNITS.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const digits = unit === 0 ? 0 : value >= 100 ? 0 : 1;
  const formatted = new Intl.NumberFormat(locale, {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  }).format(value);
  return `${formatted} ${BYTE_UNITS[unit]}`;
}

export function formatUnix(seconds: number | null, locale = "zh-CN"): string {
  if (seconds === null || !Number.isFinite(seconds) || seconds <= 0) return "—";
  return new Intl.DateTimeFormat(locale, {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  }).format(new Date(seconds * 1000));
}

/** 精确到秒的 Unix 秒格式化（设置页上次检测时间等）；0 与非正数显示 —。 */
export function formatUnixSeconds(seconds: number | null, locale = "zh-CN"): string {
  if (seconds === null || !Number.isFinite(seconds) || seconds <= 0) return "—";
  return new Intl.DateTimeFormat(locale, {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  }).format(new Date(seconds * 1000));
}

/** 只接受 #rgb/#rrggbb/#rrggbbaa，避免把任意字符串塞进 style。 */
export function safeCssColor(value: string | null | undefined): string | null {
  if (!value) return null;
  return /^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/.test(value) ? value : null;
}

/** 版本标签文案：空版本返回 null；缺 v 前缀时补 v（如 1.2.3 → v1.2.3）。 */
export function formatVersionTag(version: string | null | undefined): string | null {
  const text = version?.trim();
  if (!text) return null;
  return /^v/i.test(text) ? text : `v${text}`;
}

export function truncate(text: string, max: number): string {
  if (max <= 0) return "";
  return text.length <= max ? text : `${text.slice(0, Math.max(0, max - 1))}…`;
}

/** 把 0–100 的进度收敛到整数；未知进度返回 null。 */
export function normalizeProgress(progress: number | null): number | null {
  if (progress === null || !Number.isFinite(progress)) return null;
  return Math.min(100, Math.max(0, Math.round(progress)));
}