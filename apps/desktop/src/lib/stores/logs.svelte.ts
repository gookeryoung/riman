import { getApi } from "../client";
import { errorMessage } from "../errors";
import {
  filterLog,
  logSignature,
  parseBookmarks,
  serializeBookmarks,
} from "../logs";
import { hasLoadCompleteMarker } from "../loadHistory";
import type { CrashReport, LogFilter, LogLine, PlayerLogReport } from "../types";

const BOOKMARK_KEY = "riman.log.bookmarks.v1";
const AUTO_REFRESH_KEY = "riman.log.auto_refresh";
const POLL_INTERVAL_MS = 2000;
const LOAD_HISTORY_SYNC_DEBOUNCE_MS = 1200;

function storageGet(key: string): string | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage.getItem(key);
  } catch {
    return null;
  }
}

function storageSet(key: string, value: string): void {
  try {
    if (typeof localStorage !== "undefined") localStorage.setItem(key, value);
  } catch {
    // 隐私模式或存储被禁用时只保留内存状态。
  }
}

function readAutoRefresh(): boolean {
  return storageGet(AUTO_REFRESH_KEY) !== "0";
}

export class LogsStore {
  report = $state<PlayerLogReport | null>(null);
  loading = $state(false);
  error = $state<string | null>(null);
  filter = $state<LogFilter>("all");
  query = $state("");
  autoRefresh = $state(readAutoRefresh());
  bookmarks = $state<number[]>([]);
  crashReport = $state<CrashReport | null>(null);
  crashLoading = $state(false);
  crashError = $state<string | null>(null);
  private loaded = false;
  private bookmarkSignature = "";
  private reportFingerprint = "";
  private pollTimer: ReturnType<typeof setInterval> | null = null;
  private loadSyncTimer: ReturnType<typeof setTimeout> | null = null;
  private visibilityHandler: (() => void) | null = null;

  get filtered(): LogLine[] {
    return this.report ? filterLog(this.report.lines, this.filter, this.query) : [];
  }

  get hasReport(): boolean {
    return Boolean(this.report?.available && this.report.lines.length > 0);
  }

  setFilter(filter: LogFilter): void {
    this.filter = filter;
  }

  setQuery(query: string): void {
    this.query = query;
  }

  setAutoRefresh(enabled: boolean): void {
    this.autoRefresh = enabled;
    storageSet(AUTO_REFRESH_KEY, enabled ? "1" : "0");
    if (enabled && !this.isHidden()) void this.load(true);
  }

  toggleBookmark(lineNumber: number): void {
    if (!this.report || !Number.isInteger(lineNumber) || lineNumber <= 0) return;
    const next = this.bookmarks.includes(lineNumber)
      ? this.bookmarks.filter((line) => line !== lineNumber)
      : [...this.bookmarks, lineNumber].sort((left, right) => left - right);
    this.bookmarks = next;
    storageSet(BOOKMARK_KEY, serializeBookmarks(this.bookmarkSignature, next));
  }

  isBookmarked(lineNumber: number): boolean {
    return this.bookmarks.includes(lineNumber);
  }

  private syncBookmarks(report: PlayerLogReport): void {
    this.bookmarkSignature = logSignature(report);
    const raw = storageGet(BOOKMARK_KEY);
    const available = new Set(report.lines.map((line) => line.number));
    const parsed = parseBookmarks(raw, this.bookmarkSignature).filter((line) =>
      available.has(line),
    );
    this.bookmarks = parsed;
    if (raw && parsed.length === 0) {
      storageSet(BOOKMARK_KEY, serializeBookmarks(this.bookmarkSignature, []));
    }
  }

  private isHidden(): boolean {
    return typeof document !== "undefined" && document.hidden;
  }

  async ensureLoaded(): Promise<void> {
    if (this.loaded) return;
    await this.load();
  }

  async load(silent = false): Promise<void> {
    if (!silent) {
      this.loading = true;
      this.error = null;
    }
    try {
      const report = await getApi().getPlayerLog(5000);
      const fingerprint = report.available
        ? `${report.modified_at ?? ""}:${report.size}`
        : "";
      const changed = !this.loaded || fingerprint !== this.reportFingerprint;
      this.report = report;
      this.loaded = true;
      this.error = null;
      this.reportFingerprint = fingerprint;
      this.syncBookmarks(report);
      if (
        changed &&
        report.available &&
        hasLoadCompleteMarker(report.lines)
      ) {
        this.scheduleLoadHistorySync();
      }
    } catch (error) {
      if (!silent) this.error = errorMessage(error);
    } finally {
      if (!silent) this.loading = false;
    }
  }

  /** 检测到日志变化且出现完成界标后防抖写入加载耗时历史（ADR 0042 F9）；失败静默。 */
  private scheduleLoadHistorySync(): void {
    if (this.loadSyncTimer !== null) clearTimeout(this.loadSyncTimer);
    this.loadSyncTimer = setTimeout(() => {
      this.loadSyncTimer = null;
      const api = getApi();
      if (typeof api.syncLoadHistory !== "function") return;
      void api.syncLoadHistory().catch(() => {});
    }, LOAD_HISTORY_SYNC_DEBOUNCE_MS);
  }

  /** 按需拉取崩溃排查报告（ADR 0038）；不参与自动刷新，只读不修改任何模组。 */
  async loadCrashReport(): Promise<void> {
    if (this.crashLoading) return;
    this.crashLoading = true;
    this.crashError = null;
    try {
      this.crashReport = await getApi().getCrashReport();
    } catch (error) {
      this.crashError = errorMessage(error);
    } finally {
      this.crashLoading = false;
    }
  }

  /** 每 2 秒轮询一次；标签不可见或用户关闭自动刷新时跳过（ADR 0019 D6）。 */
  startPolling(): void {
    if (this.pollTimer !== null) return;
    this.pollTimer = setInterval(() => {
      if (!this.autoRefresh || this.loading || this.isHidden()) return;
      void this.load(true);
    }, POLL_INTERVAL_MS);
    if (typeof document !== "undefined") {
      this.visibilityHandler = () => {
        if (!document.hidden && this.autoRefresh && !this.loading) void this.load(true);
      };
      document.addEventListener("visibilitychange", this.visibilityHandler);
    }
  }

  stopPolling(): void {
    if (this.pollTimer !== null) {
      clearInterval(this.pollTimer);
      this.pollTimer = null;
    }
    if (this.loadSyncTimer !== null) {
      clearTimeout(this.loadSyncTimer);
      this.loadSyncTimer = null;
    }
    if (this.visibilityHandler && typeof document !== "undefined") {
      document.removeEventListener("visibilitychange", this.visibilityHandler);
      this.visibilityHandler = null;
    }
  }
}

export const logs = new LogsStore();