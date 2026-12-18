/**
 * 前端与本地 server 的契约。
 *
 * 与 `docs/specs/0001-architecture.md` §4 的端点一一对应；字段用 snake_case，
 * 与 Rust serde 默认命名一致。新增端点或字段时先改这里，再改规格书（H18）。
 */

export type ListId = "active" | "inactive";

/** 顶栏全局搜索的作用域：all 同时过滤活动与未活动列表（ADR 0010 D4）。 */
export type SearchScope = "all" | ListId;

/** 侧栏一级页面（ADR 0010 D2）；只存内存，不进 URL / 配置。 */
export type PageId = "mods" | "rules" | "databases" | "log" | "settings";

export type ModSource = "workshop" | "local" | "expansion" | "steamcmd" | "git" | "unknown";

/** TODDS 转换来源（ADR 0025 P1）；旧记录为 null。 */
export type ToddsConvertedSource = "texture_convert" | "todds_optimize" | "launch_hook";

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
  | "updated"
  | "todds_converted"
  | "group";

export type ModTypeFilter = "all" | "csharp" | "xml";

export type TagMatchMode = "any" | "all";

/** 按 TODDS 已转换状态筛选（ADR 0025 P1）。 */
export type ToddsFilter = "all" | "converted" | "unconverted";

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
  todds: ToddsFilter;
  /** 分组筛选（ADR 0031 D6）：null = 不过滤；"ungrouped" = 未分组；数字 = 分组 id。 */
  group: number | "ungrouped" | null;
  /** null 表示不请求排序，保持服务端传入顺序（活动列表按激活顺序返回）。 */
  sort: SortKey | null;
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
  /** TODDS 已转换且指纹仍匹配（ADR 0025）；模组更新或重装后自动失效。 */
  todds_converted: boolean;
  /** 已转换记录的转换时间（unix 秒）；未转换或旧记录为 null。 */
  todds_converted_at: number | null;
  /** 转换来源；未转换或旧记录为 null。 */
  todds_converted_source: ToddsConvertedSource | null;
  /** 当前界面语言缺少本模组翻译（只读判断，ADR 0030）。 */
  translation_missing?: boolean;
  /** 所属分组 id（ADR 0031 D6）；未分组为 null。 */
  group_id: number | null;
  /** 所属联动集 id（ADR 0031 D6）；未联动为 null。 */
  link_id: number | null;
}

export interface DependencyRef {
  /** 本地已安装时给 id，可直接跳转；缺失时为 null。 */
  id: string | null;
  name: string;
  package_id: string;
  present: boolean;
}

export interface ReplacementHint {
  name: string;
  author: string;
  package_id: string;
  workshop_id: string;
  versions: string[];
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
  ignore_warnings: boolean;
  dependencies: DependencyRef[];
  dependents: DependencyRef[];
  /** 详情接口在模组命中替换表时附带（列表接口不下发）。 */
  replacement?: ReplacementHint;
  /** 由 server 提供的预览图地址（`About/Preview.png` 内嵌为 data URL）；相对地址按 baseUrl 解析。 */
  preview_url: string | null;
}

export interface ModListResponse {
  total: number;
  offset: number;
  limit: number;
  items: ModSummary[];
  /** 最新存档与当前激活列表的只读对比（仅 active 列表且开启提示时下发）。 */
  save_comparison?: SaveComparison;
}

/** `GET /api/mods/dividers` 单项（ADR 0030 D5）。 */
export interface ModDivider {
  id: string;
  label: string;
  /** `path_hash`；null 表示放在激活列表最前。 */
  after: string | null;
}

export interface ModDividerList {
  items: ModDivider[];
}

/** `GET /api/groups` 单项（ADR 0031 D3）：单属分组，有序、可带颜色。 */
export interface ModGroupItem {
  id: number;
  name: string;
  /** `#rrggbb`；无颜色为 null。 */
  color: string | null;
  sort_order: number;
  /** 当前扫描到的成员模组数。 */
  count: number;
}

export interface ModGroupList {
  items: ModGroupItem[];
}

/** `GET /api/mod-links` 单项（ADR 0031 D4）：整块拖动的原子单位。 */
export interface ModLinkSet {
  link_id: number;
  /** 成员 `path_hash`（只含当前扫描到的模组）。 */
  ids: string[];
}

export interface ModLinkList {
  items: ModLinkSet[];
}

/** `GET /api/tags` 单项（ADR 0032 D7）。 */
export interface ModTagCount {
  tag: string;
  count: number;
}

export interface ModTagList {
  items: ModTagCount[];
}

/** 最新存档 vs 当前激活列表（只读，仅布尔与计数）。 */
export interface SaveComparison {
  has_save: boolean;
  differs: boolean;
  missing_in_active: number;
  extra_in_active: number;
  order_changed: boolean;
  save_mod_count: number;
  active_mod_count: number;
}

export interface InstanceInfo {
  name: string;
  path_hash: string;
}

export type DbKey =
  | "steam"
  | "community_rules"
  | "user_rules"
  | "use_this_instead"
  | "rimworld_versions"
  | "no_version_warning";

export interface DbStatus {
  key: DbKey;
  label: string;
  version: number;
  entries: number;
  updated_at: number | null;
  /** `backups/db/` 下该库的备份文件名（最近 50 个，倒序）。 */
  backups: string[];
}

export interface DbBuildRequest {
  include_dlc_deps?: boolean;
  update_existing?: boolean;
}

/** Compare / Merge 输入：只允许当前规范库或 `backups/db/` 内的 Steam 备份文件名。 */
export type DbFileRef = { kind: "current" } | { kind: "backup"; name: string };

export interface DbCompareDiscrepancy {
  mod_id: string;
  name: string;
  deps_a: string[];
  deps_b: string[];
}

export interface DbCompareResponse {
  total_a: number;
  total_b: number;
  discrepancies: DbCompareDiscrepancy[];
}

