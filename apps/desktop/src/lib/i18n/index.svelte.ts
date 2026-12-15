import type { LocaleName } from "../types";
import { en } from "./en";
import { zh } from "./zh";

type Params = Record<string, string | number>;

const DICTIONARIES: Record<LocaleName, Record<string, string>> = { en, zh };

class I18nStore {
  locale = $state<LocaleName>("zh");

  setLocale(locale: LocaleName): void {
    this.locale = DICTIONARIES[locale] ? locale : "en";
    if (typeof document !== "undefined") {
      document.documentElement.lang = this.locale === "zh" ? "zh-CN" : "en";
    }
  }

  t(key: string, params?: Params): string {
    const text = DICTIONARIES[this.locale][key] ?? en[key] ?? key;
    if (!params) return text;
    return Object.entries(params).reduce(
      (acc, [name, value]) => acc.replaceAll(`{${name}}`, String(value)),
      text,
    );
  }
}

export const i18n = new I18nStore();

/** 在模板里直接调用的简写；读 `i18n.locale` 会被 Svelte 追踪。 */
export function t(key: string, params?: Params): string {
  return i18n.t(key, params);
}