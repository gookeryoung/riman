import { getApi } from "../client";
import { errorMessage } from "../errors";
import { t } from "../i18n/index.svelte";
import type { SteamStatus } from "../types";
import { settings } from "./settings.svelte";

class SteamStatusStore {
  data = $state<SteamStatus | null>(null);
  loading = $state(false);
  error = $state<string | null>(null);

  /** 重新读取 `GET /api/steam/status`（只读进程探测；Steam 已在运行时会触发一次 Steamworks 探测，不拉起 Steam）。 */
  async load(): Promise<void> {
    this.loading = true;
    this.error = null;
    try {
      this.data = await getApi().getSteamStatus();
    } catch (error) {
      this.error = errorMessage(error);
    } finally {
      this.loading = false;
    }
  }

  /** 订阅类动作的门控（ADR 0018 D6 / ADR 0024）：集成开启、Steamworks 已就绪且 Steam 仍在运行。 */
  get canSubscribe(): boolean {
    return Boolean(
      settings.data.steam_client_integration &&
        this.data?.steamworks === "ready" &&
        this.data.steam_running,
    );
  }

  /** 门控未通过时的准确原因（区分集成关闭 / 未编译 Steamworks / Steam 未运行 / 尚未就绪）。 */
  get subscriptionHint(): string {
    if (!settings.data.steam_client_integration) {
      return "integrations.steam.subscribe.needsIntegration";
    }
    if (this.data?.steamworks === "disabled") {
      return "integrations.steam.subscribe.unsupported";
    }
    if (this.data && !this.data.steam_running) {
      return "integrations.steam.subscribe.steamNotRunning";
    }
    return "integrations.steam.subscribe.unavailable";
  }

  /**
   * 动作前兜底刷新（ADR 0024）：Steam 客户端已启动但状态缓存还没就绪时，
   * 重新读取状态（server 会在 Steam 运行时自动探测一次 Steamworks）再判定。
   */
  async refreshIfNeeded(): Promise<boolean> {
    if (this.canSubscribe) return true;
    if (!settings.data.steam_client_integration) return false;
    await this.load();
    return this.canSubscribe;
  }
}

export const steamStatus = new SteamStatusStore();

export function steamSubscriptionHint(canSubscribe: boolean): string {
  return canSubscribe ? "" : t(steamStatus.subscriptionHint);
}