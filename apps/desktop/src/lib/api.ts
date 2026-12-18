import type {
  AcfLogReport,
  ApiErrorBody,
  ApiErrorCode,
  BisectAnswer,
  BisectAnswerResponse,
  BisectCancelResponse,
  BisectGetResponse,
  BisectSessionView,
  Bootstrap,
  CheckReport,
  ConfigBackupDiff,
  ConfigBackupList,
  CrashReport,
  DbBuildRequest,
  DbCompareResponse,
  DbFileRef,
  DbKey,
  DbMergeResponse,
  DetectedPaths,
  FileSearchReport,
  FileSearchRequest,
  FixPlan,
  FixPlanRequest,
  GitHubModInstallRequest,
  GitHubModsView,
  GitHubModSwitchRequest,
  GitHubModView,
  GitHubPullRequestRequest,
  GitHubPullRequestResult,
  GitHubStatus,
  GitInstallRequest,
  Health,
  ImportLegacySteamKeyResult,
  InstanceCreateRequest,
  InstanceList,
  InstancePaths,
  InstancePathsPatch,
  InstanceRestoreRequest,
  InitializeResult,
  LoadHistoryResponse,
  LoadHistorySyncResponse,
  MigrationMode,
  MigrationReport,
  ModAuxPatch,
  ModDeleteAction,
  ModDeleteRequest,
  ModDeleteResult,
  ModDetail,
  ModDiagnosticsResponse,
  ModDividerList,
  ModGroupItem,
  ModGroupList,
  ModLinkList,
  ModListExportFormat,
  ModRelations,
  ModListExportResult,
  ModListFormat,
  ModListImportMode,
  ModListImportRequest,
  ModListImportResult,
  ModListResponse,
  ModQuery,
  ModTagList,
  OpenFileResponse,
  PlayerLogReport,
  RentryImportResult,
  RentryUploadRequest,
  RentryUploadResult,
  RulesDocument,
  RulesSource,
  SaveDetail,
  SaveListResponse,
  ServerEvent,
  SettingsHealth,
  SettingsAvailability,
  SettingsPatch,
  SettingsSummary,
  SteamCollectionImportResult,
  SteamEnsureResult,
  SteamDepotCacheClearResult,
  SteamAcfImportResult,
  SteamStatus,
  SteamSubscriptionAction,
  Task,
  TaskRef,
  TextureConvertRequest,
  TextureEstimateResponse,
  TextureManifestDetail,
  TextureManifestListResponse,
  TextureRollbackRequest,
  ToddsAction,
  ToddsOpenFolderResult,
  ToddsStatus,
  ToddsUpdateCheck,
  ToolsStatus,
  TroubleshootAction,
  TroubleshootApplyResult,
  TroubleshootReport,
  UpdateCheckResult,
  WorkshopUpdateList,
  ZipConflictPolicy,
  ZipInstallRequest,
} from "./types";

export const TOKEN_HEADER = "X-Riman-Token";

export interface ApiOptions {
  /** 例如 http://127.0.0.1:34117；末尾斜杠可有可无。 */
  baseUrl: string;
  token: string;
  fetchImpl?: typeof fetch;
}

export class ApiError extends Error {
  readonly code: string;
  readonly status: number;
  readonly details: unknown;

  constructor(code: string, message: string, status = 0, details: unknown = null) {
    super(message);
    this.name = "ApiError";
    this.code = code;
    this.status = status;
    this.details = details;
  }
}

const STATUS_TO_CODE: Record<number, ApiErrorCode> = {
  400: "invalid_request",
  401: "unauthorized",
  403: "unauthorized",
  404: "not_found",
  409: "conflict",
  422: "parse_error",
  500: "internal",
  502: "upstream_error",
  503: "upstream_error",
};

/** 把 HTTP 状态码与错误体收敛成前端可分支的 `ApiError`。 */
export function mapError(status: number, body: unknown): ApiError {
  const parsed = isErrorBody(body) ? body : null;
  const code = parsed?.code || STATUS_TO_CODE[status] || "internal";
  const message = parsed?.message || `HTTP ${status}`;
  return new ApiError(code, message, status, parsed?.details ?? null);
}

export function isErrorBody(value: unknown): value is ApiErrorBody {
  if (typeof value !== "object" || value === null) return false;
  const body = value as Record<string, unknown>;
  return typeof body.code === "string" && typeof body.message === "string";
}

/** 拼接 baseUrl 与路径；baseUrl 允许带或不带尾斜杠。 */
export function buildUrl(baseUrl: string, path: string, query?: URLSearchParams): string {
  const base = baseUrl.replace(/\/+$/, "");
  const suffix = path.startsWith("/") ? path : `/${path}`;
  const search = query && query.size > 0 ? `?${query.toString()}` : "";
  return `${base}${suffix}${search}`;
}

export function encodeModQuery(query: ModQuery): URLSearchParams {
  const params = new URLSearchParams();
  params.set("list", query.list);
  if (query.query.trim()) params.set("query", query.query.trim());
  params.set("field", query.field);
  params.set("sources", query.sources.join(","));
  params.set("type", query.type);
  if (query.tags.length > 0) params.set("tags", query.tags.join(","));
  params.set("tag_mode", query.tag_mode);
  params.set("include_no_tags", String(query.include_no_tags));
  params.set("todds", query.todds);
  if (query.group !== null) params.set("group", String(query.group));
  if (query.sort) params.set("sort", query.sort);
  params.set("desc", String(query.desc));
  params.set("offset", String(query.offset));
  params.set("limit", String(query.limit));
  return params;
}