export interface DbMergeResponse {
  entries: number;
  message: string;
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
  /** ADR 0030 P1：既有设置键的行为接线字段。 */
  color_background_instead_of_text_toggle: boolean;
  include_mod_notes_in_mod_name_filter: boolean;
  enable_backup_before_update: boolean;
  enable_themes: boolean;
  sorting_algorithm: "Topological" | "Alphabetical";
  /** P0（ADR 0012 D6）：与 settings.json 同名的排序 / 扫描开关。 */
  use_moddependencies_as_loadTheseBefore: boolean;
  use_alternative_package_ids_as_satisfying_dependencies: boolean;
  prefer_versioned_about_tags: boolean;
  case_insensitive_about_xml_lookup: boolean;
  check_dependencies_on_sort: boolean;
  /** P1（ADR 0012 D7）：启动、备份与清除语义。 */
  run_args: string;
  launch_via_steam_protocol: boolean;
  auto_run_todds_before_launch: boolean;
  backup_saves_on_launch: boolean;
  auto_backup_retention_count: number;
  max_backups: number;
  clear_moves_dlc: boolean;
  /** P2（ADR 0016 D7）：五个外部库的元数据来源，字段名与 settings.json 同名。 */
  external_steam_metadata_source: string;
  external_steam_metadata_file_path: string;
  external_steam_metadata_url: string;
  external_steam_metadata_repo: string;
  external_community_rules_metadata_source: string;
  external_community_rules_file_path: string;
  external_community_rules_url: string;
  external_community_rules_repo: string;
  external_no_version_warning_metadata_source: string;
  external_no_version_warning_file_path: string;
  external_no_version_warning_url: string;
  external_no_version_warning_repo_path: string;
  external_use_this_instead_metadata_source: string;
  external_use_this_instead_file_path: string;
  external_use_this_instead_url: string;
  external_use_this_instead_repo_path: string;
  external_rimworld_versions_metadata_source: string;
  external_rimworld_versions_file_path: string;
  external_rimworld_versions_url: string;
  external_rimworld_versions_repo_path: string;
  /** P0/P3（ADR 0018）：当前实例的 SteamCMD 删模组自动清理开关。 */
  steamcmd_auto_clear_depot_cache: boolean;
  /** P1/P2（ADR 0018）：当前实例的 Steam 客户端集成开关。 */
  steam_client_integration: boolean;
  /** P3（ADR 0018）：列表刷新后自动检查 Workshop 更新（全局设置）。 */
  steam_mods_update_check: boolean;
  /** ADR 0024：SteamCMD 外部集成（全局设置）。 */
  steamcmd_path: string;
  /** ADR 0024 P1：显式下载代理（`http://` / `https://`）；空串跟随系统 / 环境变量。 */
  download_proxy: string;
  /** ADR 0024 P1：SteamCMD 压缩包镜像地址；空串使用平台官方地址。 */
  steamcmd_download_url: string;
  steamcmd_validate_downloads: boolean;
  steamcmd_delete_before_update: boolean;
  /** ADR 0024：TODDS 外部集成（全局设置）。 */
  todds_path: string;
  todds_preset: string;
  todds_custom_command: string;
  todds_active_mods_target: boolean;
  todds_dry_run: boolean;
  todds_overwrite: boolean;
  auto_delete_orphaned_dds: boolean;
}

export type SettingsPatch = Partial<SettingsSummary> & {
  /** 只写：写入 `settings.json` 的 `steam_apikey`，摘要与响应不回显（H12）。 */
  steam_apikey?: string;
};

/** 当前实例的路径字段（`GET|PATCH /api/instance`）；与 `settings.json` 的 `instances[名字]` 同名。 */
export interface InstancePaths {
  name: string;
  game_folder: string;
  config_folder: string;
  local_folder: string;
  workshop_folder: string;
}

export type InstancePathsPatch = Partial<Omit<InstancePaths, "name">>;

/** `GET /api/instances` 的一项（名字保持 settings.json 里的顺序）。 */
export interface InstanceSummary {
  name: string;
  current: boolean;
}

/** `GET /api/instances` 与 `POST /api/instances/switch` 的响应（ADR 0011）。 */
export interface InstanceList {
  current: string;
  items: InstanceSummary[];
}

/** `POST /api/instances/switch` 请求体。 */
export interface InstanceSwitchRequest {
  name: string;
}

/** `POST /api/instances` 请求体（ADR 0030）：无 `clone_from` 为空白实例，有则为克隆。 */
export interface InstanceCreateRequest {
  name: string;
  clone_from?: string;
  copy_local_mods?: boolean;
  copy_workshop?: boolean;
}

/** `POST /api/instances/restore` 请求体（ADR 0030）。 */
export interface InstanceRestoreRequest {
  archive: string;
  name?: string;
  overwrite?: boolean;
}

export type InstanceTaskAction = "create" | "clone" | "backup" | "restore" | "delete";

/** `instance` 任务成功终态的 `Task.detail`。 */
export interface InstanceTaskSuccessDetail {
  action: InstanceTaskAction;
  name: string;
  /** 备份任务返回的受管归档文件名（不含目录）。 */
  file?: string;
  /** 恢复时因目录不存在而被清空的路径字段数量。 */
  cleared_paths?: number;
}

/** `instance` 任务失败终态的 `Task.detail`。 */
export interface InstanceTaskFailureDetail {
  action: InstanceTaskAction;
  code: string;
}

export type InstanceTaskDetail = InstanceTaskSuccessDetail | InstanceTaskFailureDetail;

/** `POST /api/instance/autodetect` 的候选：只含真实存在的目录，`null` 表示没探测到。 */
export interface DetectedPaths {
  game_folder: string | null;
  config_folder: string | null;
  local_folder: string | null;
  workshop_folder: string | null;
}

/** 设置页路径 / 数据库来源标签状态（ADR 0026）。 */
export type AvailabilityState = "available" | "unavailable" | "disabled" | "unset" | "unknown";

export type PathAvailabilityKey = "game_folder" | "config_folder" | "local_folder" | "workshop_folder";

export type MetadataSourceId =
  | "steam"
  | "community_rules"
  | "no_version_warning"
  | "use_this_instead"
  | "rimworld_versions";

/** 单个路径字段 / 数据库来源的可用性标签。 */
export interface AvailabilityItem {
  /** `available` = 可用/可访问，`unavailable` = 不可用/不可访问。 */
  state: AvailabilityState;
  /** 稳定原因码（如 `no_executable` / `missing_file` / `not_found`）；无原因时为 null。 */
  reason: string | null;
  /** Unix 秒；未检测时为 null。 */
  checked_at: number | null;
}

/** `GET /api/settings/availability` 与 `POST /api/settings/availability/check` 响应。 */
export interface SettingsAvailability {
  checked_at: number | null;
  /** 有条目未检测、配置已变更或超过 TTL。 */
  stale: boolean;
  paths: Record<PathAvailabilityKey, AvailabilityItem>;
  sources: Record<MetadataSourceId, AvailabilityItem>;
}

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
  /** 结构化结果；排序任务成功时为脱敏后的 SortWarnings 视图，启动任务为 LaunchTaskDetail。 */
  detail?: TaskDetail | null;
  started_at: number;
  finished_at: number | null;
}

export type TaskDetail =
  | SortWarningsDetail
  | LaunchTaskDetail
  | SteamWorkshopUpdateDetail
  | GitCheckDetail
  | GitUpdateDetail
  | ZipInstallDetail
  | ZipConflictDetail
  | TextureConvertDetail
  | TextureRollbackDetail
  | AppUpdateDetail
  | GitHubModTaskDetail
  | GitHubModTaskErrorDetail
  | InstanceTaskDetail;

export function isSortWarningsDetail(
  detail: TaskDetail | null | undefined,
): detail is SortWarningsDetail {
  return Boolean(detail && "total" in detail);
}

/** `kind = "launch"` 任务的 `Task.detail`（不含绝对路径）。 */
export interface LaunchTaskDetail {
  via_protocol?: boolean;
  backup?: LaunchBackupDetail;
  todds?: LaunchToddsDetail;
  /** 直启时 `steam_appid.txt` 的管理结果（协议启动不出现）。 */
  steam_appid?: LaunchSteamAppidDetail;
  /** 启动失败原因（失败时）。 */
  reason?: string;
}

