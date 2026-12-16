import type { Bootstrap, InstanceList } from "../types";
import { createRuntimeClient, readRuntimeConfig } from "../runtime";
import { getApi, setApiClient } from "../client";
import { errorMessage } from "../errors";
import { t } from "../i18n/index.svelte";
import { theme } from "../theme.svelte";
import { mods } from "./mods.svelte";
import { settings } from "./settings.svelte";
import { status } from "./status.svelte";
import { tasks } from "./tasks.svelte";
import { toasts } from "./toast.svelte";

class AppStore {
  bootstrap = $state<Bootstrap | null>(null);
  instances = $state<InstanceList | null>(null);
  switching = $state(false);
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
      await this.loadInstances();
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

  /** 读实例列表；读不到时保留空值，页头只显示当前实例名（不阻塞主流程）。 */
  async loadInstances(): Promise<void> {
    try {
      this.instances = await getApi().listInstances();
    } catch {
      this.instances = null;
    }
  }

  /** 切换实例：落盘与重扫由 server 完成，成功后以新实例为准重拉 bootstrap 与两个列表。 */
  async switchInstance(name: string): Promise<boolean> {
    if (this.switching) return false;
    const target = this.instances?.items.find((item) => item.name === name);
    if (target?.current) return true;
    this.switching = true;
    try {
      this.instances = await getApi().switchInstance(name);
      mods.selectedId = null;
      mods.dirty = false;
      await Promise.all([this.refreshBootstrap(), mods.loadAll()]);
      status.set(t("instance.switched", { name }), "info", 3000);
      return true;
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
      return false;
    } finally {
      this.switching = false;
    }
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