import { ApiError, type ApiClient } from "../api";
import type {
  AcfEntry,
  AcfLogReport,
  AvailabilityItem,
  AvailabilityState,
  BisectAnswer,
  BisectAnswerResponse,
  BisectCancelResponse,
  BisectGetResponse,
  BisectModRef,
  BisectResultView,
  BisectSessionView,
  Bootstrap,
  CheckDependencyIssue,
  CheckDuplicatePackageIssue,
  CheckReport,
  ConfigBackup,
  ConfigBackupDiff,
  CrashReport,
  DbBuildRequest,
  DbCompareDiscrepancy,
  DbCompareResponse,
  DbFileRef,
  DbKey,
  DbMergeResponse,
  DetectedPaths,
  FileSearchHit,
  FileSearchReport,
  FileSearchRequest,
  FixPlanAction,
  FixPlanCategory,
  FixPlanRequest,
  GitHubModItem,
  InstancePaths,
  InstanceTaskSuccessDetail,
  LoadHistoryEntry,
  LoadHistoryModRef,
  LoadHistoryResponse,
  LoadHistorySyncResponse,
  LoadModEstimate,
  MigrationMode,
  MigrationReport,
  ModDetail,
  ModDeleteResult,
  ModDiagnosticsResponse,
  ModDivider,
  ModDividerList,
  ModGroupItem,
  ModLinkList,
  ModListExportFormat,
  ModRelations,
  ModListFormat,
  ModListImportMode,
  ModListImportMissingItem,
  ModListImportResult,
  ModSummary,
  PlayerLogReport,
  PathAvailabilityKey,
  RulesDocument,
  RulesSource,
  SaveDetail,
  SaveListItem,
  SaveModItem,
  SettingsAvailability,
  SettingsHealth,
  SettingsSummary,
  Task,
  TextureConvertDetail,
  TextureEstimateResponse,
  TextureManifestDetail,
  TextureManifestSummary,
  TroubleshootAction,
  TroubleshootApplyResult,
  TroubleshootReport,
  WorkshopUpdateItem,
  WorkshopUpdateState,
  ZipConflictPolicy,
} from "../types";
import { createFixture, createPlayerLog, createRulesDocuments, filterAndSort } from "./fixtures";
import { diagnosticItemsFromReport } from "../list/diagnostics";
import { computeLogStats, scrubPaths } from "../logs";
import { hasLoadCompleteMarker } from "../loadHistory";
import { isValidHexColor, normalizeTagList } from "../modaux";

const DELAY_MS = 60;

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function wait(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(new DOMException("Aborted", "AbortError"));
      return;
    }
    const timer = setTimeout(resolve, ms);
    signal?.addEventListener(
      "abort",
      () => {
        clearTimeout(timer);
        reject(new DOMException("Aborted", "AbortError"));
      },
      { once: true },
    );
  });
}

export interface MockApiOptions {
  /** `?mock=1&migration=1`：模拟首次启动时的 `migration_required` 状态（ADR 0014）。 */
  migration?: boolean;
}

/**
 * 只在 `import.meta.env.DEV && ?mock=1` 时加载的假实现。
 * 生产构建里 `runtime.ts` 的死分支会把整个模块摇掉，不进包体。
 */
