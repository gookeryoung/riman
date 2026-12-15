import type { ThemeName } from "./types";

/**
 * 主题只做两件事：切换 `data-theme`、持久化到 localStorage。
 * 色板在 app.css 里用 CSS 变量维护（ADR 0007 D9）。
 */
class ThemeStore {
  current = $state<ThemeName>("dark");

  apply(theme: ThemeName): void {
    this.current = theme;
    if (typeof document !== "undefined") {
      document.documentElement.dataset.theme = theme;
      document.documentElement.style.colorScheme = theme;
    }
    try {
      localStorage.setItem("rimsort.theme", theme);
    } catch {
      // 隐私模式 / 配额满：主题切换不应因此失败。
    }
  }

  /** 启动时优先用本地偏好，避免闪白；服务端设置随后会再覆盖一次。 */
  restore(): void {
    let stored: string | null = null;
    try {
      stored = localStorage.getItem("rimsort.theme");
    } catch {
      stored = null;
    }
    this.apply(stored === "light" ? "light" : "dark");
  }
}

export const theme = new ThemeStore();