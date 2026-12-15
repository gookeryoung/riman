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

export type RuleSide = "loadAfter" | "loadBefore";
export type RuleFlag = "loadTop" | "loadBottom";

export interface RuleTarget {
  id: string;
  /** 显示名；社区库可能没有，就退回 packageId。 */
  name: string;
}

export interface RuleView {
  loadAfter: RuleTarget[];
  loadBefore: RuleTarget[];
  loadTop: boolean;
  loadBottom: boolean;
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

export function ruleView(rule: ExternalRule | undefined): RuleView {
  const map = (side: RuleSide): RuleTarget[] =>
    Object.entries(rule?.[side] ?? {}).map(([id, ref]) => ({
      id,
      name: targetName(ref, id),
    }));
  return {
    loadAfter: map("loadAfter"),
    loadBefore: map("loadBefore"),
    loadTop: rule?.loadTop?.value === true,
    loadBottom: rule?.loadBottom?.value === true,
  };
}

/** 添加一条目标；空值或重复返回 false。 */
export function addRuleTarget(
  rule: ExternalRule,
  side: RuleSide,
  target: string,
  name?: string,
): boolean {
  const key = normalizePackageId(target);
  if (!key) return false;
  const map = (rule[side] ??= {});
  if (map[key]) return false;
  const ref: ExternalRuleRef = {};
  if (name?.trim()) ref.name = name.trim();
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

export function setRuleFlag(rule: ExternalRule, flag: RuleFlag, value: boolean): void {
  const current = rule[flag];
  if (value) {
    rule[flag] = { ...(current ?? { value: true }), value: true } as ExternalBoolRule;
    return;
  }
  if (!current) return;
  current.value = false;
  const keys = Object.keys(current).filter((key) => key !== "value" && key !== "comment");
  const comment = current.comment;
  const hasComment = Array.isArray(comment) ? comment.length > 0 : Boolean(comment);
  if (keys.length === 0 && !hasComment) delete rule[flag];
}

export function ruleTargetCount(rule: ExternalRule | undefined): number {
  if (!rule) return 0;
  return Object.keys(rule.loadAfter ?? {}).length + Object.keys(rule.loadBefore ?? {}).length;
}

export function hasRuleContent(rule: ExternalRule | undefined): boolean {
  if (!rule) return false;
  if (ruleTargetCount(rule) > 0) return true;
  if (rule.loadTop?.value === true || rule.loadBottom?.value === true) return true;
  return Object.keys(rule).some(
    (key) => key !== "loadAfter" && key !== "loadBefore" && key !== "loadTop" && key !== "loadBottom",
  );
}

/** 去掉空规则；规则库写回前调用，避免留下 `{ "a.b": {} }`。 */
export function pruneRulesDocument(document: RulesDocument): void {
  for (const [key, rule] of Object.entries(document.rules)) {
    if (!hasRuleContent(rule)) {
      delete document.rules[key];
      continue;
    }
    if (rule.loadAfter && Object.keys(rule.loadAfter).length === 0) delete rule.loadAfter;
    if (rule.loadBefore && Object.keys(rule.loadBefore).length === 0) delete rule.loadBefore;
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