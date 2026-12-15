export interface Toast {
  id: number;
  message: string;
  kind: "info" | "success" | "error";
}

class ToastStore {
  items = $state<Toast[]>([]);
  private nextId = 1;

  push(message: string, kind: Toast["kind"] = "info", timeout = 4200): void {
    const id = this.nextId;
    this.nextId += 1;
    this.items = [...this.items, { id, message, kind }].slice(-4);
    if (timeout > 0) {
      setTimeout(() => this.dismiss(id), timeout);
    }
  }

  dismiss(id: number): void {
    this.items = this.items.filter((item) => item.id !== id);
  }
}

export const toasts = new ToastStore();