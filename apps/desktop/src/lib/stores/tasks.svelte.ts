import { getApi } from "../client";
import { errorMessage } from "../errors";
import { t } from "../i18n/index.svelte";
import type { Task } from "../types";
import { status } from "./status.svelte";
import { toasts } from "./toast.svelte";

class TasksStore {
  items = $state<Task[]>([]);

  get running(): Task[] {
    return this.items.filter((task) => task.status === "running" || task.status === "queued");
  }

  get primary(): Task | null {
    return this.running[0] ?? null;
  }

  async load(): Promise<void> {
    try {
      const response = await getApi().listTasks();
      this.items = response.items;
    } catch {
      // 任务列表只是辅助信息，失败不打断主流程。
    }
  }

  upsert(task: Task): void {
    const index = this.items.findIndex((item) => item.id === task.id);
    if (index >= 0) {
      const next = [...this.items];
      next[index] = task;
      this.items = next;
      return;
    }
    this.items = [task, ...this.items].slice(0, 50);
  }

  async cancel(id: string): Promise<void> {
    try {
      await getApi().cancelTask(id);
      const task = this.items.find((item) => item.id === id);
      if (task) this.upsert({ ...task, status: "cancelled" });
      status.set(t("status.ready"));
    } catch (error) {
      const message = errorMessage(error);
      status.set(t("status.failed", { message }), "error");
      toasts.push(message, "error");
    }
  }
}

export const tasks = new TasksStore();