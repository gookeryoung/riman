import { getApi } from "./client";
import { errorMessage } from "./errors";
import { t } from "./i18n/index.svelte";
import { tasks } from "./stores/tasks.svelte";
import { toasts } from "./stores/toast.svelte";
import type { SteamSubscriptionAction } from "./types";

/** 确认对话框标题的 i18n key。 */
export function subscriptionTitleKey(action: SteamSubscriptionAction): string {
  return `integrations.steam.${action}.confirm_title`;
}

/** 确认对话框正文的 i18n key。 */
export function subscriptionMessageKey(action: SteamSubscriptionAction): string {
  return `integrations.steam.${action}.confirm_message`;
}

/** 确认按钮文案的 i18n key。 */
export function subscriptionConfirmKey(action: SteamSubscriptionAction): string {
  return `integrations.steam.${action}.confirm`;
}

/**
 * 提交 Steamworks 订阅 / 取消订阅 / 重新订阅任务（ADR 0018 D5 / D6）。
 * 失败时弹错误 toast 并返回 false；成功时提示已入队并刷新任务列表。
 */
export async function runSteamSubscription(
  action: SteamSubscriptionAction,
  pfids: readonly string[],
): Promise<boolean> {
  const ids = [...new Set(pfids.map((value) => value.trim()).filter(Boolean))];
  if (ids.length === 0) return false;
  try {
    await getApi().steamSubscription(action, ids);
    toasts.push(t("integrations.steam.subscribe.queued", { count: ids.length }), "success");
    await tasks.load();
    return true;
  } catch (error) {
    toasts.push(errorMessage(error), "error");
    return false;
  }
}