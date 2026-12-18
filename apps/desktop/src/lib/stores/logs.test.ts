import { afterEach, describe, expect, it, vi } from "vitest";

import type { ApiClient } from "../api";
import { setApiClient } from "../client";
import type { CrashReport } from "../types";
import { LogsStore } from "./logs.svelte";

function report(): CrashReport {
  return {
    available: true,
    status: "unattributed",
    size: 10,
    modified_at: null,
    truncated: false,
    scanned_bytes: 10,
    error_lines: 1,
    candidates: [],
    recent_changes: {
      backup_available: false,
      backup_id: null,
      backup_created_at: null,
      added_count: 0,
      removed_count: 0,
      added: [],
      removed: [],
    },
    latest_save: {
      available: false,
      save_id: null,
      modified_at: null,
      mod_count: 0,
      added_count: 0,
      removed_count: 0,
      order_changed: false,
      added: [],
      removed: [],
    },
  };
}

describe("LogsStore.loadCrashReport", () => {
  afterEach(() => vi.restoreAllMocks());

  it("加载成功写入 crashReport 并清除错误", async () => {
    const load = vi.fn(async () => report());
    setApiClient({ getCrashReport: load } as unknown as ApiClient);
    const store = new LogsStore();
    await store.loadCrashReport();
    expect(load).toHaveBeenCalledTimes(1);
    expect(store.crashReport?.status).toBe("unattributed");
    expect(store.crashLoading).toBe(false);
    expect(store.crashError).toBeNull();
  });

  it("加载失败记录 crashError 且不保留旧报告", async () => {
    setApiClient({
      getCrashReport: vi.fn(async () => {
        throw new Error("boom");
      }),
    } as unknown as ApiClient);
    const store = new LogsStore();
    await store.loadCrashReport();
    expect(store.crashReport).toBeNull();
    expect(store.crashLoading).toBe(false);
    expect(store.crashError).toContain("boom");
  });
});
describe("LogsStore load history sync (ADR 0042 F9)", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  function playerReport(size: number, text: string) {
    return {
      available: true,
      name: "Player.log",
      size,
      modified_at: 1764000000,
      lines: [{ number: 1, text, level: "info" as const }],
      stats: {
        total: 1,
        info: 1,
        warning: 0,
        error: 0,
        exception: 0,
        keybind: 0,
        mod_issue: 0,
        other: 0,
      },
    };
  }

  it("日志签名变化且出现完成界标时防抖调用一次 sync", async () => {
    vi.useFakeTimers();
    const sync = vi.fn(async () => ({ recorded: false, reason: "duplicate" }));
    const reports = [
      playerReport(10, "Initialize engine version: 2022"),
      playerReport(20, "[12:00:00] Main menu loaded"),
    ];
    const getPlayerLog = vi.fn(async () => reports.shift()!);
    setApiClient({ getPlayerLog, syncLoadHistory: sync } as unknown as ApiClient);
    const store = new LogsStore();

    await store.load();
    expect(sync).not.toHaveBeenCalled();
    await store.load(true);
    expect(sync).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1200);
    expect(sync).toHaveBeenCalledTimes(1);
    expect(sync).toHaveBeenCalledWith();
  });

  it("未出现完成界标或未变化时不触发 sync", async () => {
    vi.useFakeTimers();
    const sync = vi.fn(async () => ({ recorded: false, reason: "missing_end" }));
    const reports = [
      playerReport(10, "Initialize engine version: 2022"),
      playerReport(20, "still loading"),
      playerReport(20, "still loading"),
    ];
    const getPlayerLog = vi.fn(async () => reports.shift()!);
    setApiClient({ getPlayerLog, syncLoadHistory: sync } as unknown as ApiClient);
    const store = new LogsStore();

    await store.load();
    await store.load(true);
    await store.load(true);
    await vi.advanceTimersByTimeAsync(2000);
    expect(sync).not.toHaveBeenCalled();
  });
});
