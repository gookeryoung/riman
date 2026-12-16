import { describe, expect, it } from "vitest";

import { mergeDetectedPaths, type PathKey } from "./paths";
import type { DetectedPaths } from "./types";

const emptyDraft: Record<PathKey, string> = {
  game_folder: "",
  config_folder: "",
  local_folder: "",
  workshop_folder: "",
};

const fullPaths: Record<PathKey, string> = {
  game_folder: "E:/SteamLibrary/steamapps/common/RimWorld",
  config_folder: "C:/Users/zhou/AppData/LocalLow/Ludeon Studios/RimWorld by Ludeon Studios/Config",
  local_folder: "E:/SteamLibrary/steamapps/common/RimWorld/Mods",
  workshop_folder: "E:/SteamLibrary/steamapps/workshop/content/294100",
};

const fullDetected: DetectedPaths = fullPaths;

describe("mergeDetectedPaths", () => {
  it("空表单填入全部探测到的字段", () => {
    const merged = mergeDetectedPaths(emptyDraft, fullDetected);
    expect(merged.paths).toEqual(fullDetected);
    expect(merged.found).toBe(4);
    expect(merged.changed).toBe(4);
  });

  it("已有值也覆盖：修复已填字段时自动探测无路径可填", () => {
    const stale: Record<PathKey, string> = {
      game_folder: "D:/Old/RimWorld",
      config_folder: "D:/Old/Config",
      local_folder: "D:/Old/RimWorld/Mods",
      workshop_folder: "D:/Old/workshop",
    };
    const merged = mergeDetectedPaths(stale, fullDetected);
    expect(merged.paths).toEqual(fullDetected);
    expect(merged.found).toBe(4);
    expect(merged.changed).toBe(4);
  });

  it("只覆盖探测到的字段，null 保持草稿原值", () => {
    const current: Record<PathKey, string> = {
      ...emptyDraft,
      game_folder: "D:/Manual/RimWorld",
      workshop_folder: "D:/Manual/workshop",
    };
    const detected: DetectedPaths = {
      game_folder: null,
      config_folder: fullDetected.config_folder,
      local_folder: null,
      workshop_folder: fullDetected.workshop_folder,
    };
    const merged = mergeDetectedPaths(current, detected);
    expect(merged.paths).toEqual({
      game_folder: "D:/Manual/RimWorld",
      config_folder: fullDetected.config_folder,
      local_folder: "",
      workshop_folder: fullDetected.workshop_folder,
    });
    expect(merged.found).toBe(2);
    expect(merged.changed).toBe(2);
  });

  it("草稿与探测结果一致时 changed 为 0", () => {
    const merged = mergeDetectedPaths(fullPaths, fullDetected);
    expect(merged.paths).toEqual(fullPaths);
    expect(merged.found).toBe(4);
    expect(merged.changed).toBe(0);
  });

  it("没探测到任何目录时 found 为 0 且不改动草稿", () => {
    const allNull: DetectedPaths = {
      game_folder: null,
      config_folder: null,
      local_folder: null,
      workshop_folder: null,
    };
    const current: Record<PathKey, string> = {
      ...emptyDraft,
      game_folder: "D:/Manual/RimWorld",
    };
    const merged = mergeDetectedPaths(current, allNull);
    expect(merged.paths).toEqual(current);
    expect(merged.found).toBe(0);
    expect(merged.changed).toBe(0);
  });
});