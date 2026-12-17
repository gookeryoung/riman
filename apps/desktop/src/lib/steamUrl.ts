/**
 * Steam 最小浏览器的输入解析（ADR 0021 D5）。
 *
 * 只接受纯数字 ID、`https://steamcommunity.com/sharedfiles/filedetails/?id=<id>` 与
 * `https://steamcommunity.com/workshop/filedetails/?id=<id>`；其他 `steamcommunity.com`
 * 链接只作为「在浏览器打开」链接，不解析 pfid。
 */

export interface ParsedSteamInput {
  /** 去重保序的合法 pfid。 */
  pfids: string[];
  /** 单个合法输入对应的可打开地址；多个或非法输入时为 `null`。 */
  openUrl: string | null;
  /** 非工坊条目页的社区链接（只打开，不解析）。 */
  openOnlyUrls: string[];
  /** 非 steamcommunity.com、非 https 或非法 ID 的原始输入。 */
  rejected: string[];
}

export function canonicalWorkshopUrl(pfid: string): string {
  return `https://steamcommunity.com/sharedfiles/filedetails/?id=${pfid}`;
}

const NUMERIC_ID = /^\d+$/;
const WORKSHOP_PATHS = new Set(["/sharedfiles/filedetails", "/workshop/filedetails"]);

export function parseSteamInput(input: string): ParsedSteamInput {
  const tokens = input
    .split(/[\s,，;；]+/)
    .map((token) => token.trim())
    .filter((token) => token.length > 0);
  const pfids: string[] = [];
  const seen = new Set<string>();
  const openOnlyUrls: string[] = [];
  const rejected: string[] = [];
  let singleOpenUrl: string | null = null;

  const addPfid = (pfid: string): void => {
    if (!seen.has(pfid)) {
      seen.add(pfid);
      pfids.push(pfid);
    }
  };

  for (const token of tokens) {
    if (NUMERIC_ID.test(token)) {
      addPfid(token);
      singleOpenUrl = canonicalWorkshopUrl(token);
      continue;
    }
    let url: URL;
    try {
      url = new URL(token);
    } catch {
      rejected.push(token);
      singleOpenUrl = null;
      continue;
    }
    const allowedHost =
      url.protocol === "https:" &&
      url.hostname.toLowerCase() === "steamcommunity.com" &&
      !url.username &&
      !url.password &&
      (url.port === "" || url.port === "443");
    if (!allowedHost) {
      rejected.push(token);
      singleOpenUrl = null;
      continue;
    }
    const path = url.pathname.replace(/\/+$/, "");
    if (WORKSHOP_PATHS.has(path)) {
      const id = url.searchParams.get("id")?.trim() ?? "";
      if (!NUMERIC_ID.test(id)) {
        rejected.push(token);
        singleOpenUrl = null;
        continue;
      }
      addPfid(id);
      singleOpenUrl = canonicalWorkshopUrl(id);
      continue;
    }
    const normalized = url.toString();
    if (!openOnlyUrls.includes(normalized)) openOnlyUrls.push(normalized);
    singleOpenUrl = normalized;
  }

  return {
    pfids,
    openUrl: tokens.length === 1 ? singleOpenUrl : null,
    openOnlyUrls,
    rejected,
  };
}