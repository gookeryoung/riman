import { afterEach, describe, expect, it, vi } from "vitest";

import { nativeInstallAppUpdate, nativeSaveModlistExport } from "./runtime";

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

describe("nativeInstallAppUpdate", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("无 window 或未注入桥时返回 undefined，浏览器模式禁用自动安装", () => {
    expect(nativeInstallAppUpdate()).toBeUndefined();
    vi.stubGlobal("window", { __RIMSORT__: { baseUrl: "http://127.0.0.1:1", token: "t" } });
    expect(nativeInstallAppUpdate()).toBeUndefined();
  });

  it("透传桌面壳注入的安装函数并返回平台结果", async () => {
    const install = vi.fn(async () => "appimage_replaced" as const);
    vi.stubGlobal("window", { __RIMSORT__: { installAppUpdate: install } });
    const bridge = nativeInstallAppUpdate();
    expect(bridge).toBe(install);
    await expect(bridge?.()).resolves.toBe("appimage_replaced");
    expect(install).toHaveBeenCalledTimes(1);
  });
});