import type {
  Bootstrap,
  InstanceList,
  MigrationMode,
  MigrationProgress,
  SettingsHealth,
} from "../types";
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
  /** 迁移态（ADR 0014）：非空时只渲染全屏迁移向导，不拉 bootstrap。 */
  migrationHealth = $state<SettingsHealth | null>(null);
  migrationProgress = $state<MigrationProgress | null>(null);
  migrationRunning = $state(false);
  migrationError = $state<string | null>(null);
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
      const health = await client.getSettingsHealth();
      if (health.migration_required || health.status === "migration_required") {
        this.migrationHealth = health;
        this.migrationProgress = null;
        this.migrationError = null;
        this.migrationRunning = false;
        // 连接置为 ready 以启动 SSE 订阅，接收迁移进度；主界面由 migrationHealth 拦住。
        this.connection = "ready";
        return;
      }
      await this.loadReady();
    } catch (error) {
      this.connection = "error";
      this.error = errorMessage(error);
      status.set(this.error, "error", 0);
    }
  }

  private async loadReady(): Promise<void> {
    const bootstrap = await getApi().bootstrap();
    this.applyBootstrap(bootstrap);
    await this.loadInstances();
    this.migrationHealth = null;
    this.migrationProgress = null;
    this.migrationError = null;
    this.connection = "ready";
    mods.onChanged = () => {
      void this.refreshBootstrap();
    };
    status.set(this.demo ? t("status.demo") : t("status.ready"), "info", 0);
    await mods.loadAll();
    await tasks.load();
  }

  /** SSE `migration_progress`：更新向导进度；终止失败事件带错误文案。 */
  handleMigrationProgress(progress: MigrationProgress): void {
    this.migrationProgress = progress;
    if (progress.phase === "failed" && progress.error) {
      this.migrationError = progress.error;
    }
  }

  private async runDataAction(action: () => Promise<unknown>): Promise<boolean> {
    if (this.migrationRunning) return false;
    this.migrationRunning = true;
    this.migrationError = null;
    const stats = this.migrationHealth?.legacy_stats;
    this.migrationProgress = {
      phase: "scanning",
      copied_bytes: 0,
      total_bytes: stats?.bytes ?? 0,
      files_done: 0,
      files_total: stats?.files ?? 0,
    };
    try {
      await action();
      if (this.migrationProgress && this.migrationProgress.phase !== "failed") {
        this.migrationProgress = { ...this.migrationProgress, phase: "done" };
      }
      await this.loadReady();
      return true;
    } catch (error) {
      const message = errorMessage(error);
      let stillMigration = true;
      try {
        const health = await getApi().getSettingsHealth();
        stillMigration = health.migration_required || health.status === "migration_required";
      } catch {
        // 健康检查也失败时按仍在迁移态处理，让向导保留错误与重试入口。
      }
      if (!stillMigration) {
        this.migrationHealth = null;
        this.connection = "error";
        this.error = message;
        status.set(this.error, "error", 0);
        return false;
      }
      this.migrationError = message;
      this.migrationProgress = {
        ...(this.migrationProgress ?? {
          phase: "failed",
          copied_bytes: 0,
          total_bytes: 0,
          files_done: 0,
          files_total: 0,
        }),
        phase: "failed",
        error: message,
      };
      return false;
    } finally {
      this.migrationRunning = false;
    }
  }

  /** 向导「开始迁移」：调用 POST /api/data/migrate 并进入常规模式。 */
  migrateData(mode: MigrationMode): Promise<boolean> {
    return this.runDataAction(() => getApi().migrateData(mode));
  }

  /** 向导「全新开始」：跳过旧数据，新建空根并写默认设置。 */
  initializeData(): Promise<boolean> {
    return this.runDataAction(() => getApi().initializeData());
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
      status.set(t("instance.switched", { name }), "success", 3000);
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
      status.set(t("status.refreshed"), "success");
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
    this.migrationHealth = null;
    this.migrationProgress = null;
    this.migrationError = null;
    this.migrationRunning = false;
    await this.init();
  }
}

export const app = new AppStore();