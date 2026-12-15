import { describe, expect, it } from "vitest";

import {
  addRuleTarget,
  cloneRulesDocument,
  countRules,
  emptyRule,
  ensureRule,
  hasRuleContent,
  normalizePackageId,
  pruneRulesDocument,
  removeRuleTarget,
  ruleTargetCount,
  ruleView,
  setRuleFlag,
} from "./rules";
import type { RulesDocument } from "./types";

function document(): RulesDocument {
  return { timestamp: 0, rules: {} };
}

describe("rules", () => {
  it("packageId 去空白并转小写", () => {
    expect(normalizePackageId("  Ludeon.RimWorld  ")).toBe("ludeon.rimworld");
  });

  it("ensureRule 复用同一个对象，并保留已有字段", () => {
    const doc = document();
    doc.rules["a.mod"] = { loadTop: { value: true, comment: "keep" }, extra: 1 };
    const rule = ensureRule(doc, "A.Mod");
    expect(rule).toBe(doc.rules["a.mod"]);
    expect(rule.loadTop?.comment).toBe("keep");
    expect(rule.extra).toBe(1);
  });

  it("添加目标会去重、保留显示名、拒绝空值", () => {
    const rule = emptyRule();
    expect(addRuleTarget(rule, "loadAfter", "B.Mod", "B")).toBe(true);
    expect(addRuleTarget(rule, "loadAfter", " b.mod ", "B again")).toBe(false);
    expect(addRuleTarget(rule, "loadAfter", "  ")).toBe(false);
    expect(rule.loadAfter?.["b.mod"]).toEqual({ name: "B" });
    expect(ruleTargetCount(rule)).toBe(1);
  });

  it("删除最后一个目标时移除空 map", () => {
    const rule = emptyRule();
    addRuleTarget(rule, "loadBefore", "c.mod");
    expect(removeRuleTarget(rule, "loadBefore", "C.Mod")).toBe(true);
    expect(rule.loadBefore).toBeUndefined();
    expect(removeRuleTarget(rule, "loadBefore", "c.mod")).toBe(false);
  });

  it("loadTop 关闭且没有注释时删掉对象，有注释则保留", () => {
    const rule = emptyRule();
    setRuleFlag(rule, "loadTop", true);
    expect(rule.loadTop?.value).toBe(true);
    setRuleFlag(rule, "loadTop", false);
    expect(rule.loadTop).toBeUndefined();

    rule.loadBottom = { value: true, comment: "置底" };
    setRuleFlag(rule, "loadBottom", false);
    expect(rule.loadBottom).toEqual({ value: false, comment: "置底" });
  });

  it("prune 去掉空规则，保留只有额外字段的规则", () => {
    const doc = document();
    doc.rules["empty.mod"] = {};
    doc.rules["extra.mod"] = { custom: true };
    doc.rules["kept.mod"] = { loadAfter: { "a.mod": { name: "A" } }, loadBefore: {} };
    pruneRulesDocument(doc);
    expect(doc.rules["empty.mod"]).toBeUndefined();
    expect(doc.rules["extra.mod"]).toEqual({ custom: true });
    expect(doc.rules["kept.mod"]?.loadBefore).toBeUndefined();
    expect(hasRuleContent(doc.rules["kept.mod"])).toBe(true);
  });

  it("ruleView 按插入顺序给出显示名，缺失时退回 packageId", () => {
    const doc = document();
    const rule = ensureRule(doc, "owner.mod");
    addRuleTarget(rule, "loadAfter", "b.mod", "B Name");
    addRuleTarget(rule, "loadAfter", "c.mod");
    setRuleFlag(rule, "loadBottom", true);
    expect(ruleView(rule)).toEqual({
      loadAfter: [
        { id: "b.mod", name: "B Name" },
        { id: "c.mod", name: "c.mod" },
      ],
      loadBefore: [],
      loadTop: false,
      loadBottom: true,
    });
  });

  it("countRules 只统计有内容的规则", () => {
    const doc = document();
    ensureRule(doc, "a.mod");
    addRuleTarget(doc.rules["a.mod"]!, "loadAfter", "b.mod");
    ensureRule(doc, "c.mod");
    expect(countRules(doc)).toEqual({ mods: 1, targets: 1 });
    expect(countRules(null)).toEqual({ mods: 0, targets: 0 });
  });

  it("clone 不影响原文档", () => {
    const doc = document();
    ensureRule(doc, "a.mod");
    const copy = cloneRulesDocument(doc);
    copy.rules["a.mod"]!.loadTop = { value: true };
    expect(doc.rules["a.mod"]?.loadTop).toBeUndefined();
  });
});