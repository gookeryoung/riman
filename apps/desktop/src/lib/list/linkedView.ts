import type { ModSummary } from "../types";

/** 联动块内某一行在连线中的位置。 */
export type LinkRailPosition = "first" | "middle" | "last";

/** 联动视图的展示顺序（ADR 0035）：
 * 把每个联动集的可见成员聚到该集**首个成员**所在的位置，成员内部保持原相对顺序；
 * 未联动模组保持原相对顺序不变。只重排展示，不修改实际列表顺序。
 *
 * 以传入数组身份缓存：Svelte 列表每次加载 / 筛选都会替换数组，同一数组在开关联动视图
 * 或重复派生时复用结果，避免 2000+ 行再次全量扫描。
 */
const groupedCache = new WeakMap<readonly ModSummary[], ModSummary[]>();

export function groupLinkedItems<T extends ModSummary>(items: readonly T[]): T[] {
  const cached = groupedCache.get(items);
  if (cached) return cached as T[];
  const byLink = new Map<number, T[]>();
  for (const item of items) {
    if (item.link_id === null) continue;
    const members = byLink.get(item.link_id);
    if (members) members.push(item);
    else byLink.set(item.link_id, [item]);
  }
  const emitted = new Set<number>();
  const out: T[] = [];
  for (const item of items) {
    if (item.link_id === null) {
      out.push(item);
      continue;
    }
    if (emitted.has(item.link_id)) continue;
    emitted.add(item.link_id);
    const members = byLink.get(item.link_id);
    if (members) out.push(...members);
    else out.push(item);
  }
  groupedCache.set(items, out);
  return out;
}

export interface LinkLayout {
  rails: Map<string, LinkRailPosition>;
  lastIds: Map<string, string>;
}

const layoutCache = new WeakMap<readonly ModSummary[], LinkLayout>();

/**
 * 一次遍历同时生成连线位置与块尾映射，并按数组身份缓存（调用方只读使用返回的 Map）。
 */
export function linkLayout(items: readonly ModSummary[]): LinkLayout {
  const cached = layoutCache.get(items);
  if (cached) return cached;
  const rails = new Map<string, LinkRailPosition>();
  const lastIds = new Map<string, string>();
  let i = 0;
  while (i < items.length) {
    const item = items[i];
    if (!item) break;
    const linkId = item.link_id;
    if (linkId === null) {
      i += 1;
      continue;
    }
    let j = i + 1;
    while (j < items.length && items[j]?.link_id === linkId) j += 1;
    if (j - i >= 2) {
      const last = items[j - 1];
      for (let k = i; k < j; k += 1) {
        const member = items[k];
        if (!member) continue;
        rails.set(member.id, k === i ? "first" : k === j - 1 ? "last" : "middle");
        if (last) lastIds.set(member.id, last.id);
      }
    }
    i = j;
  }
  const layout = { rails, lastIds };
  layoutCache.set(items, layout);
  return layout;
}

/**
 * 给展示顺序里连续且至少 2 行的联动成员标注连线端点：首行 first、中间 middle、尾行 last。
 * 只有单个可见成员的联动集不画线（其余成员可能被筛选或在另一列表）。
 */
export function linkRailMap(items: readonly ModSummary[]): Map<string, LinkRailPosition> {
  return linkLayout(items).rails;
}

/**
 * 联动块内每个可见成员 id → 该块最后一个可见成员 id（仅块长度 ≥ 2）。
 * 用于联动视图下把落在块中间的分隔线锚点挪到块尾，避免把连线拆断。
 */
export function linkBlockLastIds(items: readonly ModSummary[]): Map<string, string> {
  return linkLayout(items).lastIds;
}

/**
 * 把联动视图里的落点下标换算成原顺序里的锚点 id（null = 追加到末尾）。
 * - `removedIds`：同一列表拖动时已经从展示列表里拿掉的被拖动行；
 * - 落点指向联动块内部时吸附到该块首行；指向本次展开的成员（`skipIds`）时跳过；
 * - 未联动项直接作为锚点。
 */
export function resolveDisplayAnchor(
  display: readonly ModSummary[],
  index: number,
  skipIds: ReadonlySet<string>,
  removedIds?: ReadonlySet<string>,
): string | null {
  const residual = removedIds
    ? display.filter((item) => !removedIds.has(item.id))
    : display;
  let i = Math.max(0, Math.min(index, residual.length));
  while (i < residual.length) {
    const item = residual[i];
    if (!item) break;
    if (skipIds.has(item.id)) {
      i += 1;
      continue;
    }
    const linkId = item.link_id;
    if (linkId !== null) {
      let k = i;
      while (k > 0 && residual[k - 1]?.link_id === linkId) k -= 1;
      const first = residual[k];
      if (first) return first.id;
    }
    return item.id;
  }
  return null;
}