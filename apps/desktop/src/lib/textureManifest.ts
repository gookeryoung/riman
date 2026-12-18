import type { TextureManifestSummary } from "./types";

/** 清单是否已回滚（rolled_back_at 非空）。 */
export function isManifestRolledBack(
  manifest: Pick<TextureManifestSummary, "rolled_back_at">,
): boolean {
  return manifest.rolled_back_at !== null;
}

/** 清单状态对应的 i18n key。 */
export function manifestStatusKey(
  manifest: Pick<TextureManifestSummary, "rolled_back_at">,
): "mods.texture_manager.manifests.rolled_back" | "mods.texture_manager.manifests.pending" {
  return isManifestRolledBack(manifest)
    ? "mods.texture_manager.manifests.rolled_back"
    : "mods.texture_manager.manifests.pending";
}

/** 清单条目写入模式对应的 i18n key。 */
export function manifestModeKey(
  mode: string,
): "mods.texture_manager.manifests.mode.created" | "mods.texture_manager.manifests.mode.overwritten" {
  return mode === "overwritten"
    ? "mods.texture_manager.manifests.mode.overwritten"
    : "mods.texture_manager.manifests.mode.created";
}