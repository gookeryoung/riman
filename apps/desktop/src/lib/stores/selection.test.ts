import { beforeEach, describe, expect, it } from "vitest";

import type { ModSummary } from "../types";
import { selection } from "./selection.svelte";

function mod(id: string): ModSummary {
  return {
    id,
    name: id,
    package_id: `demo.${id}`,
    authors: [],
    version: "",
    supported_versions: [],
    source: "local",
    kind: "xml",
    valid: true,
    active: false,
    color: null,
    tags: [],
    warnings: [],
    errors: [],
    updated_at: null,
    todds_converted: false,
    todds_converted_at: null,
    todds_converted_source: null,
    translation_missing: false,
    group_id: null,
    link_id: null,
  };
}

describe("selection.selectAll", () => {
  beforeEach(() => {
    selection.clear();
    selection.list = "inactive";
  });

  it("全选当前列表可见项并设置锚点", () => {
    selection.selectAll("active", [mod("a"), mod("b"), mod("c")]);
    expect(selection.list).toBe("active");
    expect(selection.ids).toEqual(["a", "b", "c"]);
    expect(selection.anchor).toBe("a");
    expect(selection.count).toBe(3);
  });

  it("空列表不改变原有选择", () => {
    selection.selectOnly("inactive", "x");
    selection.selectAll("active", []);
    expect(selection.list).toBe("inactive");
    expect(selection.ids).toEqual(["x"]);
  });
});