export interface ApiClient {
  health(): Promise<Health>;
  bootstrap(): Promise<Bootstrap>;
  /** 设置健康与数据根状态（迁移态也开放，ADR 0014）。 */
  getSettingsHealth(): Promise<SettingsHealth>;
  /** 把旧数据目录只读复制到当前数据根；成功后 server 就地进入常规模式。 */
  migrateData(mode: MigrationMode): Promise<MigrationReport>;
  /** 迁移态下跳过旧数据，新建空根并写默认设置。 */
  initializeData(): Promise<InitializeResult>;
  listMods(query: ModQuery, signal?: AbortSignal): Promise<ModListResponse>;
  getModDividers(): Promise<ModDividerList>;
  putModDividers(body: ModDividerList): Promise<ModDividerList>;
  /** 分组 CRUD 与排序（ADR 0031 D3 / S0016）。 */
  listGroups(): Promise<ModGroupList>;
  createGroup(body: { name: string; color?: string | null }): Promise<ModGroupItem>;
  updateGroup(
    id: number,
    patch: { name?: string; color?: string | null },
  ): Promise<ModGroupItem>;
  deleteGroup(id: number): Promise<{ deleted: boolean }>;
  reorderGroups(ids: number[]): Promise<ModGroupList>;
  /** 批量设组；`groupId = null` 清除归属。返回去重后的有效 id 数。 */
  setModGroup(ids: string[], groupId: number | null): Promise<{ updated: number }>;
  /** 联动集列表 / 建立 / 解除（ADR 0031 D4）。 */
  getModLinks(): Promise<ModLinkList>;
  linkMods(ids: string[]): Promise<ModLinkList>;
  unlinkMods(ids: string[]): Promise<ModLinkList>;
  /** 标签管理（ADR 0032 D7）。 */
  listTags(): Promise<ModTagList>;
  renameTag(from: string, to: string): Promise<{ renamed: number }>;
  deleteTag(tag: string): Promise<{ deleted: number }>;
  getMod(id: string): Promise<ModDetail>;
  /** 列表行内诊断标记：四类问题码，只读、不含路径（ADR 0040 D2）。 */
  getModDiagnostics(): Promise<ModDiagnosticsResponse>;
  /** 选中模组的关系集合：依赖 / 被依赖 / 同联动集 / 参考翻译线索（ADR 0040 D4）。 */
  getModRelations(id: string): Promise<ModRelations>;
  /** 编辑颜色 / 标签 / 备注 / 忽略警告，返回更新后的详情。 */
  patchModAux(id: string, patch: ModAuxPatch): Promise<ModDetail>;
  /** 批量删除模组（五个删除动作，含 Steam 订阅联动 / DDS 子集删除；ADR 0020）。 */
  deleteMods(action: ModDeleteAction, ids: string[]): Promise<ModDeleteResult>;
  /** 用完整的活动列表顺序替换服务端活动列表（拖拽 / 启用禁用后调用）。 */
  setActive(active: string[]): Promise<void>;
  startSort(): Promise<TaskRef>;
  applySort(): Promise<TaskRef>;
  /** 列出可恢复的 ModsConfig.xml 历史备份（只读，不含路径）。 */
  listConfigBackups(): Promise<ConfigBackupList>;
  /** 对比指定备份与当前激活列表，返回恢复前差异预览（只读，ADR 0036 P1）。 */
  getConfigBackupDiff(id: string): Promise<ConfigBackupDiff>;
  /** 用指定备份恢复当前 ModsConfig.xml（202 + task_id，kind = restore）。 */
  restoreConfigBackup(id: string): Promise<TaskRef>;
  /** 检查活动 + 未活动模组的依赖、冲突、加载顺序与无效条目（只读）。 */
  checkMods(): Promise<CheckReport>;
  /** 生成一键修复方案预览：动作、结果顺序与复查结果（只读，ADR 0037）；可传类别开关与排除动作。 */
  checkFixPlan(request?: FixPlanRequest): Promise<FixPlan>;
  /** 创建启动游戏任务（202 + task_id，kind = launch）。 */
  launchGame(): Promise<TaskRef>;
  /** 导入 ModsConfig.xml / `.rws` 存档 / 分享清单里的模组列表（默认替换内存激活顺序，`append` 追加到末尾）。 */
  importModList(
    format: ModListFormat,
    content: string,
    mode?: ModListImportMode,
  ): Promise<ModListImportResult>;
  /** 以上传原始文件字节的方式导入模组列表（大 `.rws` 存档不读进页面 / JSON）。 */
  importModListUpload(
    format: ModListFormat,
    content: Blob,
    mode?: ModListImportMode,
  ): Promise<ModListImportResult>;
  /** 按当前激活顺序导出 ModsConfig.xml 或分享清单文本（不改写实例文件）。 */
  exportModList(format?: ModListExportFormat): Promise<ModListExportResult>;
  /** 列出当前实例 Saves/ 下的顶层 .rws 存档（只读、不含绝对路径）。 */
  listSaves(): Promise<SaveListResponse>;
  /** 读取单个存档的元数据与相对当前列表的分组详情（只读，ADR 0039）。 */
  getSaveDetail(id: string): Promise<SaveDetail>;
  getSettings(): Promise<SettingsSummary>;
  patchSettings(patch: SettingsPatch): Promise<SettingsSummary>;
  /** 当前实例的 4 个路径字段（与 `PATCH /api/settings` 分开）。 */
  getInstance(): Promise<InstancePaths>;
  /** 保存实例路径；server 校验后按新路径重新扫描模组。 */
  patchInstancePaths(patch: InstancePathsPatch): Promise<InstancePaths>;
  /** 按平台探测 RimWorld 候选路径（只读探测，不落盘）。 */
  detectInstancePaths(): Promise<DetectedPaths>;
  /** 读取持久化的路径可用性 / 来源可访问性快照（不联网，ADR 0026）。 */
  getSettingsAvailability(): Promise<SettingsAvailability>;
  /** 重新检测路径与来源并持久化快照（联网探测 URL / Git 仓库，ADR 0026）。 */
  checkSettingsAvailability(): Promise<SettingsAvailability>;
  /** 列出 settings.json 里的全部实例与当前实例。 */
  listInstances(): Promise<InstanceList>;
  /** 切换当前实例：server 写回 settings.json 并按目标实例重扫模组。 */
  switchInstance(name: string): Promise<InstanceList>;
  /** 创建空白实例或从已有实例克隆（202 + task_id，kind = instance，ADR 0030）。 */
  createInstance(request: InstanceCreateRequest): Promise<TaskRef>;
  /** 把实例工作区备份为受管 ZIP（202 + task_id，kind = instance）。 */
  backupInstance(name: string): Promise<TaskRef>;
  /** 从受管备份文件名或绝对路径恢复实例（202 + task_id，kind = instance）。 */
  restoreInstance(request: InstanceRestoreRequest): Promise<TaskRef>;
  /** 删除自定义实例的受管工作区与设置条目（202 + task_id，kind = instance）。 */
  deleteInstance(name: string): Promise<TaskRef>;
  listTasks(): Promise<{ items: Task[] }>;
  cancelTask(id: string): Promise<void>;
  subscribeEvents(onEvent: (event: ServerEvent) => void, signal?: AbortSignal): Promise<void>;
  /** 读取社区 / 用户规则库。 */
  getRules(source: RulesSource): Promise<RulesDocument>;
  /** 整份写回规则库；server 负责备份与原子写（H9）。 */
  putRules(source: RulesSource, document: RulesDocument): Promise<RulesDocument>;
  /** 触发某个数据库的更新任务。 */
  updateDb(key: DbKey): Promise<TaskRef>;
  /** 触发 Steam 库构建任务（ADR 0016 D5）。 */
  buildDb(request?: DbBuildRequest): Promise<TaskRef>;
  /** 比较当前 Steam 库与备份（只读）。 */
  compareDb(a: DbFileRef, b: DbFileRef): Promise<DbCompareResponse>;
  /** 把 source 合并进 base 并写回当前 Steam 库（自动备份）。 */
  mergeDb(base: DbFileRef, source: DbFileRef): Promise<DbMergeResponse>;
  /** 读取 Player.log 的尾部；server 已脱敏绝对路径。 */
  getPlayerLog(tail?: number): Promise<PlayerLogReport>;
  /** Player.log 崩溃归因与最近变更（ADR 0038，只读）。 */
  getCrashReport(): Promise<CrashReport>;
  /** 读取并合并 SteamCMD / Steam 客户端 ACF 工坊条目（ADR 0019 D2）。 */
  getAcfLog(): Promise<AcfLogReport>;
  /** 在模组 / 配置目录中搜索文本（ADR 0019 D3）。 */
  searchFiles(options: FileSearchRequest): Promise<FileSearchReport>;
  /** 按 server 签发的 token 打开文件或目录（ADR 0019 D5）。 */
  openFile(token: string, reveal?: boolean): Promise<OpenFileResponse>;
  /** 问题排查只读审计（ADR 0019 D7）。 */
  getTroubleshootAudit(): Promise<TroubleshootReport>;
  /** 执行问题排查动作；必须显式 confirm（server 会校验并先备份）。 */
  applyTroubleshoot(action: TroubleshootAction, confirm: boolean): Promise<TroubleshootApplyResult>;
  /** 从 Rentry 页面导入 packageid 并按导入顺序替换内存活动列表。 */
  importRentry(link: string): Promise<RentryImportResult>;
  /** 生成当前活动列表报告并上传到 Rentry。 */
  uploadRentry(options?: RentryUploadRequest): Promise<RentryUploadResult>;
  /** Steam 能力探测（只回布尔值）。 */
  getSteamStatus(): Promise<SteamStatus>;
  importLegacySteamApiKey(): Promise<ImportLegacySteamKeyResult>;
  /** 提交 SteamCMD 下载任务（返回 202 + task_id）。 */
  downloadSteam(pfids: string[]): Promise<TaskRef>;
  /** 展开 Steam 合集并把已装有效成员追加到活动列表末尾。 */
  importSteamCollection(input: string): Promise<SteamCollectionImportResult>;
  /** 确保 Steam 客户端运行（未运行时拉起并尝试初始化 Steamworks）。 */
  ensureSteam(): Promise<SteamEnsureResult>;
  /** 清理 SteamCMD 的 depotcache 目录（仅 SteamCMD 已配置时可用）。 */
  clearSteamDepotCache(): Promise<SteamDepotCacheClearResult>;
  /** 把界面读出的 ACF 文本合并进 SteamCMD 的 appworkshop ACF。 */
  importSteamAcf(content: string): Promise<SteamAcfImportResult>;
  /** 通过 Steamworks 订阅 / 取消订阅 / 重新订阅 Workshop 条目（返回 202 + task_id）。 */
  steamSubscription(action: SteamSubscriptionAction, pfids: string[]): Promise<TaskRef>;
  /** 触发 Workshop 更新检查任务（202 返回 `{ task_id }`，kind = workshop_update）。 */
  checkWorkshopUpdates(): Promise<TaskRef>;
  /** 只读读取可更新 Workshop / SteamCMD 列表（ADR 0021）。 */
  getWorkshopUpdates(): Promise<WorkshopUpdateList>;
  /** GitHub 凭据与更新检查能力（token 只给掩码）。 */
  getGithubStatus(): Promise<GitHubStatus>;
  /** 检查 riman 新版本。 */
  checkGithubUpdate(): Promise<UpdateCheckResult>;
  /** 下载并校验 riman 最新稳定版安装包（返回 202 + task_id，kind = app-update）。 */
  downloadGithubUpdate(): Promise<TaskRef>;
  /** 列出已跟踪的 GitHub Release 模组（ADR 0028）。 */
  listGithubMods(): Promise<GitHubModsView>;
  /** 检查 GitHub Release 模组更新（缺省 / 空数组 = 全部）。 */
  checkGithubMods(ids?: string[]): Promise<GitHubModsView>;
  /** 只更新 GitHub Release 模组的 auto_update 开关。 */
  setGithubModAutoUpdate(id: string, autoUpdate: boolean): Promise<GitHubModView>;
  /** 提交 GitHub Release 模组安装任务（202 + task_id，kind = github-mod）。 */
  installGithubMod(request: GitHubModInstallRequest): Promise<TaskRef>;
  /** 切换已跟踪 GitHub 模组的版本 / HEAD（202 + task_id，kind = github-mod）。 */
  switchGithubMod(id: string, request: GitHubModSwitchRequest): Promise<TaskRef>;
  /** 移除 Release 跟踪并转换为普通 Git 模组（202 + task_id，kind = github-mod）。 */
  convertGithubMod(id: string): Promise<TaskRef>;
  /** 建分支、写文本文件并创建 PR。 */
  createGithubPullRequest(request: GitHubPullRequestRequest): Promise<GitHubPullRequestResult>;
  /** 提交 Git 模组安装任务（返回 202 + task_id）。 */
  installGit(request: GitInstallRequest): Promise<TaskRef>;
  /** 检查 Git 模组远端更新（缺省 / 空数组 = 全部；返回 202 + task_id，kind = git-check）。 */
  checkGitMods(ids?: string[]): Promise<TaskRef>;
  /** 对指定 Git 模组执行 fast-forward 更新（返回 202 + task_id，kind = git-update）。 */
  updateGitMods(ids: string[]): Promise<TaskRef>;
  /** 提交 ZIP 下载安装任务（返回 202 + task_id，kind = zip-install）。 */
  installZipFromUrl(request: ZipInstallRequest): Promise<TaskRef>;
  /** 上传本地 ZIP 原始字节并提交安装任务（kind = zip-install）。 */
  installZipUpload(
    name: string,
    bytes: Uint8Array,
    conflict?: ZipConflictPolicy,
  ): Promise<TaskRef>;
  /** TODDS 可执行文件是否可用、托管状态与版本。 */
  getToddsStatus(): Promise<ToddsStatus>;
  /** 打开当前解析到的 TODDS 文件夹（目录由服务端解析，不接受任意路径）。 */
  openToddsFolder(): Promise<ToddsOpenFolderResult>;
  /** 安装 / 更新托管 TODDS（返回 202 + task_id，kind = todds_install）。 */
  installTodds(reinstall?: boolean): Promise<TaskRef>;
  /** 检查 TODDS 最新官方版本与托管安装版本。 */
  checkToddsUpdate(): Promise<ToddsUpdateCheck>;
  /** 底部状态栏工具可用性：Steam / SteamCMD / TODDS（ADR 0024）。 */
  getToolsStatus(): Promise<ToolsStatus>;
  /** 安装 / 重装托管 SteamCMD（返回 202 + task_id，kind = steamcmd_install）。 */
  installSteamCmd(reinstall?: boolean): Promise<TaskRef>;
  /** 提交 TODDS 优化 / 清理任务（返回 202 + task_id）。 */
  runTodds(action?: ToddsAction): Promise<TaskRef>;
  /** 选中模组内的 PNG 纹理批量转 DDS（返回 202 + task_id，kind = texture_convert）。 */
  runTextureConvert(request: TextureConvertRequest): Promise<TaskRef>;
  /** 估算活动非官方模组的贴图显存（只读，不写盘）。 */
  getTextureEstimate(): Promise<TextureEstimateResponse>;
  /** 列出纹理转换清单摘要（按时间倒序）。 */
  listTextureManifests(): Promise<TextureManifestListResponse>;
  /** 读取单份纹理清单详情（含逐文件条目）。 */
  getTextureManifest(id: string): Promise<TextureManifestDetail>;
  /** 按清单回滚纹理（返回 202 + task_id，kind = texture_rollback）。 */
  rollbackTextureManifest(id: string): Promise<TaskRef>;
  /** 读取当前二分排查会话（只读模式下也可用，ADR 0042 F8）。 */
  getBisect(): Promise<BisectGetResponse>;
  /** 开始二分排查：返回首轮会话或立即结果（single / pair / inconclusive）。 */
  startBisect(): Promise<BisectSessionView>;
  /** 回报本轮测试结果并推进会话。 */
  answerBisect(answer: BisectAnswer): Promise<BisectAnswerResponse>;
  /** 取消二分排查并恢复原激活顺序；无会话时幂等。 */
  cancelBisect(): Promise<BisectCancelResponse>;
  /** 读取加载耗时历史与新增模组开销估算（只读，ADR 0042 F9）。 */
  getLoadHistory(limit?: number): Promise<LoadHistoryResponse>;
  /** 解析当前 Player.log 并幂等写入一条加载耗时记录。 */
  syncLoadHistory(): Promise<LoadHistorySyncResponse>;
}

