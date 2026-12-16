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
  ruleCommentText,
  ruleTargetCount,
  ruleView,
  setRuleFlag,
  setRuleFlagComment,
  setRuleTargetComment,
  setRuleTargetName,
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
        { id: "b.mod", name: "B Name", comment: "" },
        { id: "c.mod", name: "c.mod", comment: "" },
      ],
      loadBefore: [],
      incompatibleWith: [],
      loadTop: false,
      loadBottom: true,
      loadTopComment: "",
      loadBottomComment: "",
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

  it("incompatibleWith 作为第三类目标表参与增删、计数与内容判定", () => {
    const rule = emptyRule();
    expect(addRuleTarget(rule, "incompatibleWith", "Rival.Mod", "Rival", "冲突")).toBe(true);
    expect(addRuleTarget(rule, "incompatibleWith", "rival.mod")).toBe(false);
    expect(rule.incompatibleWith?.["rival.mod"]).toEqual({ name: "Rival", comment: "冲突" });
    expect(ruleTargetCount(rule)).toBe(1);
    expect(hasRuleContent(rule)).toBe(true);
    expect(ruleView(rule).incompatibleWith).toEqual([
      { id: "rival.mod", name: "Rival", comment: "冲突" },
    ]);

    removeRuleTarget(rule, "incompatibleWith", "RIVAL.MOD");
    expect(rule.incompatibleWith).toBeUndefined();
    expect(hasRuleContent(rule)).toBe(false);
    expect(ruleTargetCount(rule)).toBe(0);
  });

  it("comment 数组取第一个非空项显示，未知字段不受编辑影响", () => {
    expect(ruleCommentText("  说明  ")).toBe("说明");
    expect(ruleCommentText(["", "  第一行 ", "第二行"])).toBe("第一行");
    expect(ruleCommentText(["", "  "])).toBe("");
    expect(ruleCommentText(undefined)).toBe("");

    const rule = emptyRule();
    rule.loadAfter = {
      "b.mod": { name: "B", comment: ["", "旧说明"], custom: { keep: true } },
    };
    expect(ruleView(rule).loadAfter[0]).toEqual({
      id: "b.mod",
      name: "B",
      comment: "旧说明",
    });

    expect(setRuleTargetName(rule, "loadAfter", "B.Mod", "新名字")).toBe(true);
    expect(setRuleTargetComment(rule, "loadAfter", "b.mod", " 新说明 ")).toBe(true);
    expect(rule.loadAfter["b.mod"]).toEqual({
      name: "新名字",
      comment: "新说明",
      custom: { keep: true },
    });

    expect(setRuleTargetComment(rule, "loadAfter", "b.mod", "   ")).toBe(true);
    expect(rule.loadAfter["b.mod"]).toEqual({ name: "新名字", custom: { keep: true } });
    expect("comment" in rule.loadAfter["b.mod"]!).toBe(false);

    expect(setRuleTargetName(rule, "loadAfter", "b.mod", " ")).toBe(true);
    expect(rule.loadAfter["b.mod"]).toEqual({ custom: { keep: true } });
    expect(setRuleTargetComment(rule, "loadAfter", "missing.mod", "x")).toBe(false);
    expect(setRuleTargetName(rule, "loadAfter", "missing.mod", "x")).toBe(false);
  });

  it("标志 comment 编辑保留其它字段，关闭并清空且无额外字段时删除标志", () => {
    const rule = emptyRule();
    setRuleFlagComment(rule, "loadTop", " 说明 ");
    expect(rule.loadTop).toEqual({ value: false, comment: "说明" });
    expect(ruleView(rule).loadTop).toBe(false);
    expect(ruleView(rule).loadTopComment).toBe("说明");
    expect(hasRuleContent(rule)).toBe(true);

    setRuleFlagComment(rule, "loadTop", "");
    expect(rule.loadTop).toBeUndefined();

    rule.loadBottom = { value: true, comment: ["旧注释"], extra: 1 };
    setRuleFlagComment(rule, "loadBottom", "新注释");
    expect(rule.loadBottom).toEqual({ value: true, comment: "新注释", extra: 1 });
    setRuleFlag(rule, "loadBottom", false);
    expect(rule.loadBottom).toEqual({ value: false, comment: "新注释", extra: 1 });

    setRuleFlagComment(rule, "loadBottom", " ");
    expect(rule.loadBottom).toEqual({ value: false, extra: 1 });
  });

  it("prune 移除空 incompatibleWith、空数组 comment 与空标志，保留非空数组", () => {
    const doc = document();
    doc.rules["empty.array.mod"] = {
      incompatibleWith: {},
      loadTop: { value: true, comment: [] },
      loadAfter: { "b.mod": { comment: ["", "  "] } },
    };
    doc.rules["keep.array.mod"] = {
      loadAfter: { "b.mod": { comment: ["", "保留"] } },
      incompatibleWith: { "c.mod": { name: "C" } },
    };
    doc.rules["only.flag.comment.mod"] = { loadBottom: { value: false, comment: "注释" } };
    doc.rules["empty.rule.mod"] = { incompatibleWith: {} };
    pruneRulesDocument(doc);

    expect(doc.rules["empty.array.mod"]).toEqual({
      loadAfter: { "b.mod": {} },
      loadTop: { value: true },
    });
    expect(doc.rules["empty.rule.mod"]).toBeUndefined();
    expect(doc.rules["keep.array.mod"]).toEqual({
      loadAfter: { "b.mod": { comment: ["", "保留"] } },
      incompatibleWith: { "c.mod": { name: "C" } },
    });
    expect(doc.rules["only.flag.comment.mod"]).toEqual({
      loadBottom: { value: false, comment: "注释" },
    });
    expect(countRules(doc)).toEqual({ mods: 3, targets: 3 });
  });

  it("未知字段和未知顶层键在编辑后仍保留", () => {
    const doc = document();
    doc.rules["a.mod"] = { loadAfter: {}, future: { x: 1 } };
    doc.futureTop = true;
    const rule = ensureRule(doc, "a.mod");
    addRuleTarget(rule, "incompatibleWith", "b.mod");
    pruneRulesDocument(doc);
    expect(doc.rules["a.mod"]).toEqual({
      incompatibleWith: { "b.mod": {} },
      future: { x: 1 },
    });
    expect(doc.futureTop).toBe(true);
  });
});