export interface LaunchSteamAppidDetail {
  status: "created" | "removed" | "unchanged" | "failed";
  reason?: string;
}

export interface LaunchBackupDetail {
  status: "disabled" | "created" | "skipped" | "failed";
  files?: number;
  removed?: number;
  reason?: string;
}

export interface LaunchToddsDetail {
  status: "disabled" | "succeeded" | "failed";
  reason?: string;
}

/** `POST /api/mods/import` 支持的导入格式。 */
export type ModListFormat = "modsconfig" | "save" | "share";

/** 导入模式：默认 `replace` 替换内存激活顺序；`append` 保留现有顺序只追加未激活的有效模组。 */
export type ModListImportMode = "replace" | "append";

/** `GET /api/mods/export` 支持的导出格式。 */
export type ModListExportFormat = "modsconfig" | "share";

export interface ModListImportRequest {
  format: ModListFormat;
  content: string;
  mode?: ModListImportMode;
}

/** 未匹配项的展示信息（名称 / 工坊编号来自分享清单，其余格式为 null）。 */
export interface ModListImportMissingItem {
  package_id: string;
  name: string | null;
  published_file_id: string | null;
}

/** `POST /api/mods/import` 响应（`active` / `inactive` 为 `path_hash`）。 */
export interface ModListImportResult {
  active: string[];
  inactive: string[];
  missing: string[];
  skipped: string[];
  /** 导入后的激活顺序与导入前不同；为 false 时不标未保存。 */
  changed: boolean;
  /** 实际使用的导入模式。 */
  mode: ModListImportMode;
  /** `append` 新增的 `path_hash`（按导入顺序）；`replace` 为空。 */
  appended: string[];
  /** `append` 时已在激活列表里的 `path_hash`；`replace` 为空。 */
  already_active: string[];
  /** 与 `missing` 一一对应的缺失项元数据。 */
  missing_items: ModListImportMissingItem[];
}

/** `GET /api/mods/export` 响应。 */
export interface ModListExportResult {
  content: string;
}

/** `GET /api/saves` 的列表项（ADR 0039 D5；`id` 为纯文件名，不含路径）。 */
export interface SaveListItem {
  id: string;
  name: string;
  colony: string;
  modified_at: number;
  size: number;
  game_version: string | null;
  mod_count: number;
}

/** `GET /api/saves` 响应；无当前实例 / Saves 不可读时 `available=false`。 */
export interface SaveListResponse {
  available: boolean;
  items: SaveListItem[];
}

/** 存档模组相对当前列表的分组（ADR 0039 D6）。 */
export type SaveModGroup = "same" | "order_changed" | "disabled" | "missing";

/** 存档详情里的单个模组条目。 */
export interface SaveModItem {
  package_id: string;
  name: string;
  path_hash: string | null;
  group: SaveModGroup;
  invalid: boolean;
}

/** `GET /api/saves/detail` 响应。 */
export interface SaveDetail extends SaveListItem {
  mods: SaveModItem[];
  active_order: string[];
  extra_active_count: number;
}

/** 排序任务成功时 `Task.detail` 的形状（没有真实路径，只有 packageId / name / path_hash / 数量）。 */
export interface SortWarningsDetail {
  missing_dependencies: MissingDependencyWarning[];
  incompatibilities: IncompatibilityWarning[];
  invalid_mods: InvalidModWarning[];
  unknown_active_paths: number;
  ignored_inferred_edges: number;
  /** 已剔除被设置抑制的缺失依赖后的警告总数；> 0 时前端弹警告面板。 */
  total: number;
  /** 排序后的激活顺序与排序前不同；为 false 时不标未保存。 */
  order_changed: boolean;
}

export interface MissingDependencyWarning {
  owner_package_id: string;
  owner_name: string;
  owner_id: string | null;
  declared_package_id: string;
}

export interface IncompatibilityWarning {
  left_package_id: string;
  left_name: string;
  right_package_id: string;
  right_name: string;
}

export interface InvalidModWarning {
  /** 无效模组的 path_hash。 */
  id: string;
  /** `missing.about` 或 `duplicate.packageid`。 */
  reason: string;
}

/** 问题严重度（ADR 0017 D1）。 */
export type CheckSeverity = "error" | "warning" | "info";

/** `GET /api/check` 响应：活动 + 未活动模组的分类检查结果（ADR 0017 D4）。 */
export interface CheckReport {
  active_mods: number;
  inactive_mods: number;
  total_issues: number;
  error_count: number;
  warning_count: number;
  info_count: number;
  /** 当前游戏版本 `主.次`；未知为 null（版本不匹配检查被跳过）。 */
  game_version: string | null;
  missing_dependencies: CheckDependencyIssue[];
  incompatibilities: CheckIncompatibilityIssue[];
  load_order_violations: CheckLoadOrderIssue[];
  invalid_mods: CheckInvalidModIssue[];
  duplicate_packages: CheckDuplicatePackageIssue[];
  cycles: CheckCycle[];
  unknown_active_paths: number;
  version_issues: CheckVersionIssue[];
  config_issues: CheckConfigIssue[];
}

/** 版本兼容问题（`version` 分类）。 */
export interface CheckVersionIssue {
  id: string;
  name: string;
  package_id: string;
  active: boolean;
  code: "version_mismatch" | "use_this_instead";
  supported_versions: string[];
  replacement?: ReplacementHint;
}

/** 配置与环境问题（`configuration` 分类）；可选字段按问题码省略。 */
export interface CheckConfigIssue {
  code:
    | "mods_config_unreadable"
    | "unknown_active_package"
    | "duplicate_active_entry"
    | "game_version_unknown"
    | "path_missing";
  severity: CheckSeverity;
  package_id?: string;
  count?: number;
  field?: "game_folder" | "config_folder" | "local_folder" | "workshop_folder";
}

export interface CheckDependencyIssue {
  owner_id: string;
  owner_name: string;
  owner_package_id: string;
  owner_active: boolean;
  declared_package_id: string;
  declared_name: string | null;
  /** `not_installed` = 本地未安装；`not_active` = 已安装但未启用。 */
  kind: "not_installed" | "not_active";
  resolved_id: string | null;
  resolved_name: string | null;
  resolved_package_id: string | null;
}

export interface CheckIncompatibilityIssue {
  left_id: string;
  left_name: string;
  left_package_id: string;
  left_active: boolean;
  right_id: string;
  right_name: string;
  right_package_id: string;
  right_active: boolean;
  both_active: boolean;
}

export interface CheckLoadOrderIssue {
  owner_id: string;
  owner_name: string;
  owner_package_id: string;
  target_id: string;
  target_name: string;
  target_package_id: string;
  /** `load_before` = 应排在目标前；`load_after` = 应排在目标后。 */
  kind: "load_before" | "load_after";
}

