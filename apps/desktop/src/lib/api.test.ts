import { describe, expect, it, vi } from "vitest";

import {
  ApiError,
  SseParser,
  buildUrl,
  createApi,
  encodeModQuery,
  mapError,
  resolveMediaUrl,
  TOKEN_HEADER,
} from "./api";
import type { ModQuery, ServerEvent } from "./types";

const query: ModQuery = {
  list: "inactive",
  query: "  vanilla  ",
  field: "name",
  sources: ["workshop", "local"],
  type: "csharp",
  tags: ["QoL", "UI"],
  tag_mode: "all",
  include_no_tags: true,
  todds: "converted",
  group: 7,
  sort: "modified_time",
  desc: true,
  offset: 40,
  limit: 200,
};

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

describe("buildUrl", () => {
  it("拼接 baseUrl 与路径，兼容尾斜杠", () => {
    expect(buildUrl("http://127.0.0.1:1/", "/api/health")).toBe("http://127.0.0.1:1/api/health");
    expect(buildUrl("http://127.0.0.1:1", "api/health")).toBe("http://127.0.0.1:1/api/health");
  });

  it("有查询参数时带 ?，空参数不带", () => {
    expect(buildUrl("http://x", "/api/mods", new URLSearchParams({ a: "1" }))).toBe(
      "http://x/api/mods?a=1",
    );
    expect(buildUrl("http://x", "/api/mods", new URLSearchParams())).toBe("http://x/api/mods");
  });
});

describe("encodeModQuery", () => {
  it("覆盖全部筛选字段，并保留空来源语义", () => {
    const params = encodeModQuery(query);
    expect(params.get("list")).toBe("inactive");
    expect(params.get("query")).toBe("vanilla");
    expect(params.get("sources")).toBe("workshop,local");
    expect(params.get("type")).toBe("csharp");
    expect(params.get("tags")).toBe("QoL,UI");
    expect(params.get("tag_mode")).toBe("all");
    expect(params.get("include_no_tags")).toBe("true");
    expect(params.get("todds")).toBe("converted");
    expect(params.get("group")).toBe("7");
    expect(params.get("sort")).toBe("modified_time");
    expect(params.get("desc")).toBe("true");
    expect(params.get("offset")).toBe("40");
    expect(params.get("limit")).toBe("200");
  });

  it("空白搜索不发送 query，空来源发送空串而不是省略", () => {
    const params = encodeModQuery({ ...query, query: "   ", sources: [] });
    expect(params.has("query")).toBe(false);
    expect(params.get("sources")).toBe("");
  });

  it("sort 为 null 时省略 sort 参数，保持服务端返回顺序", () => {
    const params = encodeModQuery({ ...query, list: "active", sort: null, desc: false });
    expect(params.has("sort")).toBe(false);
    expect(params.get("list")).toBe("active");
  });

  it("group 为 null 时省略 group 参数，ungrouped 原样发送（ADR 0031 D6）", () => {
    expect(encodeModQuery({ ...query, group: null }).has("group")).toBe(false);
    expect(encodeModQuery({ ...query, group: "ungrouped" }).get("group")).toBe("ungrouped");
  });
});

describe("mapError", () => {
  it("优先使用错误体里的 code", () => {
    const err = mapError(422, { code: "sort_cycle", message: "环", details: ["a -> b"] });
    expect(err).toBeInstanceOf(ApiError);
    expect(err.code).toBe("sort_cycle");
    expect(err.status).toBe(422);
    expect(err.details).toEqual(["a -> b"]);
  });

  it("没有错误体时按状态码回退", () => {
    expect(mapError(401, null).code).toBe("unauthorized");
    expect(mapError(404, null).code).toBe("not_found");
    expect(mapError(500, "oops").code).toBe("internal");
  });
});

describe("createApi", () => {
  it("带 token 头并解析 JSON", async () => {
    const fetchImpl = vi.fn(async () =>
      jsonResponse({ status: "ok", version: "0.1.0" }),
    ) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://127.0.0.1:9", token: "secret", fetchImpl });

    await expect(api.health()).resolves.toEqual({ status: "ok", version: "0.1.0" });
    const init = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls[0]?.[1] as RequestInit;
    const headers = new Headers(init.headers);
    expect(headers.get(TOKEN_HEADER)).toBe("secret");
    expect(headers.get("Accept")).toBe("application/json");
  });

  it("非 2xx 抛 ApiError，保留 server 错误码", async () => {
    const fetchImpl = vi.fn(async () =>
      jsonResponse({ code: "not_found", message: "没有这个模组" }, 404),
    ) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "", fetchImpl });

    await expect(api.getMod("abc")).rejects.toMatchObject({
      code: "not_found",
      status: 404,
      message: "没有这个模组",
    });
  });

  it("200 但不是 JSON 时抛 invalid_response", async () => {
    const fetchImpl = vi.fn(
      async () => new Response("<html>oops</html>", { status: 200 }),
    ) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "", fetchImpl });

    await expect(api.bootstrap()).rejects.toMatchObject({ code: "invalid_response" });
  });

  it("网络失败收敛成 network_error", async () => {
    const fetchImpl = vi.fn(async () => {
      throw new TypeError("fetch failed");
    }) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "", fetchImpl });

    await expect(api.health()).rejects.toMatchObject({ code: "network_error" });
  });

  it("setActive 用 POST 提交完整活动顺序", async () => {
    const fetchImpl = vi.fn(async () => new Response(null, { status: 204 })) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await api.setActive(["a", "b"]);
    const [url, init] = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls[0] as [
      string,
      RequestInit,
    ];
    expect(url).toBe("http://x/api/mods/active");
    expect(init.method).toBe("POST");
    expect(JSON.parse(String(init.body))).toEqual({ active: ["a", "b"] });
  });

  it("规则、数据库与日志端点使用计划契约", async () => {
    const responses = [
      jsonResponse({ timestamp: 0, rules: {} }),
      jsonResponse({ timestamp: 1, rules: {} }),
      jsonResponse({ task_id: "task-db" }),
      jsonResponse({ available: true, name: "Player.log", size: 1, modified_at: null, lines: [], stats: {} }),
      jsonResponse({ available: false, status: "unavailable", candidates: [] }),
    ];
    const fetchImpl = vi.fn(async () => responses.shift()!) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });
    const doc = { timestamp: 1, rules: {} };

    await api.getRules("community");
    await api.putRules("user", doc);
    await api.updateDb("steam");
    await api.getPlayerLog(120);
    await api.getCrashReport();

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/rules/community",
      "http://x/api/rules/user",
      "http://x/api/dbs/update",
      "http://x/api/logs/player?tail=120",
      "http://x/api/logs/crash-report",
    ]);
    expect(calls[1]?.[1].method).toBe("PUT");
    expect(JSON.parse(String(calls[1]?.[1].body))).toEqual(doc);
    expect(JSON.parse(String(calls[2]?.[1].body))).toEqual({ key: "steam" });
  });
