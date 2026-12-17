import { describe, expect, it } from "vitest";

import { canonicalWorkshopUrl, parseSteamInput } from "./steamUrl";

describe("steamUrl", () => {
  it("解析纯数字 ID 与多行输入并去重保序", () => {
    const parsed = parseSteamInput("123 456\n123, 789，456");
    expect(parsed.pfids).toEqual(["123", "456", "789"]);
    expect(parsed.rejected).toEqual([]);
    expect(parsed.openUrl).toBeNull();
    expect(parsed.openOnlyUrls).toEqual([]);
  });

  it("解析 sharedfiles 与 workshop 链接并生成规范 URL", () => {
    const shared = parseSteamInput(
      "https://steamcommunity.com/sharedfiles/filedetails/?id=100&searchtext=x#top",
    );
    expect(shared.pfids).toEqual(["100"]);
    expect(shared.openUrl).toBe(canonicalWorkshopUrl("100"));
    expect(shared.rejected).toEqual([]);

    const workshop = parseSteamInput(
      "https://steamcommunity.com/workshop/filedetails/?id=200",
    );
    expect(workshop.pfids).toEqual(["200"]);
    expect(workshop.openUrl).toBe("https://steamcommunity.com/sharedfiles/filedetails/?id=200");

    const mixed = parseSteamInput(
      "https://steamcommunity.com/sharedfiles/filedetails/?id=300\n400",
    );
    expect(mixed.pfids).toEqual(["300", "400"]);
    expect(mixed.openUrl).toBeNull();
  });

  it("拒绝非法主机、非 https 与非数字 ID", () => {
    const parsed = parseSteamInput(
      [
        "https://example.com/sharedfiles/filedetails/?id=1",
        "http://steamcommunity.com/sharedfiles/filedetails/?id=2",
        "https://steamcommunity.com/sharedfiles/filedetails/?id=abc",
        "not-a-url",
      ].join(" "),
    );
    expect(parsed.pfids).toEqual([]);
    expect(parsed.rejected).toHaveLength(4);
    expect(parsed.openUrl).toBeNull();
  });

  it("社区非工坊页只作为打开链接，不解析 pfid", () => {
    const profile = parseSteamInput("https://steamcommunity.com/profiles/7656119");
    expect(profile.pfids).toEqual([]);
    expect(profile.rejected).toEqual([]);
    expect(profile.openOnlyUrls).toEqual(["https://steamcommunity.com/profiles/7656119"]);
    expect(profile.openUrl).toBe("https://steamcommunity.com/profiles/7656119");
  });

  it("空输入返回空结果", () => {
    expect(parseSteamInput("   \n ")).toEqual({
      pfids: [],
      openUrl: null,
      openOnlyUrls: [],
      rejected: [],
    });
  });
});