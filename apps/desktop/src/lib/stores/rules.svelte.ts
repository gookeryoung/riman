import { getApi } from "../client";
import { errorMessage } from "../errors";
import { t } from "../i18n/index.svelte";
import {
  addRuleTarget as addTargetToRule,
  countRules,
  ensureRule,
  hasRuleContent,
  pruneRulesDocument,
  removeRuleTarget,
  setRuleFlag,
  setRuleFlagComment,
  setRuleTargetComment,
  setRuleTargetName,
  type RuleFlag,
  type RuleSide,
} from "../rules";
import type { ModSummary, RulesDocument, RulesSource } from "../types";
import { defaultQuery } from "./mods.svelte";
import { toasts } from "./toast.svelte";

const MOD_LIMIT = 10_000;

/**
 * 规则编辑器的草稿状态：两个来源各存一份，切换来源不丢未保存改动。
 * 保存时整份写回，由 server 负责备份与原子替换（H9）。
 */
class RulesStore {
  source = $state<RulesSource>("community");
  documents = $state<Record<RulesSource, RulesDocument | null>>({
    community: null,
    user: null,
  });
  dirty = $state<Record<RulesSource, boolean>>({ community: false, user: false });
  loading = $state(false);
  saving = $state(false);
  error = $state<string | null>(null);
  allMods = $state<ModSummary[]>([]);
  modsLoading = $state(false);
  selectedPackageId = $state<string | null>(null);
  private loaded = false;

  get document(): RulesDocument | null {
    return this.documents[this.source];
  }

  get isDirty(): boolean {
    return this.dirty[this.source];
  }

  get selectedMod(): ModSummary | null {
    const id = this.selectedPackageId;
    if (!id) return null;
    return this.allMods.find((mod) => mod.package_id.toLowerCase() === id) ?? null;
  }

  get counts(): { mods: number; targets: number } {
    return countRules(this.document);
  }

  ruleFor(packageId: string | null) {
    if (!packageId) return undefined;
    return this.document?.rules[packageId.toLowerCase()];
  }

  hasRule(packageId: string): boolean {
    return hasRuleContent(this.ruleFor(packageId));
  }

  async ensureLoaded(): Promise<void> {
    if (this.loaded || this.loading) return;
    this.loaded = true;
    await Promise.all([this.loadRules(), this.loadMods()]);
  }

  async loadRules(): Promise<void> {
    this.loading = true;
    this.error = null;
    try {
      const [community, user] = await Promise.all([
        getApi().getRules("community"),
        getApi().getRules("user"),
      ]);
      this.documents = { community, user };
      this.dirty = { community: false, user: false };
    } catch (error) {
      this.loaded = false;
      this.error = errorMessage(error);
    } finally {
      this.loading = false;
    }
  }

  async loadMods(): Promise<void> {
    if (this.allMods.length > 0 || this.modsLoading) return;
    this.modsLoading = true;
    try {
      const [active, inactive] = await Promise.all([
        getApi().listMods({ ...defaultQuery("active"), limit: MOD_LIMIT }),
        getApi().listMods({ ...defaultQuery("inactive"), limit: MOD_LIMIT }),
      ]);
      const seen = new Set<string>();
      this.allMods = [...active.items, ...inactive.items].filter((mod) => {
        const key = mod.package_id.toLowerCase();
        if (seen.has(key)) return false;
        seen.add(key);
        return true;
      });
    } catch (error) {
      this.error = errorMessage(error);
    } finally {
      this.modsLoading = false;
    }
  }

  select(packageId: string | null): void {
    this.selectedPackageId = packageId ? packageId.toLowerCase() : null;
  }

  setSource(source: RulesSource): void {
    this.source = source;
  }

  private touch(): void {
    this.dirty = { ...this.dirty, [this.source]: true };
  }

  private mutate(packageId: string, change: (rule: ReturnType<typeof ensureRule>) => void): void {
    const document = this.document;
    if (!document) return;
    const rule = ensureRule(document, packageId);
    change(rule);
    this.touch();
  }

  addTarget(side: RuleSide, target: string, name?: string): boolean {
    const id = this.selectedPackageId;
    if (!id || id === target.trim().toLowerCase()) return false;
    let added = false;
    this.mutate(id, (rule) => {
      added = addTargetToRule(rule, side, target, name);
    });
    return added;
  }

  removeTarget(side: RuleSide, target: string): void {
    const id = this.selectedPackageId;
    if (!id) return;
    this.mutate(id, (rule) => {
      removeRuleTarget(rule, side, target);
    });
  }

  setFlag(flag: RuleFlag, value: boolean): void {
    const id = this.selectedPackageId;
    if (!id) return;
    this.mutate(id, (rule) => {
      setRuleFlag(rule, flag, value);
    });
  }

  setFlagComment(flag: RuleFlag, comment: string): void {
    const id = this.selectedPackageId;
    if (!id) return;
    this.mutate(id, (rule) => {
      setRuleFlagComment(rule, flag, comment);
    });
  }

  setTargetName(side: RuleSide, target: string, name: string): void {
    const id = this.selectedPackageId;
    if (!id) return;
    this.mutate(id, (rule) => {
      setRuleTargetName(rule, side, target, name);
    });
  }

  setTargetComment(side: RuleSide, target: string, comment: string): void {
    const id = this.selectedPackageId;
    if (!id) return;
    this.mutate(id, (rule) => {
      setRuleTargetComment(rule, side, target, comment);
    });
  }

  discard(): void {
    void this.reloadSource(this.source);
  }

  private async reloadSource(source: RulesSource): Promise<void> {
    this.loading = true;
    this.error = null;
    try {
      const document = await getApi().getRules(source);
      this.documents = { ...this.documents, [source]: document };
      this.dirty = { ...this.dirty, [source]: false };
    } catch (error) {
      this.error = errorMessage(error);
    } finally {
      this.loading = false;
    }
  }

  async save(): Promise<boolean> {
    const document = this.document;
    if (!document || this.saving) return false;
    this.saving = true;
    this.error = null;
    try {
      const next = JSON.parse(JSON.stringify(document)) as RulesDocument;
      pruneRulesDocument(next);
      const saved = await getApi().putRules(this.source, next);
      this.documents = { ...this.documents, [this.source]: saved };
      this.dirty = { ...this.dirty, [this.source]: false };
      toasts.push(t("rules.saved", { count: this.counts.targets }), "success");
      return true;
    } catch (error) {
      const message = errorMessage(error);
      this.error = message;
      toasts.push(message, "error");
      return false;
    } finally {
      this.saving = false;
    }
  }
}

export const rules = new RulesStore();