it("Rentry 导入与上传端点使用 POST JSON 契约", async () => {
    const responses = [
      jsonResponse({
        package_ids: ["A.Mod"],
        published_file_ids: [],
        active: ["hash-a"],
        inactive: [],
        missing: [],
        not_installed: [],
        skipped_invalid: [],
        changed: true,
      }),
      jsonResponse({ url: "https://rentry.co/demo", mod_count: 1, truncated: true }),
    ];
    const fetchImpl = vi.fn(async () => responses.shift()!) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await api.importRentry("https://rentry.co/list");
    await api.uploadRentry({ truncate: true });

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/rentry/import",
      "http://x/api/rentry/upload",
    ]);
    expect(calls[0]?.[1].method).toBe("POST");
    expect(JSON.parse(String(calls[0]?.[1].body))).toEqual({ link: "https://rentry.co/list" });
    expect(calls[1]?.[1].method).toBe("POST");
    expect(JSON.parse(String(calls[1]?.[1].body))).toEqual({ truncate: true });
  });
});

describe("实例列表与切换端点", () => {
  it("GET /api/instances 与 POST /api/instances/switch 使用 JSON 契约", async () => {
    const list = {
      current: "Default",
      items: [
        { name: "Default", current: true },
        { name: "Second", current: false },
      ],
    };
    const fetchImpl = vi.fn(async () => jsonResponse(list)) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "secret", fetchImpl });

    await expect(api.listInstances()).resolves.toEqual(list);
    await expect(api.switchInstance("Second")).resolves.toEqual(list);

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls[0]?.[0]).toBe("http://x/api/instances");
    expect(calls[0]?.[1].method).toBeUndefined();
    expect(calls[1]?.[0]).toBe("http://x/api/instances/switch");
    expect(calls[1]?.[1].method).toBe("POST");
    expect(JSON.parse(String(calls[1]?.[1].body))).toEqual({ name: "Second" });
  });
});

describe("实例生命周期端点", () => {
  it("创建 / 备份 / 恢复 / 删除使用约定的方法、编码路径与请求体（ADR 0030）", async () => {
    const fetchImpl = vi.fn(async () => jsonResponse({ task_id: "t1" })) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "secret", fetchImpl });

    const create = {
      name: "Second",
      clone_from: "Default",
      copy_local_mods: false,
      copy_workshop: true,
    };
    const restore = { archive: "Second-20261217-000001.zip", name: "Third", overwrite: true };

    await expect(api.createInstance(create)).resolves.toEqual({ task_id: "t1" });
    await expect(api.backupInstance("My Instance")).resolves.toEqual({ task_id: "t1" });
    await expect(api.restoreInstance(restore)).resolves.toEqual({ task_id: "t1" });
    await expect(api.deleteInstance("My Instance")).resolves.toEqual({ task_id: "t1" });

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/instances",
      "http://x/api/instances/My%20Instance/backup",
      "http://x/api/instances/restore",
      "http://x/api/instances/My%20Instance",
    ]);
    expect(calls.map(([, init]) => init.method)).toEqual(["POST", "POST", "POST", "DELETE"]);
    expect(JSON.parse(String(calls[0]?.[1].body))).toEqual(create);
    expect(calls[1]?.[1].body).toBe("{}");
    expect(JSON.parse(String(calls[2]?.[1].body))).toEqual(restore);
    expect(calls[3]?.[1].body).toBeUndefined();
  });
});

describe("外部集成端点", () => {
  it("Steam / Git / TODDS / GitHub 的请求方法、路径与请求体符合契约", async () => {
    const fetchImpl = vi.fn(async () =>
      jsonResponse({
        task_id: "t1",
        collections: ["c1"],
        members: [],
        missing: [],
        appended: [],
        already_active: [],
        not_installed: [],
        skipped_invalid: [],
        available: false,
        current_version: "0.1.0",
        latest_version: null,
        name: null,
        published_at: null,
        notes: null,
        number: 7,
        html_url: "https://github.com/o/r/pull/7",
        state: "open",
        title: "t",
        metadata: true,
        download: true,
        token_configured: false,
        token_source: "none",
        token_masked: null,
        update_check_enabled: true,
      }),
    ) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "secret", fetchImpl });
    const pull = {
      owner: "o",
      repo: "r",
      base: "main",
      head: "feature",
      title: "docs: rule",
      body: "body",
      files: [{ path: "rules/user.json", content: "{}" }],
    };

    await api.getSteamStatus();
    await api.importLegacySteamApiKey();
    await api.downloadSteam(["294100", "818773962"]);
    await api.importSteamCollection("https://steamcommunity.com/sharedfiles/filedetails/?id=42");
    await api.ensureSteam();
    await api.clearSteamDepotCache();
    await api.importSteamAcf("AppWorkshop{}");
    await api.steamSubscription("resubscribe", ["294100"]);
    await api.checkWorkshopUpdates();
    await api.getGithubStatus();
    await api.checkGithubUpdate();
    await api.downloadGithubUpdate();
    await api.listGithubMods();
    await api.checkGithubMods();
    await api.checkGithubMods(["id-1"]);
    await api.setGithubModAutoUpdate("id-1", true);
    await api.installGithubMod({ url: "https://github.com/o/r" });
    await api.switchGithubMod("id-1", { version: "HEAD" });
    await api.convertGithubMod("id-1");
    await api.createGithubPullRequest(pull);
    await api.installGit({ url: "https://github.com/o/r", branch: "main" });
    await api.checkGitMods();
    await api.checkGitMods(["id-1", "id-2"]);
    await api.updateGitMods(["id-1"]);
    await api.getToddsStatus();
    await api.openToddsFolder();
    await api.installTodds(true);
    await api.checkToddsUpdate();
    await api.runTodds("clean");
    await api.runTextureConvert({
      ids: ["a"],
      options: {
        backend: "rust",
        format: "bc7",
        mipmaps: false,
        fix_size: true,
        overwrite: "rename",
      },
    });

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    const summary = calls.map(([url, init]) => [
      url.replace("http://x", ""),
      init.method ?? "GET",
      init.body ? JSON.parse(String(init.body)) : null,
    ]);
    expect(summary).toEqual([
      ["/api/steam/status", "GET", null],
      ["/api/steam/apikey/import-legacy", "POST", {}],
      ["/api/steam/download", "POST", { pfids: ["294100", "818773962"] }],
      [
        "/api/steam/collections/import",
        "POST",
        { input: "https://steamcommunity.com/sharedfiles/filedetails/?id=42" },
      ],
      ["/api/steam/ensure", "POST", {}],
      ["/api/steam/depotcache/clear", "POST", {}],
      ["/api/steam/acf/import", "POST", { content: "AppWorkshop{}" }],
      ["/api/steam/resubscribe", "POST", { pfids: ["294100"] }],
      ["/api/steam/workshop/check-updates", "POST", {}],
      ["/api/github/status", "GET", null],
      ["/api/github/update/check", "POST", {}],
      ["/api/github/update/download", "POST", {}],
      ["/api/github/mods", "GET", null],
      ["/api/github/mods/check", "POST", {}],
      ["/api/github/mods/check", "POST", { ids: ["id-1"] }],
      ["/api/github/mods/id-1", "PATCH", { auto_update: true }],
      ["/api/github/mods/install", "POST", { url: "https://github.com/o/r" }],
      ["/api/github/mods/id-1/switch", "POST", { version: "HEAD" }],
      ["/api/github/mods/id-1/convert-to-git", "POST", null],
      ["/api/github/pull-request", "POST", pull],
      ["/api/git/install", "POST", { url: "https://github.com/o/r", branch: "main" }],
      ["/api/git/check", "POST", {}],
      ["/api/git/check", "POST", { ids: ["id-1", "id-2"] }],
      ["/api/git/update", "POST", { ids: ["id-1"] }],
      ["/api/todds/status", "GET", null],
      ["/api/todds/open-folder", "POST", {}],
      ["/api/todds/install", "POST", { reinstall: true }],
      ["/api/todds/update/check", "POST", {}],
      ["/api/todds/run", "POST", { action: "clean" }],
      [
        "/api/textures/convert",
        "POST",
        {
          ids: ["a"],
          options: {
            backend: "rust",
            format: "bc7",
            mipmaps: false,
            fix_size: true,
            overwrite: "rename",
          },
        },
      ],
    ]);
  });
});

