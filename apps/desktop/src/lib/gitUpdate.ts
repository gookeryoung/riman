import type {
  GitCheckItem,
  GitCheckStatus,
  GitUpdateItem,
  GitUpdateOutcome,
} from "./types";

export const GIT_CHECK_STATUSES: readonly GitCheckStatus[] = [
  "update_available",
  "up_to_date",
  "ahead",
  "diverged",
  "error",
];

export const GIT_UPDATE_OUTCOMES: readonly GitUpdateOutcome[] = [
  "updated",
  "up_to_date",
  "ahead",
  "dirty",
  "diverged",
  "error",
];

const CHECK_RANK: Record<GitCheckStatus, number> = {
  update_available: 0,
  error: 1,
  diverged: 2,
  ahead: 3,
  up_to_date: 4,
};

export function gitCheckStatusLabelKey(status: GitCheckStatus): string {
  return `git.update.status.${status}`;
}

export function gitUpdateOutcomeLabelKey(outcome: GitUpdateOutcome): string {
  return `git.update.outcome.${outcome}`;
}

export function gitUpdateOutcomeTone(
  outcome: GitUpdateOutcome,
): "success" | "warning" | "danger" | "muted" {
  if (outcome === "updated") return "success";
  if (outcome === "up_to_date" || outcome === "ahead") return "muted";
  return "danger";
}

export function isUpdatableCheckItem(item: GitCheckItem): boolean {
  return item.status === "update_available";
}

export function updatableIds(items: readonly GitCheckItem[]): string[] {
  return items.filter(isUpdatableCheckItem).map((item) => item.id);
}

/** 更新检查列表的展示顺序：可更新 → 错误 → 分叉 → 本地领先 → 已最新，同状态按名称。 */
export function sortGitCheckItems(items: readonly GitCheckItem[]): GitCheckItem[] {
  return [...items].sort(
    (a, b) => CHECK_RANK[a.status] - CHECK_RANK[b.status] || a.name.localeCompare(b.name),
  );
}

export function summarizeGitUpdate(items: readonly GitUpdateItem[]): Record<GitUpdateOutcome, number> {
  const summary: Record<GitUpdateOutcome, number> = {
    updated: 0,
    up_to_date: 0,
    ahead: 0,
    dirty: 0,
    diverged: 0,
    error: 0,
  };
  for (const item of items) summary[item.outcome] += 1;
  return summary;
}