/**
 * 跨列表拖拽的会话状态机（纯函数）。
 *
 * 组件负责指针事件、命中测试与自动滚动，这里只维护「拖谁、从哪来、放到哪」。
 * 独立成模块是为了能对边界做单测：自研拖拽最容易错的是同一列表内的索引换算。
 */

import type { ListId } from "../types";

export const DRAG_THRESHOLD = 4;

export interface Point {
  x: number;
  y: number;
}

export interface DropTarget {
  list: ListId;
  /** 插入位置（按目标列表当前渲染顺序，含被拖拽项）。 */
  index: number;
}

export interface DragSession {
  pointer_id: number;
  /** 被拖拽项 id，按原列表顺序。 */
  ids: string[];
  /** 被拖拽项在原列表中的下标，与 ids 同序。 */
  indices: number[];
  source: ListId;
  origin: Point;
  point: Point;
  target: DropTarget | null;
  /** 是否越过阈值（未越过仍算点击，不显示拖影）。 */
  moved: boolean;
}

export interface BeginDragInput {
  pointer_id: number;
  ids: string[];
  indices: number[];
  source: ListId;
  point: Point;
}

export interface DropPayload {
  ids: string[];
  source: ListId;
  target: DropTarget;
}

export function beginDrag(input: BeginDragInput): DragSession {
  return {
    pointer_id: input.pointer_id,
    ids: [...input.ids],
    indices: [...input.indices],
    source: input.source,
    origin: { ...input.point },
    point: { ...input.point },
    target: null,
    moved: false,
  };
}

/** 指针移动：更新位置与落点；越过阈值后才进入「拖拽中」。 */
export function moveDrag(
  session: DragSession,
  point: Point,
  target: DropTarget | null,
  threshold = DRAG_THRESHOLD,
): DragSession {
  const dx = point.x - session.origin.x;
  const dy = point.y - session.origin.y;
  const moved = session.moved || Math.hypot(dx, dy) >= threshold;
  return {
    ...session,
    point: { ...point },
    target,
    moved,
  };
}

export function isDragging(session: DragSession): boolean {
  return session.moved;
}

export function cancelDrag(_session: DragSession): null {
  return null;
}

/**
 * 同一列表内拖拽时，落点索引要扣掉「被移走的、位于落点之前的项」。
 * 目标列表不同则原样返回。
 */
export function adjustIndexForRemoval(
  indices: readonly number[],
  targetIndex: number,
  sameList: boolean,
): number {
  if (!sameList) return targetIndex;
  const before = indices.filter((index) => index < targetIndex).length;
  return Math.max(0, targetIndex - before);
}

/** 结束拖拽：没越过阈值、没有落点、或拖拽项为空时返回 null（按点击处理）。 */
export function dropPayload(session: DragSession): DropPayload | null {
  if (!session.moved || !session.target || session.ids.length === 0) return null;
  const sameList = session.target.list === session.source;
  const index = adjustIndexForRemoval(session.indices, session.target.index, sameList);
  return {
    ids: [...session.ids],
    source: session.source,
    target: { list: session.target.list, index },
  };
}

/** 把一组 id 从数组里摘掉，保持其余顺序。 */
export function removeIds<T extends { id: string }>(items: readonly T[], ids: readonly string[]): T[] {
  const removing = new Set(ids);
  return items.filter((item) => !removing.has(item.id));
}

/** 按索引插入一组项；索引超界时追加。 */
export function insertAt<T>(items: readonly T[], index: number, inserting: readonly T[]): T[] {
  const at = Math.min(Math.max(0, index), items.length);
  return [...items.slice(0, at), ...inserting, ...items.slice(at)];
}

/** 把同一列表内的移动合并成一次数组操作（保持被拖项之间的相对顺序）。 */
export function moveWithin<T extends { id: string }>(
  items: readonly T[],
  ids: readonly string[],
  targetIndex: number,
): T[] {
  const moving = items.filter((item) => ids.includes(item.id));
  const rest = removeIds(items, ids);
  const indices = items
    .map((item, index) => (ids.includes(item.id) ? index : -1))
    .filter((index) => index >= 0);
  return insertAt(rest, adjustIndexForRemoval(indices, targetIndex, true), moving);
}