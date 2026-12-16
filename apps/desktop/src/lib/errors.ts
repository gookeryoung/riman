import { ApiError } from "./api";
import { t } from "./i18n/index.svelte";

/** 把任意异常翻成一句用户能看懂的话；页面与 toast 共用。 */
export function errorMessage(error: unknown): string {
  if (error instanceof ApiError) {
    switch (error.code) {
      case "network_error":
        return t("error.network");
      case "unauthorized":
        return t("error.unauthorized");
      case "not_found":
        return t("error.not_found");
      case "not_configured":
        return t("error.not_configured");
      case "sort_cycle":
        return t("error.sort_cycle", { message: error.message });
      case "invalid_response":
        return t("error.invalid_response");
      default:
        return t("error.generic", { message: error.message });
    }
  }
  if (error instanceof Error) return t("error.generic", { message: error.message });
  return t("error.generic", { message: String(error) });
}