describe("ZIP 安装 API 契约", () => {
  it("URL 安装发送 JSON；上传发送原始字节并保留 application/zip", async () => {
    const fetchImpl = vi.fn(async () => jsonResponse({ task_id: "t-1" }, 202));
    const api = createApi({ baseUrl: "http://x", token: "tok", fetchImpl });
    await api.installZipFromUrl({ url: "https://example.com/Mod.zip", conflict: "skip" });
    const bytes = new Uint8Array([0x50, 0x4b, 0x03, 0x04]);
    await api.installZipUpload("Local Mod.zip", bytes, "overwrite");

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    const urlCall = calls[0];
    const uploadCall = calls[1];
    expect(urlCall).toBeTruthy();
    expect(uploadCall).toBeTruthy();
    if (!urlCall || !uploadCall) return;
    expect(urlCall[0]).toBe("http://x/api/mods/install-zip");
    expect(urlCall[1].method).toBe("POST");
    expect(urlCall[1].body).toBe(
      JSON.stringify({ url: "https://example.com/Mod.zip", conflict: "skip" }),
    );
    expect(new Headers(urlCall[1].headers).get("Content-Type")).toBe("application/json");

    expect(uploadCall[0]).toBe(
      "http://x/api/mods/install-zip/upload?name=Local+Mod.zip&conflict=overwrite",
    );
    expect(uploadCall[1].method).toBe("POST");
    const uploadHeaders = new Headers(uploadCall[1].headers);
    expect(uploadHeaders.get("Content-Type")).toBe("application/zip");
    expect(uploadHeaders.get(TOKEN_HEADER)).toBe("tok");
    expect(uploadCall[1].body).toBeInstanceOf(Uint8Array);
    expect([...(uploadCall[1].body as Uint8Array)]).toEqual([...bytes]);
  });
});

describe("resolveMediaUrl", () => {
  it("相对地址拼 baseUrl，绝对地址原样返回", () => {
    expect(resolveMediaUrl("http://127.0.0.1:1", "/api/mods/x/preview")).toBe(
      "http://127.0.0.1:1/api/mods/x/preview",
    );
    expect(resolveMediaUrl("http://127.0.0.1:1", "https://cdn.example/a.png")).toBe(
      "https://cdn.example/a.png",
    );
    expect(resolveMediaUrl("http://127.0.0.1:1", null)).toBeNull();
  });
});

describe("SseParser", () => {
  it("跨 chunk 的事件能正确拼起来", () => {
    const parser = new SseParser();
    const first = parser.push('event: task\ndata: {"type":"task","task":{"id":"1"');
    expect(first).toEqual([]);
    const second = parser.push(
      ',"kind":"sort","status":"running","progress":10,"message":"","started_at":1,"finished_at":null}}\n\n',
    );
    expect(second).toHaveLength(1);
    expect(second[0]).toMatchObject({ type: "task", task: { id: "1", progress: 10 } });
  });

  it("支持多行 data、注释行与无 type 时回退 event 名", () => {
    const parser = new SseParser();
    const events = parser.push(
      ': keep-alive\n\nevent: mods_changed\ndata: {"lists":["active"]}\n\n',
    );
    expect(events).toEqual([{ type: "mods_changed", lists: ["active"] }] as ServerEvent[]);
  });

  it("坏 JSON 与空事件被忽略，不打断后续事件", () => {
    const parser = new SseParser();
    const events = parser.push('data: {oops\n\ndata: {"type":"dbs_changed"}\n\n');
    expect(events).toEqual([{ type: "dbs_changed" }]);
  });
});

describe("subscribeEvents", () => {
  it("用 fetch 流式读取并带上 token 头", async () => {
    const payload = 'data: {"type":"dbs_changed"}\n\n';
    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new TextEncoder().encode(payload));
        controller.close();
      },
    });
    const fetchImpl = vi.fn(async () => new Response(stream, { status: 200 })) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "secret", fetchImpl });

    const seen: ServerEvent[] = [];
    await api.subscribeEvents((event) => seen.push(event));

    expect(seen).toEqual([{ type: "dbs_changed" }]);
    const [url, init] = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls[0] as [
      string,
      RequestInit,
    ];
    expect(url).toBe("http://x/api/events");
    expect(new Headers(init.headers).get(TOKEN_HEADER)).toBe("secret");
    expect(new Headers(init.headers).get("Accept")).toBe("text/event-stream");
  });
});

