/**
 * 前端与本地 server 的契约。
 *
 * 与 `docs/specs/0001-architecture.md` §4 的端点一一对应；字段用 snake_case，
 * 与 Rust serde 默认命名一致。新增端点或字段时先改这里，再改规格书（H18）。
 */

export type ListId = "active" | "inactive";

export type ModSource = "workshop" | "local" | "expansion" | "steamcmd" | "git" | "unknown";

/** 模组形态：是否含 C# 程序集。筛选面板用 radio 二选一。 */
export type ModKind = "csharp" | "xml";

export type SearchField =
  | "name"
  | "notes"
  | "tags"
  | "package_id"
  | "authors"
  | "published_file_id"
  | "version";

export type SortKey =
  | "name"
  | "author"
  | "modified_time"
  | "folder_size"
  | "version"
  | "package_id"
  | "color"
  | "tags"
  | "updated";

export type ModTypeFilter = "all" | "csharp" | "xml";

export type TagMatchMode = "any" | "all";

export interface ModQuery {
  list: ListId;
  /** 搜索框原文，按 `field` 解释。 */
  query: string;
  field: SearchField;
  /** 选中的来源；空数组表示「一个来源都不选」，不是「全部」。 */
  sources: ModSource[];
  type: ModTypeFilter;
  tags: string[];
  tag_mode: TagMatchMode;
  include_no_tags: boolean;
  sort: SortKey;
  desc: boolean;
  offset: number;
  limit: number;
}

export interface ModSummary {
  /** 稳定哈希，前端只认它，不接触真实路径（S0001 §9）。 */
  id: string;
  name: string;
  package_id: string;
  authors: string[];
  version: string;
  supported_versions: string[];
  source: ModSource;
  kind: ModKind;
  valid: boolean;
  active: boolean;
  /** 用户在 aux 库里设的颜色，`#rrggbb`；未设为 null。 */
  color: string | null;
  tags: string[];
  warnings: string[];
  errors: string[];
  /** 最近一次 Workshop 更新时间（unix 秒），无则 null。 */
  updated_at: number | null;
}

export interface DependencyRef {
  /** 本地已安装时给 id，可直接跳转；缺失时为 null。 */
  id: string | null;
  name: string;
  package_id: string;
  present: boolean;
}

export interface ModDetail extends ModSummary {
  description: string;
  folder: string;
  steam_url: string | null;
  published_file_id: string | null;
  /** 字节。 */
  folder_size: number | null;
  /** unix 秒。 */
  last_touched: number | null;
  filesystem_modified: number | null;
  workshop_updated: number | null;
  notes: string;
  dependencies: DependencyRef[];
  dependents: DependencyRef[];
  /** 由 server 提供的预览图地址；相对地址按 baseUrl 解析。 */
  preview_url: string | null;
}

export interface ModListResponse {
  total: number;
  offset: number;
  limit: number;
  items: ModSummary[];
}

export interface InstanceInfo {
  name: string;
  path_hash: string;
}

export type DbKey = "steam" | "community_rules" | "user_rules" | "use_this_instead" | "rimworld_versions";

export interface DbStatus {
  key: DbKey;
  label: string;
  version: number;
  entries: number;
  updated_at: number | null;
}

export type ThemeName = "dark" | "light";
export type LocaleName = "en" | "zh";

export interface SettingsSummary {
  theme: ThemeName;
  locale: LocaleName;
  /** 列表里是否显示 C# / XML 图标（对应 Qt 的 mod_type_filter）。 */
  mod_type_filter: boolean;
  /** 是否在列表行尾显示用户标签。 */
  show_tags: boolean;
  show_startup_impact: boolean;
  sorting_algorithm: "Topological" | "Alphabetical";
}

export type SettingsPatch = Partial<SettingsSummary>;

export interface Bootstrap {
  version: string;
  instance: InstanceInfo;
  counts: {
    active: number;
    inactive: number;
    total: number;
    warnings: number;
    errors: number;
  };
  dbs: DbStatus[];
  /** 设置迁移失败时 server 进入只读模式（ADR 0008）。 */
  read_only: boolean;
  read_only_reason: string | null;
  settings: SettingsSummary;
}

export type TaskStatus = "queued" | "running" | "succeeded" | "failed" | "cancelled";

export interface Task {
  id: string;
  kind: string;
  status: TaskStatus;
  /** 0–100；未知进度为 null。 */
  progress: number | null;
  message: string;
  started_at: number;
  finished_at: number | null;
}

export interface TaskRef {
  task_id: string;
}

/** SSE `/api/events` 的事件形状。 */
export type ServerEvent =
  | { type: "task"; task: Task }
  | { type: "mods_changed"; lists: ListId[] }
  | { type: "dbs_changed" }
  | { type: "error"; code: string; message: string };

export type ApiErrorCode =
  // server 侧（S0001 §6）
  | "invalid_request"
  | "unauthorized"
  | "not_found"
  | "conflict"
  | "sort_cycle"
  | "parse_error"
  | "upstream_error"
  | "internal"
  // 客户端侧
  | "network_error"
  | "invalid_response"
  | "not_configured";

export interface ApiErrorBody {
  code: string;
  message: string;
  details?: unknown;
}

export interface Health {
  status: string;
  version: string;
}

export const ALL_SOURCES: readonly ModSource[] = [
  "workshop",
  "local",
  "expansion",
  "steamcmd",
  "git",
] as const;