export interface CheckInvalidModIssue {
  id: string;
  name: string;
  package_id: string | null;
  active: boolean;
  reason: string;
}

export interface CheckDuplicatePackageIssue {
  package_id: string;
  kept_id: string;
  kept_name: string;
  kept_active: boolean;
  duplicate_id: string;
  duplicate_name: string;
  duplicate_active: boolean;
}

export interface CheckCycle {
  nodes: CheckCycleNode[];
}

export interface CheckCycleNode {
  package_id: string;
  name: string;
  id: string | null;
}

/** 修复动作类型（ADR 0037）。 */
export type FixPlanAction =
  | {
      kind: "enable";
      id: string;
      package_id: string;
      name: string;
      reason: "missing_dependency";
      owner_id: string;
      owner_package_id: string;
    }
  | {
      kind: "disable";
      id: string;
      package_id: string;
      name: string;
      reason: "duplicate";
    }
  | {
      kind: "replace";
      from_id: string;
      to_id: string;
      package_id: string;
      name: string;
      reason: "duplicate_canonical";
    }
  | { kind: "reorder"; moved: number; reason: "load_order" };

/** `POST /api/check/fix-plan` 响应：动作列表、结果顺序与复查结果（ADR 0037）。 */
export interface FixPlan {
  active: string[];
  actions: FixPlanAction[];
  after: CheckReport;
}

/** 修复计划可开关的检查类别（ADR 0037 P1），与 `categories` 取值一致。 */
export type FixPlanCategory = "dependency" | "duplicate" | "load_order";

/** `POST /api/check/fix-plan` 请求体（ADR 0037 P1）；字段均可省略。 */
export interface FixPlanRequest {
  /** 启用的检查类别；省略表示全部。 */
  categories?: FixPlanCategory[];
  /** 排除的动作 key：`enable:<package_id>` / `disable:<path_hash>` / `replace:<path_hash>` / `reorder`。 */
  exclude?: string[];
}

/** 列表行内诊断的四类问题码（ADR 0040 D2 / D3）。 */
export type ModIssueKind =
  | "missing_dependency"
  | "load_order"
  | "duplicate"
  | "version_mismatch";

/** 单个模组的行内诊断标记（由 `/api/mods/diagnostics` 归并）。 */
export type ModIssueFlags = Record<ModIssueKind, boolean>;

/** `GET /api/mods/diagnostics` 的单项：只含 path_hash 与固定顺序的问题码。 */
export interface ModDiagnosticItem {
  id: string;
  kinds: ModIssueKind[];
}

/** `GET /api/mods/diagnostics` 响应（只读、不含路径 / 名称）。 */
export interface ModDiagnosticsResponse {
  items: ModDiagnosticItem[];
}

/** `GET /api/mods/relations` 响应：选中模组的依赖 / 被依赖 / 同联动集 / 参考翻译线索。 */
export interface ModRelations {
  id: string;
  dependencies: string[];
  dependents: string[];
  linked: string[];
  translations: string[];
}

/** `PATCH /api/mods/{id}/aux` 请求体（字段均可选）。 */
export interface ModAuxPatch {
  /** `#rrggbb`；传 null 清除颜色。 */
  color?: string | null;
  tags?: string[];
  notes?: string;
  ignore_warnings?: boolean;
}

export interface TaskRef {
  task_id: string;
}

/** `GET /api/mods/config-backups` 的列表项（ADR 0036）：`id` 是纯文件名，不含路径。 */
export interface ConfigBackup {
  id: string;
  created_at: number;
  mod_count: number;
}

/** `GET /api/mods/config-backups` 响应。 */
export interface ConfigBackupList {
  items: ConfigBackup[];
}

/** 备份 `activeMods` 与当前激活列表的单条差异（ADR 0036 P1）。 */
export interface ConfigBackupDiffItem {
  /** 当前已安装模组的 path_hash；未安装时为 null。 */
  id: string | null;
  package_id: string;
  name: string;
  installed: boolean;
}

/** `GET /api/mods/config-backup-diff` 响应：恢复前差异预览（只读）。 */
export interface ConfigBackupDiff {
  id: string;
  added_count: number;
  removed_count: number;
  moved_count: number;
  /** 备份有而当前未激活（恢复后将启用），最多 50 条。 */
  added: ConfigBackupDiffItem[];
  /** 当前激活而备份没有（恢复后将停用），最多 50 条。 */
  removed: ConfigBackupDiffItem[];
  /** 两边都有但位置变化，最多 50 条。 */
  moved: ConfigBackupDiffItem[];
}

/** 数据根来源（ADR 0014）。 */
export type RootSource = "env" | "dev" | "default" | "fallback";

export interface LegacyStats {
  files: number;
  bytes: number;
}

export type SettingsHealthStatus =
  | "created"
  | "unchanged"
  | "migrated"
  | "normalized"
  | "error"
  | "migration_required";

/** `GET /api/settings/health`：只报状态与路径，不回传设置值（H12）。 */
export interface SettingsHealth {
  schema_version: number;
  status: SettingsHealthStatus;
  read_only: boolean;
  reason?: string;
  settings_file: string;
  backup_dir: string;
  warnings: { field: string; detail: string }[];
  data_root: string;
  root_source: RootSource;
  migration_required: boolean;
  legacy_roots: string[];
  pending_legacy?: string;
  legacy_stats?: LegacyStats;
}

export type MigrationMode = "full" | "config";

export interface PathRewrite {
  field: string;
  from: string;
  to: string;
}

/** `POST /api/data/migrate` 的响应，与 `<数据根>/migration.json` 同构。 */
export interface MigrationReport {
  schema_version: number;
  migrated_at: string;
  source_root: string;
  target_root: string;
  mode: MigrationMode;
  files: number;
  bytes: number;
  rewritten: PathRewrite[];
  warnings: string[];
}

export interface InitializeResult {
  initialized: boolean;
}

export interface MigrationProgress {
  phase: string;
  copied_bytes: number;
  total_bytes: number;
  files_done: number;
  files_total: number;
  error?: string;
}

/** SSE `/api/events` 的事件形状。 */
export type ServerEvent =
  | { type: "task"; task: Task }
  | { type: "mods_changed"; lists: ListId[] }
  | { type: "dbs_changed" }
  | { type: "error"; code: string; message: string }
  | ({ type: "migration_progress" } & MigrationProgress);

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

/** communityRules.json / userRules.json 的来源。 */
export type RulesSource = "community" | "user";

/** 规则目标的附加信息；保持 string | string[] 两种历史写法。 */
export interface ExternalRuleRef {
  name?: string | string[];
  comment?: string | string[];
  [key: string]: unknown;
}

export interface ExternalBoolRule {
  value: boolean;
  comment?: string | string[];
  [key: string]: unknown;
}

/** 与 S0004 §2 的 JSON 同形；键名用 camelCase。 */
export interface ExternalRule {
  loadAfter?: Record<string, ExternalRuleRef>;
  loadBefore?: Record<string, ExternalRuleRef>;
  incompatibleWith?: Record<string, ExternalRuleRef>;
  loadTop?: ExternalBoolRule;
  loadBottom?: ExternalBoolRule;
  [key: string]: unknown;
}