describe("实例路径端点", () => {
  it("GET / PATCH / POST 分别打到 /api/instance 与 /api/instance/autodetect", async () => {
    const fetchImpl = vi.fn(async () =>
      jsonResponse({ name: "Default", game_folder: "C:/Game" }),
    ) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "secret", fetchImpl });

    await api.getInstance();
    await api.patchInstancePaths({ game_folder: "C:/Game" });
    await api.detectInstancePaths();

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    const [getUrl, getInit] = calls[0]!;
    const [patchUrl, patchInit] = calls[1]!;
    const [detectUrl, detectInit] = calls[2]!;
    expect(getUrl).toBe("http://x/api/instance");
    expect(getInit.method).toBeUndefined();
    expect(patchUrl).toBe("http://x/api/instance");
    expect(patchInit.method).toBe("PATCH");
    expect(patchInit.body).toBe(JSON.stringify({ game_folder: "C:/Game" }));
    expect(detectUrl).toBe("http://x/api/instance/autodetect");
    expect(detectInit.method).toBe("POST");
  });
});

describe("可用性端点", () => {
  it("GET 读取快照，POST 触发重新检测", async () => {
    const snapshot = {
      checked_at: 1700000000,
      stale: false,
      paths: {},
      sources: {},
    };
    const fetchImpl = vi.fn(async () => jsonResponse(snapshot)) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "secret", fetchImpl });

    await expect(api.getSettingsAvailability()).resolves.toEqual(snapshot);
    await expect(api.checkSettingsAvailability()).resolves.toEqual(snapshot);

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    const [getUrl, getInit] = calls[0]!;
    const [postUrl, postInit] = calls[1]!;
    expect(getUrl).toBe("http://x/api/settings/availability");
    expect(getInit.method).toBeUndefined();
    expect(postUrl).toBe("http://x/api/settings/availability/check");
    expect(postInit.method).toBe("POST");
    expect(postInit.body).toBe("{}");
  });
});

describe("模组 aux 端点", () => {
  it("PATCH /api/mods/{id}/aux 编码 path_hash 并提交 JSON 体", async () => {
    const detail = {
      id: "mod 1",
      ignore_warnings: true,
      color: "#aabbcc",
      tags: ["qol"],
      notes: "备注",
    };
    const fetchImpl = vi.fn(async () => jsonResponse(detail)) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "secret", fetchImpl });

    const patch = { color: "#aabbcc", tags: ["QoL", "qol"], notes: "备注", ignore_warnings: true };
    await expect(api.patchModAux("mod/1", patch)).resolves.toEqual(detail);

    const [url, init] = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls[0] as [
      string,
      RequestInit,
    ];
    expect(url).toBe("http://x/api/mods/mod%2F1/aux");
    expect(init.method).toBe("PATCH");
    expect(init.body).toBe(JSON.stringify(patch));
  });

  it("只读 409 保留 server 错误码", async () => {
    const fetchImpl = vi.fn(async () =>
      jsonResponse({ code: "conflict", message: "设置处于只读模式" }, 409),
    ) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "", fetchImpl });

    await expect(api.patchModAux("abc", { notes: "x" })).rejects.toMatchObject({
      code: "conflict",
      status: 409,
    });
  });
});

describe("模组删除端点", () => {
  it("POST /api/mods/delete 提交 action 与 ids", async () => {
    const result = {
      deleted: ["a"],
      failed: [],
      skipped: [],
      subscription_task_id: null,
      warning: null,
    };
    const fetchImpl = vi.fn(async () => jsonResponse(result)) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "secret", fetchImpl });

    await expect(api.deleteMods("delete_keep_dds", ["a"])).resolves.toEqual(result);

    const [url, init] = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls[0] as [
      string,
      RequestInit,
    ];
    expect(url).toBe("http://x/api/mods/delete");
    expect(init.method).toBe("POST");
    expect(JSON.parse(String(init.body))).toEqual({
      action: "delete_keep_dds",
      ids: ["a"],
    });
  });
});

describe("启动与模组列表导入导出端点", () => {
  it("launch / import / export 使用约定的方法、路径、请求体与模式参数", async () => {
    const replaceResult = {
      active: ["h1"],
      inactive: [],
      missing: [],
      skipped: [],
      changed: true,
      mode: "replace",
      appended: [],
      already_active: [],
      missing_items: [],
    };
    const uploadResult = { ...replaceResult, active: ["h2"] };
    const appendResult = {
      ...replaceResult,
      active: ["h3"],
      mode: "append",
      appended: ["h3"],
      already_active: ["h1"],
      missing: ["ghost.mod"],
      missing_items: [
        { package_id: "ghost.mod", name: "Ghost Mod", published_file_id: "444" },
      ],
    };
    const uploadAppendResult = { ...appendResult, active: ["h4"] };
    const responses = [
      jsonResponse({ task_id: "launch-1" }, 202),
      jsonResponse(replaceResult),
      jsonResponse(uploadResult),
      jsonResponse({ content: "<ModsConfigData />" }),
      jsonResponse(appendResult),
      jsonResponse(uploadAppendResult),
      jsonResponse({ content: "# riman-share-list v1\n- Mod | a.mod | -\n" }),
    ];
    const fetchImpl = vi.fn(async () => responses.shift()!) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "secret", fetchImpl });

    await expect(api.launchGame()).resolves.toEqual({ task_id: "launch-1" });
    await expect(api.importModList("save", "<savegame />")).resolves.toEqual(replaceResult);
    const saveBlob = new Blob(["<savegame />"]);
    await expect(api.importModListUpload("save", saveBlob)).resolves.toEqual(uploadResult);
    await expect(api.exportModList()).resolves.toEqual({ content: "<ModsConfigData />" });
    await expect(api.importModList("share", "- a.mod", "append")).resolves.toEqual(appendResult);
    await expect(api.importModListUpload("save", saveBlob, "append")).resolves.toEqual(
      uploadAppendResult,
    );
    await expect(api.exportModList("share")).resolves.toEqual({
      content: "# riman-share-list v1\n- Mod | a.mod | -\n",
    });

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/launch",
      "http://x/api/mods/import",
      "http://x/api/mods/import/upload?format=save",
      "http://x/api/mods/export",
      "http://x/api/mods/import",
      "http://x/api/mods/import/upload?format=save&mode=append",
      "http://x/api/mods/export?format=share",
    ]);
    expect(calls[0]?.[1].method).toBe("POST");
    expect(JSON.parse(String(calls[0]?.[1].body))).toEqual({});
    expect(calls[1]?.[1].method).toBe("POST");
    expect(JSON.parse(String(calls[1]?.[1].body))).toEqual({
      format: "save",
      content: "<savegame />",
    });
    expect(calls[2]?.[1].method).toBe("POST");
    expect((calls[2]?.[1].headers as Headers).get("Content-Type")).toBe(
      "application/octet-stream",
    );
    expect(calls[2]?.[1].body).toBe(saveBlob);
    expect(calls[3]?.[1].method).toBeUndefined();
    expect(JSON.parse(String(calls[4]?.[1].body))).toEqual({
      format: "share",
      content: "- a.mod",
      mode: "append",
    });
    expect(calls[5]?.[1].body).toBe(saveBlob);
    expect(calls[6]?.[1].method).toBeUndefined();
  });
});

