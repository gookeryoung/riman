import { getApi } from "../client";
import { i18n } from "../i18n/index.svelte";
import { theme } from "../theme.svelte";
import type { SettingsPatch, SettingsSummary } from "../types";

const DEFAULTS: SettingsSummary = {
  theme: "light",
  locale: "zh",
  mod_type_filter: true,
  show_tags: false,
  show_startup_impact: false,
  sorting_algorithm: "Topological",
};

class SettingsStore {
  data = $state<SettingsSummary>({ ...DEFAULTS });
  readOnly = $state(false);
  readOnlyReason = $state<string | null>(null);

  /** 把 server 的摘要应用到界面；主题与语言立即生效。 */
  apply(next: SettingsSummary): void {
    this.data = { ...this.data, ...next };
    theme.apply(this.data.theme);
    i18n.setLocale(this.data.locale);
  }

  async save(patch: SettingsPatch): Promise<void> {
    const next = await getApi().patchSettings(patch);
    this.apply(next);
  }
}

export const settings = new SettingsStore();