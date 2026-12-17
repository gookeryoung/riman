import type { WorkshopUpdateItem, WorkshopUpdateSource, WorkshopUpdateState } from "./types";

/** 面板分组顺序：有更新 → 需下载 → 需检查。 */
export const WORKSHOP_UPDATE_STATES: readonly WorkshopUpdateState[] = [
  "update_available",
  "needs_download",
  "needs_check",
];

export interface WorkshopUpdateGroup {
  state: WorkshopUpdateState;
  items: WorkshopUpdateItem[];
}

/** 按状态分组，保持每组的服务端排序。 */
export function groupWorkshopUpdates(items: readonly WorkshopUpdateItem[]): WorkshopUpdateGroup[] {
  return WORKSHOP_UPDATE_STATES.map((state) => ({
    state,
    items: items.filter((item) => item.state === state),
  })).filter((group) => group.items.length > 0);
}

/** 取所选条目里指定来源的 pfid（去重保序）。 */
export function pfidsForSource(
  items: readonly WorkshopUpdateItem[],
  selectedIds: readonly string[],
  source: WorkshopUpdateSource,
): string[] {
  const selected = new Set(selectedIds);
  const seen = new Set<string>();
  const result: string[] = [];
  for (const item of items) {
    if (!selected.has(item.id) || item.source !== source) continue;
    const pfid = item.published_file_id.trim();
    if (!pfid || seen.has(pfid)) continue;
    seen.add(pfid);
    result.push(pfid);
  }
  return result;
}

/** 列表刷新后去掉已不存在或不再可更新的选择。 */
export function pruneSelection(
  items: readonly WorkshopUpdateItem[],
  selectedIds: readonly string[],
): string[] {
  const available = new Set(items.map((item) => item.id));
  return selectedIds.filter((id) => available.has(id));
}

export function workshopStateLabelKey(state: WorkshopUpdateState): string {
  return `workshop.updates.state.${state}`;
}

export function workshopSourceLabelKey(source: WorkshopUpdateSource): string {
  return `workshop.updates.source.${source}`;
}