describe("模组检查端点", () => {
  it("checkMods 走只读 GET /api/check 并返回完整报告", async () => {
    const report = {
      active_mods: 2,
      inactive_mods: 3,
      total_issues: 3,
      error_count: 1,
      warning_count: 1,
      info_count: 1,
      game_version: "1.5",
      missing_dependencies: [
        {
          owner_id: "mod-0001",
          owner_name: "Owner",
          owner_package_id: "owner.mod",
          owner_active: true,
          declared_package_id: "missing.mod",
          declared_name: "Missing",
          kind: "not_installed",
          resolved_id: null,
          resolved_name: null,
          resolved_package_id: null,
        },
      ],
      incompatibilities: [],
      load_order_violations: [],
      invalid_mods: [],
      duplicate_packages: [],
      cycles: [],
      unknown_active_paths: 0,
      version_issues: [
        {
          id: "mod-0002",
          name: "Old Mod",
          package_id: "old.mod",
          active: true,
          code: "version_mismatch",
          supported_versions: ["1.4"],
        },
        {
          id: "mod-0003",
          name: "Replaced Mod",
          package_id: "replaced.mod",
          active: false,
          code: "use_this_instead",
          supported_versions: ["1.5"],
          replacement: {
            name: "New Mod",
            author: "Author",
            package_id: "new.mod",
            workshop_id: "123",
            versions: ["1.5"],
          },
        },
      ],
      config_issues: [
        {
          code: "path_missing",
          severity: "info",
          field: "workshop_folder",
        },
      ],
    };
    const fetchImpl = vi.fn(async () => jsonResponse(report)) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await expect(api.checkMods()).resolves.toEqual(report);
    const [url, init] = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls[0] as [
      string,
      RequestInit,
    ];
    expect(url).toBe("http://x/api/check");
    expect(init.method).toBeUndefined();
    expect(new Headers(init.headers).get(TOKEN_HEADER)).toBe("t");
  });

  it("checkFixPlan 走只读 POST /api/check/fix-plan 并返回计划预览", async () => {
    const plan = {
      active: ["mod-0002", "mod-0001"],
      actions: [
        {
          kind: "enable",
          id: "mod-0002",
          package_id: "dep.mod",
          name: "Dep",
          reason: "missing_dependency",
          owner_id: "mod-0001",
          owner_package_id: "owner.mod",
        },
        { kind: "reorder", moved: 2, reason: "load_order" },
      ],
      after: { active_mods: 2, inactive_mods: 0, total_issues: 0 },
    };
    const fetchImpl = vi.fn(async () => jsonResponse(plan)) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await expect(api.checkFixPlan()).resolves.toEqual(plan);
    const [url, init] = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls[0] as [
      string,
      RequestInit,
    ];
    expect(url).toBe("http://x/api/check/fix-plan");
    expect(init.method).toBe("POST");
    expect(JSON.parse(String(init.body))).toEqual({});
    expect(new Headers(init.headers).get(TOKEN_HEADER)).toBe("t");
  });

  it("checkFixPlan 可传类别开关与排除动作（ADR 0037 P1）", async () => {
    const plan = { active: ["mod-0001"], actions: [], after: { total_issues: 1 } };
    const fetchImpl = vi.fn(async () => jsonResponse(plan)) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await expect(
      api.checkFixPlan({
        categories: ["dependency", "load_order"],
        exclude: ["enable:dep.mod", "reorder"],
      }),
    ).resolves.toEqual(plan);
    const [, init] = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls[0] as [
      string,
      RequestInit,
    ];
    expect(init.method).toBe("POST");
    expect(JSON.parse(String(init.body))).toEqual({
      categories: ["dependency", "load_order"],
      exclude: ["enable:dep.mod", "reorder"],
    });
  });
});

