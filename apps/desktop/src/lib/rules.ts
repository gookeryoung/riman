import type {
  ExternalBoolRule,
  ExternalRule,
  ExternalRuleRef,
  RulesDocument,
} from "./types";

/**
 * communityRules.json / userRules.json 的编辑辅助函数。
 *
 * 规则对象带 `[key: string]: unknown`：写回时必须保留社区库里的额外字段，
 * 所以这里只在原对象上增删，不整体重建。纯函数，便于单测。
 */

export type RuleSide = "loadAfter" | "loadBefore" | "incompatibleWith";
export type RuleFlag = "loadTop" | "loadBottom";

export const RULE_SIDES: readonly RuleSide[] = ["loadAfter", "loadBefore", "incompatibleWith"];

export interface RuleTarget {
  id: string;
  /** 显示名；社区库可能没有，就退回 packageId。 */
  name: string;
  /** 显示用 comment；数组取第一个非空项，空则空串。 */
  comment: string;
}

export interface RuleView {
  loadAfter: RuleTarget[];
  loadBefore: RuleTarget[];
  incompatibleWith: RuleTarget[];
  loadTop: boolean;
  loadBottom: boolean;
  loadTopComment: string;
  loadBottomComment: string;
}

/** packageId 比较不区分大小写（S0004 §2）。 */
export function normalizePackageId(packageId: string): string {
  return packageId.trim().toLowerCase();
}

export function emptyRule(): ExternalRule {
  return {
    loadAfter: {},
    loadBefore: {},
  };
}

/** 深拷贝一份规则文档，避免编辑草稿直接改到 store 的原对象。 */
export function cloneRulesDocument(document: RulesDocument): RulesDocument {
  return JSON.parse(JSON.stringify(document)) as RulesDocument;
}

export function ensureRule(document: RulesDocument, packageId: string): ExternalRule {
  const key = normalizePackageId(packageId);
  const existing = document.rules[key];
  if (existing) return existing;
  const created = emptyRule();
  document.rules[key] = created;
  return created;
}

export function displayRuleName(ref: ExternalRuleRef | undefined): string {
  if (!ref) return "";
  const raw = ref.name;
  if (Array.isArray(raw)) return raw.filter(Boolean).join(", ");
  return typeof raw === "string" ? raw : "";
}

function targetName(ref: ExternalRuleRef | undefined, key: string): string {
  const name = displayRuleName(ref);
  return name.trim() ? name : key;
}

/** comment 的历史写法是 string | string[]；显示时取第一个非空项。 */
export function ruleCommentText(comment: unknown): string {
  if (typeof comment === "string") return comment.trim();
  if (Array.isArray(comment)) {
    for (const item of comment) {
      if (typeof item === "string" && item.trim()) return item.trim();
    }
  }
  return "";
}

function isEmptyComment(comment: unknown): boolean {
  return ruleCommentText(comment) === "";
}

function ruleMap(rule: ExternalRule | undefined, side: RuleSide): Record<string, ExternalRuleRef> {
  return (rule?.[side] ?? {}) as Record<string, ExternalRuleRef>;
}

function ruleViewForSide(rule: ExternalRule | undefined, side: RuleSide): RuleTarget[] {
  return Object.entries(ruleMap(rule, side)).map(([id, ref]) => ({
    id,
    name: targetName(ref, id),
    comment: ruleCommentText(ref?.comment),
  }));
}

export function ruleView(rule: ExternalRule | undefined): RuleView {
  return {
    loadAfter: ruleViewForSide(rule, "loadAfter"),
    loadBefore: ruleViewForSide(rule, "loadBefore"),
    incompatibleWith: ruleViewForSide(rule, "incompatibleWith"),
    loadTop: rule?.loadTop?.value === true,
    loadBottom: rule?.loadBottom?.value === true,
    loadTopComment: ruleCommentText(rule?.loadTop?.comment),
    loadBottomComment: ruleCommentText(rule?.loadBottom?.comment),
  };
}

/** 添加一条目标；空值或重复返回 false。 */
export function addRuleTarget(
  rule: ExternalRule,
  side: RuleSide,
  target: string,
  name?: string,
  comment?: string,
): boolean {
  const key = normalizePackageId(target);
  if (!key) return false;
  const map = (rule[side] ??= {});
  if (map[key]) return false;
  const ref: ExternalRuleRef = {};
  if (name?.trim()) ref.name = name.trim();
  if (comment?.trim()) ref.comment = comment.trim();
  map[key] = ref;
  return true;
}

