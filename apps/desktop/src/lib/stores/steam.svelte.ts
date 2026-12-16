import { getApi } from "../client";
import { errorMessage } from "../errors";
import { t } from "../i18n/index.svelte";
import type { SteamStatus } from "../types";
import { settings } from "./settings.svelte";

class SteamStatusStore {
  data = $state<SteamStatus | null>(null);
  loading = $state(false);
  error = $state<string | null>(null);

  /** 重新读取 `GET /api/steam/status`（只读轮询，不拉起 Steam）。 */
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

  /** 订阅类动作的门控（ADR 0018 D6）：集成开关开启且 Steamworks 已就绪。 */
  get canSubscribe(): boolean {
    return Boolean(
      settings.data.steam_client_integration && this.data?.steamworks === "ready",
    );
  }
}

export const steamStatus = new SteamStatusStore();

export function steamSubscriptionHint(canSubscribe: boolean): string {
  return canSubscribe ? "" : t("integrations.steam.subscribe.unavailable");
}