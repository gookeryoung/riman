import { describe, expect, it } from "vitest";

import { createMockApi } from "./mockApi";

describe("mockApi ADR 0016", () => {
  it("设置摘要暴露 20 个外部来源字段并可持久化修改", async () => {
    const api = createMockApi();
    const settings = await api.getSettings();
    for (const key of [
      "external_steam_metadata_source",
      "external_steam_metadata_file_path",
      "external_steam_metadata_url",
      "external_steam_metadata_repo",
      "external_community_rules_metadata_source",
      "external_no_version_warning_repo_path",
      "external_use_this_instead_file_path",
      "external_rimworld_versions_url",
    ]) {
      expect(settings).toHaveProperty(key);
      expect(typeof settings[key as keyof typeof settings]).toBe("string");
    }
    expect(settings.external_steam_metadata_source).toBe("Configured URL");
    const patched = await api.patchSettings({
      external_use_this_instead_metadata_source: "Disabled",
      external_community_rules_metadata_file_path: "/tmp/rules.json",
    });
    expect(patched.external_use_this_instead_metadata_source).toBe("Disabled");
    expect((await api.getSettings()).external_community_rules_metadata_file_path).toBe(
      "/tmp/rules.json",
    );
  });

  it("列表与详情带机器码警告和替代提示，规则数据含 incompatibleWith", async () => {
    const api = createMockApi();
    const bootstrap = await api.bootstrap();
    const steam = bootstrap.dbs.find((db) => db.key === "steam");
    expect(steam?.backups.length).toBeGreaterThan(0);

    const list = await api.listMods({
      list: "active",
      query: "",
      field: "name",
      sources: ["workshop", "local", "expansion", "steamcmd", "git", "unknown"],
      type: "all",
      tags: [],
      tag_mode: "all",
      include_no_tags: false,
      sort: null,
      desc: false,
      offset: 0,
      limit: 10_000,
    });
    const warned = list.items.find((item) => item.warnings.includes("use_this_instead"));
    expect(warned).toBeDefined();
    const detail = await api.getMod(warned!.id);
    expect(detail.replacement?.name).toContain("Continued");

    const community = await api.getRules("community");
    const withIncompatible = Object.values(community.rules).find(
      (rule) => rule.incompatibleWith && Object.keys(rule.incompatibleWith).length > 0,
    );
    expect(withIncompatible).toBeDefined();
    const ref = Object.values(withIncompatible!.incompatibleWith!)[0];
    expect(ref?.comment).toBeTruthy();
  });

  it("模组检查返回分类计数与版本 / 配置样例", async () => {
    const api = createMockApi();
    const report = await api.checkMods();
    expect(report.total_issues).toBe(report.error_count + report.warning_count + report.info_count);
    expect(report.game_version).toBe("1.5");
    expect(
      report.version_issues.some(
        (item) => item.code === "version_mismatch" && item.supported_versions.length > 0,
      ),
    ).toBe(true);
    expect(
      report.version_issues.some((item) => item.code === "use_this_instead" && item.replacement),
    ).toBe(true);
    expect(
      report.config_issues.some(
        (item) => item.code === "path_missing" && item.field === "workshop_folder",
      ),
    ).toBe(true);
    expect(
      report.config_issues.some(
        (item) => item.code === "duplicate_active_entry" && item.count === 2,
      ),
    ).toBe(true);
  });

  it("DB Builder 的 Build / Compare / Merge 在 mock 上可用", async () => {
    const api = createMockApi();
    const ref = await api.buildDb({ include_dlc_deps: false, update_existing: false });
    const { items } = await api.listTasks();
    const task = items.find((item) => item.id === ref.task_id);
    expect(task?.kind).toBe("db");
    expect(task?.status).toBe("succeeded");
    expect(task?.message).toContain("Steam 库已构建");

    const bootstrap = await api.bootstrap();
    const steam = bootstrap.dbs.find((db) => db.key === "steam");
    expect(steam?.backups.length).toBeGreaterThan(0);
    const newest = steam!.backups[0]!;

    const report = await api.compareDb(
      { kind: "current" },
      { kind: "backup", name: newest },
    );
    expect(report.total_a).toBeGreaterThan(0);
    expect(report.total_b).toBeGreaterThan(0);
    expect(report.discrepancies.length).toBeGreaterThan(0);

    const merged = await api.mergeDb(
      { kind: "current" },
      { kind: "backup", name: newest },
    );
    expect(merged.entries).toBeGreaterThan(0);
    expect(merged.message).toContain("Steam 库已合并");

    await expect(
      api.compareDb({ kind: "current" }, { kind: "backup", name: "steamDB-404.json" }),
    ).rejects.toMatchObject({ code: "not_found", status: 404 });
  });

  it("删除模组在 mock 上跳过官方内容、保留 dds 动作条目并联动 Steam 任务", async () => {
    const { defaultQuery } = await import("../stores/mods.svelte");
    const api = createMockApi();
    const page = await api.listMods(defaultQuery("inactive"));
    const expansion = page.items.find((item) => item.source === "expansion");
    const work = page.items.find((item) => item.source === "workshop");
    const keep = page.items.find((item) => item.source === "local");
    expect(expansion).toBeTruthy();
    expect(work).toBeTruthy();
    expect(keep).toBeTruthy();
    if (!expansion || !work || !keep) return;

    const skipped = await api.deleteMods("delete", [expansion.id]);
    expect(skipped.deleted).toEqual([]);
    expect(skipped.skipped).toEqual([{ id: expansion.id, reason: "official_expansion" }]);

    const keepResult = await api.deleteMods("delete_keep_dds", [keep.id]);
    expect(keepResult.deleted).toEqual([keep.id]);
    expect((await api.listMods(defaultQuery("inactive"))).items.some((item) => item.id === keep.id)).toBe(true);

    const steam = await api.deleteMods("delete_unsubscribe", [work.id]);
    expect(steam.deleted).toEqual([work.id]);
    expect(steam.subscription_task_id).toBeTruthy();
    expect((await api.listMods(defaultQuery("inactive"))).items.some((item) => item.id === work.id)).toBe(false);
  });

  it("Workshop 更新列表 mock 返回三种状态并复用下载 / 重新订阅动作", async () => {
    const api = createMockApi();
    const list = await api.getWorkshopUpdates();
    expect(list.items.length).toBeGreaterThan(0);
    expect(new Set(list.items.map((item) => item.state))).toEqual(
      new Set(["update_available", "needs_download", "needs_check"]),
    );
    for (const item of list.items) {
      expect(item.published_file_id).toMatch(/^\d+$/);
      expect(["workshop", "steamcmd"]).toContain(item.source);
    }
    const pfid = list.items[0]!.published_file_id;
    await expect(api.downloadSteam([pfid])).resolves.toHaveProperty("task_id");
    const resub = await api.steamSubscription("resubscribe", [pfid]);
    expect(resub.task_id).toBeTruthy();
  });

  it("Git 更新 mock 支持检查、更新与参数校验", async () => {
    const api = createMockApi();
    const { defaultQuery } = await import("../stores/mods.svelte");
    const page = await api.listMods({ ...defaultQuery("inactive"), sources: ["git"] });
    const gitMod = page.items[0];
    expect(gitMod).toBeTruthy();
    if (!gitMod) return;

    const checkRef = await api.checkGitMods();
    const checkTask = (await api.listTasks()).items.find((item) => item.id === checkRef.task_id);
    expect(checkTask?.kind).toBe("git-check");
    expect(checkTask?.detail).toBeTruthy();
    const checkItems = (checkTask?.detail as { items: { id: string; status: string }[] }).items;
    expect(checkItems.length).toBeGreaterThan(0);
    expect(checkItems.some((item) => item.status === "update_available")).toBe(true);

    const updateRef = await api.updateGitMods([gitMod.id]);
    const updateTask = (await api.listTasks()).items.find((item) => item.id === updateRef.task_id);
    expect(updateTask?.kind).toBe("git-update");
    expect(updateTask?.detail).toMatchObject({ updated: 1, failed: 0 });

    await expect(api.updateGitMods([])).rejects.toMatchObject({ code: "invalid_request" });
    await expect(api.checkGitMods(["missing"])).rejects.toMatchObject({ code: "invalid_request" });
  });

  it("图片转 DDS mock 校验选模组 / 选项并返回 texture_convert 任务", async () => {
    const api = createMockApi();
    const { defaultQuery } = await import("../stores/mods.svelte");
    const page = await api.listMods({ ...defaultQuery("inactive") });
    const local = page.items.find((item) => item.source === "local" || item.source === "workshop");
    const expansion = page.items.find((item) => item.source === "expansion");
    expect(local).toBeTruthy();
    if (!local) return;

    const ref = await api.runTextureConvert({
      ids: [local.id],
      options: { format: "bc7", mipmaps: false, fix_size: true, overwrite: "rename" },
    });
    const task = (await api.listTasks()).items.find((item) => item.id === ref.task_id);
    expect(task?.kind).toBe("texture_convert");
    await expect(api.runTextureConvert({ ids: [] })).rejects.toMatchObject({
      code: "invalid_request",
    });
    await expect(api.runTextureConvert({ ids: ["missing"] })).rejects.toMatchObject({
      code: "not_found",
    });
    if (expansion) {
      await expect(api.runTextureConvert({ ids: [expansion.id] })).rejects.toMatchObject({
        code: "invalid_request",
      });
    }
  });

  it("ZIP 安装 mock 支持 URL / 上传、冲突 detail 与参数校验", async () => {
    const api = createMockApi();
    const { defaultQuery } = await import("../stores/mods.svelte");
    const page = await api.listMods({ ...defaultQuery("inactive") });
    const existing = page.items[0];
    expect(existing).toBeTruthy();
    if (!existing) return;

    const urlRef = await api.installZipFromUrl({
      url: "https://example.com/files/CoolMod.zip",
      conflict: "skip",
    });
    const urlTask = (await api.listTasks()).items.find((item) => item.id === urlRef.task_id);
    expect(urlTask?.kind).toBe("zip-install");
    expect(urlTask?.detail).toMatchObject({ installed: ["CoolMod"], skipped_files: 1 });

    const bytes = new Uint8Array([0x50, 0x4b, 0x03, 0x04]);
    const conflictRef = await api.installZipUpload(
      `${existing.id}.zip`,
      bytes,
      "abort",
    );
    const conflictTask = (await api.listTasks()).items.find(
      (item) => item.id === conflictRef.task_id,
    );
    expect(conflictTask?.status).toBe("failed");
    expect(conflictTask?.detail).toMatchObject({
      code: "zip_conflict",
      conflicts: [existing.id],
      conflict_count: 1,
    });

    const overwriteRef = await api.installZipUpload(`${existing.id}.zip`, bytes, "overwrite");
    const overwriteTask = (await api.listTasks()).items.find(
      (item) => item.id === overwriteRef.task_id,
    );
    expect(overwriteTask?.status).toBe("succeeded");
    expect(overwriteTask?.detail).toMatchObject({
      installed: [existing.id],
      overwritten_files: 1,
      backup_name: "zip-demo",
    });

    await expect(api.installZipFromUrl({ url: "ftp://example.com/a.zip" })).rejects.toMatchObject({
      code: "invalid_request",
    });
    await expect(api.installZipUpload("Bad.zip", new Uint8Array([1, 2, 3, 4]))).rejects.toMatchObject(
      { code: "invalid_request" },
    );
  });
});