export function createApi(options: ApiOptions): ApiClient {
  const fetchImpl = options.fetchImpl ?? globalThis.fetch;

  async function request<T>(path: string, init: RequestInit = {}): Promise<T> {
    const headers = new Headers(init.headers);
    headers.set("Accept", "application/json");
    if (options.token) headers.set(TOKEN_HEADER, options.token);
    if (init.body !== undefined && !headers.has("Content-Type")) {
      headers.set("Content-Type", "application/json");
    }

    let response: Response;
    try {
      response = await fetchImpl(buildUrl(options.baseUrl, path), { ...init, headers });
    } catch (error) {
      if (error instanceof DOMException && error.name === "AbortError") throw error;
      throw new ApiError(
        "network_error",
        error instanceof Error ? error.message : "网络请求失败",
      );
    }

    if (response.status === 204) return undefined as T;

    const text = await response.text();
    let body: unknown = null;
    if (text) {
      try {
        body = JSON.parse(text);
      } catch {
        if (!response.ok) throw mapError(response.status, null);
        throw new ApiError("invalid_response", "服务端返回了非 JSON 响应", response.status);
      }
    }

    if (!response.ok) throw mapError(response.status, body);
    return body as T;
  }

  return {
    health: () => request<Health>("/api/health"),
    bootstrap: () => request<Bootstrap>("/api/bootstrap"),
    getSettingsHealth: () => request<SettingsHealth>("/api/settings/health"),
    migrateData: (mode) =>
      request<MigrationReport>("/api/data/migrate", {
        method: "POST",
        body: JSON.stringify({ mode }),
      }),
    initializeData: () =>
      request<InitializeResult>("/api/data/initialize", {
        method: "POST",
        body: "{}",
      }),
    listMods: (query, signal) =>
      request<ModListResponse>(`/api/mods?${encodeModQuery(query).toString()}`, { signal }),
    getModDividers: () => request<ModDividerList>("/api/mods/dividers"),
    putModDividers: (body) =>
      request<ModDividerList>("/api/mods/dividers", {
        method: "PUT",
        body: JSON.stringify(body),
      }),
    listGroups: () => request<ModGroupList>("/api/groups"),
    createGroup: (body) =>
      request<ModGroupItem>("/api/groups", { method: "POST", body: JSON.stringify(body) }),
    updateGroup: (id, patch) =>
      request<ModGroupItem>(`/api/groups/${id}`, {
        method: "PATCH",
        body: JSON.stringify(patch),
      }),
    deleteGroup: (id) =>
      request<{ deleted: boolean }>(`/api/groups/${id}`, { method: "DELETE" }),
    reorderGroups: (ids) =>
      request<ModGroupList>("/api/groups/order", {
        method: "PUT",
        body: JSON.stringify({ ids }),
      }),
    setModGroup: (ids, groupId) =>
      request<{ updated: number }>("/api/mods/group", {
        method: "POST",
        body: JSON.stringify({ ids, group_id: groupId }),
      }),
    getModLinks: () => request<ModLinkList>("/api/mod-links"),
    linkMods: (ids) =>
      request<ModLinkList>("/api/mod-links", {
        method: "POST",
        body: JSON.stringify({ ids }),
      }),
    unlinkMods: (ids) =>
      request<ModLinkList>("/api/mod-links/unlink", {
        method: "POST",
        body: JSON.stringify({ ids }),
      }),
    listTags: () => request<ModTagList>("/api/tags"),
    renameTag: (from, to) =>
      request<{ renamed: number }>("/api/tags/rename", {
        method: "POST",
        body: JSON.stringify({ from, to }),
      }),
    deleteTag: (tag) =>
      request<{ deleted: number }>("/api/tags/delete", {
        method: "POST",
        body: JSON.stringify({ tag }),
      }),
    getMod: (id) => request<ModDetail>(`/api/mods/${encodeURIComponent(id)}`),
    getModDiagnostics: () => request<ModDiagnosticsResponse>("/api/mods/diagnostics"),
    getModRelations: (id) =>
      request<ModRelations>(`/api/mods/relations?id=${encodeURIComponent(id)}`),
    patchModAux: (id, patch) =>
      request<ModDetail>(`/api/mods/${encodeURIComponent(id)}/aux`, {
        method: "PATCH",
        body: JSON.stringify(patch),
      }),
    deleteMods: (action, ids) =>
      request<ModDeleteResult>("/api/mods/delete", {
        method: "POST",
        body: JSON.stringify({ action, ids } satisfies ModDeleteRequest),
      }),
    setActive: (active) =>
      request<void>("/api/mods/active", { method: "POST", body: JSON.stringify({ active }) }),
    startSort: () => request<TaskRef>("/api/sort", { method: "POST", body: "{}" }),
    applySort: () => request<TaskRef>("/api/sort/apply", { method: "POST", body: "{}" }),
    listConfigBackups: () => request<ConfigBackupList>("/api/mods/config-backups"),
    getConfigBackupDiff: (id) =>
      request<ConfigBackupDiff>(
        `/api/mods/config-backup-diff?id=${encodeURIComponent(id)}`,
      ),
    restoreConfigBackup: (id) =>
      request<TaskRef>("/api/mods/config-restore", {
        method: "POST",
        body: JSON.stringify({ id }),
      }),
    checkMods: () => request<CheckReport>("/api/check"),
    checkFixPlan: (filter) =>
      request<FixPlan>("/api/check/fix-plan", {
        method: "POST",
        body: JSON.stringify(filter ?? {}),
      }),
    launchGame: () => request<TaskRef>("/api/launch", { method: "POST", body: "{}" }),
    importModList: (format, content, mode) => {
      const body: ModListImportRequest = { format, content };
      if (mode) body.mode = mode;
      return request<ModListImportResult>("/api/mods/import", {
        method: "POST",
        body: JSON.stringify(body),
      });
    },
    importModListUpload: (format, content, mode) => {
      const query = new URLSearchParams({ format });
      if (mode) query.set("mode", mode);
      return request<ModListImportResult>(`/api/mods/import/upload?${query.toString()}`, {
        method: "POST",
        headers: { "Content-Type": "application/octet-stream" },
        body: content,
      });
    },
    exportModList: (format) => {
      const suffix = format && format !== "modsconfig" ? `?format=${format}` : "";
      return request<ModListExportResult>(`/api/mods/export${suffix}`);
    },
    listSaves: () => request<SaveListResponse>("/api/saves"),
    getSaveDetail: (id) =>
      request<SaveDetail>(`/api/saves/detail?id=${encodeURIComponent(id)}`),
    getSettings: () => request<SettingsSummary>("/api/settings"),
    patchSettings: (patch) =>
      request<SettingsSummary>("/api/settings", { method: "PATCH", body: JSON.stringify(patch) }),
    getInstance: () => request<InstancePaths>("/api/instance"),
    patchInstancePaths: (patch) =>
      request<InstancePaths>("/api/instance", { method: "PATCH", body: JSON.stringify(patch) }),
    detectInstancePaths: () =>
      request<DetectedPaths>("/api/instance/autodetect", { method: "POST", body: "{}" }),
    getSettingsAvailability: () =>
      request<SettingsAvailability>("/api/settings/availability"),
    checkSettingsAvailability: () =>
      request<SettingsAvailability>("/api/settings/availability/check", {
        method: "POST",
        body: "{}",
      }),
    listInstances: () => request<InstanceList>("/api/instances"),
    switchInstance: (name) =>
      request<InstanceList>("/api/instances/switch", {
        method: "POST",
        body: JSON.stringify({ name }),
      }),
    createInstance: (requestBody) =>
      request<TaskRef>("/api/instances", {
        method: "POST",
        body: JSON.stringify(requestBody),
      }),
    backupInstance: (name) =>
      request<TaskRef>(`/api/instances/${encodeURIComponent(name)}/backup`, {
        method: "POST",
        body: "{}",
      }),
    restoreInstance: (requestBody) =>
      request<TaskRef>("/api/instances/restore", {
        method: "POST",
        body: JSON.stringify(requestBody),
      }),
    deleteInstance: (name) =>
      request<TaskRef>(`/api/instances/${encodeURIComponent(name)}`, {
        method: "DELETE",
      }),
    listTasks: () => request<{ items: Task[] }>("/api/tasks"),
    cancelTask: (id) =>
      request<void>(`/api/tasks/${encodeURIComponent(id)}/cancel`, { method: "POST", body: "{}" }),
    subscribeEvents: (onEvent, signal) => streamEvents(options, onEvent, signal),
    getRules: (source) => request<RulesDocument>(`/api/rules/${encodeURIComponent(source)}`),
    putRules: (source, document) =>
      request<RulesDocument>(`/api/rules/${encodeURIComponent(source)}`, {
        method: "PUT",
        body: JSON.stringify(document),
      }),
    updateDb: (key) =>
      request<TaskRef>("/api/dbs/update", { method: "POST", body: JSON.stringify({ key }) }),
    buildDb: (requestBody = {}) =>
      request<TaskRef>("/api/dbs/build", {
        method: "POST",
        body: JSON.stringify(requestBody),
      }),
    compareDb: (a, b) =>
      request<DbCompareResponse>("/api/dbs/compare", {
        method: "POST",
        body: JSON.stringify({ a, b }),
      }),
    mergeDb: (base, source) =>
      request<DbMergeResponse>("/api/dbs/merge", {
        method: "POST",
        body: JSON.stringify({ base, source }),
      }),
    getPlayerLog: (tail = 5000) => {
      const limit = Math.min(Math.max(Math.trunc(tail), 100), 20_000);
      return request<PlayerLogReport>(`/api/logs/player?tail=${limit}`);
    },
    getCrashReport: () => request<CrashReport>("/api/logs/crash-report"),
    getAcfLog: () => request<AcfLogReport>("/api/logs/acf"),
    searchFiles: (options) =>
      request<FileSearchReport>("/api/search/files", {
        method: "POST",
        body: JSON.stringify(options),
      }),
    openFile: (token, reveal = false) =>
      request<OpenFileResponse>("/api/files/open", {
        method: "POST",
        body: JSON.stringify({ token, reveal }),
      }),
    getTroubleshootAudit: () => request<TroubleshootReport>("/api/troubleshoot/audit"),
    applyTroubleshoot: (action, confirm) =>
      request<TroubleshootApplyResult>("/api/troubleshoot/apply", {
        method: "POST",
        body: JSON.stringify({ action, confirm }),
      }),
    importRentry: (link) =>
      request<RentryImportResult>("/api/rentry/import", {
        method: "POST",
        body: JSON.stringify({ link }),
      }),
    uploadRentry: (options = {}) =>
      request<RentryUploadResult>("/api/rentry/upload", {
        method: "POST",
        body: JSON.stringify({ truncate: options.truncate ?? false }),
      }),
    getSteamStatus: () => request<SteamStatus>("/api/steam/status"),
    importLegacySteamApiKey: () =>
      request<ImportLegacySteamKeyResult>("/api/steam/apikey/import-legacy", {
        method: "POST",
        body: "{}",
      }),
    downloadSteam: (pfids) =>
      request<TaskRef>("/api/steam/download", {
        method: "POST",
        body: JSON.stringify({ pfids }),
      }),
    importSteamCollection: (input) =>
      request<SteamCollectionImportResult>("/api/steam/collections/import", {
        method: "POST",
        body: JSON.stringify({ input }),
      }),
    ensureSteam: () =>
      request<SteamEnsureResult>("/api/steam/ensure", { method: "POST", body: "{}" }),
    clearSteamDepotCache: () =>
      request<SteamDepotCacheClearResult>("/api/steam/depotcache/clear", {
        method: "POST",
        body: "{}",
      }),
    importSteamAcf: (content) =>
      request<SteamAcfImportResult>("/api/steam/acf/import", {
        method: "POST",
        body: JSON.stringify({ content }),
      }),
    steamSubscription: (action, pfids) =>
      request<TaskRef>(`/api/steam/${action}`, {
        method: "POST",
        body: JSON.stringify({ pfids }),
      }),
    checkWorkshopUpdates: () =>
      request<TaskRef>("/api/steam/workshop/check-updates", { method: "POST", body: "{}" }),
    getWorkshopUpdates: () => request<WorkshopUpdateList>("/api/steam/workshop/updates"),
    getGithubStatus: () => request<GitHubStatus>("/api/github/status"),
    checkGithubUpdate: () =>
      request<UpdateCheckResult>("/api/github/update/check", {
        method: "POST",
        body: "{}",
      }),
    downloadGithubUpdate: () =>
      request<TaskRef>("/api/github/update/download", {
        method: "POST",
        body: "{}",
      }),
    listGithubMods: () => request<GitHubModsView>("/api/github/mods"),
    checkGithubMods: (ids) =>
      request<GitHubModsView>("/api/github/mods/check", {
        method: "POST",
        body: JSON.stringify(ids && ids.length > 0 ? { ids } : {}),
      }),
    setGithubModAutoUpdate: (id, autoUpdate) =>
      request<GitHubModView>(`/api/github/mods/${encodeURIComponent(id)}`, {
        method: "PATCH",
        body: JSON.stringify({ auto_update: autoUpdate }),
      }),
    installGithubMod: (requestBody) =>
      request<TaskRef>("/api/github/mods/install", {
        method: "POST",
        body: JSON.stringify(requestBody),
      }),
    switchGithubMod: (id, requestBody) =>
      request<TaskRef>(`/api/github/mods/${encodeURIComponent(id)}/switch`, {
        method: "POST",
        body: JSON.stringify(requestBody),
      }),
    convertGithubMod: (id) =>
      request<TaskRef>(`/api/github/mods/${encodeURIComponent(id)}/convert-to-git`, {
        method: "POST",
      }),
    createGithubPullRequest: (pull) =>
      request<GitHubPullRequestResult>("/api/github/pull-request", {
        method: "POST",
        body: JSON.stringify(pull),
      }),
    installGit: (requestBody) =>
      request<TaskRef>("/api/git/install", {
        method: "POST",
        body: JSON.stringify(requestBody),
      }),
    checkGitMods: (ids) =>
      request<TaskRef>("/api/git/check", {
        method: "POST",
        body: JSON.stringify(ids && ids.length > 0 ? { ids } : {}),
      }),
    updateGitMods: (ids) =>
      request<TaskRef>("/api/git/update", {
        method: "POST",
        body: JSON.stringify({ ids }),
      }),
    installZipFromUrl: (requestBody) =>
      request<TaskRef>("/api/mods/install-zip", {
        method: "POST",
        body: JSON.stringify(requestBody),
      }),
    installZipUpload: (name, bytes, conflict = "abort") =>
      request<TaskRef>(
        `/api/mods/install-zip/upload?${new URLSearchParams({ name, conflict }).toString()}`,
        {
          method: "POST",
          headers: { "Content-Type": "application/zip" },
          body: new Uint8Array(bytes),
        },
      ),
    getToddsStatus: () => request<ToddsStatus>("/api/todds/status"),
    openToddsFolder: () =>
      request<ToddsOpenFolderResult>("/api/todds/open-folder", { method: "POST", body: "{}" }),
    installTodds: (reinstall = false) =>
      request<TaskRef>("/api/todds/install", {
        method: "POST",
        body: JSON.stringify({ reinstall }),
      }),
    checkToddsUpdate: () =>
      request<ToddsUpdateCheck>("/api/todds/update/check", { method: "POST", body: "{}" }),
    getToolsStatus: () => request<ToolsStatus>("/api/tools/status"),
    installSteamCmd: (reinstall = false) =>
      request<TaskRef>("/api/steamcmd/install", {
        method: "POST",
        body: JSON.stringify({ reinstall }),
      }),
    runTodds: (action = "optimize") =>
      request<TaskRef>("/api/todds/run", {
        method: "POST",
        body: JSON.stringify({ action }),
      }),
    runTextureConvert: (requestBody) =>
      request<TaskRef>("/api/textures/convert", {
        method: "POST",
        body: JSON.stringify(requestBody),
      }),
    getTextureEstimate: () => request<TextureEstimateResponse>("/api/textures/estimate"),
    listTextureManifests: () =>
      request<TextureManifestListResponse>("/api/textures/manifests"),
    getTextureManifest: (id) =>
      request<TextureManifestDetail>(`/api/textures/manifests/${encodeURIComponent(id)}`),
    rollbackTextureManifest: (id) => {
      const body: TextureRollbackRequest = { id };
      return request<TaskRef>("/api/textures/rollback", {
        method: "POST",
        body: JSON.stringify(body),
      });
    },
    getBisect: () => request<BisectGetResponse>("/api/bisect"),
    startBisect: () =>
      request<BisectSessionView>("/api/bisect/start", { method: "POST", body: "{}" }),
    answerBisect: (answer) =>
      request<BisectAnswerResponse>("/api/bisect/answer", {
        method: "POST",
        body: JSON.stringify({ answer }),
      }),
    cancelBisect: () =>
      request<BisectCancelResponse>("/api/bisect/cancel", { method: "POST", body: "{}" }),
    getLoadHistory: (limit = 50) => {
      const bounded = Math.min(Math.max(Math.trunc(limit), 1), 200);
      return request<LoadHistoryResponse>(`/api/load-history?limit=${bounded}`);
    },
    syncLoadHistory: () =>
      request<LoadHistorySyncResponse>("/api/load-history/sync", { method: "POST", body: "{}" }),
  };
}