describe("数据根迁移端点（ADR 0014）", () => {
  it("settings health 走只读 GET 并返回数据根与迁移字段", async () => {
    const health = {
      schema_version: 0,
      status: "migration_required",
      read_only: true,
      reason: "legacy data detected",
      settings_file: "/home/u/.riman/settings.json",
      backup_dir: "/home/u/.riman/backups/settings",
      warnings: [],
      data_root: "/home/u/.riman",
      root_source: "default",
      migration_required: true,
      legacy_roots: ["/home/u/.local/share/RimSort"],
      pending_legacy: "/home/u/.local/share/RimSort",
      legacy_stats: { files: 3, bytes: 1024 },
    };
    const fetchImpl = vi.fn(async () => jsonResponse(health)) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await expect(api.getSettingsHealth()).resolves.toEqual(health);
    const [url, init] = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls[0] as [
      string,
      RequestInit,
    ];
    expect(url).toBe("http://x/api/settings/health");
    expect(init.method).toBeUndefined();
    expect(new Headers(init.headers).get(TOKEN_HEADER)).toBe("t");
  });

  it("migrateData 发送严格 {mode} 并返回迁移报告", async () => {
    const report = {
      schema_version: 1,
      migrated_at: "2026-01-02T03:04:05Z",
      source_root: "/old",
      target_root: "/home/u/.riman",
      mode: "config",
      files: 2,
      bytes: 900,
      rewritten: [],
      warnings: [],
    };
    const fetchImpl = vi.fn(async () => jsonResponse(report)) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await expect(api.migrateData("config")).resolves.toEqual(report);
    const [url, init] = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls[0] as [
      string,
      RequestInit,
    ];
    expect(url).toBe("http://x/api/data/migrate");
    expect(init.method).toBe("POST");
    expect(JSON.parse(String(init.body))).toEqual({ mode: "config" });
    expect(new Headers(init.headers).get(TOKEN_HEADER)).toBe("t");
  });

  it("initializeData 走 POST /api/data/initialize 并返回 initialized", async () => {
    const fetchImpl = vi.fn(async () => jsonResponse({ initialized: true })) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await expect(api.initializeData()).resolves.toEqual({ initialized: true });
    const [url, init] = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls[0] as [
      string,
      RequestInit,
    ];
    expect(url).toBe("http://x/api/data/initialize");
    expect(init.method).toBe("POST");
    expect(new Headers(init.headers).get(TOKEN_HEADER)).toBe("t");
  });

  it("buildDb / compareDb / mergeDb 使用 ADR 0016 契约", async () => {
    const report = {
      total_a: 2,
      total_b: 3,
      discrepancies: [{ mod_id: "101", name: "Alpha", deps_a: ["102"], deps_b: ["102", "999"] }],
    };
    const merged = { entries: 3, message: "Steam 库已合并：3 条" };
    const responses = [
      jsonResponse({ task_id: "build-1" }, 202),
      jsonResponse({ task_id: "build-2" }, 202),
      jsonResponse(report),
      jsonResponse(merged),
    ];
    const fetchImpl = vi.fn(async () => responses.shift()!) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await expect(
      api.buildDb({ include_dlc_deps: false, update_existing: true }),
    ).resolves.toEqual({ task_id: "build-1" });
    await expect(api.buildDb()).resolves.toEqual({ task_id: "build-2" });
    await expect(
      api.compareDb(
        { kind: "current" },
        { kind: "backup", name: "steamDB-1.json" },
      ),
    ).resolves.toEqual(report);
    await expect(
      api.mergeDb(
        { kind: "current" },
        { kind: "backup", name: "steamDB-1.json" },
      ),
    ).resolves.toEqual(merged);

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/dbs/build",
      "http://x/api/dbs/build",
      "http://x/api/dbs/compare",
      "http://x/api/dbs/merge",
    ]);
    expect(calls.every(([, init]) => init.method === "POST")).toBe(true);
    expect(JSON.parse(String(calls[0]?.[1].body))).toEqual({
      include_dlc_deps: false,
      update_existing: true,
    });
    expect(JSON.parse(String(calls[1]?.[1].body))).toEqual({});
    const ref = { kind: "backup", name: "steamDB-1.json" };
    expect(JSON.parse(String(calls[2]?.[1].body))).toEqual({
      a: { kind: "current" },
      b: ref,
    });
    expect(JSON.parse(String(calls[3]?.[1].body))).toEqual({
      base: { kind: "current" },
      source: ref,
    });
  });

  it("日志工具 API 读取 ACF、搜索文件并按 token 打开", async () => {
    const fetchImpl = vi.fn(async (url: string) => {
      if (url.endsWith("/api/logs/acf")) {
        return jsonResponse({ items: [], sources: [] });
      }
      if (url.endsWith("/api/search/files")) {
        return jsonResponse({
          results: [],
          scanned_files: 1,
          skipped_files: 0,
          truncated: false,
          took_ms: 2,
        });
      }
      return jsonResponse({ opened: true });
    }) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "secret", fetchImpl });

    await expect(api.getAcfLog()).resolves.toEqual({ items: [], sources: [] });
    await expect(
      api.searchFiles({ query: "Vanilla", scope: "active", use_regex: true, limit: 50 }),
    ).resolves.toMatchObject({ scanned_files: 1 });
    await expect(api.openFile("f1", true)).resolves.toEqual({ opened: true });

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/logs/acf",
      "http://x/api/search/files",
      "http://x/api/files/open",
    ]);
    expect(calls[0]?.[1].method).toBeUndefined();
    expect(calls[1]?.[1].method).toBe("POST");
    expect(JSON.parse(String(calls[1]?.[1].body))).toEqual({
      query: "Vanilla",
      scope: "active",
      use_regex: true,
      limit: 50,
    });
    expect(JSON.parse(String(calls[2]?.[1].body))).toEqual({ token: "f1", reveal: true });
  });

  it("问题排查 API 读取审计并携带 confirm 执行动作", async () => {
    const fetchImpl = vi.fn(async (url: string) => {
      if (url.endsWith("/api/troubleshoot/audit")) {
        return jsonResponse({ checks: [{ key: "acf_readable", status: "ok" }] });
      }
      return jsonResponse({ action: "verify_game_files", message: "ok" });
    }) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "secret", fetchImpl });

    await expect(api.getTroubleshootAudit()).resolves.toEqual({
      checks: [{ key: "acf_readable", status: "ok" }],
    });
    await expect(api.applyTroubleshoot("verify_game_files", true)).resolves.toEqual({
      action: "verify_game_files",
      message: "ok",
    });

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/troubleshoot/audit",
      "http://x/api/troubleshoot/apply",
    ]);
    expect(calls[0]?.[1].method).toBeUndefined();
    expect(calls[1]?.[1].method).toBe("POST");
    expect(JSON.parse(String(calls[1]?.[1].body))).toEqual({
      action: "verify_game_files",
      confirm: true,
    });
  });

  it("SSE 解析 migration_progress（含失败 error 字段）", () => {
    const parser = new SseParser();
    const events = parser.push(
      'event: migration_progress\ndata: {"copied_bytes":64,"total_bytes":128,"files_done":1,"files_total":2,"phase":"copying"}\n\n' +
        'event: migration_progress\ndata: {"copied_bytes":64,"total_bytes":128,"files_done":1,"files_total":2,"phase":"failed","error":"disk full"}\n\n',
    );
    expect(events).toEqual([
      {
        type: "migration_progress",
        phase: "copying",
        copied_bytes: 64,
        total_bytes: 128,
        files_done: 1,
        files_total: 2,
      },
      {
        type: "migration_progress",
        phase: "failed",
        copied_bytes: 64,
        total_bytes: 128,
        files_done: 1,
        files_total: 2,
        error: "disk full",
      },
    ] as ServerEvent[]);
  });

  it("读取 Workshop 可更新列表（只读 GET，携带 token）", async () => {
    const payload = {
      items: [
        {
          id: "mod-1",
          published_file_id: "111",
          name: "Alpha",
          package_id: "alpha.mod",
          source: "workshop",
          internal_time: 100,
          external_time: 200,
          state: "update_available",
        },
      ],
    };
    const fetchImpl = vi.fn(async () => jsonResponse(payload)) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "secret", fetchImpl });

    await expect(api.getWorkshopUpdates()).resolves.toEqual(payload);
    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls[0]?.[0]).toBe("http://x/api/steam/workshop/updates");
    expect(calls[0]?.[1].method).toBeUndefined();
    const headers = calls[0]?.[1].headers as Headers;
    expect(headers.get("X-Riman-Token")).toBe("secret");
  });
  it("活动列表分隔线 GET / PUT 走受保护端点并提交 items", async () => {
    const payload = { items: [{ id: "d1", label: "核心", after: null }] };
    const fetchImpl = vi.fn(async () => jsonResponse(payload)) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "secret", fetchImpl });

    await expect(api.getModDividers()).resolves.toEqual(payload);
    await expect(api.putModDividers(payload)).resolves.toEqual(payload);

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/mods/dividers",
      "http://x/api/mods/dividers",
    ]);
    expect(calls[0]?.[1].method).toBeUndefined();
    expect(calls[1]?.[1].method).toBe("PUT");
    expect(JSON.parse(String(calls[1]?.[1].body))).toEqual(payload);
    expect(new Headers(calls[1]?.[1].headers).get(TOKEN_HEADER)).toBe("secret");
  });

  it("分组 / 联动 / 标签端点走约定的方法、路径与请求体（ADR 0031 / 0032）", async () => {
    const fetchImpl = vi.fn(async () => jsonResponse({})) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "secret", fetchImpl });

    await api.listGroups();
    await api.createGroup({ name: "战斗", color: "#ff8800" });
    await api.updateGroup(3, { name: "新名字" });
    await api.deleteGroup(3);
    await api.reorderGroups([2, 1]);
    await api.setModGroup(["a", "b"], 2);
    await api.getModLinks();
    await api.linkMods(["a", "b"]);
    await api.unlinkMods(["a"]);
    await api.listTags();
    await api.renameTag("old", "new");
    await api.deleteTag("old");

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/groups",
      "http://x/api/groups",
      "http://x/api/groups/3",
      "http://x/api/groups/3",
      "http://x/api/groups/order",
      "http://x/api/mods/group",
      "http://x/api/mod-links",
      "http://x/api/mod-links",
      "http://x/api/mod-links/unlink",
      "http://x/api/tags",
      "http://x/api/tags/rename",
      "http://x/api/tags/delete",
    ]);
    expect(calls.map(([, init]) => init.method ?? "GET")).toEqual([
      "GET",
      "POST",
      "PATCH",
      "DELETE",
      "PUT",
      "POST",
      "GET",
      "POST",
      "POST",
      "GET",
      "POST",
      "POST",
    ]);
    expect(JSON.parse(String(calls[1]?.[1].body))).toEqual({ name: "战斗", color: "#ff8800" });
    expect(JSON.parse(String(calls[2]?.[1].body))).toEqual({ name: "新名字" });
    expect(JSON.parse(String(calls[4]?.[1].body))).toEqual({ ids: [2, 1] });
    expect(JSON.parse(String(calls[5]?.[1].body))).toEqual({ ids: ["a", "b"], group_id: 2 });
    expect(JSON.parse(String(calls[7]?.[1].body))).toEqual({ ids: ["a", "b"] });
    expect(JSON.parse(String(calls[8]?.[1].body))).toEqual({ ids: ["a"] });
    expect(JSON.parse(String(calls[10]?.[1].body))).toEqual({ from: "old", to: "new" });
    expect(JSON.parse(String(calls[11]?.[1].body))).toEqual({ tag: "old" });
    expect(new Headers(calls[0]?.[1].headers).get(TOKEN_HEADER)).toBe("secret");
  });
});

