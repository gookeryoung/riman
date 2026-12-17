import {
  beginDrag,
  dropPayload,
  moveDrag,
  type DragSession,
  type DropTarget,
} from "../dnd/session";
import { DEFAULT_ROW_HEIGHT, insertionIndexAt } from "../list/windowing";
import type { ListId } from "../types";
import { mods } from "./mods.svelte";

const EDGE_PX = 28;
const SCROLL_STEP_PX = 12;

/**
 * 指针拖拽的 DOM 适配层：命中测试、自动滚动、全局监听都在这里，
 * 状态迁移本身交给 `dnd/session.ts` 的纯函数。
 */
class DragStore {
  session = $state<DragSession | null>(null);
  private viewports = new Map<ListId, HTMLElement>();
  private scrollRaf = 0;
  private lastPoint = { x: 0, y: 0 };

  register(list: ListId, element: HTMLElement): void {
    this.viewports.set(list, element);
  }

  unregister(list: ListId, element: HTMLElement): void {
    if (this.viewports.get(list) === element) this.viewports.delete(list);
  }

  begin(input: {
    pointerId: number;
    list: ListId;
    ids: string[];
    indices: number[];
    point: { x: number; y: number };
  }): void {
    if (this.session || input.ids.length === 0) return;
    this.session = beginDrag({
      pointer_id: input.pointerId,
      ids: input.ids,
      indices: input.indices,
      source: input.list,
      point: input.point,
    });
    this.lastPoint = { ...input.point };
    window.addEventListener("pointermove", this.onPointerMove, { passive: true });
    window.addEventListener("pointerup", this.onPointerUp);
    window.addEventListener("pointercancel", this.onPointerCancel);
    window.addEventListener("keydown", this.onKeyDown);
    this.scrollRaf = requestAnimationFrame(this.tick);
  }

  private onPointerMove = (event: PointerEvent): void => {
    if (!this.session || event.pointerId !== this.session.pointer_id) return;
    this.lastPoint = { x: event.clientX, y: event.clientY };
    this.refresh(event.clientX, event.clientY);
  };

  private onPointerUp = (event: PointerEvent): void => {
    if (!this.session || event.pointerId !== this.session.pointer_id) return;
    const payload = dropPayload(this.session);
    this.finish();
    if (payload) void mods.move(payload);
  };

  private onPointerCancel = (): void => {
    this.finish();
  };

  private onKeyDown = (event: KeyboardEvent): void => {
    if (event.key === "Escape") {
      event.preventDefault();
      this.finish();
    }
  };

  private tick = (): void => {
    if (!this.session) {
      this.scrollRaf = 0;
      return;
    }
    this.autoScroll(this.lastPoint.y);
    this.refresh(this.lastPoint.x, this.lastPoint.y);
    this.scrollRaf = requestAnimationFrame(this.tick);
  };

  private refresh(x: number, y: number): void {
    if (!this.session) return;
    const target = this.hitTest(x, y);
    this.session = moveDrag(this.session, { x, y }, target);
    if (this.session.moved) document.body.classList.add("is-dragging");
  }

  private autoScroll(y: number): void {
    for (const element of this.viewports.values()) {
      const rect = element.getBoundingClientRect();
      if (y < rect.top || y > rect.bottom) continue;
      if (y - rect.top < EDGE_PX) element.scrollTop -= SCROLL_STEP_PX;
      else if (rect.bottom - y < EDGE_PX) element.scrollTop += SCROLL_STEP_PX;
    }
  }

  private hitTest(x: number, y: number): DropTarget | null {
    const element = document.elementFromPoint(x, y);
    const viewport = element?.closest<HTMLElement>("[data-list-viewport]");
    if (!viewport) return null;
    const list = viewport.dataset.list;
    if (list !== "active" && list !== "inactive") return null;
    const rect = viewport.getBoundingClientRect();
    if (y < rect.top || y > rect.bottom) return null;
    const count = Number(viewport.dataset.count ?? "0");
    const safeCount = Number.isFinite(count) ? count : 0;
    // 活动列表含分隔线行时，用可见 `.mod-row` 的真实位置换算模组插入下标，
    // 不能按「总行数 = 模组数」估算（否则分隔线会让落点偏移）。
    if (list === "active" && viewport.querySelector(".divider-row")) {
      const modRows = [...viewport.querySelectorAll<HTMLElement>(".mod-row")];
      let index = safeCount;
      for (const row of modRows) {
        const rowRect = row.getBoundingClientRect();
        if (y < rowRect.top + rowRect.height / 2) {
          const rowIndex = Number(row.dataset.index);
          index = Number.isInteger(rowIndex) ? rowIndex : safeCount;
          break;
        }
      }
      const last = modRows.at(-1);
      if (last) {
        const lastIndex = Number(last.dataset.index);
        if (Number.isInteger(lastIndex) && y > last.getBoundingClientRect().bottom) {
          index = lastIndex + 1;
        }
      }
      return { list, index };
    }
    const index = insertionIndexAt(
      y - rect.top,
      viewport.scrollTop,
      DEFAULT_ROW_HEIGHT,
      safeCount,
    );
    return { list, index };
  }

  private finish(): void {
    this.session = null;
    this.scrollRaf = 0;
    document.body.classList.remove("is-dragging");
    window.removeEventListener("pointermove", this.onPointerMove);
    window.removeEventListener("pointerup", this.onPointerUp);
    window.removeEventListener("pointercancel", this.onPointerCancel);
    window.removeEventListener("keydown", this.onKeyDown);
  }

  cancel(): void {
    this.finish();
  }
}

export const drag = new DragStore();