/** 把可能相对的预览图地址按 baseUrl 解析成可直接用的绝对地址。 */
export function resolveMediaUrl(baseUrl: string, url: string | null): string | null {
  if (!url) return null;
  if (/^(https?|data|blob):/i.test(url)) return url;
  return buildUrl(baseUrl, url);
}

/**
 * SSE 解析器：按行缓冲，遇到空行派发一个事件。
 *
 * 不用 `EventSource` 是因为它不能带 `X-Riman-Token` 头；
 * token 放 query 会进 server 访问日志，违反 H12 的凭据不落日志口径。
 */
export class SseParser {
  private buffer = "";
  private dataLines: string[] = [];
  private eventName = "";

  push(chunk: string): ServerEvent[] {
    this.buffer += chunk.replace(/\r\n/g, "\n");
    const events: ServerEvent[] = [];

    let newline = this.buffer.indexOf("\n");
    while (newline >= 0) {
      const line = this.buffer.slice(0, newline);
      this.buffer = this.buffer.slice(newline + 1);
      const event = this.consumeLine(line);
      if (event) events.push(event);
      newline = this.buffer.indexOf("\n");
    }
    return events;
  }

  private consumeLine(line: string): ServerEvent | null {
    if (line === "") {
      return this.dispatch();
    }
    if (line.startsWith(":")) return null;

    const colon = line.indexOf(":");
    const field = colon >= 0 ? line.slice(0, colon) : line;
    let value = colon >= 0 ? line.slice(colon + 1) : "";
    if (value.startsWith(" ")) value = value.slice(1);

    if (field === "data") this.dataLines.push(value);
    else if (field === "event") this.eventName = value;
    return null;
  }

