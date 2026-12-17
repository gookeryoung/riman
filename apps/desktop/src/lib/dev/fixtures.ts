import type {
  DbStatus,
  DependencyRef,
  ExternalRule,
  ModDetail,
  ModQuery,
  ModSource,
  ModSummary,
  ModKind,
  PlayerLogReport,
  RulesDocument,
  RulesSource,
} from "../types";
import { classifyLine, computeLogStats } from "../logs";

/**
 * 开发用固定语料：与真实 server 无关，只为在没有后端时能看界面与量滚动。
 * 生成过程完全确定（同 seed 同结果），便于截图对比与手工复现。
 */

const NAMES = [
  "Vanilla Expanded Framework",
  "Harmony",
  "HugsLib",
  "RimHUD",
  "Colony Manager",
  "Prepare Carefully",
  "Dubs Bad Hygiene",
  "Rimatomics",
  "Combat Extended",
  "Hospitality",
  "RimFridge",
  "Allow Tool",
  "Pick Up And Haul",
  "Work Tab",
  "Numbers",
  "Character Editor",
  "EdB Prepare Carefully",
  "Better Workbench Management",
  "Simple Sidearms",
  "Trading Spot",
  "Power++",
  "Geothermal Expanded",
  "SRTS Expanded",
  "Medieval Overhaul",
];

const AUTHORS = [
  "Oskar Potocki",
  "brrainz",
  "UnlimitedHugs",
  "Dubs",
  "Mehni",
  "Fluffy",
  "Mlie",
  "erdelf",
  "Jecrell",
  "syrus",
  "kayu",
  "Trisscar",
];

const TAGS = [
  "QoL",
  "UI",
  "Combat",
  "Graphics",
  "Furniture",
  "Performance",
  "Library",
  "中文",
  "Audio",
  "Factions",
];

const SOURCES: ModSource[] = [
  "workshop",
  "workshop",
  "workshop",
  "workshop",
  "local",
  "local",
  "steamcmd",
  "git",
  "expansion",
];