export interface RulesDocument {
  timestamp: number;
  rules: Record<string, ExternalRule>;
  [key: string]: unknown;
}

export type LogLevel =
  | "info"
  | "warning"
  | "error"
  | "exception"
  | "keybind"
  | "mod_issue"
  | "other";

export type LogFilter =
  | "all"
  | "info"
  | "warning"
  | "error"
  | "exception"
  | "keybind"
  | "mod_issue";

export interface LogLine {
  /** Player.log 中的行号，从 1 开始。 */
  number: number;
  /** 已由 server 去掉绝对路径的文本。 */
  text: string;
  level: LogLevel;
}

export interface LogStats {
  total: number;
  info: number;
  warning: number;
  error: number;
  exception: number;
  keybind: number;
  mod_issue: number;
  other: number;
}

export interface PlayerLogReport {
  available: boolean;
  name: string;
  size: number;
  modified_at: number | null;
  lines: LogLine[];
  stats: LogStats;
}

/** `GET /api/logs/crash-report` 的置信度（ADR 0038）。 */
export type CrashConfidence = "high" | "medium" | "low";

/** `GET /api/logs/crash-report` 的分析状态。 */
export type CrashStatus = "ok" | "no_errors" | "unattributed" | "unavailable";

export interface CrashEvidence {
  line: number;
  text: string;
}

export interface CrashCandidate {
  id: string;
  package_id: string;
  name: string;
  score: number;
  confidence: CrashConfidence;
  evidence: CrashEvidence[];
}

export interface RecentAdded {
  id: string;
  package_id: string;
  name: string;
  installed: boolean;
}

export interface RecentRemoved {
  package_id: string;
  name: string;
}

export interface RecentChanges {
  backup_available: boolean;
  backup_id: string | null;
  backup_created_at: number | null;
  added_count: number;
  removed_count: number;
  added: RecentAdded[];
  removed: RecentRemoved[];
}

export interface LatestSave {
  available: boolean;
  save_id: string | null;
  modified_at: number | null;
  mod_count: number;
  added_count: number;
  removed_count: number;
  order_changed: boolean;
  added: RecentAdded[];
  removed: RecentRemoved[];
}

export interface CrashReport {
  available: boolean;
  status: CrashStatus;
  size: number;
  modified_at: number | null;
  truncated: boolean;
  scanned_bytes: number;
  error_lines: number;
  candidates: CrashCandidate[];
  recent_changes: RecentChanges;
  latest_save: LatestSave;
}

/** `GET /api/logs/acf` 的单来源状态（ADR 0019 D2）。 */
export interface AcfSourceStatus {
  key: "steamcmd" | "steam";
  available: boolean;
  count: number;
  error: string | null;
}

/** `GET /api/logs/acf` 的工坊条目：已按 pfid 合并 ACF 来源并关联已扫模组。 */
export interface AcfEntry {
  pfid: string;
  sources: Array<"steamcmd" | "steam">;
  name: string | null;
  authors: string[];
  package_id: string | null;
  mod_id: string | null;
  folder_token: string | null;
  active: boolean;
  valid: boolean;
  time_updated: number | null;
  size: number | null;
  manifest_id: string | null;
  workshop_url: string;
}

export interface AcfLogReport {
  items: AcfEntry[];
  sources: AcfSourceStatus[];
}

export type FileSearchScope = "all" | "active" | "inactive" | "configs";

/** `POST /api/search/files` 请求（ADR 0019 D3）。 */
export interface FileSearchRequest {
  query: string;
  scope?: FileSearchScope;
  case_sensitive?: boolean;
  use_regex?: boolean;
  xml_only?: boolean;
  skip_translations?: boolean;
  skip_git?: boolean;
  skip_source?: boolean;
  skip_textures?: boolean;
  limit?: number;
}

export interface FileSearchHit {
  root_id: string;
  root_name: string;
  relative_path: string;
  file_name: string;
  line_number: number;
  preview: string;
  file_token: string;
  folder_token: string;
}

export interface FileSearchReport {
  results: FileSearchHit[];
  scanned_files: number;
  skipped_files: number;
  truncated: boolean;
  took_ms: number;
}

export interface OpenFileResponse {
  opened: boolean;
}

export const ALL_SOURCES: readonly ModSource[] = [
  "workshop",
  "local",
  "expansion",
  "steamcmd",
  "git",
] as const;

/** `GET /api/steam/status`：Steam 能力探测（ADR 0005 I1 / ADR 0018 D3，按此隐藏不可用入口）。 */
export interface SteamStatus {
  /** 配置了合法的 `steam_apikey`：可导入合集、可全量建库。 */
  metadata: boolean;
  /** 注入的 SteamCMD 可执行文件存在：可发起下载任务。 */
  download: boolean;
  /** Steamworks 原生库状态；`disabled` = 当前构建未编译该 feature。 */
  steamworks: "disabled" | "unavailable" | "ready";
  /** Steam 客户端进程是否在运行（只读探测，不拉起）。 */
  steam_running: boolean;
}

/** `POST /api/steam/apikey/import-legacy` 响应。 */
export interface ImportLegacySteamKeyResult {
  /** 旧版配置中存在合法 `steam_apikey` 且已写入当前设置。 */
  imported: boolean;
}

/** `POST /api/steam/ensure` 响应。 */
export interface SteamEnsureResult {
  /** 本次是否由 server 拉起了 Steam。 */
  started: boolean;
  steam_running: boolean;
}

/** `POST /api/steam/depotcache/clear` 响应。 */
export interface SteamDepotCacheClearResult {
  cleared: boolean;
}

/** `POST /api/steam/acf/import` 响应（合并报告；`applied=false` 表示无变化）。 */
export interface SteamAcfImportResult {
  applied: boolean;
  items_installed_before: number;
  items_installed_after: number;
  item_details_before: number;
  item_details_after: number;
}

export type SteamSubscriptionAction = "subscribe" | "unsubscribe" | "resubscribe";

/** `POST /api/mods/delete` 的 action（对齐 Python 版 ModDeletionMenu 五个动作，ADR 0020）。 */
export type ModDeleteAction =
  | "delete"
  | "delete_keep_dds"
  | "delete_dds_only"
  | "delete_unsubscribe"
  | "delete_resubscribe";

/** `POST /api/mods/delete` 请求体。 */
export interface ModDeleteRequest {
  action: ModDeleteAction;
  ids: string[];
}

/** 删除失败 / 跳过条目的原因（`reason` 是稳定机器码）。 */
export interface ModDeleteFailure {
  id: string;
  reason: string;
}

