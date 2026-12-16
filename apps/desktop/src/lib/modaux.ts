/**
 * 模组 aux 元数据（颜色 / 标签）的前端校验与规范化。
 * 规则与 server 的 `AuxStore` / `PATCH /api/mods/{id}/aux` 保持一致：
 * 颜色只接受 `#rrggbb`；标签去首尾空白、转小写、去空、去重、排序。
 */

const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;

export function isValidHexColor(value: string): boolean {
  return HEX_COLOR.test(value);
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