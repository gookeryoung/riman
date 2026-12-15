import { getApi } from "../client";
import { errorMessage } from "../errors";
import { filterLog } from "../logs";
import type { LogFilter, LogLine, PlayerLogReport } from "../types";

class LogsStore {
  report = $state<PlayerLogReport | null>(null);
  loading = $state(false);
  error = $state<string | null>(null);
  filter = $state<LogFilter>("all");
  query = $state("");
  private loaded = false;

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

  async ensureLoaded(): Promise<void> {
    if (this.loaded) return;
    await this.load();
  }

  async load(): Promise<void> {
    this.loading = true;
    this.error = null;
    try {
      this.report = await getApi().getPlayerLog(5000);
      this.loaded = true;
    } catch (error) {
      this.error = errorMessage(error);
    } finally {
      this.loading = false;
    }
  }
}

export const logs = new LogsStore();