function mulberry32(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function pick<T>(random: () => number, items: readonly T[]): T {
  return items[Math.floor(random() * items.length)] ?? items[0]!;
}

export interface Fixture {
  mods: ModSummary[];
  detail(id: string): ModDetail | null;
  dbs: DbStatus[];
}

const PREVIEW_PALETTES: readonly (readonly [string, string])[] = [
  ["#1f6feb", "#7bc0ff"],
  ["#0f766e", "#6ee7b7"],
  ["#7c3aed", "#c4b5fd"],
  ["#b45309", "#fcd34d"],
  ["#be123c", "#fda4af"],
  ["#334155", "#94a3b8"],
];

function escapeXml(text: string): string {
  return text.replace(/[<>&"']/g, (ch) => {
    switch (ch) {
      case "<":
        return "&lt;";
      case ">":
        return "&gt;";
      case "&":
        return "&amp;";
      case '"':
        return "&quot;";
      default:
        return "&apos;";
    }
  });
}

/** 演示用 16:9 预览图（SVG data URL），模拟真实模组的 About/Preview.png。 */
function previewDataUrl(name: string, index: number): string {
  const palette = PREVIEW_PALETTES[index % PREVIEW_PALETTES.length] ?? ["#1f6feb", "#7bc0ff"];
  const initials =
    name
      .split(/\s+/)
      .filter(Boolean)
      .slice(0, 2)
      .map((part) => part.charAt(0).toUpperCase())
      .join("") || "RW";
  const label = escapeXml(name.length > 26 ? `${name.slice(0, 25)}…` : name);
  const svg = [
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 360">',
    `<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${palette[0]}"/><stop offset="1" stop-color="${palette[1]}"/></linearGradient></defs>`,
    '<rect width="640" height="360" fill="url(#g)"/>',
    '<circle cx="566" cy="36" r="132" fill="rgba(255,255,255,0.12)"/>',
    '<circle cx="84" cy="336" r="164" fill="rgba(255,255,255,0.10)"/>',
    '<rect x="36" y="32" width="72" height="72" rx="18" fill="rgba(255,255,255,0.22)"/>',
    `<text x="72" y="80" text-anchor="middle" font-family="Segoe UI, sans-serif" font-size="28" font-weight="700" fill="#ffffff">${escapeXml(initials)}</text>`,
    `<text x="36" y="282" font-family="Segoe UI, sans-serif" font-size="30" font-weight="650" fill="#ffffff">${label}</text>`,
    '<text x="36" y="318" font-family="Segoe UI, sans-serif" font-size="15" fill="rgba(255,255,255,0.78)">RimWorld · Demo preview</text>',
    "</svg>",
  ].join("");
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

export function createFixture(count = 2000, seed = 20261215): Fixture {
  const random = mulberry32(seed);
  const mods: ModSummary[] = [];
  const byId = new Map<string, ModSummary>();
  const usedNames = new Set<string>();

  for (let i = 0; i < count; i += 1) {
    const base = NAMES[i % NAMES.length] ?? "Mod";
    let name = i < NAMES.length ? base : `${base} ${String(i).padStart(4, "0")}`;
    if (usedNames.has(name)) name = `${name} (${i})`;
    usedNames.add(name);

    const source = i % 97 === 0 ? "expansion" : pick(random, SOURCES);
    const kind: ModKind = random() < 0.22 ? "csharp" : "xml";
    const errors: string[] = [];
    const warnings: string[] = [];
    if (i % 401 === 0) errors.push("About.xml 缺少 packageId");
    if (i % 137 === 0) warnings.push("version_mismatch");
    if (i % 211 === 0) warnings.push("use_this_instead");

    const tags: string[] = [];
    if (random() < 0.55) {
      const tagCount = 1 + Math.floor(random() * 2);
      for (let t = 0; t < tagCount; t += 1) {
        const tag = pick(random, TAGS);
        if (!tags.includes(tag)) tags.push(tag);
      }
    }

    const mod: ModSummary = {
      id: `mod-${String(i).padStart(5, "0")}`,
      name,
      package_id: `${pick(random, AUTHORS).toLowerCase().replace(/\s+/g, "")}.${name
        .toLowerCase()
        .replace(/[^a-z0-9]+/g, "")
        .slice(0, 18)}`,
      authors: [pick(random, AUTHORS)],
      version: `${1 + Math.floor(random() * 4)}.${Math.floor(random() * 10)}.${Math.floor(
        random() * 20,
      )}`,
      supported_versions: random() < 0.15 ? ["1.4"] : ["1.5", "1.6"],
      source,
      kind,
      valid: errors.length === 0,
      active: i < 320,
      color: i % 53 === 0 ? "#4c9aff" : null,
      tags,
      warnings,
      errors,
      updated_at: source === "workshop" ? 1_760_000_000 + i * 3600 : null,
      todds_converted: i % 7 === 0,
      todds_converted_at: i % 7 === 0 ? 1_763_600_000 + i * 600 : null,
      todds_converted_source:
        i % 7 !== 0 ? null : i % 14 === 0 ? "texture_convert" : "todds_optimize",
      translation_missing: source !== "expansion" && i % 5 === 4,
      group_id: null,
      link_id: null,
    };
    mods.push(mod);
    byId.set(mod.id, mod);
  }

  // 活动列表默认按名称排，避免演示时看起来是随机顺序。
  mods.sort((a, b) => (a.active === b.active ? a.name.localeCompare(b.name) : a.active ? -1 : 1));

  const details = new Map<string, ModDetail>();

  function detail(id: string): ModDetail | null {
    const cached = details.get(id);
    if (cached) return cached;
    const mod = byId.get(id);
    if (!mod) return null;

    const randomDetail = mulberry32(Number(id.slice(4)) + 7);
    const dependencies: DependencyRef[] = [];
    const dependencyCount = Math.floor(randomDetail() * 4);
    for (let d = 0; d < dependencyCount; d += 1) {
      const candidate = mods[Math.floor(randomDetail() * Math.min(400, mods.length))];
      if (!candidate || candidate.id === id) continue;
      dependencies.push({
        id: candidate.id,
        name: candidate.name,
        package_id: candidate.package_id,
        present: true,
      });
    }
    if (randomDetail() < 0.18) {
      dependencies.push({
        id: null,
        name: "Missing Dependency Example",
        package_id: "example.missing.dependency",
        present: false,
      });
    }

    const dependents: DependencyRef[] = [];
    if (mod.name.startsWith("Harmony")) {
      for (const candidate of mods.slice(0, 24)) {
        dependents.push({
          id: candidate.id,
          name: candidate.name,
          package_id: candidate.package_id,
          present: true,
        });
      }
    }

    const description = [
      `[b]${mod.name}[/b]`,
      "",
      `由 [i]${mod.authors.join(", ")}[/i] 制作，支持 RimWorld ${mod.supported_versions.join(" / ")}。`,
      "",
      `<color=#8ab4f8>这是一个用于界面验证的演示描述。</color> 真实内容来自模组的 About.xml。`,
      "",
      "特性：",
      "· 与真实数据同形的字段布局",
      "· 长描述在面板内部滚动，不撑开三栏布局",
      "· Unity 富文本只放行 b / i / u / color / size",
      "",
      `<size=18>字号也会被限制在安全范围内。</size>`,
      "",
      "A very long paragraph follows so the detail pane has something to scroll. ".repeat(8),
    ].join("\n");

    const built: ModDetail = {
      ...mod,
      description,
      folder: `${mod.package_id.replace(/\./g, "_")}_${mod.version}`,
      steam_url:
        mod.source === "workshop" ? `https://steamcommunity.com/sharedfiles/filedetails/?id=${3000000000 + Number(id.slice(4))}` : null,
      published_file_id: mod.source === "workshop" ? String(3000000000 + Number(id.slice(4))) : null,
      folder_size: 1024 * (200 + Math.floor(randomDetail() * 60000)),
      last_touched: 1_763_000_000 + Math.floor(randomDetail() * 1_000_000),
      filesystem_modified: 1_763_000_000 + Math.floor(randomDetail() * 1_000_000),
      workshop_updated: mod.updated_at,
      notes: Number(id.slice(4)) % 19 === 0 ? "个人备注：等 1.6 稳定后再启用。" : "",
      ignore_warnings: false,
      dependencies,
      dependents,
      preview_url: Number(id.slice(4)) % 7 === 0 ? null : previewDataUrl(mod.name, Number(id.slice(4))),
      ...(mod.warnings.includes("use_this_instead")
        ? {
            replacement: {
              name: `${mod.name} Continued`,
              author: mod.authors[0] ?? "Demo Author",
              package_id: `${mod.package_id}.continued`,
              workshop_id: String(3_500_000_000 + Number(id.slice(4))),
              versions: ["1.5", "1.6"],
            },
          }
        : {}),
    };
    details.set(id, built);
    return built;
  }

  const dbs: DbStatus[] = [
    {
      key: "steam",
      label: "Steam Workshop",
      version: 3,
      entries: 184_212,
      updated_at: 1_763_500_000,
      backups: ["steamDB-1763500000.json", "steamDB-1763400000.json"],
    },
    { key: "community_rules", label: "Community Rules", version: 2, entries: 6_402, updated_at: 1_763_400_000, backups: [] },
    { key: "user_rules", label: "User Rules", version: 1, entries: 42, updated_at: 1_763_300_000, backups: [] },
    { key: "use_this_instead", label: "Use This Instead", version: 1, entries: 1_204, updated_at: 1_763_200_000, backups: [] },
    { key: "rimworld_versions", label: "RimWorld Versions", version: 1, entries: 87, updated_at: 1_763_100_000, backups: [] },
    { key: "no_version_warning", label: "No Version Warning", version: 1, entries: 42, updated_at: 1_763_000_000, backups: [] },
  ];

  return { mods, detail, dbs };
}

export function filterAndSort(
  mods: readonly ModSummary[],
  query: ModQuery,
  activeOrder?: readonly string[],
): ModSummary[] {
  const needle = query.query.trim().toLowerCase();
  const filtered = mods.filter((mod) => {
    if (needle) {
      const value = searchValue(mod, query.field).toLowerCase();
      if (!value.includes(needle)) return false;
    }
    if (!query.sources.includes(mod.source)) return false;
    if (query.type !== "all" && mod.kind !== query.type) return false;
    if (query.todds === "converted" && !mod.todds_converted) return false;
    if (query.todds === "unconverted" && mod.todds_converted) return false;
    if (query.group === "ungrouped" && mod.group_id !== null) return false;
    if (typeof query.group === "number" && mod.group_id !== query.group) return false;

    const tagFilterActive = query.tags.length > 0 || query.include_no_tags;
    if (tagFilterActive) {
      const matchesTags =
        query.tags.length > 0 &&
        (query.tag_mode === "all"
          ? query.tags.every((tag) => mod.tags.includes(tag))
          : query.tags.some((tag) => mod.tags.includes(tag)));
      const matchesNoTags = query.include_no_tags && mod.tags.length === 0;
      if (!matchesTags && !matchesNoTags) return false;
    }
    return true;
  });

  if (activeOrder) {
    const rank = new Map(activeOrder.map((id, index) => [id, index]));
    return [...filtered].sort((a, b) => (rank.get(a.id) ?? 0) - (rank.get(b.id) ?? 0));
  }

  const direction = query.desc ? -1 : 1;
  const sorted = [...filtered].sort((a, b) => {
    const cmp = compareBy(a, b, query.sort);
    return cmp !== 0 ? cmp * direction : a.id.localeCompare(b.id);
  });
  return sorted;
}

function searchValue(mod: ModSummary, field: ModQuery["field"]): string {
  switch (field) {
    case "authors":
      return mod.authors.join(" ");
    case "tags":
      return mod.tags.join(" ");
    case "package_id":
      return mod.package_id;
    case "version":
      return mod.version;
    case "notes":
      return "";
    case "published_file_id":
      return "";
    default:
      return mod.name;
  }
}

function compareBy(a: ModSummary, b: ModSummary, key: ModQuery["sort"]): number {
  switch (key) {
    case "author":
      return (a.authors[0] ?? "").localeCompare(b.authors[0] ?? "");
    case "modified_time":
    case "updated":
      return (a.updated_at ?? 0) - (b.updated_at ?? 0);
    case "todds_converted":
      return (a.todds_converted_at ?? 0) - (b.todds_converted_at ?? 0);
    case "version":
      return a.version.localeCompare(b.version, undefined, { numeric: true });
    case "package_id":
      return a.package_id.localeCompare(b.package_id);
    case "color":
      return (a.color ?? "").localeCompare(b.color ?? "");
    case "tags":
      return a.tags.join(",").localeCompare(b.tags.join(","));
    case "group":
      return (
        (a.group_id ?? Number.MAX_SAFE_INTEGER) - (b.group_id ?? Number.MAX_SAFE_INTEGER)
      );
    default:
      return a.name.localeCompare(b.name, undefined, { sensitivity: "base" });
  }
}

const RULE_LINES = [
  "Loading mod {name}",
  "Initialized {name}",
  "[HugsLib] {name} initialized",
  "Texture C:\\Users\\zhou\\AppData\\LocalLoa" + "d\\RimWorld\\Mods\\{id}\\Textures\\Icon.png not found",
  "Could not resolve def ThingDef/{id}",
  "[{id}] Warning: deprecated field in About.xml",
  "[{id}] Error: failed to load def ThingDef/Example",
  "System.NullReferenceException: Object reference not set to an instance of an object",
  "  at Verse.Root.Update () [0x00000] in <1234567890>:0",
  "Key binding conflict: SomeKey is already used by another mod",
  "[{id}] config issue: duplicate packageId",
  "UnityEngine.Debug:Log (object)",
];

/** 规则库演示数据：community 60 个模组、user 5 个模组，覆盖四类规则。 */
export function createRulesDocuments(mods: readonly ModSummary[]): Record<RulesSource, RulesDocument> {
  const random = mulberry32(0x5eed);
  const community: RulesDocument = { timestamp: 1_763_500_000, rules: {} };
  const user: RulesDocument = { timestamp: 1_763_300_000, rules: {} };
  const candidates = mods.filter((mod) => mod.package_id && !community.rules[mod.package_id]);
  const limit = Math.min(60, candidates.length);

  for (let i = 0; i < limit; i += 1) {
    const mod = candidates[i];
    if (!mod) continue;
    const rule: ExternalRule = {};
    const after = candidates[(i + 1 + Math.floor(random() * 5)) % candidates.length];
    const before = candidates[(i + 7 + Math.floor(random() * 9)) % candidates.length];
    if (after && after.package_id !== mod.package_id) {
      rule.loadAfter = { [after.package_id]: { name: after.name } };
    }
    if (before && before.package_id !== mod.package_id && before.package_id !== after?.package_id) {
      rule.loadBefore = { [before.package_id]: { name: before.name, comment: "演示规则" } };
    }
    if (i % 17 === 0) rule.loadTop = { value: true, comment: "框架模组置顶" };
    if (i % 23 === 0) rule.loadBottom = { value: true };
    if (i % 13 === 0) {
      const rival = candidates[(i + 11) % candidates.length];
      if (rival && rival.package_id !== mod.package_id) {
        rule.incompatibleWith = {
          [rival.package_id]: { name: rival.name, comment: ["演示冲突说明"] },
        };
      }
    }
    community.rules[mod.package_id] = rule;
  }

  for (let i = 0; i < Math.min(5, candidates.length); i += 1) {
    const mod = candidates[i + 3];
    if (!mod) continue;
    const rule: ExternalRule = {};
    const after = candidates[(i + 2) % candidates.length];
    if (after && after.package_id !== mod.package_id) {
      rule.loadAfter = { [after.package_id]: { name: after.name } };
    }
    if (i === 0) rule.loadTop = { value: true, comment: "本地覆盖" };
    user.rules[mod.package_id] = rule;
  }

  return { community, user };
}

/** 400 行左右的 Player.log 演示数据；级别由真实分类函数算出。 */
export function createPlayerLog(lines = 400): PlayerLogReport {
  const random = mulberry32(0x10c);
  const mods = [
    "Harmony",
    "HugsLib",
    "RimHUD",
    "Combat Extended",
    "Dubs Bad Hygiene",
    "Vanilla Expanded Framework",
    "Pick Up And Haul",
    "Numbers",
  ];
  const result = [];
  for (let i = 0; i < lines; i += 1) {
    const template = RULE_LINES[Math.floor(random() * RULE_LINES.length)] ?? "UnityEngine.Debug:Log";
    const name = mods[Math.floor(random() * mods.length)] ?? "Harmony";
    const id = name.toLowerCase().replace(/[^a-z0-9]+/g, ".");
    const text = template.replaceAll("{name}", name).replaceAll("{id}", id);
    result.push({ number: i + 1, text, level: classifyLine(text) });
  }
  const content = result.map((line) => `${line.number} ${line.text}`).join("\n");
  return {
    available: true,
    name: "Player.log",
    size: content.length,
    modified_at: 1_763_500_000,
    lines: result,
    stats: computeLogStats(result),
  };
}