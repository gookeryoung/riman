import { describe, expect, it } from "vitest";

import type { ModRelations } from "../types";
import { relationLabelFor, relationLabelKey, relationRoleFor } from "./relations";

const relations: ModRelations = {
  id: "base",
  dependencies: ["dep"],
  dependents: ["child"],
  translations: ["zh"],
  linked: ["sibling", "dep"],
};

describe("选中行关系高亮 (ADR 0040 D5)", () => {
  it("按 dependency > dependent > translation > linked 优先级返回单值角色", () => {
    expect(relationRoleFor("dep", "base", relations)).toBe("dependency");
    expect(relationRoleFor("child", "base", relations)).toBe("dependent");
    expect(relationRoleFor("zh", "base", relations)).toBe("translation");
    expect(relationRoleFor("sibling", "base", relations)).toBe("linked");
  });

  it("自身、空选、过期或被替换的关系响应都不高亮", () => {
    expect(relationRoleFor("base", "base", relations)).toBeNull();
    expect(relationRoleFor("dep", null, relations)).toBeNull();
    expect(relationRoleFor("dep", "base", null)).toBeNull();
    expect(relationRoleFor("dep", "other", relations)).toBeNull();
    expect(relationRoleFor("unknown", "base", relations)).toBeNull();
  });

  it("关系文案走 i18n key，找不到翻译时回退为角色名", () => {
    expect(relationLabelKey("dependency")).toBe("list.relation.dependency");
    expect(relationLabelFor("child", "base", relations, (key) => key)).toBe("dependent");
    expect(relationLabelFor("child", "base", relations, () => "被依赖")).toBe("被依赖");
    expect(relationLabelFor("other", "base", relations, () => "不应使用")).toBeNull();
  });
});