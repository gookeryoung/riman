import { describe, expect, it } from "vitest";

import { formatTagsInput, isValidHexColor, normalizeTagList, parseTagsInput } from "./modaux";

describe("isValidHexColor", () => {
  it("只接受 6 位十六进制 #rrggbb", () => {
    expect(isValidHexColor("#aabbcc")).toBe(true);
    expect(isValidHexColor("#AABBCC")).toBe(true);
    expect(isValidHexColor("aabbcc")).toBe(false);
    expect(isValidHexColor("#abc")).toBe(false);
    expect(isValidHexColor("#gggggg")).toBe(false);
    expect(isValidHexColor("#aabbcc00")).toBe(false);
  });
});

describe("normalizeTagList", () => {
  it("去首尾空白、转小写、去空、去重并排序", () => {
    expect(normalizeTagList([" QoL ", "qol", "", "UI", "  "])).toEqual(["qol", "ui"]);
  });
});

describe("parseTagsInput", () => {
  it("支持英文逗号、中文逗号与换行分隔", () => {
    expect(parseTagsInput(" QoL, UI，qol\nCombat , ")).toEqual(["combat", "qol", "ui"]);
  });

  it("与 formatTagsInput 往返一致", () => {
    const tags = ["combat", "qol", "ui"];
    expect(parseTagsInput(formatTagsInput(tags))).toEqual(tags);
  });
});