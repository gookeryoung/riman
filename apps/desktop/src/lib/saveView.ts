import type { SaveModGroup, SaveModItem } from "./types";

/** 存档详情分组的固定展示顺序（ADR 0039 D6）：组内保持服务端返回的存档顺序。 */
export const SAVE_GROUP_ORDER: readonly SaveModGroup[] = [
  "same",
  "disabled",
  "missing",
  "order_changed",
];

export interface SaveGroupBucket {
  group: SaveModGroup;
  items: SaveModItem[];
}

/** 把服务端按存档顺序返回的 mods 拆成四组；空组不返回。 */
export function groupSaveMods(mods: readonly SaveModItem[]): SaveGroupBucket[] {
  return SAVE_GROUP_ORDER.map((group) => ({
    group,
    items: mods.filter((item) => item.group === group),
  })).filter((bucket) => bucket.items.length > 0);
}