describe("config backups API (ADR 0036)", () => {
  it("list 用 GET，restore 用 POST 发送 id", async () => {
    const responses = [
      jsonResponse({ items: [{ id: "ModsConfig-1.xml", created_at: 1700000000, mod_count: 2 }] }),
      jsonResponse({ task_id: "task-restore" }),
    ];
    const fetchImpl = vi.fn(async () => responses.shift()!) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    const listed = await api.listConfigBackups();
    expect(listed.items).toEqual([
      { id: "ModsConfig-1.xml", created_at: 1700000000, mod_count: 2 },
    ]);
    await expect(api.restoreConfigBackup("ModsConfig-1.xml")).resolves.toEqual({
      task_id: "task-restore",
    });

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/mods/config-backups",
      "http://x/api/mods/config-restore",
    ]);
    expect(calls[1]?.[1].method).toBe("POST");
    expect(JSON.parse(String(calls[1]?.[1].body))).toEqual({ id: "ModsConfig-1.xml" });
  });

  it("getConfigBackupDiff 用 GET 并对 id 做 URL 编码（ADR 0036 P1）", async () => {
    const diff = {
      id: "ModsConfig 1+2.xml",
      added_count: 1,
      removed_count: 0,
      moved_count: 0,
      added: [{ id: "mod-1", package_id: "a.b", name: "B", installed: true }],
      removed: [],
      moved: [],
    };
    const fetchImpl = vi.fn(async () => jsonResponse(diff)) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await expect(api.getConfigBackupDiff("ModsConfig 1+2.xml")).resolves.toEqual(diff);
    const [url, init] = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls[0] as [
      string,
      RequestInit,
    ];
    expect(url).toBe("http://x/api/mods/config-backup-diff?id=ModsConfig%201%2B2.xml");
    expect(init.method).toBeUndefined();
    expect(new Headers(init.headers).get(TOKEN_HEADER)).toBe("t");
  });
});

describe("saves API (ADR 0039 P1)", () => {
  it("list 用 GET，detail 对文件名做 URL 编码且不拼接路径", async () => {
    const list = {
      available: true,
      items: [
        {
          id: "Colony (Permadeath).rws",
          name: "Colony (Permadeath)",
          colony: "Colony",
          modified_at: 1700000000,
          size: 1024,
          game_version: "1.5.4243",
          mod_count: 2,
        },
      ],
    };
    const detail = {
      ...list.items[0],
      mods: [
        {
          package_id: "a.mod",
          name: "A",
          path_hash: "p-a",
          group: "same",
          invalid: false,
        },
      ],
      active_order: ["p-a"],
      extra_active_count: 0,
    };
    const responses = [jsonResponse(list), jsonResponse(detail)];
    const fetchImpl = vi.fn(async () => responses.shift()!) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await expect(api.listSaves()).resolves.toEqual(list);
    await expect(api.getSaveDetail("Colony (Permadeath).rws")).resolves.toEqual(detail);

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/saves",
      "http://x/api/saves/detail?id=Colony%20(Permadeath).rws",
    ]);
    expect(calls[0]?.[1].method).toBeUndefined();
    expect(calls[1]?.[1].method).toBeUndefined();
  });

  it("读取行内诊断与关系响应，关系 id 做 URL 编码", async () => {
    const diagnostics = {
      items: [{ id: "hash-a", kinds: ["missing_dependency", "duplicate"] }],
    };
    const relations = {
      id: "hash/a b",
      dependencies: ["dep"],
      dependents: [],
      linked: [],
      translations: [],
    };
    const responses = [jsonResponse(diagnostics), jsonResponse(relations)];
    const fetchImpl = vi.fn(async () => responses.shift()!) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await expect(api.getModDiagnostics()).resolves.toEqual(diagnostics);
    await expect(api.getModRelations("hash/a b")).resolves.toEqual(relations);

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/mods/diagnostics",
      "http://x/api/mods/relations?id=hash%2Fa%20b",
    ]);
    expect(calls[0]?.[1].method).toBeUndefined();
    expect(calls[1]?.[1].method).toBeUndefined();
  });
});