export function createMockApi(options: MockApiOptions = {}): ApiClient {
  const fixture = createFixture();
  const dataRoot = "/home/demo/.riman";
  const legacyRoot = "/home/demo/.local/share/RimSort";
  const legacyStats = { files: 4, bytes: 20_480 };
  let migrationRequired = Boolean(options.migration);
  const mods: ModSummary[] = fixture.mods;
  const byId = new Map(mods.map((mod) => [mod.id, mod]));
  let activeOrder = mods.filter((mod) => mod.active).map((mod) => mod.id);
  let dividers: ModDivider[] = [
    { id: "divider-1", label: "框架与库", after: activeOrder[9] ?? null },
    { id: "divider-2", label: "玩法扩展", after: activeOrder[39] ?? null },
  ];
  type MockGroup = Omit<ModGroupItem, "count">;
  let groups: MockGroup[] = [
    { id: 1, name: "核心框架", color: "#4c9aff", sort_order: 0 },
    { id: 2, name: "界面与 QoL", color: "#22c55e", sort_order: 1 },
  ];
  let nextGroupId = 3;
  let bisectSession: BisectSessionView | null = null;
  let bisectOriginalActive: string[] | null = null;
  type MockLoadHistoryRow = {
    id: number;
    captured_at: number;
    duration_ms: number;
    mod_ids: string[];
  };
  const loadHistoryBase = activeOrder
    .map((id) => byId.get(id)?.package_id ?? "")
    .filter(Boolean)
    .slice(0, 4);
  const extraLoadMod = mods.find(
    (mod) =>
      !activeOrder.includes(mod.id) &&
      mod.valid &&
      mod.source !== "expansion" &&
      !mod.package_id.toLowerCase().startsWith("ludeon.rimworld"),
  );
  let loadHistoryRows: MockLoadHistoryRow[] = [
    { id: 1, captured_at: 1_763_000_000, duration_ms: 18_400, mod_ids: [...loadHistoryBase] },
    { id: 2, captured_at: 1_763_010_000, duration_ms: 19_100, mod_ids: [...loadHistoryBase] },
    { id: 3, captured_at: 1_763_020_000, duration_ms: 18_900, mod_ids: [...loadHistoryBase] },
    {
      id: 4,
      captured_at: 1_763_030_000,
      duration_ms: 21_300,
      mod_ids: [
        ...loadHistoryBase,
        ...(extraLoadMod ? [extraLoadMod.package_id] : []),
      ],
    },
  ];
  let nextLoadHistoryId = 5;
  const sampleTextureModId =
    mods.find(
      (mod) =>
        mod.source !== "expansion" &&
        !mod.package_id.toLowerCase().startsWith("ludeon.rimworld"),
    )?.id ?? "mod-demo";
  const summarizeManifest = (manifest: TextureManifestDetail): TextureManifestSummary => {
    const { entries, ...summary } = clone(manifest);
    return {
      ...summary,
      file_count: entries.length,
      total_bytes: entries.reduce((sum, entry) => sum + entry.size, 0),
    };
  };
  let textureManifests: TextureManifestDetail[] = [
    {
      id: "m-1766000000-demo-1",
      created_at: 1766000000,
      source: "texture_convert",
      backend: "rust",
      format: "auto",
      max_edge: 1024,
      file_count: 2,
      total_bytes: 300000,
      rolled_back_at: null,
      entries: [
        {
          mod_id: sampleTextureModId,
          source_file: "Textures/Things/Wall.png",
          target_file: "Textures/Things/Wall.dds",
          sha256: "a".repeat(64),
          size: 160000,
          width: 1024,
          height: 512,
          mode: "created",
        },
        {
          mod_id: sampleTextureModId,
          source_file: "Textures/Things/Floor.png",
          target_file: "Textures/Things/Floor.dds",
          sha256: "b".repeat(64),
          size: 140000,
          width: 1024,
          height: 512,
          mode: "overwritten",
          previous_sha256: "c".repeat(64),
          backup_file: "prior-1.bin",
        },
      ],
    },
    {
      id: "m-1765900000-demo-2",
      created_at: 1765900000,
      source: "texture_convert",
      backend: "todds",
      format: "bc7",
      max_edge: null,
      file_count: 1,
      total_bytes: 64000,
      rolled_back_at: 1765950000,
      entries: [
        {
          mod_id: sampleTextureModId,
          source_file: "Textures/Things/Tree.png",
          target_file: "Textures/Things/Tree.dds",
          sha256: "d".repeat(64),
          size: 64000,
          width: 512,
          height: 512,
          mode: "created",
        },
      ],
    },
  ];
  function findTextureManifest(id: string): TextureManifestDetail {
    if (!/^[a-z0-9-]{1,128}$/.test(id)) {
      throw new ApiError("invalid_request", "id 格式无效", 400);
    }
    const manifest = textureManifests.find((item) => item.id === id);
    if (!manifest) throw new ApiError("not_found", "纹理清单不存在", 404);
    return manifest;
  }
  // 演示用初始分组与一组联动（只改内存态摘要，模拟 aux.db 里的归属）。
  {
    const candidates = mods.filter((mod) => mod.source !== "expansion");
    candidates.forEach((mod, index) => {
      if (index < 3) mod.group_id = 1;
      else if (index < 6) mod.group_id = 2;
    });
    const [first, second] = candidates.slice(3, 5);
    if (first && second) {
      first.link_id = 1;
      second.link_id = 1;
    }
  }
  function normalizeDividers(items: ModDivider[]): ModDividerList {
    const seen = new Set<string>();
    for (const item of items) {
      if (!item.id.trim() || item.id.length > 128 || seen.has(item.id)) {
        throw new ApiError("invalid_request", "分隔线 id 不能为空且必须唯一", 400);
      }
      seen.add(item.id);
      if (item.label.length > 80) {
        throw new ApiError("invalid_request", "分隔线名称最多 80 字符", 400);
      }
      if (item.after !== null && !activeOrder.includes(item.after)) {
        throw new ApiError("invalid_request", "分隔线 after 必须属于当前激活列表", 400);
      }
    }
    return { items: items.map((item) => ({ ...item })) };
  }
  let settings: SettingsSummary = {
    theme: "light",
    locale: "zh",
    mod_type_filter: true,
    show_tags: false,
    show_startup_impact: false,
    color_background_instead_of_text_toggle: true,
    include_mod_notes_in_mod_name_filter: false,
    enable_backup_before_update: true,
    enable_themes: true,
    sorting_algorithm: "Topological",
    use_moddependencies_as_loadTheseBefore: false,
    use_alternative_package_ids_as_satisfying_dependencies: true,
    prefer_versioned_about_tags: true,
    case_insensitive_about_xml_lookup: false,
    check_dependencies_on_sort: true,
    run_args: "",
    launch_via_steam_protocol: false,
    auto_run_todds_before_launch: false,
    backup_saves_on_launch: false,
    auto_backup_retention_count: 10,
    max_backups: 30,
    clear_moves_dlc: false,
    external_steam_metadata_source: "Configured URL",
    external_steam_metadata_file_path: "",
    external_steam_metadata_url:
      "https://github.com/RimSort/Steam-Workshop-Database/archive/refs/heads/main.zip",
    external_steam_metadata_repo: "https://github.com/RimSort/Steam-Workshop-Database",
    external_community_rules_metadata_source: "Configured URL",
    external_community_rules_file_path: "",
    external_community_rules_url:
      "https://github.com/RimSort/Community-Rules-Database/archive/refs/heads/main.zip",
    external_community_rules_repo: "https://github.com/RimSort/Community-Rules-Database",
    external_no_version_warning_metadata_source: "Configured URL",
    external_no_version_warning_file_path: "",
    external_no_version_warning_url:
      "https://github.com/emipa606/NoVersionWarning/archive/refs/heads/main.zip",
    external_no_version_warning_repo_path: "https://github.com/emipa606/NoVersionWarning",
    external_use_this_instead_metadata_source: "Configured URL",
    external_use_this_instead_file_path: "",
    external_use_this_instead_url:
      "https://github.com/emipa606/UseThisInstead/archive/refs/heads/main.zip",
    external_use_this_instead_repo_path: "https://github.com/emipa606/UseThisInstead",
    external_rimworld_versions_metadata_source: "Configured URL",
    external_rimworld_versions_file_path: "",
    external_rimworld_versions_url:
      "https://github.com/bukforks/rimworld-versions/archive/refs/heads/main.zip",
    external_rimworld_versions_repo_path: "https://github.com/bukforks/rimworld-versions",
    steamcmd_auto_clear_depot_cache: true,
    steam_client_integration: true,
    steam_mods_update_check: false,
    steamcmd_path: "",
    download_proxy: "",
    steamcmd_download_url: "",
    steamcmd_validate_downloads: true,
    steamcmd_delete_before_update: false,
    todds_path: "",
    todds_preset: "optimized",
    todds_custom_command: "",
    todds_active_mods_target: true,
    todds_dry_run: false,
    todds_overwrite: false,
    auto_delete_orphaned_dds: false,
  };
  let steamcmdManaged = false;
  let toddsManaged = false;
  let toddsInstalledVersion: string | null = null;
  const toddsLatestVersion = "0.4.1";
  let githubModItems: GitHubModItem[] = [];
  const tasks: Task[] = [];
  // 模拟 ModsConfig.xml 历史备份（ADR 0036）：记录 id、时间、模组数与当时的顺序。
  let configBackups: ConfigBackup[] = [];
  const configBackupOrders = new Map<string, string[]>();
  let configBackupSeq = 0;
  function recordConfigBackup(order: string[]): void {
    const now = Math.floor(Date.now() / 1000);
    configBackupSeq += 1;
    const id = `ModsConfig-${now}${configBackupSeq > 1 ? `-${configBackupSeq}` : ""}.xml`;
    configBackups.push({ id, created_at: now, mod_count: order.length });
    configBackupOrders.set(id, [...order]);
  }
  const dbs = fixture.dbs.map((db) => ({ ...db }));
  const rules: Record<RulesSource, RulesDocument> = createRulesDocuments(mods);
  const playerLog = createPlayerLog();
  let instanceNames = ["Demo", "Alt"];
  let currentInstance = "Demo";
  const instanceBackups: { file: string; source: string }[] = [];
  let instanceBackupSeq = 0;
  let instancePaths: InstancePaths = {
    name: currentInstance,
    game_folder: "/demo/RimWorld",
    config_folder: "/demo/RimWorld/Config",
    local_folder: "/demo/RimWorld/Mods",
    workshop_folder: "/demo/workshop/content/294100",
  };
  const detectedPaths: DetectedPaths = {
    game_folder: instancePaths.game_folder,
    config_folder: instancePaths.config_folder,
    local_folder: instancePaths.local_folder,
    workshop_folder: instancePaths.workshop_folder,
  };
  let availabilitySnapshot: SettingsAvailability | null = null;

  function availabilityItem(
    state: AvailabilityState,
    reason: string | null = null,
    checkedAt: number | null = null,
  ): AvailabilityItem {
    return { state, reason, checked_at: checkedAt };
  }

  function unknownAvailability(): SettingsAvailability {
    const item = () => availabilityItem("unknown");
    return {
      checked_at: null,
      stale: true,
      paths: {
        game_folder: item(),
        config_folder: item(),
        local_folder: item(),
        workshop_folder: item(),
      },
      sources: {
        steam: item(),
        community_rules: item(),
        no_version_warning: item(),
        use_this_instead: item(),
        rimworld_versions: item(),
      },
    };
  }

  function buildMockAvailability(checkedAt: number): SettingsAvailability {
    const pathItem = (key: PathAvailabilityKey) =>
      instancePaths[key].trim()
        ? availabilityItem("available", null, checkedAt)
        : availabilityItem("unset", null, checkedAt);
    const sourceItem = (source: string, file: string, url: string, repo: string) => {
      const kind = source.trim();
      if (!kind) return availabilityItem("unset", null, checkedAt);
      if (kind === "Disabled") return availabilityItem("disabled", null, checkedAt);
      if (kind === "Configured file path") {
        return file.trim()
          ? availabilityItem("available", null, checkedAt)
          : availabilityItem("unavailable", "missing_file", checkedAt);
      }
      if (kind === "Configured URL") {
        return /^https?:\/\/\S+/i.test(url.trim())
          ? availabilityItem("available", null, checkedAt)
          : availabilityItem("unavailable", "invalid_url", checkedAt);
      }
      if (kind === "Configured git repository") {
        return repo.trim()
          ? availabilityItem("available", null, checkedAt)
          : availabilityItem("unavailable", "invalid_repo", checkedAt);
      }
      return availabilityItem("unavailable", "invalid_source", checkedAt);
    };
    return {
      checked_at: checkedAt,
      stale: false,
      paths: {
        game_folder: pathItem("game_folder"),
        config_folder: pathItem("config_folder"),
        local_folder: pathItem("local_folder"),
        workshop_folder: pathItem("workshop_folder"),
      },
      sources: {
        steam: sourceItem(
          settings.external_steam_metadata_source,
          settings.external_steam_metadata_file_path,
          settings.external_steam_metadata_url,
          settings.external_steam_metadata_repo,
        ),
        community_rules: sourceItem(
          settings.external_community_rules_metadata_source,
          settings.external_community_rules_file_path,
          settings.external_community_rules_url,
          settings.external_community_rules_repo,
        ),
        no_version_warning: sourceItem(
          settings.external_no_version_warning_metadata_source,
          settings.external_no_version_warning_file_path,
          settings.external_no_version_warning_url,
          settings.external_no_version_warning_repo_path,
        ),
        use_this_instead: sourceItem(
          settings.external_use_this_instead_metadata_source,
          settings.external_use_this_instead_file_path,
          settings.external_use_this_instead_url,
          settings.external_use_this_instead_repo_path,
        ),
        rimworld_versions: sourceItem(
          settings.external_rimworld_versions_metadata_source,
          settings.external_rimworld_versions_file_path,
          settings.external_rimworld_versions_url,
          settings.external_rimworld_versions_repo_path,
        ),
      },
    };
  }

  type MockDbEntry = {
    packageId?: string;
    steamName?: string;
    dependencies?: unknown;
    unpublished?: boolean;
    [key: string]: unknown;
  };

  function rebuiltSteamDatabase(): Record<string, MockDbEntry> {
    const database: Record<string, MockDbEntry> = {};
    mods.slice(0, 8).forEach((mod, index) => {
      const next = mods[index + 1];
      database[String(4000 + index)] = {
        packageId: mod.package_id,
        steamName: mod.name,
        dependencies:
          index % 3 === 0 && next ? { [String(4001 + index)]: [next.name] } : [],
      };
    });
    return database;
  }

  let steamDatabase: Record<string, MockDbEntry> = rebuiltSteamDatabase();

  function steamDb() {
    const db = dbs.find((item) => item.key === "steam");
    if (!db) throw new ApiError("internal", "mock steam database missing", 500);
    return db;
  }

  function backupSnapshot(name: string): Record<string, MockDbEntry> {
    const snapshot = clone(steamDatabase);
    const firstId = Object.keys(snapshot).sort()[0];
    if (firstId !== undefined) {
      const first = snapshot[firstId];
      if (first) {
        snapshot[firstId] = { ...first, dependencies: ["legacy.override"] };
      }
    }
    if (name.includes("empty")) return {};
    return snapshot;
  }

  function resolveDbRef(ref: DbFileRef): Record<string, MockDbEntry> {
    if (ref.kind === "current") return clone(steamDatabase);
    const db = steamDb();
    if (!db.backups.includes(ref.name)) {
      throw new ApiError("not_found", `备份不存在：${ref.name}`, 404);
    }
    return backupSnapshot(ref.name);
  }

  function dependencyIds(entry: MockDbEntry | undefined): string[] {
    const raw = entry?.dependencies;
    if (Array.isArray(raw)) return raw.map(String);
    if (raw && typeof raw === "object") return Object.keys(raw as Record<string, unknown>);
    return [];
  }

  function isPlainObject(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null && !Array.isArray(value);
  }

  function mergeObjects(
    base: Record<string, unknown>,
    source: Record<string, unknown>,
  ): Record<string, unknown> {
    const next: Record<string, unknown> = { ...base };
    for (const [key, value] of Object.entries(source)) {
      const current = next[key];
      next[key] =
        isPlainObject(current) && isPlainObject(value)
          ? mergeObjects(current, value)
          : clone(value);
    }
    return next;
  }

  function activeMods(): ModSummary[] {
    return activeOrder.map((id) => byId.get(id)).filter((mod): mod is ModSummary => Boolean(mod));
  }

  function demoTask(
    kind: string,
    message: string,
    extra: { status?: Task["status"]; detail?: Task["detail"] } = {},
  ): { task_id: string } {
    const now = Math.floor(Date.now() / 1000);
    const status = extra.status ?? "succeeded";
    const task: Task = {
      id: `demo-${kind}-${tasks.length + 1}`,
      kind,
      status,
      progress: status === "succeeded" ? 100 : 0,
      message,
      ...(extra.detail !== undefined ? { detail: extra.detail } : {}),
      started_at: now,
      finished_at: now,
    };
    tasks.unshift(task);
    return { task_id: task.id };
  }

  function mockZipInstall(name: string, bytes: Uint8Array, conflict: ZipConflictPolicy): { task_id: string } {
    if (conflict === "abort" && byId.has(name)) {
      return demoTask("zip-install", "目标模组目录已存在，未写入任何文件", {
        status: "failed",
        detail: { code: "zip_conflict", conflicts: [name], conflict_count: 1 },
      });
    }
    if (bytes.length < 4 || bytes[0] !== 0x50 || bytes[1] !== 0x4b || bytes[2] !== 0x03 || bytes[3] !== 0x04) {
      throw new ApiError("invalid_request", "上传内容不是有效 ZIP 文件", 400);
    }
    return demoTask("zip-install", "Demo ZIP install finished", {
      detail: {
        installed: [name],
        skipped_files: conflict === "skip" ? 1 : 0,
        overwritten_files: conflict === "overwrite" ? 1 : 0,
        ...(conflict === "overwrite" ? { backup_name: "zip-demo" } : {}),
      },
    });
  }

  function inactiveMods(): ModSummary[] {
    return mods.filter((mod) => !activeOrder.includes(mod.id));
  }

  function groupItems(): ModGroupItem[] {
    return [...groups]
      .sort((a, b) => a.sort_order - b.sort_order || a.id - b.id)
      .map((group) => ({
        ...group,
        count: mods.filter((mod) => mod.group_id === group.id).length,
      }));
  }

  function linkItems(): ModLinkList {
    const sets = new Map<number, string[]>();
    for (const mod of mods) {
      if (mod.link_id === null) continue;
      const list = sets.get(mod.link_id) ?? [];
      list.push(mod.id);
      sets.set(mod.link_id, list);
    }
    return {
      items: [...sets.entries()]
        .filter(([, ids]) => ids.length >= 2)
        .sort(([left], [right]) => left - right)
        .map(([link_id, ids]) => ({ link_id, ids: [...ids].sort() })),
    };
  }

  /** 联动集成员恒 ≥ 2：清理只剩 1 个成员（或更少）的集合。 */
  function cleanupLinks(): void {
    const counts = new Map<number, number>();
    for (const mod of mods) {
      if (mod.link_id !== null) counts.set(mod.link_id, (counts.get(mod.link_id) ?? 0) + 1);
    }
    for (const mod of mods) {
      if (mod.link_id !== null && (counts.get(mod.link_id) ?? 0) < 2) mod.link_id = null;
    }
  }

  /** 校验 `path_hash` 列表：去重保序；未知 id /（`forbidOfficial` 时）官方内容 → 400。 */
  function resolveTargets(ids: string[], forbidOfficial: boolean): string[] {
    const unique = [...new Set(ids)];
    if (unique.length === 0) throw new ApiError("invalid_request", "ids 不能为空", 400);
    for (const id of unique) {
      const mod = byId.get(id);
      if (!mod) throw new ApiError("invalid_request", `未知的模组 id：${id}`, 400);
      if (forbidOfficial && mod.source === "expansion") {
        throw new ApiError("invalid_request", `官方内容（本体与 DLC）不能加入分组或联动：${id}`, 400);
      }
    }
    return unique;
  }

  function normalizedTag(raw: string): string {
    const tag = raw.trim().toLowerCase();
    if (!tag) throw new ApiError("invalid_request", "标签不能为空", 400);
    return tag;
  }

  function settingsHealth(): SettingsHealth {
    if (migrationRequired) {
      return {
        schema_version: 0,
        status: "migration_required",
        read_only: true,
        reason: "检测到旧数据目录，需要先迁移或选择全新开始",
        settings_file: `${dataRoot}/settings.json`,
        backup_dir: `${dataRoot}/backups/settings`,
        warnings: [],
        data_root: dataRoot,
        root_source: "default",
        migration_required: true,
        legacy_roots: [legacyRoot],
        pending_legacy: legacyRoot,
        legacy_stats: { ...legacyStats },
      };
    }
    return {
      schema_version: 1,
      status: "unchanged",
      read_only: false,
      settings_file: `${dataRoot}/settings.json`,
      backup_dir: `${dataRoot}/backups/settings`,
      warnings: [],
      data_root: dataRoot,
      root_source: "default",
      migration_required: false,
      legacy_roots: [legacyRoot],
    };
  }

  function bootstrap(): Bootstrap {
    if (migrationRequired) {
      throw new ApiError("conflict", "数据目录迁移尚未完成，请先完成迁移或选择全新开始", 409);
    }
    const active = activeMods();
    return {
      version: "0.1.0-demo",
      instance: {
        name: currentInstance,
        path_hash: `demo-instance-${currentInstance.toLowerCase()}`,
      },
      counts: {
        active: active.length,
        inactive: mods.length - active.length,
        total: mods.length,
        warnings: mods.filter((mod) => mod.warnings.length > 0).length,
        errors: mods.filter((mod) => mod.errors.length > 0).length,
      },
      dbs,
      read_only: false,
      read_only_reason: null,
      settings: { ...settings },
    };
  }

  interface MockShareEntry {
    package_id: string;
    name: string | null;
    published_file_id: string | null;
  }

  function parseShareRows(content: string): MockShareEntry[] {
    const entries: MockShareEntry[] = [];
    const seen = new Set<string>();
    for (const rawLine of content.replace(/^\uFEFF/, "").split(/\r?\n/)) {
      const line = rawLine.trim();
      if (!line || line.startsWith("#")) continue;
      if (!line.startsWith("-")) continue;
      const columns: string[] = [];
      let current = "";
      const rest = line.slice(1).trimStart();
      for (let index = 0; index < rest.length; index += 1) {
        const char = rest[index]!;
        if (char === "\\") {
          const next = rest[index + 1];
          if (next !== undefined) {
            current += next;
            index += 1;
          } else {
            current += "\\";
          }
        } else if (char === "|") {
          columns.push(current);
          current = "";
        } else {
          current += char;
        }
      }
      columns.push(current);
      if (columns.length !== 3) continue;
      const name = columns[0]!.trim();
      const packageId = columns[1]!.trim();
      if (!packageId || /\s/.test(packageId)) continue;
      const key = packageId.toLowerCase();
      if (seen.has(key)) continue;
      seen.add(key);
      const rawWorkshop = columns[2]!.trim();
      let pfid: string | null = null;
      if (/^\d+$/.test(rawWorkshop)) {
        pfid = rawWorkshop;
      } else if (rawWorkshop.includes("steamcommunity.com") && rawWorkshop.includes("/sharedfiles/filedetails")) {
        const query = rawWorkshop.split("?")[1] ?? "";
        for (const pair of query.split("&")) {
          const [key, value] = pair.split("=");
          if (key?.toLowerCase() === "id" && value && /^\d+$/.test(value)) {
            pfid = value;
            break;
          }
        }
      }
      entries.push({
        package_id: packageId,
        name: name || null,
        published_file_id: pfid,
      });
    }
    return entries;
  }

  interface MockSaveEntry {
    mod_id: string | null;
    package_id: string;
    name: string;
  }

  interface MockSaveRecord {
    id: string;
    modified_at: number;
    size: number;
    game_version: string;
    entries: MockSaveEntry[];
  }

  function sourceEntry(mod: ModSummary): MockSaveEntry {
    return { mod_id: mod.id, package_id: mod.package_id, name: mod.name };
  }

  const mockSavedActive = activeOrder
    .map((id) => byId.get(id))
    .filter((mod): mod is ModSummary => Boolean(mod && mod.valid));
  const mockSavedInactive = mods.filter(
    (mod) => mod.valid && !activeOrder.includes(mod.id) && mod.source !== "expansion",
  );
  const mockFrontierEntries: MockSaveEntry[] = [];
  const [mockFirst, mockSecond, mockThird] = mockSavedActive;
  // 前两项对调：演示「顺序不同」；第三项未动；再加一个未激活与一个缺失项。
  if (mockSecond) mockFrontierEntries.push(sourceEntry(mockSecond));
  if (mockFirst) mockFrontierEntries.push(sourceEntry(mockFirst));
  if (mockThird && mockThird !== mockFirst && mockThird !== mockSecond) {
    mockFrontierEntries.push(sourceEntry(mockThird));
  }
  if (mockSavedInactive[0]) mockFrontierEntries.push(sourceEntry(mockSavedInactive[0]));
  mockFrontierEntries.push({
    mod_id: null,
    package_id: "ghost.example.mod",
    name: "Ghost Colony Mod",
  });
  const mockCrashEntries = [mockFirst, mockSecond]
    .filter((mod): mod is ModSummary => Boolean(mod))
    .map(sourceEntry);
  const mockSaveRecords: MockSaveRecord[] = [
    {
      id: "Frontier (Permadeath).rws",
      modified_at: 1_766_000_000,
      size: 1_048_576,
      game_version: "1.5.4243",
      entries: mockFrontierEntries,
    },
    {
      id: "Crash Site.rws",
      modified_at: 1_765_900_000,
      size: 786_432,
      game_version: "1.6.0",
      entries: mockCrashEntries,
    },
  ];

  const emptyLatestSave: CrashReport["latest_save"] = {
    available: false,
    save_id: null,
    modified_at: null,
    mod_count: 0,
    added_count: 0,
    removed_count: 0,
    order_changed: false,
    added: [],
    removed: [],
  };

  function mockLatestSave(): CrashReport["latest_save"] {
    const latest = [...mockSaveRecords].sort(
      (left, right) => right.modified_at - left.modified_at || left.id.localeCompare(right.id),
    )[0];
    if (!latest) return emptyLatestSave;
    const activeKeys: string[] = [];
    const activeSeen = new Set<string>();
    const activeByKey = new Map<string, ModSummary>();
    for (const id of activeOrder) {
      const mod = byId.get(id);
      if (!mod || !mod.valid) continue;
      const key = mod.package_id.trim().toLowerCase();
      if (!key || activeSeen.has(key)) continue;
      activeSeen.add(key);
      activeByKey.set(key, mod);
      activeKeys.push(key);
    }
    const saveKeys: string[] = [];
    const saveSeen = new Set<string>();
    const saveByKey = new Map<string, MockSaveEntry>();
    for (const entry of latest.entries) {
      const key = entry.package_id.trim().toLowerCase();
      if (!key || saveSeen.has(key)) continue;
      saveSeen.add(key);
      saveByKey.set(key, entry);
      saveKeys.push(key);
    }
    const added = activeKeys
      .filter((key) => !saveSeen.has(key))
      .map((key) => {
        const mod = activeByKey.get(key)!;
        return { id: mod.id, package_id: mod.package_id, name: mod.name, installed: true };
      });
    const removed = saveKeys
      .filter((key) => !activeSeen.has(key))
      .map((key) => {
        const entry = saveByKey.get(key)!;
        const installed = mods.find((mod) => mod.valid && mod.package_id.trim().toLowerCase() === key);
        return {
          package_id: installed?.package_id ?? entry.package_id,
          name: installed?.name ?? (entry.name || key),
        };
      });
    const saveCommon = saveKeys.filter((key) => activeSeen.has(key));
    const activeCommon = activeKeys.filter((key) => saveSeen.has(key));
    const orderChanged = saveCommon.some((key, index) => key !== activeCommon[index]);
    return {
      available: true,
      save_id: latest.id,
      modified_at: latest.modified_at,
      mod_count: saveKeys.length,
      added_count: added.length,
      removed_count: removed.length,
      order_changed: orderChanged,
      added: added.slice(0, 50),
      removed: removed.slice(0, 50),
    };
  }

  function mockSaveName(id: string): { name: string; colony: string } {
    const name = id.replace(/\.rws$/i, "");
    return { name, colony: name.replace(/ \(Permadeath\)$/, "") };
  }

  function mockSaveListItem(record: MockSaveRecord): SaveListItem {
    const { name, colony } = mockSaveName(record.id);
    return {
      id: record.id,
      name,
      colony,
      modified_at: record.modified_at,
      size: record.size,
      game_version: record.game_version,
      mod_count: record.entries.length,
    };
  }

  function mockSaveDetail(record: MockSaveRecord): SaveDetail {
    const matched = new Set<string>();
    const built: Array<{ item: SaveModItem; validId: string | null }> = record.entries.map(
      (entry) => {
        const installed = entry.mod_id ? byId.get(entry.mod_id) : undefined;
        if (installed?.valid) {
          matched.add(installed.id);
          return {
            item: {
              package_id: installed.package_id,
              name: installed.name,
              path_hash: installed.id,
              group: activeOrder.includes(installed.id) ? "same" : "disabled",
              invalid: false,
            },
            validId: installed.id,
          };
        }
        if (installed) {
          return {
            item: {
              package_id: installed.package_id,
              name: installed.name,
              path_hash: installed.id,
              group: "missing",
              invalid: true,
            },
            validId: null,
          };
        }
        return {
          item: {
            package_id: entry.package_id,
            name: entry.name,
            path_hash: null,
            group: "missing",
            invalid: false,
          },
          validId: null,
        };
      },
    );
    const savedActive = built
      .map((entry) => entry.validId)
      .filter((id): id is string => id !== null && activeOrder.includes(id));
    const activeInSave = activeOrder.filter((id) => matched.has(id));
    const orderChanged = savedActive.some((id, index) => id !== activeInSave[index]);
    if (orderChanged) {
      for (const entry of built) {
        if (entry.item.group === "same") entry.item.group = "order_changed";
      }
    }
    const { name, colony } = mockSaveName(record.id);
    return {
      ...mockSaveListItem(record),
      id: record.id,
      name,
      colony,
      mods: built.map((entry) => entry.item),
      active_order: built
        .map((entry) => entry.validId)
        .filter((id): id is string => id !== null),
      extra_active_count: activeOrder.filter((id) => !matched.has(id)).length,
    };
  }

  async function runImportList(
    format: ModListFormat,
    content: string,
    mode: ModListImportMode = "replace",
  ): Promise<ModListImportResult> {
    await wait(DELAY_MS);
    if (format !== "modsconfig" && format !== "save" && format !== "share") {
      throw new ApiError("invalid_request", "format 只接受 modsconfig / save / share", 400);
    }
    if (mode !== "replace" && mode !== "append") {
      throw new ApiError("invalid_request", "mode 只接受 replace / append", 400);
    }
    let entries: MockShareEntry[] = [];
    if (format === "share") {
      entries = parseShareRows(content);
      if (entries.length === 0) {
        throw new ApiError("invalid_request", "无法解析导入内容：分享清单为空或没有有效的 packageId", 400);
      }
    } else {
      const sectionPattern =
        format === "modsconfig"
          ? /<activeMods>([\s\S]*?)<\/activeMods>/
          : /<modIds>([\s\S]*?)<\/modIds>/;
      const section = sectionPattern.exec(content)?.[1] ?? "";
      const pattern = /<li>\s*([^<]+?)\s*<\/li>/g;
      for (const match of section.matchAll(pattern)) {
        const value = match[1];
        if (value) {
          entries.push({ package_id: value, name: null, published_file_id: null });
        }
      }
    }
    const previous = [...activeOrder];
    const next = mode === "append" ? [...previous] : [];
    const appended: string[] = [];
    const alreadyActive: string[] = [];
    const missing: string[] = [];
    const missingItems: ModListImportMissingItem[] = [];
    const skipped: string[] = [];
    const missingSeen = new Set<string>();
    const skippedSeen = new Set<string>();
    for (const entry of entries) {
      const raw = entry.package_id;
      const lower = raw.toLowerCase();
      const isSteam = lower.includes("_steam");
      const target = lower.replaceAll("_steam", "");
      const candidates = mods.filter((mod) => {
        const id = mod.package_id.toLowerCase();
        return id === lower || (isSteam && id === target);
      });
      if (candidates.length === 0) {
        if (missingSeen.has(lower)) continue;
        if (skippedSeen.has(target)) continue;
        missingSeen.add(lower);
        missing.push(raw);
        missingItems.push({
          package_id: raw,
          name: entry.name,
          published_file_id: entry.published_file_id,
        });
        continue;
      }
      const valid = candidates.find((mod) => mod.valid);
      if (!valid) {
        if (!skippedSeen.has(lower)) {
          skippedSeen.add(lower);
          skipped.push(raw);
        }
        continue;
      }
      if (mode === "append") {
        if (previous.includes(valid.id)) {
          if (!alreadyActive.includes(valid.id)) alreadyActive.push(valid.id);
        } else if (!next.includes(valid.id)) {
          next.push(valid.id);
          appended.push(valid.id);
        }
      } else if (!next.includes(valid.id)) {
        next.push(valid.id);
      }
    }
    activeOrder = next;
    return {
      active: next,
      inactive: mods.filter((mod) => !next.includes(mod.id)).map((mod) => mod.id),
      missing,
      skipped,
      changed:
        next.length !== previous.length || next.some((id, index) => id !== previous[index]),
      mode,
      appended,
      already_active: alreadyActive,
      missing_items: missingItems,
    };
  }

  function mockOfficialMod(mod: ModSummary): boolean {
    return (
      mod.source === "expansion" ||
      mod.package_id.toLowerCase().startsWith("ludeon.rimworld")
    );
  }

  function mockModRef(mod: ModSummary): BisectModRef {
    return { id: mod.id, name: mod.name, package_id: mod.package_id || null };
  }

  function loadHistoryRef(packageId: string): LoadHistoryModRef {
    const installed = mods.find(
      (mod) => mod.package_id.toLowerCase() === packageId.toLowerCase(),
    );
    return {
      id: packageId,
      name: installed?.name ?? packageId,
      package_id: packageId,
    };
  }

  function packageKeyMap(ids: readonly string[]): Map<string, string> {
    const map = new Map<string, string>();
    for (const raw of ids) {
      const trimmed = raw.trim();
      if (!trimmed) continue;
      const key = trimmed.toLowerCase();
      if (!map.has(key)) map.set(key, trimmed);
    }
    return map;
  }

  function buildMockLoadHistory(limit: number): LoadHistoryResponse {
    const all = [...loadHistoryRows].sort((left, right) => left.id - right.id);
    const total = all.length;
    const bounded = Math.min(Math.max(Math.trunc(limit), 1), 200);
    const start = Math.max(0, total - bounded);
    const entries: LoadHistoryEntry[] = [];
    for (let index = start; index < total; index += 1) {
      const current = all[index]!;
      let added: LoadHistoryModRef[] = [];
      let removed: LoadHistoryModRef[] = [];
      if (index > 0) {
        const previous = all[index - 1]!;
        const prev = packageKeyMap(previous.mod_ids);
        const cur = packageKeyMap(current.mod_ids);
        const addedIds = [...cur.entries()]
          .filter(([key]) => !prev.has(key))
          .map(([, id]) => id)
          .sort((left, right) => left.localeCompare(right));
        const removedIds = [...prev.entries()]
          .filter(([key]) => !cur.has(key))
          .map(([, id]) => id)
          .sort((left, right) => left.localeCompare(right));
        added = addedIds.slice(0, 20).map(loadHistoryRef);
        removed = removedIds.slice(0, 20).map(loadHistoryRef);
        entries.push({
          id: current.id,
          captured_at: current.captured_at,
          duration_ms: current.duration_ms,
          mod_count: current.mod_ids.length,
          added_count: addedIds.length,
          removed_count: removedIds.length,
          added,
          removed,
        });
      } else {
        entries.push({
          id: current.id,
          captured_at: current.captured_at,
          duration_ms: current.duration_ms,
          mod_count: current.mod_ids.length,
          added_count: 0,
          removed_count: 0,
          added: [],
          removed: [],
        });
      }
    }
    const samples = new Map<string, { packageId: string; values: number[] }>();
    for (let index = 1; index < all.length; index += 1) {
      const previous = all[index - 1]!;
      const current = all[index]!;
      const prev = packageKeyMap(previous.mod_ids);
      const cur = packageKeyMap(current.mod_ids);
      const addedIds = [...cur.entries()].filter(([key]) => !prev.has(key));
      const removedIds = [...prev.keys()].filter((key) => !cur.has(key));
      if (addedIds.length !== 1 || removedIds.length !== 0) continue;
      const [, packageId] = addedIds[0]!;
      if (packageId.toLowerCase().startsWith("ludeon.rimworld")) continue;
      const key = packageId.toLowerCase();
      const bucket = samples.get(key) ?? { packageId, values: [] };
      bucket.values.push(current.duration_ms - previous.duration_ms);
      samples.set(key, bucket);
    }
    const mod_estimates: LoadModEstimate[] = [...samples.values()]
      .map(({ packageId, values }) => {
        const sorted = [...values].sort((left, right) => left - right);
        const middle = Math.floor(sorted.length / 2);
        const median =
          sorted.length % 2 === 1
            ? sorted[middle]!
            : Math.round((sorted[middle - 1]! + sorted[middle]!) / 2);
        const installed = mods.find(
          (mod) => mod.package_id.toLowerCase() === packageId.toLowerCase(),
        );
        return {
          package_id: packageId,
          name: installed?.name ?? packageId,
          installed: Boolean(installed),
          sample_count: values.length,
          median_delta_ms: median,
        };
      })
      .sort(
        (left, right) =>
          right.median_delta_ms - left.median_delta_ms ||
          left.package_id.localeCompare(right.package_id),
      )
      .slice(0, 10);
    return { available: true, total, entries, mod_estimates };
  }

  function restoreMockActive(): void {
    if (bisectOriginalActive) {
      activeOrder = [...bisectOriginalActive];
    }
    bisectSession = null;
    bisectOriginalActive = null;
  }

  const api: ApiClient = {
    async health() {
      await wait(DELAY_MS / 3);
      return { status: "ok", version: "0.1.0-demo" };
    },

    async bootstrap() {
      await wait(DELAY_MS);
      return bootstrap();
    },

    async getSettingsHealth() {
      await wait(DELAY_MS / 3);
      return clone(settingsHealth());
    },

    async migrateData(mode: MigrationMode) {
      await wait(DELAY_MS * 4);
      if (mode !== "full" && mode !== "config") {
        throw new ApiError("invalid_request", "mode 只能是 full 或 config", 400);
      }
      if (!migrationRequired) {
        throw new ApiError("conflict", "当前数据目录已就绪，无需迁移", 409);
      }
      migrationRequired = false;
      const report: MigrationReport = {
        schema_version: 1,
        migrated_at: new Date().toISOString().replace(/\.\d{3}Z$/, "Z"),
        source_root: legacyRoot,
        target_root: dataRoot,
        mode,
        files: mode === "full" ? legacyStats.files : 2,
        bytes: mode === "full" ? legacyStats.bytes : 4096,
        rewritten: [
          {
            field: "current_instance_path",
            from: `${legacyRoot}/instances/Demo`,
            to: `${dataRoot}/instances/${currentInstance}`,
          },
        ],
        warnings: [],
      };
      return report;
    },

    async initializeData() {
      await wait(DELAY_MS * 2);
      if (!migrationRequired) {
        throw new ApiError("conflict", "当前数据目录已就绪，无需初始化", 409);
      }
      migrationRequired = false;
      return { initialized: true };
    },

    async listMods(query, signal) {
      await wait(DELAY_MS, signal);
      const base = query.list === "active" ? activeMods() : inactiveMods();
      const ordered = filterAndSort(base, query, query.list === "active" ? activeOrder : undefined);
      return {
        total: ordered.length,
        offset: query.offset,
        limit: query.limit,
        items: ordered.slice(query.offset, query.offset + query.limit),
        ...(query.list === "active"
          ? {
              save_comparison: {
                has_save: true,
                differs: true,
                missing_in_active: 2,
                extra_in_active: 1,
                order_changed: true,
                save_mod_count: Math.max(activeOrder.length - 1, 0),
                active_mod_count: activeOrder.length,
              },
            }
          : {}),
      };
    },

    async getModDividers() {
      await wait(DELAY_MS / 3);
      return { items: dividers.map((item) => ({ ...item })) };
    },

    async putModDividers(payload) {
      await wait(DELAY_MS / 3);
      const next = normalizeDividers(payload.items);
      dividers = next.items;
      return { items: dividers.map((item) => ({ ...item })) };
    },

    async listGroups() {
      await wait(DELAY_MS / 3);
      return { items: groupItems() };
    },

    async createGroup(body) {
      await wait(DELAY_MS / 3);
      const name = body.name.trim();
      if (!name) throw new ApiError("invalid_request", "name 不能为空", 400);
      if (name.length > 40) throw new ApiError("invalid_request", "name 不能超过 40 个字符", 400);
      if (groups.some((group) => group.name === name)) {
        throw new ApiError("invalid_request", `分组名称已存在：${name}`, 400);
      }
      if (body.color !== undefined && body.color !== null && !isValidHexColor(body.color)) {
        throw new ApiError("invalid_request", "color 必须是 #rrggbb 或 null", 400);
      }
      const sort_order = groups.reduce((max, group) => Math.max(max, group.sort_order + 1), 0);
      const created: MockGroup = {
        id: nextGroupId,
        name,
        color: body.color ?? null,
        sort_order,
      };
      nextGroupId += 1;
      groups = [...groups, created];
      return { ...created, count: 0 };
    },

    async updateGroup(id, patch) {
      await wait(DELAY_MS / 3);
      const group = groups.find((item) => item.id === id);
      if (!group) throw new ApiError("not_found", `没有 id = ${id} 的分组`, 404);
      if (patch.name === undefined && patch.color === undefined) {
        throw new ApiError("invalid_request", "至少提供 name 或 color 之一", 400);
      }
      if (patch.name !== undefined) {
        const name = patch.name.trim();
        if (!name) throw new ApiError("invalid_request", "name 不能为空", 400);
        if (name.length > 40) throw new ApiError("invalid_request", "name 不能超过 40 个字符", 400);
        if (groups.some((item) => item.id !== id && item.name === name)) {
          throw new ApiError("invalid_request", `分组名称已存在：${name}`, 400);
        }
        group.name = name;
      }
      if (patch.color !== undefined) {
        if (patch.color !== null && !isValidHexColor(patch.color)) {
          throw new ApiError("invalid_request", "color 必须是 #rrggbb 或 null", 400);
        }
        group.color = patch.color;
      }
      return groupItems().find((item) => item.id === id)!;
    },

    async deleteGroup(id) {
      await wait(DELAY_MS / 3);
      if (!groups.some((group) => group.id === id)) {
        throw new ApiError("not_found", `没有 id = ${id} 的分组`, 404);
      }
      groups = groups.filter((group) => group.id !== id);
      for (const mod of mods) {
        if (mod.group_id === id) mod.group_id = null;
      }
      return { deleted: true };
    },

    async reorderGroups(ids) {
      await wait(DELAY_MS / 3);
      if (new Set(ids).size !== ids.length) {
        throw new ApiError("invalid_request", "ids 含重复分组", 400);
      }
      for (const id of ids) {
        if (!groups.some((group) => group.id === id)) {
          throw new ApiError("not_found", `没有 id = ${id} 的分组`, 404);
        }
      }
      const ordered: MockGroup[] = [];
      for (const id of ids) {
        const group = groups.find((item) => item.id === id);
        if (group) ordered.push(group);
      }
      for (const group of [...groups].sort((a, b) => a.sort_order - b.sort_order || a.id - b.id)) {
        if (!ordered.includes(group)) ordered.push(group);
      }
      ordered.forEach((group, index) => {
        group.sort_order = index;
      });
      groups = ordered;
      return { items: groupItems() };
    },

    async setModGroup(ids, groupId) {
      await wait(DELAY_MS / 3);
      const unique = resolveTargets(ids, true);
      if (groupId !== null && !groups.some((group) => group.id === groupId)) {
        throw new ApiError("not_found", `没有 id = ${groupId} 的分组`, 404);
      }
      for (const id of unique) {
        const mod = byId.get(id);
        if (mod) mod.group_id = groupId;
      }
      return { updated: unique.length };
    },

    async getModLinks() {
      await wait(DELAY_MS / 3);
      return linkItems();
    },

    async linkMods(ids) {
      await wait(DELAY_MS / 3);
      const unique = resolveTargets(ids, true);
      if (unique.length < 2) {
        throw new ApiError("invalid_request", "联动至少需要 2 个不同的模组", 400);
      }
      const targets = unique.map((id) => byId.get(id)!);
      const existing = targets
        .map((mod) => mod.link_id)
        .filter((value): value is number => value !== null);
      let linkId: number;
      if (existing.length > 0) {
        linkId = Math.min(...existing);
      } else {
        linkId = mods.reduce((max, mod) => Math.max(max, mod.link_id ?? 0), 0) + 1;
      }
      for (const mod of targets) mod.link_id = linkId;
      cleanupLinks();
      return linkItems();
    },

    async unlinkMods(ids) {
      await wait(DELAY_MS / 3);
      const unique = resolveTargets(ids, false);
      for (const id of unique) {
        const mod = byId.get(id);
        if (mod) mod.link_id = null;
      }
      cleanupLinks();
      return linkItems();
    },

    async listTags() {
      await wait(DELAY_MS / 3);
      const counts = new Map<string, number>();
      for (const mod of mods) {
        for (const tag of mod.tags) counts.set(tag, (counts.get(tag) ?? 0) + 1);
      }
      return {
        items: [...counts.entries()]
          .sort(([left], [right]) => left.localeCompare(right))
          .map(([tag, count]) => ({ tag, count })),
      };
    },

    async renameTag(from, to) {
      await wait(DELAY_MS / 3);
      const fromTag = normalizedTag(from);
      const toTag = normalizedTag(to);
      if (fromTag === toTag) return { renamed: 0 };
      const exists = mods.some((mod) => mod.tags.includes(fromTag));
      if (!exists) return { renamed: 0 };
      let renamed = 0;
      for (const mod of mods) {
        if (!mod.tags.includes(fromTag)) continue;
        renamed += 1;
        const next = new Set(mod.tags.map((tag) => (tag === fromTag ? toTag : tag)));
        mod.tags = [...next].sort();
      }
      return { renamed };
    },

    async deleteTag(tag) {
      await wait(DELAY_MS / 3);
      const target = normalizedTag(tag);
      let deleted = 0;
      for (const mod of mods) {
        if (!mod.tags.includes(target)) continue;
        deleted += 1;
        mod.tags = mod.tags.filter((item) => item !== target);
      }
      return { deleted };
    },

    async getMod(id) {
      await wait(DELAY_MS / 2);
      const detail: ModDetail | null = fixture.detail(id);
      if (!detail) throw new Error(`unknown mod ${id}`);
      const current = byId.get(id);
      return {
        ...detail,
        active: activeOrder.includes(id),
        todds_converted: current?.todds_converted ?? detail.todds_converted,
        todds_converted_at: current?.todds_converted_at ?? detail.todds_converted_at,
        todds_converted_source: current?.todds_converted_source ?? detail.todds_converted_source,
        group_id: current?.group_id ?? null,
        link_id: current?.link_id ?? null,
      };
    },

    async getModDiagnostics() {
      await wait(DELAY_MS / 2);
      const report = await api.checkMods();
      const response: ModDiagnosticsResponse = {
        items: diagnosticItemsFromReport(report),
      };
      return response;
    },

    async getModRelations(id) {
      await wait(DELAY_MS / 2);
      const selected = byId.get(id);
      if (!selected) throw new ApiError("not_found", "模组不存在", 404);
      const byPackage = new Map<string, ModSummary>();
      for (const mod of mods) {
        const key = mod.package_id.toLowerCase();
        if (key && !byPackage.has(key)) byPackage.set(key, mod);
      }
      const dependencies = new Set<string>();
      for (const dep of fixture.detail(id)?.dependencies ?? []) {
        const target = dep.id ? byId.get(dep.id) : byPackage.get(dep.package_id.toLowerCase());
        if (target && target.id !== id) dependencies.add(target.id);
      }
      const dependents = new Set<string>();
      const selectedPackage = selected.package_id.toLowerCase();
      for (const mod of mods.slice(0, 800)) {
        if (mod.id === id) continue;
        const candidate = fixture.detail(mod.id);
        if (!candidate) continue;
        const hit = candidate.dependencies.some(
          (dep) =>
            dep.id === id ||
            dep.package_id.toLowerCase() === selectedPackage ||
            (dep.id !== null && dep.id === id),
        );
        if (hit) dependents.add(mod.id);
      }
      const linked =
        selected.link_id === null
          ? []
          : mods
              .filter((mod) => mod.id !== id && mod.link_id === selected.link_id)
              .map((mod) => mod.id);
      const translations: string[] = [];
      if (selected.source !== "expansion") {
        const cue = /汉化|翻译|翻譯|translation|translate|localization|localisation|language ?pack|简中|简体/i;
        const cueMatch = mods.find(
          (mod) =>
            mod.id !== id &&
            mod.valid &&
            mod.source !== "expansion" &&
            (cue.test(mod.name) || cue.test(mod.package_id)),
        );
        const firstWord = selected.name.split(/\s+/)[0]?.toLowerCase() ?? "";
        const demoMatch =
          firstWord.length >= 2
            ? mods.find(
                (mod) =>
                  mod.id !== id &&
                  mod.valid &&
                  mod.source !== "expansion" &&
                  mod.name.toLowerCase().includes(firstWord) &&
                  !mod.name.startsWith(selected.name),
              )
            : undefined;
        const translation = cueMatch ?? demoMatch;
        if (translation) translations.push(translation.id);
      }
      const relations: ModRelations = {
        id,
        dependencies: [...dependencies].sort(),
        dependents: [...dependents].sort(),
        linked: [...new Set(linked)].sort(),
        translations: [...new Set(translations)].sort(),
      };
      return relations;
    },

    async patchModAux(id, patch) {
      await wait(DELAY_MS / 2);
      const detail = fixture.detail(id);
      const summary = byId.get(id);
      if (!detail || !summary) throw new ApiError("not_found", `unknown mod ${id}`, 404);
      if (patch.color !== undefined) {
        if (patch.color !== null && !isValidHexColor(patch.color)) {
          throw new ApiError("invalid_request", "color 只接受 #rrggbb 或 null", 400);
        }
        detail.color = patch.color;
        summary.color = patch.color;
      }
      if (patch.tags !== undefined) {
        const tags = normalizeTagList(patch.tags);
        detail.tags = tags;
        summary.tags = tags;
      }
      if (patch.notes !== undefined) detail.notes = patch.notes;
      if (patch.ignore_warnings !== undefined) detail.ignore_warnings = patch.ignore_warnings;
      return clone({
        ...detail,
        active: activeOrder.includes(id),
        group_id: summary.group_id,
        link_id: summary.link_id,
      });
    },

    async deleteMods(action, ids) {
      await wait(DELAY_MS);
      const unique = [...new Set(ids)];
      if (unique.length === 0) throw new ApiError("invalid_request", "ids 不能为空", 400);
      for (const id of unique) {
        if (!byId.has(id)) throw new ApiError("not_found", "模组不存在或已被删除", 404);
      }
      const steamAction = action === "delete_unsubscribe" || action === "delete_resubscribe";
      if (steamAction) {
        const hasPfid = unique.some((id) => {
          const source = byId.get(id)?.source;
          return source === "workshop" || source === "steamcmd";
        });
        if (!hasPfid) {
          throw new ApiError(
            "invalid_request",
            "所选模组都没有有效的 Workshop 编号，无法联动取消 / 重新订阅",
            400,
          );
        }
        if (!settings.steam_client_integration) {
          throw new ApiError("invalid_request", "需启用 Steam 客户端集成并保持 Steam 运行", 400);
        }
      }
      const deleted: string[] = [];
      const failed: ModDeleteResult["failed"] = [];
      const skipped: ModDeleteResult["skipped"] = [];
      let subscriptionTaskId: string | null = null;
      for (const id of unique) {
        const mod = byId.get(id);
        if (!mod) continue;
        if (mod.source === "expansion") {
          skipped.push({ id, reason: "official_expansion" });
          continue;
        }
        if (action !== "delete_keep_dds" && action !== "delete_dds_only") {
          const index = mods.indexOf(mod);
          if (index >= 0) mods.splice(index, 1);
          byId.delete(id);
          activeOrder = activeOrder.filter((value) => value !== id);
        } else {
          mod.todds_converted = false;
          mod.todds_converted_at = null;
          mod.todds_converted_source = null;
        }
        deleted.push(id);
      }
      cleanupLinks();
      if (steamAction && deleted.length > 0) {
        const task = demoTask(
          "steamworks",
          action === "delete_unsubscribe" ? "取消订阅模组" : "重新订阅模组",
        );
        subscriptionTaskId = task.task_id;
      }
      return {
        deleted,
        failed,
        skipped,
        subscription_task_id: subscriptionTaskId,
        warning: null,
      };
    },

    async setActive(active) {
      await wait(DELAY_MS);
      const known = active.filter((id) => byId.has(id));
      activeOrder = [...new Set(known)];
    },

    async startSort() {
      await wait(DELAY_MS * 2);
      const previous = [...activeOrder];
      activeOrder = [...activeOrder].sort((a, b) =>
        (byId.get(a)?.name ?? "").localeCompare(byId.get(b)?.name ?? ""),
      );
      const orderChanged =
        activeOrder.length !== previous.length ||
        activeOrder.some((id, index) => id !== previous[index]);
      return demoTask("sort", "Demo sort finished", {
        detail: {
          missing_dependencies: [],
          incompatibilities: [],
          invalid_mods: [],
          unknown_active_paths: 0,
          ignored_inferred_edges: 0,
          total: 0,
          order_changed: orderChanged,
        },
      });
    },

    async applySort() {
      await wait(DELAY_MS * 2);
      recordConfigBackup(activeOrder);
      const task: Task = {
        id: "demo-save",
        kind: "apply",
        status: "succeeded",
        progress: 100,
        message: "Demo write-back finished",
        started_at: Math.floor(Date.now() / 1000),
        finished_at: Math.floor(Date.now() / 1000),
      };
      tasks.unshift(task);
      return { task_id: task.id };
    },

    async listConfigBackups() {
      await wait(DELAY_MS / 3);
      const items = [...configBackups].sort(
        (left, right) =>
          right.created_at - left.created_at || right.id.localeCompare(left.id),
      );
      return { items };
    },

    async restoreConfigBackup(id) {
      await wait(DELAY_MS * 2);
      const backup = configBackups.find((item) => item.id === id);
      if (!backup) {
        throw new ApiError("not_found", `备份不存在：${id}`, 404);
      }
      const restored = configBackupOrders.get(id) ?? [];
      recordConfigBackup(activeOrder);
      activeOrder = restored.filter((modId) => byId.has(modId));
      const unmatched = restored.length - activeOrder.length;
      const task = demoTask(
        "restore",
        `已恢复 ${restored.length} 个 activeMods 条目（其中 ${unmatched} 个未匹配本实例已安装模组）`,
      );
      return task;
    },

    async getConfigBackupDiff(id) {
      await wait(DELAY_MS / 3);
      const backup = configBackups.find((item) => item.id === id);
      if (!backup) {
        throw new ApiError("not_found", `备份不存在：${id}`, 404);
      }
      const backupOrder = configBackupOrders.get(id) ?? [];
      const installedByPackage = new Map<string, ModSummary>();
      for (const mod of mods) {
        if (!mod.valid) continue;
        const key = mod.package_id.trim().toLowerCase();
        if (key && !installedByPackage.has(key)) installedByPackage.set(key, mod);
      }
      for (const mod of mods) {
        const key = mod.package_id.trim().toLowerCase();
        if (key && !installedByPackage.has(key)) installedByPackage.set(key, mod);
      }
      const backupEntries: Array<{ key: string; display: string }> = [];
      const backupKeys = new Set<string>();
      for (const modId of backupOrder) {
        const mod = byId.get(modId);
        const display = (mod?.package_id ?? modId).trim();
        const key = display.toLowerCase();
        if (!key || backupKeys.has(key)) continue;
        backupKeys.add(key);
        backupEntries.push({ key, display });
      }
      const currentEntries: Array<{ key: string; mod: ModSummary }> = [];
      const currentKeys = new Set<string>();
      for (const modId of activeOrder) {
        const mod = byId.get(modId);
        if (!mod) continue;
        const key = mod.package_id.trim().toLowerCase();
        if (!key || currentKeys.has(key)) continue;
        currentKeys.add(key);
        currentEntries.push({ key, mod });
      }
      const itemForBackup = (entry: { key: string; display: string }) => {
        const installed = installedByPackage.get(entry.key);
        if (installed) {
          return {
            id: installed.id,
            package_id: installed.package_id,
            name: installed.name,
            installed: true,
          };
        }
        return { id: null, package_id: entry.display, name: entry.display, installed: false };
      };
      const addedAll = backupEntries
        .filter((entry) => !currentKeys.has(entry.key))
        .map(itemForBackup);
      const removedAll = currentEntries
        .filter((entry) => !backupKeys.has(entry.key))
        .map(({ mod }) => ({
          id: mod.id,
          package_id: mod.package_id,
          name: mod.name,
          installed: true,
        }));
      const commonBackup = backupEntries.filter((entry) => currentKeys.has(entry.key));
      const currentCommon = currentEntries.filter((entry) => backupKeys.has(entry.key));
      const currentPos = new Map(currentCommon.map((entry, index) => [entry.key, index]));
      const movedAll = commonBackup
        .filter((entry, index) => currentPos.get(entry.key) !== index)
        .map(itemForBackup);
      return {
        id,
        added_count: addedAll.length,
        removed_count: removedAll.length,
        moved_count: movedAll.length,
        added: addedAll.slice(0, 50),
        removed: removedAll.slice(0, 50),
        moved: movedAll.slice(0, 50),
      } satisfies ConfigBackupDiff;
    },

    async checkMods() {
      await wait(DELAY_MS * 2);
      const active = activeMods();
      const inactive = inactiveMods();
      const activeIds = new Set(active.map((mod) => mod.id));
      const byPackage = new Map<string, ModSummary>();
      for (const mod of mods) {
        const key = mod.package_id.toLowerCase();
        if (key && !byPackage.has(key)) byPackage.set(key, mod);
      }
      const missing: CheckDependencyIssue[] = [];
      const seen = new Set<string>();
      for (const owner of active.slice(0, 24)) {
        const detail = fixture.detail(owner.id);
        if (!detail) continue;
        for (const dep of detail.dependencies) {
          const key = `${owner.id}|${dep.package_id.toLowerCase()}`;
          if (seen.has(key)) continue;
          seen.add(key);
          const resolved = dep.id
            ? byId.get(dep.id)
            : byPackage.get(dep.package_id.toLowerCase());
          if (resolved && activeIds.has(resolved.id)) continue;
          missing.push({
            owner_id: owner.id,
            owner_name: owner.name,
            owner_package_id: owner.package_id,
            owner_active: true,
            declared_package_id: dep.package_id,
            declared_name: dep.name || null,
            kind: resolved ? "not_active" : "not_installed",
            resolved_id: resolved?.id ?? null,
            resolved_name: resolved?.name ?? null,
            resolved_package_id: resolved?.package_id ?? null,
          });
          if (missing.length >= 10) break;
        }
        if (missing.length >= 10) break;
      }
      let inactiveMissing = 0;
      for (const owner of inactive.slice(0, 16)) {
        if (inactiveMissing >= 4) break;
        const detail = fixture.detail(owner.id);
        if (!detail) continue;
        for (const dep of detail.dependencies) {
          if (inactiveMissing >= 4) break;
          const key = `${owner.id}|${dep.package_id.toLowerCase()}`;
          if (seen.has(key)) continue;
          seen.add(key);
          const installed = dep.id
            ? byId.get(dep.id)
            : byPackage.get(dep.package_id.toLowerCase());
          if (installed) continue;
          missing.push({
            owner_id: owner.id,
            owner_name: owner.name,
            owner_package_id: owner.package_id,
            owner_active: false,
            declared_package_id: dep.package_id,
            declared_name: dep.name || null,
            kind: "not_installed",
            resolved_id: null,
            resolved_name: null,
            resolved_package_id: null,
          });
          inactiveMissing += 1;
        }
      }
      missing.sort((left, right) => {
        if (left.owner_active !== right.owner_active) return left.owner_active ? -1 : 1;
        return left.owner_name.localeCompare(right.owner_name);
      });

      const [firstActive, secondActive, thirdActive] = active;
      const incompatibilities =
        firstActive && secondActive
          ? [
              {
                left_id: firstActive.id,
                left_name: firstActive.name,
                left_package_id: firstActive.package_id,
                left_active: true,
                right_id: secondActive.id,
                right_name: secondActive.name,
                right_package_id: secondActive.package_id,
                right_active: true,
                both_active: true,
              },
            ]
          : [];
      const load_order_violations =
        secondActive && thirdActive
          ? [
              {
                owner_id: thirdActive.id,
                owner_name: thirdActive.name,
                owner_package_id: thirdActive.package_id,
                target_id: secondActive.id,
                target_name: secondActive.name,
                target_package_id: secondActive.package_id,
                kind: "load_after" as const,
              },
            ]
          : [];
      const invalid_mods = mods
        .filter((mod) => !mod.valid)
        .slice(0, 8)
        .map((mod) => ({
          id: mod.id,
          name: mod.name,
          package_id: mod.package_id || null,
          active: activeIds.has(mod.id),
          reason: mod.errors[0] ?? "missing.about",
        }));
      const duplicate_packages: CheckDuplicatePackageIssue[] = [];
      const grouped = new Map<string, ModSummary[]>();
      for (const mod of mods) {
        const key = mod.package_id.toLowerCase();
        if (!key) continue;
        grouped.set(key, [...(grouped.get(key) ?? []), mod]);
      }
      for (const group of grouped.values()) {
        if (group.length < 2 || duplicate_packages.length >= 4) continue;
        const [kept, ...rest] = group;
        if (!kept) continue;
        for (const duplicate of rest) {
          duplicate_packages.push({
            package_id: kept.package_id,
            kept_id: kept.id,
            kept_name: kept.name,
            kept_active: activeIds.has(kept.id),
            duplicate_id: duplicate.id,
            duplicate_name: duplicate.name,
            duplicate_active: activeIds.has(duplicate.id),
          });
        }
      }
      const cycles: CheckReport["cycles"] = [];
      const version_issues: CheckReport["version_issues"] = [];
      for (const mod of mods) {
        if (mod.warnings.includes("version_mismatch")) {
          version_issues.push({
            id: mod.id,
            name: mod.name,
            package_id: mod.package_id,
            active: activeIds.has(mod.id),
            code: "version_mismatch",
            supported_versions: mod.supported_versions,
          });
        }
        if (mod.warnings.includes("use_this_instead")) {
          const replacement = fixture.detail(mod.id)?.replacement;
          version_issues.push({
            id: mod.id,
            name: mod.name,
            package_id: mod.package_id,
            active: activeIds.has(mod.id),
            code: "use_this_instead",
            supported_versions: mod.supported_versions,
            ...(replacement ? { replacement } : {}),
          });
        }
      }
      version_issues.sort((left, right) => {
        if (left.active !== right.active) return left.active ? -1 : 1;
        return left.code.localeCompare(right.code) || left.package_id.localeCompare(right.package_id);
      });
      const config_issues: CheckReport["config_issues"] = [];
      if (firstActive) {
        config_issues.push({
          code: "duplicate_active_entry",
          severity: "warning",
          package_id: firstActive.package_id,
          count: 2,
        });
      }
      config_issues.push({ code: "path_missing", severity: "info", field: "workshop_folder" });
      config_issues.sort((left, right) => {
        const order = { error: 0, warning: 1, info: 2 } as const;
        return (
          order[left.severity] - order[right.severity] ||
          left.code.localeCompare(right.code) ||
          (left.package_id ?? "").localeCompare(right.package_id ?? "")
        );
      });
      const unknownActivePaths = 0;
      const error_count =
        missing.filter((item) => item.kind === "not_active" || item.owner_active).length +
        incompatibilities.filter((item) => item.both_active).length +
        invalid_mods.length +
        cycles.length;
      const warning_count =
        missing.filter((item) => item.kind !== "not_active" && !item.owner_active).length +
        incompatibilities.filter((item) => !item.both_active).length +
        load_order_violations.length +
        duplicate_packages.length +
        version_issues.length +
        unknownActivePaths +
        config_issues.filter((item) => item.severity === "warning").length;
      const info_count = config_issues.filter((item) => item.severity === "info").length;
      const total_issues = error_count + warning_count + info_count;
      return clone({
        active_mods: active.length,
        inactive_mods: inactive.length,
        total_issues,
        error_count,
        warning_count,
        info_count,
        game_version: "1.5",
        missing_dependencies: missing,
        incompatibilities,
        load_order_violations,
        invalid_mods,
        duplicate_packages,
        cycles,
        unknown_active_paths: unknownActivePaths,
        version_issues,
        config_issues,
      } satisfies CheckReport);
    },

    async checkFixPlan(request?: FixPlanRequest) {
      await wait(DELAY_MS * 2);
      const report = await api.checkMods();
      const enabledCategories = new Set<FixPlanCategory>(
        request?.categories ?? ["dependency", "duplicate", "load_order"],
      );
      const excludedKeys = new Set(request?.exclude ?? []);
      const activeSet = new Set(activeOrder);
      const byPackage = new Map<string, ModSummary>();
      for (const mod of mods) {
        const key = mod.package_id.toLowerCase();
        if (key && !byPackage.has(key)) byPackage.set(key, mod);
      }
      const resolveDep = (dep: { id?: string | null; package_id: string }): ModSummary | undefined =>
        dep.id ? byId.get(dep.id) : byPackage.get(dep.package_id.toLowerCase());
      const enabled = new Map<string, { mod: ModSummary; owner: ModSummary }>();
      const queue: ModSummary[] = [];
      if (enabledCategories.has("dependency")) {
        for (const issue of report.missing_dependencies) {
          if (issue.kind !== "not_active" || !issue.owner_active || !issue.resolved_id) continue;
          const target = byId.get(issue.resolved_id);
          const owner = byId.get(issue.owner_id);
          if (!target || !owner || activeSet.has(target.id) || enabled.has(target.id)) continue;
          if (excludedKeys.has(`enable:${target.package_id.trim().toLowerCase()}`)) continue;
          enabled.set(target.id, { mod: target, owner });
          queue.push(target);
        }
        while (queue.length > 0) {
          const current = queue.shift();
          if (!current) break;
          const detail = fixture.detail(current.id);
          if (!detail) continue;
          for (const dep of detail.dependencies) {
            const found = resolveDep(dep);
            if (!found || activeSet.has(found.id) || enabled.has(found.id)) continue;
            if (excludedKeys.has(`enable:${found.package_id.trim().toLowerCase()}`)) continue;
            enabled.set(found.id, { mod: found, owner: current });
            queue.push(found);
          }
        }
      }

      const disabled = new Map<string, ModSummary>();
      const replaced = new Map<string, { from: ModSummary; to: ModSummary }>();
      const replaceTargets = new Set<string>();
      if (enabledCategories.has("duplicate")) {
        for (const issue of report.duplicate_packages) {
          if (issue.package_id.toLowerCase().startsWith("ludeon.rimworld")) continue;
          if (!issue.duplicate_active) continue;
          const duplicate = byId.get(issue.duplicate_id);
          const kept = byId.get(issue.kept_id);
          if (!duplicate || !kept) continue;
          if (issue.kept_active) {
            if (!excludedKeys.has(`disable:${duplicate.id}`)) disabled.set(duplicate.id, duplicate);
          } else if (!excludedKeys.has(`replace:${duplicate.id}`)) {
            if (!replaceTargets.has(kept.id)) {
              replaceTargets.add(kept.id);
              replaced.set(duplicate.id, { from: duplicate, to: kept });
            } else if (!excludedKeys.has(`disable:${duplicate.id}`)) {
              disabled.set(duplicate.id, duplicate);
            }
          }
        }
      }

      const result: string[] = [];
      const seen = new Set<string>();
      for (const id of activeOrder) {
        if (disabled.has(id)) continue;
        const target = replaced.get(id)?.to.id ?? id;
        if (seen.has(target)) continue;
        seen.add(target);
        result.push(target);
      }
      const enabledList = [...enabled.values()].sort(
        (a, b) =>
          a.mod.package_id.localeCompare(b.mod.package_id) || a.mod.id.localeCompare(b.mod.id),
      );
      for (const { mod } of enabledList) {
        if (seen.has(mod.id)) continue;
        seen.add(mod.id);
        result.push(mod.id);
      }

      const actions: FixPlanAction[] = [];
      for (const { mod, owner } of enabledList) {
        actions.push({
          kind: "enable",
          id: mod.id,
          package_id: mod.package_id,
          name: mod.name,
          reason: "missing_dependency",
          owner_id: owner.id,
          owner_package_id: owner.package_id,
        });
      }
      for (const mod of [...disabled.values()].sort((a, b) =>
        a.package_id.localeCompare(b.package_id) || a.id.localeCompare(b.id),
      )) {
        actions.push({
          kind: "disable",
          id: mod.id,
          package_id: mod.package_id,
          name: mod.name,
          reason: "duplicate",
        });
      }
      for (const { from, to } of [...replaced.values()].sort((a, b) =>
        a.from.package_id.localeCompare(b.from.package_id) ||
        a.from.id.localeCompare(b.from.id),
      )) {
        actions.push({
          kind: "replace",
          from_id: from.id,
          to_id: to.id,
          package_id: from.package_id,
          name: from.name,
          reason: "duplicate_canonical",
        });
      }

      const after = clone(report);
      const resultSet = new Set(result);
      after.active_mods = result.length;
      after.inactive_mods = Math.max(0, mods.length - result.length);
      after.missing_dependencies = report.missing_dependencies.filter(
        (item) =>
          !(
            item.owner_active &&
            item.kind === "not_active" &&
            item.resolved_id &&
            resultSet.has(item.resolved_id)
          ),
      );
      after.duplicate_packages = report.duplicate_packages.map((item) => ({
        ...item,
        kept_active: resultSet.has(item.kept_id),
        duplicate_active: resultSet.has(item.duplicate_id),
      }));
      const fixed = enabled.size + disabled.size + replaced.size;
      after.total_issues = Math.max(0, report.total_issues - fixed);
      after.error_count = Math.min(report.error_count, after.total_issues);
      return clone({ active: result, actions, after });
    },

    async launchGame() {
      await wait(DELAY_MS * 2);
      const task = demoTask(
        "launch",
        settings.launch_via_steam_protocol
          ? "Demo launch sent via Steam protocol"
          : "Demo launch sent directly",
      );
      const stored = tasks.find((item) => item.id === task.task_id);
      if (stored) {
        stored.detail = {
          via_protocol: settings.launch_via_steam_protocol,
          backup: { status: "disabled" },
          todds: { status: "disabled" },
        };
      }
      return task;
    },

    async importModList(format, content, mode) {
      return runImportList(format, content, mode);
    },

    async importModListUpload(format, content, mode) {
      return runImportList(format, await content.text(), mode);
    },

    async exportModList(format: ModListExportFormat = "modsconfig") {
      await wait(DELAY_MS / 2);
      if (format !== "modsconfig" && format !== "share") {
        throw new ApiError("invalid_request", "format 只接受 modsconfig / share", 400);
      }
      if (format === "share") {
        const lines = activeMods().map((mod) => {
          const name = mod.name.replace(/\\/g, "\\\\").replace(/\|/g, "\\|").replace(/[\r\n]/g, " ");
          return `- ${name || mod.package_id} | ${mod.package_id} | -`;
        });
        return { content: `# riman-share-list v1\n${lines.length ? `${lines.join("\n")}\n` : ""}` };
      }
      const lis = activeMods()
        .map((mod) => `    <li>${mod.package_id}</li>`)
        .join("\n");
      return {
        content: `<?xml version="1.0" encoding="utf-8"?>\n<ModsConfigData>\n  <version>1.5</version>\n  <activeMods>\n${lis}\n  </activeMods>\n  <knownExpansions />\n</ModsConfigData>\n`,
      };
    },

    async listSaves() {
      await wait(DELAY_MS / 2);
      return { available: true, items: mockSaveRecords.map(mockSaveListItem) };
    },

    async getSaveDetail(id) {
      await wait(DELAY_MS / 2);
      const record = mockSaveRecords.find((item) => item.id === id);
      if (!record) throw new ApiError("not_found", "存档不存在", 404);
      return mockSaveDetail(record);
    },

    async getSettings() {
      await wait(DELAY_MS / 3);
      return { ...settings };
    },

    async patchSettings(patch) {
      await wait(DELAY_MS / 3);
      const { steam_apikey: _apiKey, ...summary } = patch;
      void _apiKey;
      settings = { ...settings, ...summary };
      availabilitySnapshot = null;
      return { ...settings };
    },

    async getInstance() {
      await wait(DELAY_MS / 3);
      return { ...instancePaths, name: currentInstance };
    },

    async listInstances() {
      await wait(DELAY_MS / 4);
      return {
        current: currentInstance,
        items: instanceNames.map((name) => ({ name, current: name === currentInstance })),
      };
    },

    async switchInstance(name) {
      await wait(DELAY_MS / 2);
      if (!instanceNames.includes(name)) {
        throw new ApiError("not_found", `没有名为 ${name} 的实例`, 404);
      }
      currentInstance = name;
      instancePaths = { ...instancePaths, name };
      availabilitySnapshot = null;
      return {
        current: currentInstance,
        items: instanceNames.map((item) => ({ name: item, current: item === currentInstance })),
      };
    },

    async createInstance(request) {
      await wait(DELAY_MS);
      const name = request.name.trim();
      if (!name || name.length > 64) {
        throw new ApiError("invalid_request", "实例名不能为空且不能超过 64 个字符", 400);
      }
      if (name.toLowerCase() === "default") {
        throw new ApiError("invalid_request", "Default 为保留实例名", 400);
      }
      if (instanceNames.includes(name)) {
        throw new ApiError("conflict", "实例名已存在", 409);
      }
      const source = request.clone_from?.trim();
      if (source && !instanceNames.includes(source)) {
        throw new ApiError("not_found", `没有名为 ${source} 的实例`, 404);
      }
      instanceNames = [...instanceNames, name];
      const action = source ? "clone" : "create";
      const detail: InstanceTaskSuccessDetail = { action, name };
      return demoTask("instance", source ? `已克隆实例 ${name}` : `已创建实例 ${name}`, {
        detail,
      });
    },

    async backupInstance(name) {
      await wait(DELAY_MS);
      if (!instanceNames.includes(name)) {
        throw new ApiError("not_found", `没有名为 ${name} 的实例`, 404);
      }
      instanceBackupSeq += 1;
      const file = `${name}-20261217-0000${instanceBackupSeq}.zip`;
      instanceBackups.unshift({ file, source: name });
      const detail: InstanceTaskSuccessDetail = { action: "backup", name, file };
      return demoTask("instance", `已备份实例 ${name}`, { detail });
    },

    async restoreInstance(request) {
      await wait(DELAY_MS);
      const archive = instanceBackups.find((item) => item.file === request.archive.trim());
      if (!archive) {
        throw new ApiError("invalid_request", "归档文件不存在", 400);
      }
      const target = (request.name ?? archive.source).trim();
      if (!target || target.toLowerCase() === "default") {
        throw new ApiError("invalid_request", "实例名不合法", 400);
      }
      const exists = instanceNames.includes(target);
      if (exists && !request.overwrite) {
        throw new ApiError("conflict", "目标实例已存在；覆盖恢复需要 overwrite=true", 409);
      }
      if (exists && currentInstance === target) {
        throw new ApiError("conflict", "当前实例不能覆盖恢复，请先切换实例", 409);
      }
      if (!exists) instanceNames = [...instanceNames, target];
      const detail: InstanceTaskSuccessDetail = { action: "restore", name: target, cleared_paths: 0 };
      return demoTask("instance", `已恢复实例 ${target}`, { detail });
    },

    async deleteInstance(name) {
      await wait(DELAY_MS);
      if (name.toLowerCase() === "default") {
        throw new ApiError("invalid_request", "Default 为保留实例名", 400);
      }
      if (!instanceNames.includes(name)) {
        throw new ApiError("not_found", `没有名为 ${name} 的实例`, 404);
      }
      if (currentInstance === name) {
        throw new ApiError("conflict", "当前实例不能删除，请先切换实例", 409);
      }
      instanceNames = instanceNames.filter((item) => item !== name);
      const detail: InstanceTaskSuccessDetail = { action: "delete", name };
      return demoTask("instance", `已删除实例 ${name}`, { detail });
    },

    async patchInstancePaths(patch) {
      await wait(DELAY_MS / 3);
      instancePaths = { ...instancePaths, ...patch };
      availabilitySnapshot = null;
      return { ...instancePaths };
    },

    async detectInstancePaths() {
      await wait(DELAY_MS / 3);
      return { ...detectedPaths };
    },

    async getSettingsAvailability() {
      await wait(DELAY_MS / 4);
      return clone(availabilitySnapshot ?? unknownAvailability());
    },

    async checkSettingsAvailability() {
      await wait(DELAY_MS * 2);
      availabilitySnapshot = buildMockAvailability(Math.floor(Date.now() / 1000));
      return clone(availabilitySnapshot);
    },

    async listTasks() {
      await wait(DELAY_MS / 3);
      return { items: [...tasks] };
    },

    async cancelTask(id) {
      await wait(DELAY_MS / 3);
      const task = tasks.find((item) => item.id === id);
      if (task) task.status = "cancelled";
    },

    async getRules(source) {
      await wait(DELAY_MS);
      return clone(rules[source]);
    },

    async putRules(source, document) {
      await wait(DELAY_MS * 2);
      const next = clone(document);
      next.timestamp = Math.floor(Date.now() / 1000);
      rules[source] = next;
      return clone(next);
    },

    async updateDb(key: DbKey) {
      await wait(DELAY_MS * 8);
      const db = dbs.find((item) => item.key === key);
      if (!db) throw new Error(`unknown db ${key}`);
      db.version += 1;
      db.entries += 17;
      db.updated_at = Math.floor(Date.now() / 1000);
      const task: Task = {
        id: `demo-db-${key}`,
        kind: "db",
        status: "succeeded",
        progress: 100,
        message: `Demo ${key} rebuild finished`,
        started_at: Math.floor(Date.now() / 1000),
        finished_at: Math.floor(Date.now() / 1000),
      };
      tasks.unshift(task);
      return { task_id: task.id };
    },

    async buildDb(request: DbBuildRequest = {}) {
      await wait(DELAY_MS * 6);
      const db = steamDb();
      const now = Math.floor(Date.now() / 1000);
      db.backups.unshift(`steamDB-${now}.json`);
      if (db.backups.length > 50) db.backups.length = 50;
      steamDatabase = request.update_existing
        ? (mergeObjects(steamDatabase, rebuiltSteamDatabase()) as Record<string, MockDbEntry>)
        : rebuiltSteamDatabase();
      db.version += 1;
      db.entries = Object.keys(steamDatabase).length;
      db.updated_at = now;
      const message = request.update_existing
        ? `Steam 库已更新：${db.entries} 条`
        : `Steam 库已构建：${db.entries} 条`;
      const task: Task = {
        id: `demo-db-build-${tasks.length + 1}`,
        kind: "db",
        status: "succeeded",
        progress: 100,
        message,
        started_at: now,
        finished_at: now,
      };
      tasks.unshift(task);
      return { task_id: task.id };
    },

    async compareDb(a: DbFileRef, b: DbFileRef): Promise<DbCompareResponse> {
      await wait(DELAY_MS * 2);
      const left = resolveDbRef(a);
      const right = resolveDbRef(b);
      const discrepancies: DbCompareDiscrepancy[] = [];
      for (const modId of Object.keys(right).sort()) {
        const entryA = left[modId];
        const entryB = right[modId];
        if (!entryA || !entryB || entryA.unpublished === true) continue;
        const depsA = dependencyIds(entryA);
        const depsB = dependencyIds(entryB);
        if (depsA.length === 0) continue;
        const sortedA = [...depsA].sort();
        const sortedB = [...depsB].sort();
        if (sortedA.join(",") === sortedB.join(",")) continue;
        discrepancies.push({
          mod_id: modId,
          name: String(entryB.steamName ?? entryB.packageId ?? "Unknown"),
          deps_a: sortedA,
          deps_b: sortedB,
        });
      }
      return {
        total_a: Object.keys(left).length,
        total_b: Object.keys(right).length,
        discrepancies,
      };
    },

    async mergeDb(base: DbFileRef, source: DbFileRef): Promise<DbMergeResponse> {
      await wait(DELAY_MS * 3);
      const merged = mergeObjects(resolveDbRef(base), resolveDbRef(source)) as Record<
        string,
        MockDbEntry
      >;
      const db = steamDb();
      const now = Math.floor(Date.now() / 1000);
      db.backups.unshift(`steamDB-${now}.json`);
      if (db.backups.length > 50) db.backups.length = 50;
      steamDatabase = merged;
      db.version += 1;
      db.entries = Object.keys(merged).length;
      db.updated_at = now;
      return {
        entries: db.entries,
        message: `Steam 库已合并：${db.entries} 条`,
      };
    },

    async getPlayerLog(tail = 5000) {
      await wait(DELAY_MS);
      const keep = Math.min(Math.max(tail, 100), playerLog.lines.length);
      const lines = playerLog.lines.slice(-keep);
      return { ...playerLog, lines, stats: computeLogStats(lines) };
    },

    async getCrashReport(): Promise<CrashReport> {
      await wait(DELAY_MS);
      const errorLines = playerLog.lines.filter(
        (line) => line.level === "error" || line.level === "exception",
      );
      if (!playerLog.available) {
        return {
          available: false,
          status: "unavailable",
          size: 0,
          modified_at: null,
          truncated: false,
          scanned_bytes: 0,
          error_lines: 0,
          candidates: [],
          recent_changes: {
            backup_available: false,
            backup_id: null,
            backup_created_at: null,
            added_count: 0,
            removed_count: 0,
            added: [],
            removed: [],
          },
          latest_save: emptyLatestSave,
        };
      }
      const candidates: CrashReport["candidates"] = [];
      for (const mod of mods) {
        const needles = [mod.package_id, mod.name]
          .map((value) => value.trim().toLowerCase())
          .filter((value) => value.length >= 3);
        const evidence = errorLines
          .filter((line) => {
            const lowered = line.text.toLowerCase();
            return needles.some((needle) => lowered.includes(needle));
          })
          .slice(0, 3)
          .map((line) => ({ line: line.number, text: scrubPaths(line.text) }));
        if (evidence.length > 0) {
          candidates.push({
            id: mod.id,
            package_id: mod.package_id,
            name: mod.name,
            score: 5,
            confidence: "high",
            evidence,
          });
        }
      }
      candidates.sort((left, right) => right.score - left.score || left.package_id.localeCompare(right.package_id));
      const status = errorLines.length === 0 ? "no_errors" : candidates.length === 0 ? "unattributed" : "ok";
      return {
        available: true,
        status,
        size: playerLog.size,
        modified_at: playerLog.modified_at,
        truncated: false,
        scanned_bytes: playerLog.size,
        error_lines: errorLines.length,
        candidates: candidates.slice(0, 10),
        recent_changes: {
          backup_available: false,
          backup_id: null,
          backup_created_at: null,
          added_count: 0,
          removed_count: 0,
          added: [],
          removed: [],
        },
        latest_save: mockLatestSave(),
      };
    },

    async getAcfLog(): Promise<AcfLogReport> {
      await wait(DELAY_MS);
      const workshopMods = mods.filter((mod) => mod.source === "workshop");
      const items: AcfEntry[] = workshopMods.slice(0, 12).map((mod, index) => ({
        pfid: String(2_400_000_000 + index),
        sources: index % 3 === 0 ? ["steamcmd", "steam"] : ["steam"],
        name: mod.name,
        authors: mod.authors,
        package_id: mod.package_id,
        mod_id: mod.id,
        folder_token: mod.id,
        active: activeOrder.includes(mod.id),
        valid: mod.valid,
        time_updated: mod.updated_at,
        size: 1024 * (128 + index * 37),
        manifest_id: `mock-manifest-${index}`,
        workshop_url: `https://steamcommunity.com/sharedfiles/filedetails/?id=${2_400_000_000 + index}`,
      }));
      items.push({
        pfid: "2999999999",
        sources: ["steamcmd"],
        name: null,
        authors: [],
        package_id: null,
        mod_id: null,
        folder_token: null,
        active: false,
        valid: false,
        time_updated: 1_760_000_000,
        size: 4096,
        manifest_id: null,
        workshop_url: "https://steamcommunity.com/sharedfiles/filedetails/?id=2999999999",
      });
      return {
        items,
        sources: [
          { key: "steamcmd", available: true, count: 5, error: null },
          { key: "steam", available: true, count: 9, error: null },
        ],
      };
    },

    async searchFiles(options: FileSearchRequest): Promise<FileSearchReport> {
      await wait(DELAY_MS);
      const query = options.query.trim().toLowerCase();
      if (!query) {
        throw new ApiError("invalid_request", "搜索内容不能为空", 400);
      }
      const scoped = mods.filter((mod) => {
        if (options.scope === "configs") return false;
        const active = activeOrder.includes(mod.id);
        if (options.scope === "active") return active;
        if (options.scope === "inactive") return !active;
        return true;
      });
      const matched = scoped
        .filter(
          (mod) =>
            mod.name.toLowerCase().includes(query) ||
            mod.package_id.toLowerCase().includes(query) ||
            mod.authors.some((author) => author.toLowerCase().includes(query)),
        )
        .slice(0, options.limit ?? 200);
      const results: FileSearchHit[] = matched.map((mod) => ({
        root_id: mod.id,
        root_name: mod.name,
        relative_path: options.xml_only === false ? "Source/Mod.cs" : "About/About.xml",
        file_name: options.xml_only === false ? "Mod.cs" : "About.xml",
        line_number: 1,
        preview: `<About><name>${mod.name}</name><author>${mod.authors.join(", ")}</author></About>`,
        file_token: `mock-file-${mod.id}`,
        folder_token: `mock-folder-${mod.id}`,
      }));
      if (options.scope === "configs" && "modsconfig".includes(query)) {
        results.push({
          root_id: "configs",
          root_name: "configs",
          relative_path: "ModsConfig.xml",
          file_name: "ModsConfig.xml",
          line_number: 1,
          preview: "<ModsConfigData><activeMods>…</activeMods></ModsConfigData>",
          file_token: "mock-file-config",
          folder_token: "mock-folder-config",
        });
      }
      return {
        results,
        scanned_files: Math.max(results.length * 3, 12),
        skipped_files: 1,
        truncated: matched.length >= (options.limit ?? 200),
        took_ms: 18,
      };
    },

    async openFile(token: string) {
      await wait(DELAY_MS);
      if (!token.startsWith("mock-")) {
        throw new ApiError("not_found", "文件 token 无效或已过期", 404);
      }
      return { opened: true };
    },

    async getTroubleshootAudit(): Promise<TroubleshootReport> {
      await wait(DELAY_MS);
      return {
        checks: [
          { key: "instance_paths", status: "ok", detail: "实例路径可用" },
          { key: "mods_config", status: "ok", count: activeMods().length, detail: "ModsConfig.xml 可读" },
          { key: "steamcmd_depotcache", status: "warning", count: 2, detail: "depotcache 存在" },
          { key: "workshop_orphans", status: "warning", count: 1, detail: "存在孤儿条目" },
          { key: "acf_readable", status: "ok", count: 1, detail: "ACF 可读" },
        ],
      };
    },

    async applyTroubleshoot(
      action: TroubleshootAction,
      confirm: boolean,
    ): Promise<TroubleshootApplyResult> {
      await wait(DELAY_MS * 2);
      if (!confirm) {
        throw new ApiError("invalid_request", "执行排查动作需要 confirm: true", 400);
      }
      const messages: Record<TroubleshootAction, string> = {
        clear_depotcache: "已清理 SteamCMD 下载缓存",
        cleanup_orphans: "已清理 Workshop 孤儿条目",
        reset_mods_config: "已重置 ModsConfig.xml 为原版基线",
        verify_game_files: "已请求 Steam 校验游戏文件",
        clear_mods: "已清空本地模组并重置 ModsConfig.xml",
      };
      return {
        action,
        message: messages[action],
        detail: action === "verify_game_files" ? undefined : "已创建排查备份",
      };
    },

    async importRentry(link) {
      await wait(DELAY_MS * 2);
      if (!/^https:\/\/rentry\.co\/[A-Za-z0-9._-]+(?:\/(?:raw|edit))?\/?$/.test(link.trim())) {
        throw new ApiError("invalid_request", "请输入合法的 https://rentry.co/... 链接", 400);
      }
      const active = activeMods();
      return {
        package_ids: active.map((mod) => mod.package_id),
        published_file_ids: [],
        active: active.map((mod) => mod.id),
        inactive: inactiveMods().map((mod) => mod.id),
        missing: [],
        not_installed: [],
        skipped_invalid: [],
        changed: false,
      };
    },

    async uploadRentry(options = {}) {
      await wait(DELAY_MS * 2);
      if (activeOrder.length === 0) {
        throw new ApiError("invalid_request", "活动列表为空，无法上传", 400);
      }
      return {
        url: "https://rentry.co/riman-demo",
        mod_count: activeOrder.length,
        truncated: options.truncate ?? false,
      };
    },

    async importLegacySteamApiKey() {
      await wait(DELAY_MS / 3);
      return { imported: false };
    },

    async getSteamStatus() {
      await wait(DELAY_MS / 3);
      return {
        metadata: true,
        download: true,
        steamworks: settings.steam_client_integration ? "ready" : "disabled",
        steam_running: true,
      };
    },

    async ensureSteam() {
      await wait(DELAY_MS);
      return { started: false, steam_running: true };
    },

    async getToolsStatus() {
      await wait(DELAY_MS / 3);
      return {
        steam: {
          running: true,
          integration_enabled: settings.steam_client_integration,
          steamworks: settings.steam_client_integration ? "ready" : "disabled",
        },
        steamcmd: {
          available: true,
          managed: steamcmdManaged,
        },
        todds: { available: true },
      } as const;
    },

    async installSteamCmd(reinstall = false) {
      await wait(DELAY_MS);
      if (steamcmdManaged && !reinstall) {
        throw new ApiError("invalid_request", "SteamCMD 已安装在托管目录；如需替换请传 reinstall=true", 400);
      }
      steamcmdManaged = true;
      return demoTask("steamcmd_install", "SteamCMD 安装完成");
    },

    async clearSteamDepotCache() {
      await wait(DELAY_MS);
      return { cleared: true };
    },

    async importSteamAcf(content) {
      await wait(DELAY_MS);
      if (!content.includes("AppWorkshop")) {
        throw new ApiError("parse_error", "ACF 内容缺少 AppWorkshop 节", 422);
      }
      return {
        applied: true,
        items_installed_before: 1,
        items_installed_after: 2,
        item_details_before: 1,
        item_details_after: 2,
      };
    },

    async steamSubscription(action, pfids) {
      await wait(DELAY_MS);
      const cleaned = pfids.map((value) => value.trim()).filter(Boolean);
      if (cleaned.length === 0 || cleaned.some((value) => !/^\d+$/.test(value))) {
        throw new ApiError("invalid_request", "Workshop ID 必须是数字", 400);
      }
      if (!settings.steam_client_integration) {
        throw new ApiError("invalid_request", "需启用 Steam 客户端集成并保持 Steam 运行", 400);
      }
      const label =
        action === "subscribe" ? "subscribe" : action === "unsubscribe" ? "unsubscribe" : "resubscribe";
      return demoTask("steamworks", `Demo Steamworks ${label} finished (${cleaned.length})`);
    },

    async checkWorkshopUpdates() {
      await wait(DELAY_MS / 2);
      const result = demoTask("workshop_update", "Demo workshop update check finished");
      const stored = tasks.find((item) => item.id === result.task_id);
      if (stored) {
        stored.detail = { checked: 2, updated: 0, failed_pfids: [] };
      }
      return result;
    },

    async getWorkshopUpdates() {
      await wait(DELAY_MS / 3);
      const states: WorkshopUpdateState[] = [
        "update_available",
        "needs_download",
        "needs_check",
      ];
      const candidates = mods
        .filter((mod) => mod.source === "workshop" || mod.source === "steamcmd")
        .slice(0, 3);
      const items: WorkshopUpdateItem[] = candidates.map((mod, index) => {
        const state = states[index % states.length] ?? "needs_check";
        const external = state === "needs_check" ? 0 : 1_700_000_000 + index * 100;
        const internal = state === "needs_download" ? 0 : 1_699_999_000;
        const suffix = Number.parseInt(mod.id.replace(/\D/g, ""), 10);
        return {
          id: mod.id,
          published_file_id: String(3_000_000_000 + (Number.isFinite(suffix) ? suffix : index)),
          name: mod.name,
          package_id: mod.package_id,
          source: mod.source === "steamcmd" ? "steamcmd" : "workshop",
          internal_time: internal,
          external_time: external,
          state,
        };
      });
      return { items };
    },

    async downloadSteam(pfids) {
      await wait(DELAY_MS);
      const cleaned = pfids.map((value) => value.trim()).filter(Boolean);
      if (cleaned.length === 0 || cleaned.some((value) => !/^\d+$/.test(value))) {
        throw new ApiError("invalid_request", "Workshop ID 必须是数字", 400);
      }
      return demoTask("download", `Demo download finished (${cleaned.length})`);
    },

    async importSteamCollection(input) {
      await wait(DELAY_MS * 2);
      if (!/\d+/.test(input.trim())) {
        throw new ApiError("invalid_request", "无效的 Steam 合集链接或 id", 400);
      }
      const already = [...activeOrder];
      const pending = inactiveMods().slice(0, 1);
      activeOrder = [...activeOrder, ...pending.map((mod) => mod.id)];
      return {
        collections: ["demo-collection"],
        members: pending.map((mod) => mod.package_id),
        missing: [],
        appended: pending.map((mod) => mod.id),
        already_active: already,
        not_installed: [],
        skipped_invalid: [],
      };
    },

    async getGithubStatus() {
      await wait(DELAY_MS / 3);
      return {
        token_configured: true,
        token_source: "settings",
        token_masked: "****demo",
        update_check_enabled: true,
      };
    },

    async checkGithubUpdate() {
      await wait(DELAY_MS);
      return {
        available: false,
        current_version: "0.1.0-demo",
        latest_version: null,
        name: null,
        published_at: null,
        notes: null,
      };
    },

    async downloadGithubUpdate() {
      await wait(DELAY_MS);
      return demoTask("app-update", "已下载并校验 riman-demo.AppImage", {
        detail: {
          asset_name: "riman-demo.AppImage",
          installer: "appimage",
          sha256: "00",
        },
      });
    },

    async listGithubMods() {
      await wait(DELAY_MS / 3);
      return { items: githubModItems.map((item) => ({ ...item, releases: [...item.releases] })) };
    },

    async checkGithubMods(ids = []) {
      await wait(DELAY_MS);
      const selected = new Set(ids);
      const items = githubModItems
        .filter((item) => selected.size === 0 || selected.has(item.id))
        .map((item) => {
          const latest = item.releases[0]?.tag ?? item.latest_version;
          return {
            ...item,
            latest_version: latest ?? null,
            has_update: latest ? latest !== item.installed_version : false,
            releases: [...item.releases],
          };
        });
      if (items.length > 0) {
        const byId = new Map(items.map((item) => [item.id, item]));
        githubModItems = githubModItems.map((item) => byId.get(item.id) ?? item);
      }
      return { items: githubModItems.map((item) => ({ ...item, releases: [...item.releases] })) };
    },

    async setGithubModAutoUpdate(id, autoUpdate) {
      await wait(DELAY_MS / 3);
      const index = githubModItems.findIndex((item) => item.id === id);
      const current = githubModItems[index];
      if (!current) {
        throw new ApiError("not_found", "未找到该 GitHub 模组跟踪记录", 404);
      }
      const updated: GitHubModItem = { ...current, auto_update: autoUpdate };
      githubModItems = githubModItems.map((item, i) => (i === index ? updated : item));
      return { item: { ...updated, releases: [...updated.releases] } };
    },

    async installGithubMod(request) {
      await wait(DELAY_MS);
      const raw = request.url.trim().replace(/^https?:\/\/(www\.)?github\.com\//i, "");
      const parts = raw.replace(/\.git$/i, "").split("/").filter(Boolean);
      if (!/^https?:\/\/(www\.)?github\.com\//i.test(request.url.trim()) || parts.length < 2) {
        throw new ApiError("invalid_request", "无效的 GitHub 仓库地址：仅支持 github.com 的 owner/repo", 400);
      }
      const owner = parts[0] ?? "";
      const repo = parts[1] ?? "";
      const ownerRepo = `${owner}/${repo}`;
      const version = request.version?.trim() || "v1.0.0";
      const existing = githubModItems.find((item) => item.owner_repo === ownerRepo);
      if (existing && !request.overwrite) {
        throw new ApiError("conflict", "目标模组目录已存在或非空；如需替换请传 overwrite=true", 409);
      }
      const assetName = version === "HEAD" ? null : (request.asset?.trim() || `${repo}-${version}.zip`);
      const id = existing?.id ?? `demo-github-mod-${githubModItems.length + 1}`;
      const releases = existing?.releases.length
        ? existing.releases
        : [
            {
              tag: "v2.0.0",
              name: `${repo} v2.0.0`,
              published_at: "2026-02-01T00:00:00Z",
              prerelease: false,
              notes: "Demo release",
              assets: [{ name: `${repo}-2.0.0.zip`, size: 1024 }],
            },
            {
              tag: "v1.0.0",
              name: `${repo} v1.0.0`,
              published_at: "2026-01-01T00:00:00Z",
              prerelease: false,
              notes: "Demo release",
              assets: [{ name: `${repo}-1.0.0.zip`, size: 1024 }],
            },
          ];
      const item: GitHubModItem = {
        id,
        name: repo,
        owner_repo: ownerRepo,
        installed_version: version,
        installed_asset_name: assetName,
        installed_commit_sha: version === "HEAD" ? "demo1234" : null,
        auto_update: existing?.auto_update ?? false,
        installed: true,
        latest_version: existing?.latest_version ?? version,
        has_update: false,
        release_notes: existing?.release_notes ?? "Demo release",
        releases,
      };
      githubModItems = existing
        ? githubModItems.map((value) => (value.id === id ? item : value))
        : [...githubModItems, item];
      return demoTask("github-mod", `已安装模组 ${repo}（${version}）`, {
        detail: { id, owner_repo: ownerRepo, version, asset_name: assetName },
      });
    },

    async switchGithubMod(id, request) {
      await wait(DELAY_MS);
      const item = githubModItems.find((value) => value.id === id);
      if (!item) {
        throw new ApiError("not_found", "未找到该 GitHub 模组跟踪记录", 404);
      }
      const version = request.version.trim();
      if (version !== "HEAD" && !item.releases.some((release) => release.tag === version)) {
        return demoTask("github-mod", "未找到指定的版本，请检查版本号", {
          status: "failed",
          detail: { code: "github_mod.release_not_found" },
        });
      }
      const repo = item.owner_repo.split("/").pop() ?? item.owner_repo;
      const assetName = version === "HEAD" ? null : (request.asset?.trim() || `${repo}-${version}.zip`);
      const updated: GitHubModItem = {
        ...item,
        installed_version: version,
        installed_asset_name: assetName,
        installed_commit_sha: version === "HEAD" ? "demo1234" : null,
        has_update: item.latest_version ? item.latest_version !== version : false,
      };
      githubModItems = githubModItems.map((value) => (value.id === id ? updated : value));
      return demoTask("github-mod", `已切换模组 ${repo} 到 ${version}`, {
        detail: { id, owner_repo: item.owner_repo, version, asset_name: assetName },
      });
    },

    async convertGithubMod(id) {
      await wait(DELAY_MS);
      const item = githubModItems.find((value) => value.id === id);
      if (!item) {
        throw new ApiError("not_found", "未找到该 GitHub 模组跟踪记录", 404);
      }
      githubModItems = githubModItems.filter((value) => value.id !== id);
      const repo = item.owner_repo.split("/").pop() ?? item.owner_repo;
      const version = item.installed_asset_name ? "HEAD" : item.installed_version;
      return demoTask("github-mod", `已将 ${repo} 转换为 Git 跟踪`, {
        detail: { id, owner_repo: item.owner_repo, version, asset_name: null },
      });
    },

    async createGithubPullRequest(pull) {
      await wait(DELAY_MS);
      if (
        !pull.owner.trim() ||
        !pull.repo.trim() ||
        !pull.head.trim() ||
        !pull.title.trim() ||
        pull.files.length === 0
      ) {
        throw new ApiError("invalid_request", "PR 参数不完整", 400);
      }
      return {
        number: 42,
        html_url: `https://github.com/${pull.owner.trim()}/${pull.repo.trim()}/pull/42`,
        state: "open",
        title: pull.title.trim(),
      };
    },

    async installGit(request) {
      await wait(DELAY_MS);
      if (!request.url.trim()) {
        throw new ApiError("invalid_request", "请输入仓库地址", 400);
      }
      return demoTask("git-install", "Demo git install finished");
    },

    async checkGitMods(ids = []) {
      await wait(DELAY_MS);
      const chosen =
        ids.length === 0
          ? mods.filter((mod) => mod.source === "git")
          : ids.map((id) => {
              const mod = byId.get(id);
              if (!mod) {
                throw new ApiError("invalid_request", "所选模组不存在或已变化，请刷新后重试", 400);
              }
              if (mod.source !== "git") {
                throw new ApiError("invalid_request", "仅支持 Git 模组", 400);
              }
              return mod;
            });
      if (chosen.length === 0) {
        throw new ApiError("invalid_request", "当前实例没有 Git 模组", 400);
      }
      const result = demoTask("git-check", `Demo git check finished (${chosen.length})`);
      const stored = tasks.find((item) => item.id === result.task_id);
      if (stored) {
        stored.detail = {
          items: chosen.slice(0, 6).map((mod, index) => ({
            id: mod.id,
            name: mod.name,
            status: index % 2 === 0 ? "update_available" : "up_to_date",
            ...(index % 2 === 0 ? { behind: 1 } : {}),
          })),
        };
      }
      return result;
    },

    async updateGitMods(ids) {
      await wait(DELAY_MS);
      if (ids.length === 0) {
        throw new ApiError("invalid_request", "ids 不能为空", 400);
      }
      const chosen = [...new Set(ids)].map((id) => {
        const mod = byId.get(id);
        if (!mod) {
          throw new ApiError("invalid_request", "所选模组不存在或已变化，请刷新后重试", 400);
        }
        if (mod.source !== "git") {
          throw new ApiError("invalid_request", "仅支持 Git 模组", 400);
        }
        return mod;
      });
      const result = demoTask("git-update", `Demo git update finished (${chosen.length})`);
      for (const mod of chosen) {
        mod.todds_converted = false;
        mod.todds_converted_at = null;
        mod.todds_converted_source = null;
      }
      const stored = tasks.find((item) => item.id === result.task_id);
      if (stored) {
        stored.detail = {
          items: chosen.map((mod) => ({
            id: mod.id,
            name: mod.name,
            outcome: "updated" as const,
            from: "aaa1111",
            to: "bbb2222",
          })),
          updated: chosen.length,
          failed: 0,
        };
      }
      return result;
    },

    async getToddsStatus() {
      await wait(DELAY_MS / 3);
      return {
        available: true,
        managed: toddsManaged,
        installed_version: toddsInstalledVersion,
      };
    },

    async openToddsFolder() {
      await wait(DELAY_MS / 3);
      return { opened: true };
    },

    async installTodds(reinstall = false) {
      await wait(DELAY_MS);
      if (toddsManaged && !reinstall) {
        throw new ApiError("invalid_request", "TODDS 已安装在托管目录；如需更新或重装请传 reinstall=true", 400);
      }
      toddsManaged = true;
      toddsInstalledVersion = toddsLatestVersion;
      return demoTask("todds_install", `TODDS 安装完成（${toddsLatestVersion}）`);
    },

    async checkToddsUpdate() {
      await wait(DELAY_MS / 2);
      return {
        managed: toddsManaged,
        installed_version: toddsInstalledVersion,
        latest_version: toddsLatestVersion,
        update_available: toddsManaged && toddsInstalledVersion !== toddsLatestVersion,
      };
    },

    async runTodds(action = "optimize") {
      await wait(DELAY_MS);
      if (action !== "optimize" && action !== "clean") {
        throw new ApiError("invalid_request", "未知的 TODDS 操作", 400);
      }
      const now = Math.floor(Date.now() / 1000);
      for (const mod of mods) {
        if (mod.source === "expansion" || mod.package_id.toLowerCase().startsWith("ludeon.rimworld")) {
          continue;
        }
        mod.todds_converted = action === "optimize";
        mod.todds_converted_at = action === "optimize" ? now : null;
        mod.todds_converted_source = action === "optimize" ? "todds_optimize" : null;
      }
      return demoTask("todds", `Demo TODDS ${action} finished`);
    },

    async installZipFromUrl(request) {
      await wait(DELAY_MS);
      const url = request.url.trim();
      if (!/^https?:\/\//i.test(url) || /\s/.test(url)) {
        throw new ApiError("invalid_request", "ZIP 地址仅支持 http / https", 400);
      }
      const conflict = request.conflict ?? "abort";
      if (conflict !== "abort" && conflict !== "skip" && conflict !== "overwrite") {
        throw new ApiError("invalid_request", "conflict 只接受 abort / skip / overwrite", 400);
      }
      const afterScheme = url.slice(url.indexOf("://") + 3);
      const slash = afterScheme.indexOf("/");
      const path = slash < 0 ? "" : (afterScheme.slice(slash).split(/[?#]/, 1)[0] ?? "");
      const segment = path.split("/").filter(Boolean).pop() ?? "";
      const derived = (request.name?.trim() || segment.replace(/\.zip$/i, "")).trim();
      if (!derived || derived === "." || derived === ".." || derived.includes("..") || derived.includes("/") || derived.includes("\\")) {
        throw new ApiError("invalid_request", "无法从地址推导模组目录名，请提供合法 name", 400);
      }
      return mockZipInstall(derived, new Uint8Array([0x50, 0x4b, 0x03, 0x04]), conflict);
    },

    async installZipUpload(name, bytes, conflict = "abort") {
      await wait(DELAY_MS);
      const trimmed = name.trim();
      if (!trimmed || trimmed.includes("/") || trimmed.includes("\\") || trimmed.includes("..")) {
        throw new ApiError("invalid_request", "ZIP 文件名包含非法字符或路径分隔符", 400);
      }
      if (conflict !== "abort" && conflict !== "skip" && conflict !== "overwrite") {
        throw new ApiError("invalid_request", "conflict 只接受 abort / skip / overwrite", 400);
      }
      return mockZipInstall(trimmed.replace(/\.zip$/i, ""), bytes, conflict);
    },

    async runTextureConvert(request) {
      await wait(DELAY_MS);
      const unique = [...new Set(request.ids)];
      if (unique.length === 0) throw new ApiError("invalid_request", "ids 不能为空", 400);
      const skipped: TextureConvertDetail["skipped"] = [];
      const targets: string[] = [];
      for (const id of unique) {
        const mod = byId.get(id);
        if (!mod) throw new ApiError("not_found", "模组不存在或已被删除", 404);
        if (
          mod.source === "expansion" ||
          mod.package_id.toLowerCase().startsWith("ludeon.rimworld")
        ) {
          skipped.push({ id, file: "", reason: "official_expansion" });
          continue;
        }
        targets.push(id);
      }
      const options = request.options ?? {};
      if (options.backend && !["todds", "rust"].includes(options.backend)) {
        throw new ApiError("invalid_request", "options.backend 只接受 todds / rust", 400);
      }
      if (options.format && !["auto", "bc1", "bc7"].includes(options.format)) {
        throw new ApiError("invalid_request", "options.format 只接受 auto / bc1 / bc7", 400);
      }
      if (
        options.overwrite &&
        !["skip", "overwrite", "rename"].includes(options.overwrite)
      ) {
        throw new ApiError("invalid_request", "options.overwrite 只接受 skip / overwrite / rename", 400);
      }
      const maxEdge = options.max_edge ?? null;
      if (maxEdge !== null && ![2048, 1024, 512].includes(maxEdge)) {
        throw new ApiError("invalid_request", "options.max_edge 只接受 null / 2048 / 1024 / 512", 400);
      }
      const backend = options.backend ?? "todds";
      if (backend === "todds" && maxEdge !== null) {
        throw new ApiError(
          "invalid_request",
          "TODDS 后端不支持最大边长缩放，请改用内置 Rust 编码器或关闭缩放",
          400,
        );
      }
      const now = Math.floor(Date.now() / 1000);
      for (const id of targets) {
        const mod = byId.get(id);
        if (mod) {
          mod.todds_converted = true;
          mod.todds_converted_at = now;
          mod.todds_converted_source = "texture_convert";
        }
      }
      const entries: TextureManifestDetail["entries"] = targets.map((id) => ({
        mod_id: id,
        source_file: "Textures/Demo.png",
        target_file: "Textures/Demo.dds",
        sha256: "e".repeat(64),
        size: 4096,
        width: maxEdge ? Math.min(maxEdge, 512) : 512,
        height: 256,
        mode: "created" as const,
      }));
      if (entries.length > 0) {
        const id = `m-${now}-demo-${textureManifests.length + 1}`;
        textureManifests.unshift({
          id,
          created_at: now,
          source: "texture_convert",
          backend,
          format: options.format ?? "auto",
          max_edge: maxEdge,
          file_count: entries.length,
          total_bytes: entries.reduce((sum, entry) => sum + entry.size, 0),
          rolled_back_at: null,
          entries,
        });
      }
      const message =
        targets.length === 0
          ? skipped.length > 0
            ? `图片转 DDS 完成：0 个文件（跳过 ${skipped.length} 个）`
            : "所选模组没有可转换的 PNG 纹理（仅处理 Textures/ 目录下的 PNG）"
          : skipped.length > 0
            ? `Demo texture conversion finished (skipped ${skipped.length})`
            : "Demo texture conversion finished";
      return demoTask("texture_convert", message, {
        detail: { converted: 0, skipped, failed: [] },
      });
    },

    async getTextureEstimate() {
      await wait(DELAY_MS);
      const official = (mod: ModSummary): boolean =>
        mod.source === "expansion" || mod.package_id.toLowerCase().startsWith("ludeon.rimworld");
      const items = activeMods()
        .filter((mod) => !official(mod))
        .slice(0, 6)
        .map((mod, index) => ({
          id: mod.id,
          name: mod.name,
          bytes: (index + 1) * 8 * 1024 * 1024,
          texture_count: (index + 1) * 4,
        }));
      const response: TextureEstimateResponse = {
        total_bytes: items.reduce((sum, item) => sum + item.bytes, 0),
        texture_count: items.reduce((sum, item) => sum + item.texture_count, 0),
        skipped_count: 1,
        items,
      };
      return response;
    },

    async listTextureManifests() {
      await wait(DELAY_MS);
      const items = [...textureManifests]
        .sort((a, b) => b.created_at - a.created_at || b.id.localeCompare(a.id))
        .map(summarizeManifest);
      return { items };
    },

    async getTextureManifest(id) {
      await wait(DELAY_MS);
      return clone(findTextureManifest(id));
    },

    async rollbackTextureManifest(id) {
      await wait(DELAY_MS);
      const manifest = findTextureManifest(id);
      if (manifest.rolled_back_at !== null) {
        throw new ApiError("conflict", "该纹理清单已回滚", 409);
      }
      const now = Math.floor(Date.now() / 1000);
      manifest.rolled_back_at = now;
      const removed = manifest.entries.filter((entry) => entry.mode === "created").length;
      const restored = manifest.entries.filter((entry) => entry.mode === "overwritten").length;
      for (const entry of manifest.entries) {
        const mod = byId.get(entry.mod_id);
        if (mod) {
          mod.todds_converted = false;
          mod.todds_converted_at = null;
          mod.todds_converted_source = null;
        }
      }
      return demoTask("texture_rollback", "Demo texture rollback finished", {
        detail: { removed, restored, skipped: [], failed: [] },
      });
    },

    async getLoadHistory(limit = 50): Promise<LoadHistoryResponse> {
      await wait(DELAY_MS / 3);
      return buildMockLoadHistory(limit);
    },

    async syncLoadHistory(): Promise<LoadHistorySyncResponse> {
      await wait(DELAY_MS);
      if (!playerLog.available) {
        return { recorded: false, reason: "log_unavailable" };
      }
      if (!hasLoadCompleteMarker(playerLog.lines)) {
        return { recorded: false, reason: "missing_end" };
      }
      return { recorded: false, reason: "duplicate" };
    },

    async getBisect(): Promise<BisectGetResponse> {
      await wait(DELAY_MS / 3);
      return {
        active: bisectSession !== null,
        session: bisectSession ? clone(bisectSession) : null,
      };
    },

    async startBisect(): Promise<BisectSessionView> {
      await wait(DELAY_MS);
      if (bisectSession) {
        throw new ApiError("bisect_active", "二分排查会话已在进行中", 409);
      }
      const candidates = activeMods().filter(
        (mod) => mod.valid && !mockOfficialMod(mod),
      );
      if (candidates.length === 0) {
        throw new ApiError("no_candidates", "没有可排查的激活模组", 400);
      }
      const now = Math.floor(Date.now() / 1000);
      const testActiveRefs = activeMods().map(mockModRef);
      if (candidates.length === 1) {
        const refs = candidates.map(mockModRef);
        return {
          id: "",
          instance_name: currentInstance,
          started_at: now,
          round_number: 1,
          total_candidates: 1,
          remaining_count: 1,
          disabled: [],
          remaining: refs,
          test_active: testActiveRefs,
          result: { kind: "single", mods: refs } satisfies BisectResultView,
        };
      }
      bisectOriginalActive = [...activeOrder];
      const cut = Math.floor(candidates.length / 2);
      const disabled = candidates.slice(0, cut);
      const disabledIds = new Set(disabled.map((mod) => mod.id));
      activeOrder = bisectOriginalActive.filter((id) => !disabledIds.has(id));
      bisectSession = {
        id: `mock-bisect-${now}`,
        instance_name: currentInstance,
        started_at: now,
        round_number: 1,
        total_candidates: candidates.length,
        remaining_count: candidates.length,
        disabled: disabled.map(mockModRef),
        remaining: candidates.map(mockModRef),
        test_active: activeOrder
          .map((id) => byId.get(id))
          .filter((mod): mod is ModSummary => Boolean(mod))
          .map(mockModRef),
        result: null,
      };
      return clone(bisectSession);
    },

    async answerBisect(answer: BisectAnswer): Promise<BisectAnswerResponse> {
      await wait(DELAY_MS);
      if (answer !== "gone" && answer !== "persists") {
        throw new ApiError("invalid_request", "answer 只能是 gone 或 persists", 400);
      }
      if (!bisectSession || !bisectOriginalActive) {
        throw new ApiError("conflict", "没有进行中的二分排查会话", 409);
      }
      const current = bisectSession;
      const disabledIds = new Set(current.disabled.map((item) => item.id));
      const nextRemaining =
        answer === "gone"
          ? current.remaining.filter((item) => disabledIds.has(item.id))
          : current.remaining.filter((item) => !disabledIds.has(item.id));
      if (nextRemaining.length <= 2) {
        const result: BisectResultView = {
          kind: nextRemaining.length === 1 ? "single" : "pair",
          mods: nextRemaining.map((item) => ({ ...item })),
        };
        restoreMockActive();
        return { active: false, result };
      }
      const cut = Math.floor(nextRemaining.length / 2);
      const disabled = nextRemaining.slice(0, cut);
      const nextDisabledIds = new Set(disabled.map((item) => item.id));
      activeOrder = bisectOriginalActive.filter(
        (id) => !nextDisabledIds.has(id),
      );
      bisectSession = {
        ...current,
        round_number: current.round_number + 1,
        remaining_count: nextRemaining.length,
        disabled: disabled.map((item) => ({ ...item })),
        remaining: nextRemaining.map((item) => ({ ...item })),
        test_active: activeOrder
          .map((id) => byId.get(id))
          .filter((mod): mod is ModSummary => Boolean(mod))
          .map(mockModRef),
        result: null,
      };
      return { active: true, session: clone(bisectSession) };
    },

    async cancelBisect(): Promise<BisectCancelResponse> {
      await wait(DELAY_MS);
      if (!bisectSession) {
        return { active: false, restored: false };
      }
      restoreMockActive();
      return { active: false, restored: true };
    },

    subscribeEvents(_onEvent, signal) {
      return new Promise<void>((resolve) => {
        if (signal?.aborted) {
          resolve();
          return;
        }
        signal?.addEventListener("abort", () => resolve(), { once: true });
      });
    },
  };
  return api;
}