/** `POST /api/mods/delete` 响应。 */
export interface ModDeleteResult {
  /** 删除成功的 `path_hash`（保持请求顺序）。 */
  deleted: string[];
  failed: ModDeleteFailure[];
  /** 按规则不参与删除的条目（如官方内容 `official_expansion`）。 */
  skipped: ModDeleteFailure[];
  /** 删除后提交的 `steamworks` 任务 id；未提交时为 `null`。 */
  subscription_task_id: string | null;
  /** 非致命告警（ACF 清理 / 订阅任务提交失败等）。 */
  warning: string | null;
}

/** `POST /api/steam/workshop/check-updates` 任务的 `detail`。 */
export interface SteamWorkshopUpdateDetail {
  checked: number;
  updated: number;
  failed_pfids: string[];
}

/** 可更新面板条目状态（ADR 0021 D2）。 */
export type WorkshopUpdateState = "update_available" | "needs_check" | "needs_download";

/** 可更新条目的来源。 */
export type WorkshopUpdateSource = "workshop" | "steamcmd";

/** `GET /api/steam/workshop/updates` 的条目。 */
export interface WorkshopUpdateItem {
  id: string;
  published_file_id: string;
  name: string;
  package_id?: string;
  source: WorkshopUpdateSource;
  internal_time: number;
  external_time: number;
  state: WorkshopUpdateState;
}

/** `GET /api/steam/workshop/updates` 响应。 */
export interface WorkshopUpdateList {
  items: WorkshopUpdateItem[];
}

/** `POST /api/steam/download` 请求体（202 返回 `{ task_id }`，kind = `download`）。 */
export interface SteamDownloadRequest {
  pfids: string[];
}

/** `POST /api/steam/collections/import` 请求体。 */
export interface SteamCollectionImportRequest {
  /** 合集链接或裸数字 id。 */
  input: string;
}

/** `POST /api/steam/collections/import` 响应。 */
export interface SteamCollectionImportResult {
  collections: string[];
  members: string[];
  missing: string[];
  /** 本次追加到激活列表末尾的模组（`path_hash`，按合集顺序）。 */
  appended: string[];
  /** 已在激活列表里的模组（`path_hash`）。 */
  already_active: string[];
  /** 合集里存在但当前未安装的 pfid（可交给 `/api/steam/download`）。 */
  not_installed: string[];
  /** 已安装但扫描无效的 pfid，不追加。 */
  skipped_invalid: string[];
}

/** `GET /api/github/status`：GitHub 凭据与更新检查能力（token 只给掩码）。 */
export interface GitHubStatus {
  token_configured: boolean;
  token_source: "keyring" | "settings" | "environment" | "none";
  token_masked: string | null;
  update_check_enabled: boolean;
}

/** `POST /api/github/update/check` 响应（无更新时 latest 字段为 `null`）。 */
export interface UpdateCheckResult {
  available: boolean;
  current_version: string;
  latest_version: string | null;
  name: string | null;
  published_at: string | null;
  notes: string | null;
}

/** `app-update` 任务支持的安装器（ADR 0027 / S0013）。 */
export type AppUpdateInstaller = "windows-exe" | "windows-msi" | "appimage";

/** `app-update` 任务成功终态的 `Task.detail`。 */
export interface AppUpdateSuccessDetail {
  asset_name: string;
  installer: AppUpdateInstaller;
  sha256: string;
}

/** `app-update` 任务失败终态的 `Task.detail`。 */
export interface AppUpdateFailureDetail {
  code: string;
}

export type AppUpdateDetail = AppUpdateSuccessDetail | AppUpdateFailureDetail;

/** 桌面壳 `install_app_update` 原生命令的成功返回值。 */
export type AppUpdateInstallOutcome = "installer_started" | "appimage_replaced";

/** GitHub Release 模组的自定义 ZIP 资产（ADR 0028）。 */
export interface GitHubReleaseAsset {
  name: string;
  size: number | null;
}

/** GitHub Release 选项（仅含已缓存的版本列表，不含下载 URL）。 */
export interface GitHubReleaseOption {
  tag: string;
  name: string;
  published_at: string | null;
  prerelease: boolean;
  notes: string;
  assets: GitHubReleaseAsset[];
}

/** `GET /api/github/mods`、`POST /api/github/mods/check` 的跟踪项（不含本机路径）。 */
export interface GitHubModItem {
  id: string;
  name: string;
  owner_repo: string;
  installed_version: string;
  installed_asset_name: string | null;
  installed_commit_sha: string | null;
  auto_update: boolean;
  installed: boolean;
  latest_version: string | null;
  has_update: boolean;
  release_notes: string | null;
  releases: GitHubReleaseOption[];
  /** 单个仓库检查失败时的稳定错误码（如 `github.not_found`）。 */
  check_error?: string;
}

export interface GitHubModsView {
  items: GitHubModItem[];
}

export interface GitHubModView {
  item: GitHubModItem;
}

/** `POST /api/github/mods/install` 请求体（202 返回 `{ task_id }`，kind = `github-mod`）。 */
export interface GitHubModInstallRequest {
  /** 仅支持 `github.com` 的 `owner/repo` 地址。 */
  url: string;
  /** 省略 = 最新稳定版（无 Release 回退 HEAD）；`HEAD` = 浅克隆默认分支；其它按 tag 精确匹配。 */
  version?: string;
  /** 多个自定义 ZIP 资产时必须指定。 */
  asset?: string;
  /** 目标目录已存在时是否替换。 */
  overwrite?: boolean;
}

/** `POST /api/github/mods/{id}/switch` 请求体（202 返回 `{ task_id }`，kind = `github-mod`）。 */
export interface GitHubModSwitchRequest {
  version: string;
  asset?: string;
}

/** `github-mod` 成功终态 `detail`（不含本机路径）。 */
export interface GitHubModTaskDetail {
  id: string;
  owner_repo: string;
  version: string;
  asset_name: string | null;
}

/** `github-mod` 失败终态 `detail` 的固定错误码。 */
export interface GitHubModTaskErrorDetail {
  code: string;
}

/** `POST /api/git/install` 请求体（202 返回 `{ task_id }`，kind = `git-install`）。 */
export interface GitInstallRequest {
  /** 仓库地址；支持 http(s)、ssh、git@ 与 file://，不允许内嵌凭据。 */
  url: string;
  /** 可选；覆盖 URL 的 `/tree/<branch>` 或仓库默认分支。 */
  branch?: string;
}

/** `POST /api/git/check` 请求体；缺省 / 空数组 = 全部 Git 模组（ADR 0022）。 */
export interface GitCheckRequest {
  ids?: string[];
}

/** 单个 Git 模组的检查状态。 */
export type GitCheckStatus =
  | "up_to_date"
  | "update_available"
  | "ahead"
  | "diverged"
  | "error";

/** `git-check` 任务 `detail.items` 条目（不含真实路径）。 */
export interface GitCheckItem {
  id: string;
  name: string;
  status: GitCheckStatus;
  ahead?: number;
  behind?: number;
  message?: string;
}

/** `git-check` 任务终态 `detail`。 */
export interface GitCheckDetail {
  items: GitCheckItem[];
}

/** `POST /api/git/update` 请求体（ids 非空，202 返回 `{ task_id }`，kind = `git-update`）。 */
export interface GitUpdateRequest {
  ids: string[];
}

