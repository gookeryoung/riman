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