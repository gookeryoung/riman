import { describe, expect, it } from "vitest";

import { formatBytes } from "./format";
import { isManifestRolledBack, manifestModeKey, manifestStatusKey } from "./textureManifest";

describe("textureManifest", () => {
  it("识别清单是否已回滚并给出状态 key", () => {
    expect(isManifestRolledBack({ rolled_back_at: null })).toBe(false);
    expect(isManifestRolledBack({ rolled_back_at: 1766000000 })).toBe(true);
    expect(manifestStatusKey({ rolled_back_at: null })).toBe(
      "mods.texture_manager.manifests.pending",
    );
    expect(manifestStatusKey({ rolled_back_at: 1766000000 })).toBe(
      "mods.texture_manager.manifests.rolled_back",
    );
  });

  it("清单条目模式 key 对未知值回退为新建", () => {
    expect(manifestModeKey("created")).toBe("mods.texture_manager.manifests.mode.created");
    expect(manifestModeKey("overwritten")).toBe(
      "mods.texture_manager.manifests.mode.overwritten",
    );
    expect(manifestModeKey("other")).toBe("mods.texture_manager.manifests.mode.created");
  });

  it("显存估算字节数沿用 formatBytes 格式化", () => {
    expect(formatBytes(0, "en-US")).toBe("0 B");
    expect(formatBytes(1536 * 1024, "en-US")).toBe("1.5 MB");
  });
});