/** 单个 Git 模组的更新结果。 */
export type GitUpdateOutcome =
  | "updated"
  | "up_to_date"
  | "ahead"
  | "dirty"
  | "diverged"
  | "error";

/** `git-update` 任务 `detail.items` 条目。 */
export interface GitUpdateItem {
  id: string;
  name: string;
  outcome: GitUpdateOutcome;
  from?: string;
  to?: string;
  message?: string;
}

/** `git-update` 任务终态 `detail`。 */
export interface GitUpdateDetail {
  items: GitUpdateItem[];
  updated: number;
  failed: number;
}

/** ZIP 安装遇到同名目标目录时的冲突策略（ADR 0022）。 */
export type ZipConflictPolicy = "abort" | "skip" | "overwrite";

/** `POST /api/mods/install-zip` 请求体（202 返回 `{ task_id }`，kind = `zip-install`）。 */
export interface ZipInstallRequest {
  url: string;
  name?: string;
  conflict?: ZipConflictPolicy;
}

/** `zip-install` 成功终态 `detail`（不含真实路径）。 */
export interface ZipInstallDetail {
  installed: string[];
  skipped_files: number;
  overwritten_files: number;
  backup_name?: string;
}

/** `zip-install` 冲突失败 `detail`（默认 abort 策略遇到已有目标）。 */
export interface ZipConflictDetail {
  code: "zip_conflict";
  conflicts: string[];
  conflict_count: number;
}

/** `GET /api/todds/status`：TODDS 是否可用、是否托管安装与已安装版本（ADR 0024）。 */
export interface ToddsStatus {
  available: boolean;
  /** 托管目录 `<root>/todds/` 中存在可执行文件。 */
  managed: boolean;
  /** 托管安装记录的版本号；没有版本标记时为 null。 */
  installed_version: string | null;
}

/** `POST /api/todds/open-folder` 响应：已交给系统文件管理器打开 TODDS 文件夹。 */
export interface ToddsOpenFolderResult {
  opened: boolean;
}

/** `POST /api/todds/install` 请求体（202 返回 `{ task_id }`，kind = `todds_install`）。 */
export interface ToddsInstallRequest {
  /** 托管目录已安装时是否整目录替换（更新 / 重装）。 */
  reinstall?: boolean;
}

/** `POST /api/todds/update/check` 响应：最新官方版本与托管安装版本比较（不含路径）。 */
export interface ToddsUpdateCheck {
  managed: boolean;
  installed_version: string | null;
  latest_version: string;
  update_available: boolean;
}

/** `GET /api/tools/status`：底部状态栏的 Steam / SteamCMD / TODDS 可用性（ADR 0024）。 */
export interface ToolsStatus {
  steam: {
    running: boolean;
    integration_enabled: boolean;
    steamworks: "disabled" | "unavailable" | "ready";
  };
  steamcmd: {
    available: boolean;
    /** 托管目录 `<root>/steamcmd/` 里已有可执行文件。 */
    managed: boolean;
  };
  todds: {
    available: boolean;
  };
}

/** `POST /api/steamcmd/install` 请求体（202 返回 `{ task_id }`，kind = `steamcmd_install`）。 */
export interface SteamCmdInstallRequest {
  /** 托管目录已安装时是否整目录替换。 */
  reinstall?: boolean;
}

/** TODDS 操作：optimize 按设置预设优化，clean 强制清理。 */
export type ToddsAction = "optimize" | "clean";

/** `POST /api/todds/run` 请求体（202 返回 `{ task_id }`，kind = `todds`）。 */
export interface ToddsRunRequest {
  /** 缺省为 optimize。 */
  action?: ToddsAction;
}

/** 图片转 DDS 的输出格式（TODDS 只支持 BC1 / BC7，没有 BC3）。 */
export type TextureConvertFormat = "auto" | "bc1" | "bc7";

/** 编码后端：默认外部 TODDS，可显式选择内置纯 Rust 编码器。 */
export type TextureConvertBackend = "todds" | "rust";

/** 目标 `.dds` 已存在时的处理策略。 */
export type TextureOverwritePolicy = "skip" | "overwrite" | "rename";

/** Rust 后端允许的最大边长档位（ADR 0041 D1）；`null` 表示不缩放。 */
export type TextureMaxEdge = 2048 | 1024 | 512;

/** `POST /api/textures/convert` 的转换选项（缺省值由服务端补全）。 */
export interface TextureConvertOptions {
  backend?: TextureConvertBackend;
  format?: TextureConvertFormat;
  mipmaps?: boolean;
  fix_size?: boolean;
  overwrite?: TextureOverwritePolicy;
  /** 仅 rust 后端支持；todds 携带非空值会被服务端拒绝。 */
  max_edge?: TextureMaxEdge | null;
}

/** `POST /api/textures/convert` 请求体（202 返回 `{ task_id }`，kind = `texture_convert`）。 */
export interface TextureConvertRequest {
  /** 已扫描模组的 `path_hash` 列表（仅处理各模组 `Textures/` 下的 PNG）。 */
  ids: string[];
  options?: TextureConvertOptions;
}

/** 转换任务 `detail` 里的一条跳过 / 失败记录（无真实绝对路径）。 */
export interface TextureConvertEntry {
  id: string;
  file: string;
  reason: string;
}

/** `kind = "texture_convert"` 任务成功 / 失败时的 `Task.detail`。 */
export interface TextureConvertDetail {
  converted: number;
  skipped: TextureConvertEntry[];
  failed: TextureConvertEntry[];
}

/** `GET /api/textures/estimate` 里单个模组的显存估算（粗略估算，非承诺）。 */
export interface TextureEstimateItem {
  id: string;
  name: string;
  bytes: number;
  texture_count: number;
}

/** `GET /api/textures/estimate` 响应（只含活动、有效、非官方模组）。 */
export interface TextureEstimateResponse {
  total_bytes: number;
  texture_count: number;
  skipped_count: number;
  items: TextureEstimateItem[];
}

/** 转换清单条目：模组内相对路径与输出指纹（无绝对路径）。 */
export interface TextureManifestEntry {
  mod_id: string;
  source_file: string;
  target_file: string;
  sha256: string;
  size: number;
  width: number;
  height: number;
  mode: TextureManifestMode;
  previous_sha256?: string | null;
  backup_file?: string | null;
}

export type TextureManifestMode = "created" | "overwritten";

/** `GET /api/textures/manifests` 列表摘要。 */
export interface TextureManifestSummary {
  id: string;
  created_at: number;
  source: string;
  backend: TextureConvertBackend;
  format: TextureConvertFormat;
  max_edge: TextureMaxEdge | null;
  file_count: number;
  total_bytes: number;
  rolled_back_at: number | null;
}

/** `GET /api/textures/manifests` 响应。 */
export interface TextureManifestListResponse {
  items: TextureManifestSummary[];
}

/** `GET /api/textures/manifests/{id}` 详情。 */
export interface TextureManifestDetail extends TextureManifestSummary {
  entries: TextureManifestEntry[];
}

