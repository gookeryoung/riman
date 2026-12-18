import type { PageId } from "../types";

/** 跨页面导航（仅内存态）：支持从日志崩溃候选直接跳到模组详情（ADR 0038 D7）。 */
class NavigationStore {
  page = $state<PageId>("mods");
  pendingModId = $state<string | null>(null);

  go(page: PageId): void {
    this.page = page;
  }

  openMod(id: string): void {
    this.pendingModId = id;
    this.page = "mods";
  }

  takePendingMod(): string | null {
    const id = this.pendingModId;
    this.pendingModId = null;
    return id;
  }
}

export const navigation = new NavigationStore();