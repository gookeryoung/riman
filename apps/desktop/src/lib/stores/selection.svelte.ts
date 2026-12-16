import type { ListId, ModSummary } from "../types";

export interface ClickOptions {
  shift: boolean;
  meta: boolean;
}

/**
 * 列表选择：单选 / Ctrl 切换 / Shift 连选。
 * 两个列表共享一份选择，但记住选择来自哪一个，键盘与拖拽据此取列表。
 */
class SelectionStore {
  list = $state<ListId>("inactive");
  ids = $state<string[]>([]);
  anchor = $state<string | null>(null);

  get count(): number {
    return this.ids.length;
  }

  has(id: string): boolean {
    return this.ids.includes(id);
  }

  click(list: ListId, id: string, items: readonly ModSummary[], options: ClickOptions): void {
    if (options.shift && this.anchor && this.list === list) {
      const from = items.findIndex((item) => item.id === this.anchor);
      const to = items.findIndex((item) => item.id === id);
      if (from >= 0 && to >= 0) {
        const [start, end] = from <= to ? [from, to] : [to, from];
        this.ids = items.slice(start, end + 1).map((item) => item.id);
        return;
      }
    }

    if (options.meta && this.list === list) {
      this.ids = this.ids.includes(id) ? this.ids.filter((item) => item !== id) : [...this.ids, id];
      this.anchor = id;
      return;
    }

    this.list = list;
    this.ids = [id];
    this.anchor = id;
  }

  selectOnly(list: ListId, id: string): void {
    this.list = list;
    this.ids = [id];
    this.anchor = id;
  }

  selectAll(list: ListId, items: readonly ModSummary[]): void {
    const first = items[0];
    if (!first) return;
    this.list = list;
    this.ids = items.map((item) => item.id);
    this.anchor = first.id;
  }

  clear(): void {
    this.ids = [];
    this.anchor = null;
  }

  /** 列表刷新后剔除已不存在的项；锚点丢失时重置。 */
  prune(items: readonly ModSummary[]): void {
    if (this.ids.length === 0) return;
    const present = new Set(items.map((item) => item.id));
    const next = this.ids.filter((id) => present.has(id));
    if (next.length !== this.ids.length) this.ids = next;
    if (this.anchor && !present.has(this.anchor)) this.anchor = null;
  }
}

export const selection = new SelectionStore();