/** 回滚任务 `detail` 里跳过 / 失败的条目（模组内相对路径）。 */
export interface TextureRollbackEntry {
  id: string;
  file: string;
  reason: string;
}

/** `kind = "texture_rollback"` 任务终态 `detail`。 */
export interface TextureRollbackDetail {
  removed: number;
  restored: number;
  skipped: TextureRollbackEntry[];
  failed: TextureRollbackEntry[];
}

/** `POST /api/textures/rollback` 请求体。 */
export interface TextureRollbackRequest {
  id: string;
}

/** `POST /api/github/pull-request` 里的一个待写入文件（UTF-8 文本）。 */
export interface GitHubPullRequestFile {
  /** 仓库内相对路径（不允许绝对路径、反斜杠、`.` / `..` 段）。 */
  path: string;
  content: string;
}

/** `POST /api/github/pull-request` 请求体：建分支 → 写文件 → 建 PR。 */
export interface GitHubPullRequestRequest {
  owner: string;
  repo: string;
  /** 缺省用仓库默认分支。 */
  base?: string;
  /** 支持 `branch` 或 `owner:branch`（fork）。 */
  head: string;
  title: string;
  body?: string;
  files: GitHubPullRequestFile[];
}

/** `POST /api/github/pull-request` 成功响应。 */
export interface GitHubPullRequestResult {
  number: number;
  html_url: string;
  state: string;
  title: string;
}

/** `POST /api/rentry/import` 请求体。 */
export interface RentryImportRequest {
  /** `https://rentry.co/<名称>`（可带 `/raw` 或 `/edit`）。 */
  link: string;
}

/** `POST /api/rentry/import` 响应：按导入列表替换激活列表。 */
export interface RentryImportResult {
  package_ids: string[];
  published_file_ids: string[];
  /** 匹配并启用的模组（`path_hash`，按导入顺序去重）。 */
  active: string[];
  /** 其余已扫模组（`path_hash`）。 */
  inactive: string[];
  /** 未匹配到已安装模组的 packageId（去重保序）。 */
  missing: string[];
  /** 页面里存在但当前未安装的 pfid（去重保序，可交给下载端点）。 */
  not_installed: string[];
  /** 已安装但扫描无效的 packageId（跳过，不启用）。 */
  skipped_invalid: string[];
  /** 导入后的激活顺序与导入前不同；为 false 时不标未保存。 */
  changed: boolean;
}

/** `POST /api/rentry/upload` 请求体。 */
export interface RentryUploadRequest {
  /** 报告超过 200,000 字符时是否截断；默认 false。 */
  truncate?: boolean;
}

/** `POST /api/rentry/upload` 成功响应。 */
export interface RentryUploadResult {
  url: string;
  /** 实际写入报告的模组数（截断后可能小于激活列表长度）。 */
  mod_count: number;
  truncated: boolean;
}

/** `GET /api/troubleshoot/audit` 的检查项状态。 */
export type TroubleshootCheckStatus = "ok" | "warning" | "error" | "skipped";

/** 问题排查审计的单个检查项（server 只回状态、计数与固定说明，不回路径）。 */
export interface TroubleshootCheck {
  key: string;
  status: TroubleshootCheckStatus;
  count?: number;
  detail?: string;
}

/** `GET /api/troubleshoot/audit` 响应。 */
export interface TroubleshootReport {
  checks: TroubleshootCheck[];
}

/** `POST /api/troubleshoot/apply` 支持的排查动作（ADR 0019 D7）。 */
export type TroubleshootAction =
  | "clear_depotcache"
  | "cleanup_orphans"
  | "reset_mods_config"
  | "verify_game_files"
  | "clear_mods";

/** `POST /api/troubleshoot/apply` 请求体：必须显式带 `confirm: true`。 */
export interface TroubleshootApplyRequest {
  action: TroubleshootAction;
  confirm: boolean;
}

/** `POST /api/troubleshoot/apply` 成功响应。 */
export interface TroubleshootApplyResult {
  action: TroubleshootAction;
  message: string;
  detail?: string;
}

/** F8 二分排查 / F9 加载耗时里的模组引用（`id` 是 path_hash 或 package_id，绝不含路径）。 */
export interface BisectModRef {
  id: string;
  name: string;
  package_id: string | null;
}

/** 二分排查回报：禁用测试组后问题消失 / 仍然存在（ADR 0042 D4）。 */
export type BisectAnswer = "gone" | "persists";

/** 二分排查终态：单个 / 两个无法再拆 / 不可拆的依赖簇。 */
export type BisectOutcomeKind = "single" | "pair" | "inconclusive";

export interface BisectResultView {
  kind: BisectOutcomeKind;
  mods: BisectModRef[];
}

export interface BisectSessionView {
  /** 立即结果（single / pair / inconclusive）时为空字符串。 */
  id: string;
  instance_name: string | null;
  started_at: number;
  round_number: number;
  total_candidates: number;
  remaining_count: number;
  disabled: BisectModRef[];
  remaining: BisectModRef[];
  test_active: BisectModRef[];
  result: BisectResultView | null;
}

/** `GET /api/bisect` 响应。 */
export interface BisectGetResponse {
  active: boolean;
  session: BisectSessionView | null;
}

/** `POST /api/bisect/answer` 响应：继续时带 session，结束时带 result。 */
export interface BisectAnswerResponse {
  active: boolean;
  session?: BisectSessionView;
  result?: BisectResultView;
}

/** `POST /api/bisect/cancel` 响应。 */
export interface BisectCancelResponse {
  active: boolean;
  restored: boolean;
}

/** 加载耗时相邻记录差集里的模组引用。 */
export interface LoadHistoryModRef {
  id: string;
  name: string;
  package_id: string | null;
}

/** `GET /api/load-history` 的单条加载耗时记录（含相对上一条的模组增减）。 */
export interface LoadHistoryEntry {
  id: number;
  captured_at: number;
  duration_ms: number;
  mod_count: number;
  added_count: number;
  removed_count: number;
  added: LoadHistoryModRef[];
  removed: LoadHistoryModRef[];
}

/** 干净单增样本得到的新增模组加载开销估算。 */
export interface LoadModEstimate {
  package_id: string;
  name: string;
  installed: boolean;
  sample_count: number;
  median_delta_ms: number;
}

/** `GET /api/load-history?limit=50` 响应。 */
export interface LoadHistoryResponse {
  available: boolean;
  total: number;
  entries: LoadHistoryEntry[];
  mod_estimates: LoadModEstimate[];
}

/** `POST /api/load-history/sync` 成功入库时的摘要。 */
export interface LoadHistorySyncEntry {
  id: number;
  captured_at: number;
  duration_ms: number;
  mod_count: number;
}

/** `POST /api/load-history/sync` 响应：成功或跳过均为 200。 */
export interface LoadHistorySyncResponse {
  recorded: boolean;
  reason?: string;
  entry?: LoadHistorySyncEntry;
}
