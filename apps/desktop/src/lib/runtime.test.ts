import { afterEach, describe, expect, it, vi } from "vitest";

import { nativeSaveModlistExport } from "./runtime";

describe("nativeSaveModlistExport", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("无 window 或未注入桥时返回 undefined，供界面回退下载", () => {
    expect(nativeSaveModlistExport()).toBeUndefined();
    vi.stubGlobal("window", {});
    expect(nativeSaveModlistExport()).toBeUndefined();
    vi.stubGlobal("window", { __RIMSORT__: { baseUrl: "http://127.0.0.1:1", token: "t" } });
    expect(nativeSaveModlistExport()).toBeUndefined();
  });

  it("透传桌面壳注入的保存函数并返回保存路径", async () => {
    const save = vi.fn(async (_content: string) => "C:\\Users\\tester\\.rimsort-rs\\modlists\\ModsConfig.xml");
    vi.stubGlobal("window", { __RIMSORT__: { saveModlistExport: save } });
    const bridge = nativeSaveModlistExport();
    expect(bridge).toBe(save);
    await expect(bridge?.("<ModsConfigData />")).resolves.toBe(
      "C:\\Users\\tester\\.rimsort-rs\\modlists\\ModsConfig.xml",
    );
    expect(save).toHaveBeenCalledWith("<ModsConfigData />");
  });

  it("用户取消对话框时返回 null", async () => {
    const save = vi.fn(async (_content: string): Promise<string | null> => null);
    vi.stubGlobal("window", { __RIMSORT__: { saveModlistExport: save } });
    await expect(nativeSaveModlistExport()?.("<ModsConfigData />")).resolves.toBeNull();
  });
});