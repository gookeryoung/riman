import { describe, expect, it } from "vitest";

import { crashReportToText } from "./crashReport";
import type { CrashReport } from "./types";

const report: CrashReport = {
  available: true,
  status: "ok",
  size: 10_485_760,
  modified_at: 1_766_000_000,
  truncated: true,
  scanned_bytes: 8_388_608,
  error_lines: 17,
  candidates: [
    {
      id: "a1b2c3d4e5f6a7b8",
      package_id: "author.mod",
      name: "Some Mod",
      score: 9,
      confidence: "high",
      evidence: [{ line: 1234, text: "[Some Mod] Exception in <path>/SomeMod.dll" }],
    },
  ],
  recent_changes: {
    backup_available: true,
    backup_id: "ModsConfig-1766000000.xml",
    backup_created_at: 1_766_000_000,
    added_count: 1,
    removed_count: 1,
    added: [{ id: "b2", package_id: "author.new", name: "New Mod", installed: true }],
    removed: [{ package_id: "author.old", name: "Old Mod" }],
  },
  latest_save: {
    available: true,
    save_id: "Frontier.rws",
    modified_at: 1_766_000_100,
    mod_count: 3,
    added_count: 1,
    removed_count: 1,
    order_changed: true,
    added: [{ id: "c3", package_id: "author.after", name: "After Save", installed: true }],
    removed: [{ package_id: "author.before", name: "Before Save" }],
  },
};

describe("crashReportToText", () => {
  it("中文报告包含状态、证据、截断提示与最近变更", () => {
    const text = crashReportToText(report, "zh");
    expect(text).toContain("riman 崩溃排查报告");
    expect(text).toContain("已定位候选模组");
    expect(text).toContain("Some Mod (author.mod)");
    expect(text).toContain("置信度: 高");
    expect(text).toContain("L1234: [Some Mod] Exception in <path>/SomeMod.dll");
    expect(text).toContain("仅分析日志末尾 8 MiB");
    expect(text).toContain("新增 1，移除 1");
    expect(text).toContain("New Mod (author.new)");
    expect(text).toContain("Old Mod (author.old)");
    expect(text).toContain("与最新存档 Frontier.rws 对照");
    expect(text).toContain("共有模组顺序与当前不同");
    expect(text).toContain("After Save (author.after)");
    expect(text).toContain("Before Save (author.before)");
  });

  it("英文报告按当前语言拼装，无备份 / 无存档时不输出对应区块", () => {
    const text = crashReportToText(
      {
        ...report,
        truncated: false,
        recent_changes: { ...report.recent_changes, backup_available: false },
        latest_save: {
          ...report.latest_save,
          available: false,
          save_id: null,
          order_changed: false,
        },
      },
      "en",
    );
    expect(text).toContain("riman crash report");
    expect(text).toContain("Candidate mods found");
    expect(text).toContain("confidence: high");
    expect(text).not.toContain("Recent changes");
    expect(text).not.toContain("latest save");
    expect(text).not.toContain("last 8 MiB");
  });
});