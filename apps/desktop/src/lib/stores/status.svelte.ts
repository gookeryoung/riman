/** 底部状态栏的一行字：显示一段时间后自动清空；success / error 分别带绿色对勾 / 红叉。 */
class StatusStore {
  message = $state("");
  kind = $state<"info" | "success" | "error">("info");
  private timer: ReturnType<typeof setTimeout> | null = null;

  set(message: string, kind: "info" | "success" | "error" = "info", timeout = 6000): void {
    this.message = message;
    this.kind = kind;
    if (this.timer) clearTimeout(this.timer);
    if (timeout > 0) {
      this.timer = setTimeout(() => {
        if (this.message === message) this.message = "";
      }, timeout);
    }
  }

  clear(): void {
    this.message = "";
    if (this.timer) clearTimeout(this.timer);
  }
}

export const status = new StatusStore();