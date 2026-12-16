/**
 * 固定行高 windowing。
 *
 * 只做纯计算，不碰 DOM：组件把 scrollTop / 视口高度喂进来，拿回要渲染的区间。
 * 行高固定是 ADR 0007 D3 的前提，不要在这里引入测量分支。
 */

/** 必须与 app.css 的 `--row-height` 保持同步（ADR 0010 I4）。 */
export const DEFAULT_ROW_HEIGHT = 30;
export const DEFAULT_OVERSCAN = 10;

export interface WindowInput {
  scrollTop: number;
  viewportHeight: number;
  rowHeight: number;
  count: number;
  overscan?: number;
}

export interface RowWindow {
  /** 渲染区间 [start, end)。 */
  start: number;
  end: number;
  /** 区间首行相对滚动内容顶部的像素偏移。 */
  offset: number;
  /** 滚动内容总高度。 */
  total: number;
}

export function maxScrollTop(count: number, rowHeight: number, viewportHeight: number): number {
  return Math.max(0, count * rowHeight - Math.max(0, viewportHeight));
}

export function clampScrollTop(
  scrollTop: number,
  count: number,
  rowHeight: number,
  viewportHeight: number,
): number {
  if (!Number.isFinite(scrollTop)) return 0;
  return Math.min(Math.max(0, scrollTop), maxScrollTop(count, rowHeight, viewportHeight));
}

export function computeWindow(input: WindowInput): RowWindow {
  const rowHeight = Math.max(1, input.rowHeight);
  const count = Math.max(0, Math.trunc(input.count));
  const viewportHeight = Math.max(0, input.viewportHeight);
  const overscan = Math.max(0, Math.trunc(input.overscan ?? DEFAULT_OVERSCAN));
  const total = count * rowHeight;

  if (count === 0) return { start: 0, end: 0, offset: 0, total };

  const scrollTop = clampScrollTop(input.scrollTop, count, rowHeight, viewportHeight);
  const firstVisible = Math.floor(scrollTop / rowHeight);
  const lastVisible = Math.ceil((scrollTop + viewportHeight) / rowHeight);

  const start = Math.max(0, firstVisible - overscan);
  const end = Math.min(count, Math.max(firstVisible + 1, lastVisible) + overscan);

  return { start, end, offset: start * rowHeight, total };
}

/** 指针落在哪一行；用于单选 / shift 连选。越界时收敛到首尾。 */
export function rowIndexAt(
  viewportY: number,
  scrollTop: number,
  rowHeight: number,
  count: number,
): number {
  if (count <= 0) return -1;
  const index = Math.floor((scrollTop + viewportY) / Math.max(1, rowHeight));
  return Math.min(count - 1, Math.max(0, index));
}

/**
 * 拖拽落点：行与行之间取最近边界，返回值是「插入到第几个元素之前」。
 * 0 表示插到最前，count 表示追加到最后。
 */
export function insertionIndexAt(
  viewportY: number,
  scrollTop: number,
  rowHeight: number,
  count: number,
): number {
  const index = Math.round((scrollTop + viewportY) / Math.max(1, rowHeight));
  return Math.min(count, Math.max(0, index));
}