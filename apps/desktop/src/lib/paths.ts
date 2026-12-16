import type { DetectedPaths, InstancePaths } from "./types";

export type PathKey = keyof Omit<InstancePaths, "name">;

/** 设置页路径表单的 4 个字段，顺序与表单展示一致。 */
export const INSTANCE_PATH_KEYS: readonly PathKey[] = [
  "game_folder",
  "config_folder",
  "local_folder",
  "workshop_folder",
];

/** `mergeDetectedPaths` 的结果。 */
export interface DetectedPathMerge {
  /** 合并后的表单草稿；探测结果里为 `null` 的字段保持原值。 */
  paths: Record<PathKey, string>;
  /** 探测到的非空候选数（0 表示没探测到任何存在的目录）。 */
  found: number;
  /** 与当前草稿不同的字段数（0 表示草稿已与探测结果一致）。 */
  changed: number;
}

/**
 * 把「自动探测」的候选并入设置页路径草稿。
 *
 * 用户点按钮即表示明确要求重新探测，所以探测到的字段覆盖草稿已有值（修复已填字段时
 * 按钮永远提示「没有可填入的路径」的问题）；`null` 字段保持原值不动。只改草稿，
 * 点「保存」才经 `PATCH /api/instance` 校验并落盘。
 */
export function mergeDetectedPaths(
  current: Readonly<Record<PathKey, string>>,
  detected: DetectedPaths,
): DetectedPathMerge {
  const paths: Record<PathKey, string> = { ...current };
  let found = 0;
  let changed = 0;
  for (const key of INSTANCE_PATH_KEYS) {
    const candidate = detected[key];
    if (!candidate) continue;
    found += 1;
    if (paths[key] !== candidate) {
      paths[key] = candidate;
      changed += 1;
    }
  }
  return { paths, found, changed };
}