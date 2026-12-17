/**
 * 模组 aux 元数据（颜色 / 标签）的前端校验与规范化。
 * 规则与 server 的 `AuxStore` / `PATCH /api/mods/{id}/aux` 保持一致：
 * 颜色只接受 `#rrggbb`；标签去首尾空白、转小写、去空、去重、排序。
 */

const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;

/** 详情抽屉「启用颜色」里的预设色卡（全部为合法 #rrggbb，覆盖常见色相并含默认蓝）。 */
export const COLOR_PRESETS = [
  "#ef4444",
  "#f97316",
  "#eab308",
  "#84cc16",
  "#22c55e",
  "#14b8a6",
  "#06b6d4",
  "#4c9aff",
  "#6366f1",
  "#a855f7",
  "#ec4899",
  "#64748b",
] as const;

export function isValidHexColor(value: string): boolean {
  return HEX_COLOR.test(value);
}

/** 预设色卡是否命中当前颜色（大小写不敏感）。 */
export function isPresetSelected(current: string, preset: string): boolean {
  return current.trim().toLowerCase() === preset;
}

export function normalizeTagList(tags: readonly string[]): string[] {
  const next = new Set<string>();
  for (const tag of tags) {
    const normalized = tag.trim().toLowerCase();
    if (normalized) next.add(normalized);
  }
  return [...next].sort();
}

/** 编辑框里的标签文本：支持英文逗号、中文逗号与换行分隔。 */
export function parseTagsInput(input: string): string[] {
  return normalizeTagList(input.split(/[,，\n]/));
}

export function formatTagsInput(tags: readonly string[]): string {
  return tags.join(", ");
}