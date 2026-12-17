import { describe, expect, it } from "vitest";

import {
  GIT_CHECK_STATUSES,
  GIT_UPDATE_OUTCOMES,
  gitCheckStatusLabelKey,
  gitUpdateOutcomeLabelKey,
  gitUpdateOutcomeTone,
  sortGitCheckItems,
  summarizeGitUpdate,
  updatableIds,
} from "./gitUpdate";
import type { GitCheckItem, GitUpdateItem } from "./types";

const check = (id: string, status: GitCheckItem["status"], name = id): GitCheckItem => ({
  id,
  name,
  status,
});

describe("gitUpdate helpers", () => {
  it("状态枚举与 i18n key 一一对应", () => {
    expect(GIT_CHECK_STATUSES).toEqual([
      "update_available",
      "up_to_date",
      "ahead",
      "diverged",
      "error",
    ]);
    for (const status of GIT_CHECK_STATUSES) {
      expect(gitCheckStatusLabelKey(status)).toBe(`git.update.status.${status}`);
    }
    for (const outcome of GIT_UPDATE_OUTCOMES) {
      expect(gitUpdateOutcomeLabelKey(outcome)).toBe(`git.update.outcome.${outcome}`);
    }
  });

  it("只把 update_available 视为可更新并保持顺序", () => {
    const items = [
      check("a", "up_to_date"),
      check("b", "update_available"),
      check("c", "diverged"),
      check("d", "update_available"),
    ];
    expect(updatableIds(items)).toEqual(["b", "d"]);
  });

  it("按优先级排序，同状态按名称", () => {
    const items = [
      check("old", "up_to_date", "Zeta"),
      check("err", "error", "Beta"),
      check("upd-b", "update_available", "Beta"),
      check("upd-a", "update_available", "Alpha"),
      check("ahead", "ahead", "Gamma"),
      check("div", "diverged", "Delta"),
    ];
    expect(sortGitCheckItems(items).map((item) => item.id)).toEqual([
      "upd-a",
      "upd-b",
      "err",
      "div",
      "ahead",
      "old",
    ]);
  });

  it("汇总更新结果并区分色调", () => {
    const items: GitUpdateItem[] = [
      { id: "1", name: "One", outcome: "updated", from: "aaa1111", to: "bbb2222" },
      { id: "2", name: "Two", outcome: "up_to_date" },
      { id: "3", name: "Three", outcome: "ahead" },
      { id: "4", name: "Four", outcome: "dirty" },
      { id: "5", name: "Five", outcome: "diverged" },
      { id: "6", name: "Six", outcome: "error" },
      { id: "7", name: "Seven", outcome: "dirty" },
    ];
    expect(summarizeGitUpdate(items)).toEqual({
      updated: 1,
      up_to_date: 1,
      ahead: 1,
      dirty: 2,
      diverged: 1,
      error: 1,
    });
    expect(gitUpdateOutcomeTone("updated")).toBe("success");
    expect(gitUpdateOutcomeTone("up_to_date")).toBe("muted");
    expect(gitUpdateOutcomeTone("ahead")).toBe("muted");
    expect(gitUpdateOutcomeTone("dirty")).toBe("danger");
    expect(gitUpdateOutcomeTone("diverged")).toBe("danger");
    expect(gitUpdateOutcomeTone("error")).toBe("danger");
  });
});