export function removeRuleTarget(rule: ExternalRule, side: RuleSide, target: string): boolean {
  const key = normalizePackageId(target);
  const map = rule[side];
  if (!map || !map[key]) return false;
  delete map[key];
  if (Object.keys(map).length === 0) delete rule[side];
  return true;
}

export function setRuleTargetName(
  rule: ExternalRule,
  side: RuleSide,
  target: string,
  name: string,
): boolean {
  const ref = ruleMap(rule, side)[normalizePackageId(target)];
  if (!ref) return false;
  const next = name.trim();
  if (next) ref.name = next;
  else delete ref.name;
  return true;
}

/** 编辑目标 comment：写回字符串；清空只删 comment 键，保留同一条目其它字段。 */
export function setRuleTargetComment(
  rule: ExternalRule,
  side: RuleSide,
  target: string,
  comment: string,
): boolean {
  const ref = ruleMap(rule, side)[normalizePackageId(target)];
  if (!ref) return false;
  const next = comment.trim();
  if (next) ref.comment = next;
  else delete ref.comment;
  return true;
}

function cleanupFlag(rule: ExternalRule, flag: RuleFlag, current: ExternalBoolRule): void {
  const extra = Object.keys(current).filter((key) => key !== "value" && key !== "comment");
  if (!current.value && isEmptyComment(current.comment) && extra.length === 0) {
    delete rule[flag];
  }
}

export function setRuleFlag(rule: ExternalRule, flag: RuleFlag, value: boolean): void {
  const current = rule[flag];
  if (value) {
    rule[flag] = { ...(current ?? { value: true }), value: true } as ExternalBoolRule;
    return;
  }
  if (!current) return;
  current.value = false;
  cleanupFlag(rule, flag, current);
}

/** 编辑 loadTop / loadBottom 的 comment；off 且清空时若没有其它字段则删除该标志。 */
export function setRuleFlagComment(
  rule: ExternalRule,
  flag: RuleFlag,
  comment: string,
): void {
  const current = rule[flag];
  const next = comment.trim();
  if (!next) {
    if (!current) return;
    delete current.comment;
    cleanupFlag(rule, flag, current);
    return;
  }
  rule[flag] = { ...(current ?? { value: false }), comment: next } as ExternalBoolRule;
}

export function ruleTargetCount(rule: ExternalRule | undefined): number {
  if (!rule) return 0;
  return RULE_SIDES.reduce((sum, side) => sum + Object.keys(ruleMap(rule, side)).length, 0);
}

const KNOWN_RULE_KEYS = new Set([
  "loadAfter",
  "loadBefore",
  "incompatibleWith",
  "loadTop",
  "loadBottom",
]);

function flagHasContent(flag: ExternalBoolRule | undefined): boolean {
  if (!flag) return false;
  return flag.value === true || !isEmptyComment(flag.comment);
}

export function hasRuleContent(rule: ExternalRule | undefined): boolean {
  if (!rule) return false;
  if (ruleTargetCount(rule) > 0) return true;
  if (flagHasContent(rule.loadTop) || flagHasContent(rule.loadBottom)) return true;
  return Object.keys(rule).some((key) => !KNOWN_RULE_KEYS.has(key));
}

function pruneComment(holder: { comment?: string | string[]; [key: string]: unknown }): void {
  if ("comment" in holder && isEmptyComment(holder.comment)) delete holder.comment;
}

/** 去掉空规则、空目标表与空 comment；规则库写回前调用，避免留下噪音。 */
export function pruneRulesDocument(document: RulesDocument): void {
  for (const [key, rule] of Object.entries(document.rules)) {
    for (const side of RULE_SIDES) {
      const map = rule[side];
      if (!map) continue;
      for (const ref of Object.values(map)) pruneComment(ref);
      if (Object.keys(map).length === 0) delete rule[side];
    }
    if (rule.loadTop) {
      pruneComment(rule.loadTop);
      cleanupFlag(rule, "loadTop", rule.loadTop);
    }
    if (rule.loadBottom) {
      pruneComment(rule.loadBottom);
      cleanupFlag(rule, "loadBottom", rule.loadBottom);
    }
    if (!hasRuleContent(rule)) delete document.rules[key];
  }
}

export function countRules(document: RulesDocument | null): { mods: number; targets: number } {
  if (!document) return { mods: 0, targets: 0 };
  let targets = 0;
  let mods = 0;
  for (const rule of Object.values(document.rules)) {
    if (!hasRuleContent(rule)) continue;
    mods += 1;
    targets += ruleTargetCount(rule);
  }
  return { mods, targets };
}