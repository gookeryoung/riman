import { getApi } from "../client";
import { errorMessage } from "../errors";
import type { ToolsStatus } from "../types";

class ToolsStatusStore {
  data = $state<ToolsStatus | null>(null);
  loading = $state(false);
  error = $state<string | null>(null);

  private inFlight: Promise<void> | null = null;

  /** 读取 `GET /api/tools/status`：底部状态栏的 Steam / SteamCMD / TODDS 可用性（ADR 0024）。 */
  load(): Promise<void> {
    if (this.inFlight) return this.inFlight;
    this.loading = true;
    this.error = null;
    this.inFlight = (async () => {
      try {
        this.data = await getApi().getToolsStatus();
      } catch (error) {
        this.error = errorMessage(error);
      } finally {
        this.loading = false;
        this.inFlight = null;
      }
    })();
    return this.inFlight;
  }
}

export const toolsStatus = new ToolsStatusStore();