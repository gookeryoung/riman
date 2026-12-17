import { errorMessage } from "./errors";
import { t } from "./i18n/index.svelte";
import { mods } from "./stores/mods.svelte";
import { toasts } from "./stores/toast.svelte";
import type { ModDeleteAction } from "./types";

/** 删除下拉菜单的选项顺序（与 Python 版 ModDeletionMenu 一致）。 */
export const DELETE_ACTIONS: readonly ModDeleteAction[] = [
  "delete",
  "delete_keep_dds",
  "delete_dds_only",
  "delete_unsubscribe",
  "delete_resubscribe",
];

const STEAM_DELETE_ACTIONS: readonly ModDeleteAction[] = ["delete_unsubscribe", "delete_resubscribe"];

export function isSteamDeleteAction(action: ModDeleteAction): boolean {
  return STEAM_DELETE_ACTIONS.includes(action);
}

/** 下拉项文案的 i18n key。 */
export function deleteActionLabelKey(action: ModDeleteAction): string {
  return `mods.delete.${action}`;
}

/** 确认对话框标题 / 正文 / 确认按钮的 i18n key。 */
export function deleteTitleKey(action: ModDeleteAction): string {
  return `confirm.delete.${action}.title`;
}

export function deleteMessageKey(action: ModDeleteAction): string {
  return `confirm.delete.${action}.body`;
}

export function deleteConfirmKey(action: ModDeleteAction): string {
  return `confirm.delete.${action}.confirm`;
}

/** 所选模组里带 Workshop 来源的个数（仅用于确认文案与前置提示，服务端仍会校验编号）。 */
export function countSteamMods(ids: readonly string[]): number {
  const sources = new Map<string, string>();
  for (const item of [...mods.active.items, ...mods.inactive.items]) {
    sources.set(item.id, item.source);
  }
  return ids.filter((id) => {
    const source = sources.get(id);
    return source === "workshop" || source === "steamcmd";
  }).length;
}

/** 提交删除并汇总 toast；失败时弹错误 toast 并返回 false（ADR 0020）。 */
export async function runModDelete(
  action: ModDeleteAction,
  ids: readonly string[],
): Promise<boolean> {
  const unique = [...new Set(ids)];
  if (unique.length === 0) return false;
  try {
    const result = await mods.deleteMods(action, unique);
    const doneKey =
      action === "delete_keep_dds"
        ? "mods.delete.done_keep_dds"
        : action === "delete_dds_only"
          ? "mods.delete.done_dds_only"
          : "mods.delete.done";
    if (result.deleted.length > 0) {
      toasts.push(t(doneKey, { count: result.deleted.length }), "success");
    }
    if (result.skipped.length > 0) {
      toasts.push(t("mods.delete.skipped_official", { count: result.skipped.length }), "info");
    }
    if (result.failed.length > 0) {
      toasts.push(t("mods.delete.failed", { count: result.failed.length }), "error");
    }
    if (result.warning) {
      toasts.push(result.warning, "error", 6000);
    }
    if (result.subscription_task_id) {
      toasts.push(t("mods.delete.steam_queued"), "success");
    }
    return true;
  } catch (error) {
    toasts.push(errorMessage(error), "error");
    return false;
  }
}