  private dispatch(): ServerEvent | null {
    if (this.dataLines.length === 0) {
      this.eventName = "";
      return null;
    }
    const raw = this.dataLines.join("\n");
    const name = this.eventName;
    this.dataLines = [];
    this.eventName = "";
    try {
      const parsed: unknown = JSON.parse(raw);
      if (typeof parsed !== "object" || parsed === null) return null;
      const record = parsed as Record<string, unknown>;
      if (typeof record.type !== "string" && name) record.type = name;
      if (typeof record.type !== "string") return null;
      return record as unknown as ServerEvent;
    } catch {
      return null;
    }
  }
}

async function streamEvents(
  options: ApiOptions,
  onEvent: (event: ServerEvent) => void,
  signal?: AbortSignal,
): Promise<void> {
  const fetchImpl = options.fetchImpl ?? globalThis.fetch;
  const headers: Record<string, string> = { Accept: "text/event-stream" };
  if (options.token) headers[TOKEN_HEADER] = options.token;

  let response: Response;
  try {
    response = await fetchImpl(buildUrl(options.baseUrl, "/api/events"), { headers, signal });
  } catch (error) {
    if (signal?.aborted) return;
    throw new ApiError("network_error", error instanceof Error ? error.message : "事件流连接失败");
  }

  if (!response.ok) {
    const text = await response.text().catch(() => "");
    let body: unknown = null;
    try {
      body = text ? JSON.parse(text) : null;
    } catch {
      body = null;
    }
    throw mapError(response.status, body);
  }
  if (!response.body) {
    throw new ApiError("invalid_response", "事件流没有响应体", response.status);
  }

  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  const parser = new SseParser();

  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      for (const event of parser.push(decoder.decode(value, { stream: true }))) {
        onEvent(event);
      }
    }
  } catch (error) {
    if (signal?.aborted) return;
    throw error;
  } finally {
    reader.releaseLock();
  }
}