describe("textures API (ADR 0041)", () => {
  it("估算 / 清单 / 详情 / 回滚使用约定方法与路径，详情 id 做 URL 编码", async () => {
    const estimate = {
      total_bytes: 1024,
      texture_count: 2,
      skipped_count: 1,
      items: [{ id: "a", name: "A", bytes: 1024, texture_count: 2 }],
    };
    const list = { items: [] };
    const detail = {
      id: "m-1-a b",
      created_at: 1766000000,
      source: "texture_convert",
      backend: "rust",
      format: "auto",
      max_edge: 1024,
      file_count: 0,
      total_bytes: 0,
      rolled_back_at: null,
      entries: [],
    };
    const responses = [
      jsonResponse(estimate),
      jsonResponse(list),
      jsonResponse(detail),
      jsonResponse({ task_id: "task-rollback" }),
    ];
    const fetchImpl = vi.fn(async () => responses.shift()!) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await expect(api.getTextureEstimate()).resolves.toEqual(estimate);
    await expect(api.listTextureManifests()).resolves.toEqual(list);
    await expect(api.getTextureManifest("m-1-a b")).resolves.toEqual(detail);
    await expect(api.rollbackTextureManifest("m-1-a b")).resolves.toEqual({
      task_id: "task-rollback",
    });

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/textures/estimate",
      "http://x/api/textures/manifests",
      "http://x/api/textures/manifests/m-1-a%20b",
      "http://x/api/textures/rollback",
    ]);
    expect(calls.slice(0, 3).map(([, init]) => init.method)).toEqual([
      undefined,
      undefined,
      undefined,
    ]);
    expect(calls[3]?.[1].method).toBe("POST");
    expect(JSON.parse(String(calls[3]?.[1].body))).toEqual({ id: "m-1-a b" });
    expect(new Headers(calls[3]?.[1].headers).get(TOKEN_HEADER)).toBe("t");
  });

  it("runTextureConvert 透传 max_edge 与 null", async () => {
    const fetchImpl = vi.fn(async () => jsonResponse({ task_id: "task-convert" })) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await api.runTextureConvert({ ids: ["a"], options: { backend: "rust", max_edge: 1024 } });
    await api.runTextureConvert({ ids: ["a"], options: { backend: "rust", max_edge: null } });

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(JSON.parse(String(calls[0]?.[1].body))).toEqual({
      ids: ["a"],
      options: { backend: "rust", max_edge: 1024 },
    });
    expect(JSON.parse(String(calls[1]?.[1].body))).toEqual({
      ids: ["a"],
      options: { backend: "rust", max_edge: null },
    });
  });
});

describe("bisect & load history API (ADR 0042)", () => {
  it("bisect 四个端点使用约定路径、方法与 payload", async () => {
    const session = {
      id: "b-1",
      instance_name: "Demo",
      started_at: 1763000000,
      round_number: 1,
      total_candidates: 4,
      remaining_count: 4,
      disabled: [],
      remaining: [],
      test_active: [],
      result: null,
    };
    const responses = [
      jsonResponse({ active: false, session: null }),
      jsonResponse(session),
      jsonResponse({ active: true, session }),
      jsonResponse({ active: false, result: { kind: "single", mods: [] } }),
      jsonResponse({ active: false, restored: true }),
    ];
    const fetchImpl = vi.fn(async () => responses.shift()!) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await api.getBisect();
    await api.startBisect();
    await api.answerBisect("persists");
    await api.answerBisect("gone");
    await api.cancelBisect();

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/bisect",
      "http://x/api/bisect/start",
      "http://x/api/bisect/answer",
      "http://x/api/bisect/answer",
      "http://x/api/bisect/cancel",
    ]);
    expect(calls.map(([, init]) => init.method)).toEqual([
      undefined,
      "POST",
      "POST",
      "POST",
      "POST",
    ]);
    expect(calls.slice(1).map(([, init]) => JSON.parse(String(init.body)))).toEqual([
      {},
      { answer: "persists" },
      { answer: "gone" },
      {},
    ]);
  });

  it("load history 查询限制 limit 范围，sync 使用 POST", async () => {
    const history = { available: true, total: 0, entries: [], mod_estimates: [] };
    const responses = [
      jsonResponse(history),
      jsonResponse(history),
      jsonResponse({ recorded: false, reason: "duplicate" }),
    ];
    const fetchImpl = vi.fn(async () => responses.shift()!) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });

    await api.getLoadHistory(500);
    await api.getLoadHistory(-2);
    await api.syncLoadHistory();

    const calls = (fetchImpl as unknown as ReturnType<typeof vi.fn>).mock.calls as [
      string,
      RequestInit,
    ][];
    expect(calls.map(([url]) => url)).toEqual([
      "http://x/api/load-history?limit=200",
      "http://x/api/load-history?limit=1",
      "http://x/api/load-history/sync",
    ]);
    expect(calls[2]?.[1].method).toBe("POST");
    expect(JSON.parse(String(calls[2]?.[1].body))).toEqual({});
  });
});

describe("bisect API errors (ADR 0042)", () => {
  it("解析 409 bisect_active 错误体", async () => {
    const fetchImpl = vi.fn(async () =>
      new Response(JSON.stringify({ code: "bisect_active", message: "二分排查进行中", details: null }), {
        status: 409,
        headers: { "content-type": "application/json" },
      }),
    ) as unknown as typeof fetch;
    const api = createApi({ baseUrl: "http://x", token: "t", fetchImpl });
    await expect(api.startBisect()).rejects.toMatchObject({
      code: "bisect_active",
      status: 409,
    });
  });
});
