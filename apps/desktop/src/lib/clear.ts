import type { ModSummary } from "./types";

/** 官方本体与 DLC 的 packageId（顺序对齐 Python `app/utils/constants.py`）。 */
export const BASE_GAME_PACKAGE_ID = "ludeon.rimworld";
export const DLC_PACKAGE_IDS: readonly string[] = [
  "ludeon.rimworld.royalty",
  "ludeon.rimworld.ideology",
  "ludeon.rimworld.biotech",
  "ludeon.rimworld.anomaly",
  "ludeon.rimworld.odyssey",
];

/** 「清除」时保留在活动列表里的官方 packageId（按加载顺序）。 */
export function clearKeepPackageIds(clearMovesDlc: boolean): string[] {
  return clearMovesDlc ? [BASE_GAME_PACKAGE_ID] : [BASE_GAME_PACKAGE_ID, ...DLC_PACKAGE_IDS];
}

/** 按 Python `_do_clear` 口径挑出保留的官方模组 id（本体 / DLC 按规范顺序）。 */
export function clearKeepModIds(
  all: readonly Pick<ModSummary, "id" | "package_id" | "source" | "valid">[],
  clearMovesDlc: boolean,
): string[] {
  const keep: string[] = [];
  for (const packageId of clearKeepPackageIds(clearMovesDlc)) {
    const match = all.find(
      (item) =>
        item.valid &&
        item.source === "expansion" &&
        item.package_id.toLowerCase() === packageId,
    );
    if (match && !keep.includes(match.id)) keep.push(match.id);
  }
  return keep;
}