import type { ModRelations } from "../types";

/** 选中行关系高亮角色；单值优先级固定（ADR 0040 D5）。 */
export type RelationRole = "dependency" | "dependent" | "translation" | "linked";

export const RELATION_PRIORITY: readonly RelationRole[] = [
  "dependency",
  "dependent",
  "translation",
  "linked",
];

export const RELATION_LABEL_KEYS: Record<RelationRole, string> = {
  dependency: "list.relation.dependency",
  dependent: "list.relation.dependent",
  translation: "list.relation.translation",
  linked: "list.relation.linked",
};

/** 某个 id 相对当前选中行的关系角色；自身、空选、过期响应都返回 null。 */
export function relationRoleFor(
  id: string,
  selectedId: string | null,
  relations: ModRelations | null | undefined,
): RelationRole | null {
  if (!selectedId || !relations || relations.id !== selectedId || id === selectedId) {
    return null;
  }
  for (const role of RELATION_PRIORITY) {
    const ids =
      role === "dependency"
        ? relations.dependencies
        : role === "dependent"
          ? relations.dependents
          : role === "translation"
            ? relations.translations
            : relations.linked;
    if (ids.includes(id)) return role;
  }
  return null;
}

export function relationLabelKey(role: RelationRole): string {
  return RELATION_LABEL_KEYS[role];
}

/** 给模组标题补充关系文案（无关系返回 null）。 */
export function relationLabelFor(
  id: string,
  selectedId: string | null,
  relations: ModRelations | null | undefined,
  translate: (key: string) => string,
): string | null {
  const role = relationRoleFor(id, selectedId, relations);
  if (!role) return null;
  const key = relationLabelKey(role);
  const label = translate(key);
  return label === key ? role : label;
}