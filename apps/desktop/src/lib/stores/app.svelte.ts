import type { Bootstrap } from "../types";
import { createRuntimeClient, readRuntimeConfig } from "../runtime";
import { getApi, setApiClient } from "../client";
import { errorMessage } from "../errors";
import { t } from "../i18n/index.svelte";
import { theme } from "../theme.svelte";
import { mods } from "./mods.svelte";
import { settings } from "./settings.svelte";
import { status } from "./status.svelte";
import { tasks } from "./tasks.svelte";

class AppStore {
  bootstrap = $state<Bootstrap | null>(null);
  connection = $state<"connecting" | "ready" | "error">("connecting");
  error = $state<string | null>(null);
  demo = $state(false);
  baseUrl = $state("");
  private started = false;

  async init(): Promise<void> {
    if (this.started) return;
    this.started = true;
    theme.restore();

    const config = readRuntimeConfig();
    this.demo = config.demo;
    this.baseUrl = config.baseUrl;
    this.connection = "connecting";

    try {
      const client = await createRuntimeClient(config);
      setApiClient(client);
      const bootstrap = await client.bootstrap();
      this.applyBootstrap(bootstrap);
      this.connection = "ready";
      mods.onChanged = () => {
        void this.refreshBootstrap();
      };
      status.set(this.demo ? t("status.demo") : t("status.ready"), "info", 0);
      await mods.loadAll();
      await tasks.load();
    } catch (error) {
      this.connection = "error";
      this.error = errorMessage(error);
      status.set(this.error, "error", 0);
    }
  }

  applyBootstrap(bootstrap: Bootstrap): void {
    this.bootstrap = bootstrap;
    settings.apply(bootstrap.settings);
    settings.readOnly = bootstrap.read_only;
    settings.readOnlyReason = bootstrap.read_only_reason;
    mods.active.showTags = bootstrap.settings.show_tags;
    mods.inactive.showTags = bootstrap.settings.show_tags;
  }

  async refreshBootstrap(): Promise<void> {
    const bootstrap = await getApi().bootstrap();
    this.applyBootstrap(bootstrap);
  }

  /** 刷新按钮：重新读 bootstrap 与两个列表。 */
  async refreshAll(): Promise<void> {
    status.set(t("status.loading"), "info", 0);
    try {
      await this.refreshBootstrap();
      await mods.loadAll();
      status.set(t("status.refreshed"));
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
    }
  }

  async retry(): Promise<void> {
    this.started = false;
    this.connection = "connecting";
    this.error = null;
    this.bootstrap = null;
    await this.init();
  }
}

export const app = new AppStore();