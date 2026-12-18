import { describe, expect, it } from "vitest";

import { createMockApi } from "./mockApi";
import type { ModQuery } from "../types";
import { ALL_SOURCES } from "../types";

describe("mockApi ADR 0016", () => {
  it("崩溃排查返回结构化报告并带只读最近变更占位", async () => {
    const api = createMockApi();
    const report = await api.getCrashReport();
    expect(report.available).toBe(true);
    expect(["ok", "no_errors", "unattributed"]).toContain(report.status);
    expect(Array.isArray(report.candidates)).toBe(true);
    expect(report.candidates.length).toBeLessThanOrEqual(10);
    expect(report.recent_changes.backup_available).toBe(false);
    expect(report.scanned_bytes).toBe(report.size);
    expect(report.latest_save.available).toBe(true);
    expect(report.latest_save.save_id).toBe("Frontier (Permadeath).rws");
    expect(report.latest_save.order_changed).toBe(true);
    expect(report.latest_save.removed.some((item) => item.package_id === "ghost.example.mod")).toBe(true);
    expect(report.latest_save.added_count).toBeGreaterThan(0);
  });
  it("设置摘要暴露 20 个外部来源字段并可持久化修改", async () => {
    const api = createMockApi();
    const settings = await api.getSettings();
    for (const key of [
      "external_steam_metadata_source",
      "external_steam_metadata_file_path",
      "external_steam_metadata_url",
      "external_steam_metadata_repo",
      "external_community_rules_metadata_source",
      "external_community_rules_file_path",
      "external_community_rules_url",
      "external_community_rules_repo",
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
      external_community_rules_file_path: "/tmp/rules.json",
    });
    expect(patched.external_use_this_instead_metadata_source).toBe("Disabled");
    expect((await api.getSettings()).external_community_rules_file_path).toBe(
      "/tmp/rules.json",
    );
  });

  it("可用性快照默认未检测，检测后返回结果并在配置变动后失效", async () => {
    const api = createMockApi();
    const before = await api.getSettingsAvailability();
    expect(before.stale).toBe(true);
    expect(before.checked_at).toBeNull();
    expect(before.paths.game_folder.state).toBe("unknown");

    const checked = await api.checkSettingsAvailability();
    expect(checked.stale).toBe(false);
    expect(checked.checked_at).toBeTypeOf("number");
    expect(checked.paths.game_folder.state).toBe("available");
    expect(checked.sources.steam.state).toBe("available");
    expect(["available", "disabled", "unset", "unavailable"]).toContain(
      checked.sources.rimworld_versions.state,
    );
    expect(await api.getSettingsAvailability()).toEqual(checked);

    await api.patchSettings({ external_steam_metadata_source: "Disabled" });
    const stale = await api.getSettingsAvailability();
    expect(stale.stale).toBe(true);
    expect(stale.paths.game_folder.state).toBe("unknown");

    const rechecked = await api.checkSettingsAvailability();
    expect(rechecked.sources.steam.state).toBe("disabled");
  });

  it("列表支持 TODDS 转换筛选与排序，并带转换时间 / 来源（ADR 0025 P1）", async () => {
    const api = createMockApi();
    const base: ModQuery = {
      list: "inactive",
      query: "",
      field: "name",
      sources: ["workshop", "local", "expansion", "steamcmd", "git", "unknown"],
      type: "all",
      tags: [],
      tag_mode: "any",
      include_no_tags: false,
      todds: "all",
      group: null,
      sort: "todds_converted",
      desc: true,
      offset: 0,
      limit: 10_000,
    };
    const all = await api.listMods(base);
    const converted = await api.listMods({ ...base, todds: "converted" });
    expect(converted.total).toBeGreaterThan(0);
    expect(converted.total).toBeLessThanOrEqual(all.total);
    expect(converted.items.every((item) => item.todds_converted)).toBe(true);
    const unconverted = await api.listMods({ ...base, todds: "unconverted" });
    expect(unconverted.items.some((item) => item.todds_converted)).toBe(false);
    const first = converted.items[0]!;
    expect(first.todds_converted_at).toBeTypeOf("number");
    expect(["texture_convert", "todds_optimize", "launch_hook"]).toContain(
      first.todds_converted_source,
    );
    const sorted = await api.listMods(base);
    const firstUnconverted = sorted.items.findIndex((item) => !item.todds_converted);
    if (firstUnconverted >= 0) {
      expect(sorted.items.slice(firstUnconverted).every((item) => !item.todds_converted)).toBe(
        true,
      );
    }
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
      todds: "all",
      group: null,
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

  it("修复计划返回动作、结果顺序与复查结果，且可按结果顺序应用", async () => {
    const api = createMockApi();
    const plan = await api.checkFixPlan();
    expect(Array.isArray(plan.active)).toBe(true);
    expect(plan.after.active_mods).toBe(plan.active.length);
    expect(plan.actions.every((action) => action.reason.length > 0)).toBe(true);
    expect(
      plan.actions.some((action) => action.kind === "enable" || action.kind === "disable"),
    ).toBe(true);
    await api.setActive(plan.active);
    const report = await api.checkMods();
    expect(report.active_mods).toBe(plan.active.length);
  });

  it("修复计划支持类别开关与单条排除（ADR 0037 P1）", async () => {
    const api = createMockApi();
    const full = await api.checkFixPlan();
    const enableAction = full.actions.find((action) => action.kind === "enable");
    expect(enableAction).toBeDefined();
    if (!enableAction || enableAction.kind !== "enable") return;
    const key = `enable:${enableAction.package_id.trim().toLowerCase()}`;
    const excluded = await api.checkFixPlan({ exclude: [key] });
    expect(
      excluded.actions.some(
        (action) => action.kind === "enable" && action.package_id === enableAction.package_id,
      ),
    ).toBe(false);
    expect(excluded.active).not.toContain(enableAction.id);

    const duplicatesOnly = await api.checkFixPlan({ categories: ["duplicate"] });
    expect(
      duplicatesOnly.actions.every(
        (action) => action.kind === "disable" || action.kind === "replace",
      ),
    ).toBe(true);
    expect(
      duplicatesOnly.actions.some(
        (action) => action.kind === "disable" || action.kind === "replace",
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
    await api.runTodds("optimize");
    const page = await api.listMods(defaultQuery("inactive"));
    const expansion = page.items.find((item) => item.source === "expansion");
    const work = page.items.find((item) => item.source === "workshop");
    const keep = page.items.find((item) => item.source === "local");
    expect(expansion).toBeTruthy();
    expect(work).toBeTruthy();
    expect(keep).toBeTruthy();
    if (!expansion || !work || !keep) return;
    expect(keep.todds_converted).toBe(true);

    const skipped = await api.deleteMods("delete", [expansion.id]);
    expect(skipped.deleted).toEqual([]);
    expect(skipped.skipped).toEqual([{ id: expansion.id, reason: "official_expansion" }]);

    const keepResult = await api.deleteMods("delete_keep_dds", [keep.id]);
    expect(keepResult.deleted).toEqual([keep.id]);
    const keptAfter = (await api.listMods(defaultQuery("inactive"))).items.find(
      (item) => item.id === keep.id,
    );
    expect(keptAfter).toBeTruthy();
    expect(keptAfter?.todds_converted).toBe(false);
    expect((await api.getMod(keep.id)).todds_converted).toBe(false);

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
    await api.runTodds("optimize");
    const { defaultQuery } = await import("../stores/mods.svelte");
    const page = await api.listMods({ ...defaultQuery("inactive"), sources: ["git"] });
    const gitMod = page.items[0];
    expect(gitMod).toBeTruthy();
    expect(gitMod?.todds_converted).toBe(true);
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
    expect((await api.getMod(gitMod.id)).todds_converted).toBe(false);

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
      ids: expansion ? [local.id, expansion.id] : [local.id],
      options: {
        backend: "rust",
        format: "bc7",
        mipmaps: false,
        fix_size: true,
        overwrite: "rename",
      },
    });
    const task = (await api.listTasks()).items.find((item) => item.id === ref.task_id);
    expect(task?.kind).toBe("texture_convert");
    const converted = (await api.listMods(defaultQuery("inactive"))).items.find(
      (item) => item.id === local.id,
    );
    expect(converted?.todds_converted).toBe(true);
    if (expansion) {
      const skippedAfter = (await api.listMods(defaultQuery("inactive"))).items.find(
        (item) => item.id === expansion.id,
      );
      expect(skippedAfter?.todds_converted).not.toBe(true);
      expect(task?.detail).toMatchObject({
        skipped: [{ id: expansion.id, file: "", reason: "official_expansion" }],
      });
      const onlyOfficial = await api.runTextureConvert({ ids: [expansion.id] });
      const officialTask = (await api.listTasks()).items.find(
        (item) => item.id === onlyOfficial.task_id,
      );
      expect(officialTask?.status).toBe("succeeded");
      expect(officialTask?.message).toContain("跳过 1 个");
      expect(officialTask?.detail).toMatchObject({
        converted: 0,
        skipped: [{ id: expansion.id, file: "", reason: "official_expansion" }],
      });
    }
    await expect(api.runTextureConvert({ ids: [] })).rejects.toMatchObject({
      code: "invalid_request",
    });
    await expect(api.runTextureConvert({ ids: ["missing"] })).rejects.toMatchObject({
      code: "not_found",
    });
    await expect(
      api.runTextureConvert({ ids: [local.id], options: { backend: "native" as never } }),
    ).rejects.toMatchObject({
      code: "invalid_request",
      message: expect.stringContaining("backend"),
    });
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

  it("检查结果中的完整性异常模组可用 delete 动作直接清理，不要求 Workshop 编号", async () => {
    const api = createMockApi();
    const report = await api.checkMods();
    expect(report.invalid_mods.length).toBeGreaterThan(0);
    let cleanedId: string | null = null;
    for (const item of report.invalid_mods) {
      const result = await api.deleteMods("delete", [item.id]);
      if (!result.deleted.includes(item.id)) continue;
      expect(result.subscription_task_id).toBeNull();
      cleanedId = item.id;
      break;
    }
    expect(cleanedId).toBeTruthy();
    const after = await api.checkMods();
    expect(after.invalid_mods.some((item) => item.id === cleanedId)).toBe(false);
  });

  it("应用更新下载返回已成功的演示任务", async () => {
    const api = createMockApi();
    const ref = await api.downloadGithubUpdate();
    const task = (await api.listTasks()).items.find((item) => item.id === ref.task_id);
    expect(task).toMatchObject({
      kind: "app-update",
      status: "succeeded",
      detail: {
        asset_name: "riman-demo.AppImage",
        installer: "appimage",
        sha256: "00",
      },
    });
  });

  it("GitHub 模组演示 API 覆盖安装、检查、开关、切换与冲突", async () => {
    const api = createMockApi();
    expect((await api.listGithubMods()).items).toEqual([]);
    await expect(api.installGithubMod({ url: "https://example.com/o/r" })).rejects.toMatchObject({
      status: 400,
    });
    const ref = await api.installGithubMod({ url: "https://github.com/o/r" });
    const task = (await api.listTasks()).items.find((item) => item.id === ref.task_id);
    expect(task).toMatchObject({
      kind: "github-mod",
      status: "succeeded",
      detail: { owner_repo: "o/r", version: "v1.0.0" },
    });
    const detail = task?.detail as { id: string } | null | undefined;
    const id = detail?.id ?? "";
    expect(id).not.toBe("");
    expect((await api.listGithubMods()).items).toHaveLength(1);
    await expect(api.installGithubMod({ url: "https://github.com/o/r" })).rejects.toMatchObject({
      status: 409,
    });

    const checked = await api.checkGithubMods([id]);
    expect(checked.items[0]).toMatchObject({ latest_version: "v2.0.0", has_update: true });
    expect((await api.setGithubModAutoUpdate(id, true)).item.auto_update).toBe(true);
    await expect(api.setGithubModAutoUpdate("missing", true)).rejects.toMatchObject({
      status: 404,
    });

    const switchRef = await api.switchGithubMod(id, { version: "v2.0.0" });
    const switched = (await api.listTasks()).items.find((item) => item.id === switchRef.task_id);
    expect(switched).toMatchObject({
      kind: "github-mod",
      status: "succeeded",
      detail: { id, version: "v2.0.0", asset_name: "r-v2.0.0.zip" },
    });
    const afterSwitch = (await api.listGithubMods()).items[0];
    expect(afterSwitch).toMatchObject({
      installed_version: "v2.0.0",
      auto_update: true,
      has_update: false,
    });

    const badRef = await api.switchGithubMod(id, { version: "v9.9.9" });
    const failed = (await api.listTasks()).items.find((item) => item.id === badRef.task_id);
    expect(failed).toMatchObject({
      status: "failed",
      detail: { code: "github_mod.release_not_found" },
    });

    const overwriteRef = await api.installGithubMod({
      url: "https://github.com/o/r",
      version: "HEAD",
      overwrite: true,
    });
    const overwritten = (await api.listTasks()).items.find(
      (item) => item.id === overwriteRef.task_id,
    );
    expect(overwritten).toMatchObject({
      kind: "github-mod",
      status: "succeeded",
      detail: { id, version: "HEAD", asset_name: null },
    });
    const afterOverwrite = await api.listGithubMods();
    expect(afterOverwrite.items).toHaveLength(1);
    expect(afterOverwrite.items[0]).toMatchObject({
      installed_version: "HEAD",
      installed_asset_name: null,
    });
    expect(afterOverwrite.items[0]?.installed_commit_sha).toBeTruthy();

    const convertRef = await api.convertGithubMod(id);
    const converted = (await api.listTasks()).items.find(
      (item) => item.id === convertRef.task_id,
    );
    expect(converted).toMatchObject({
      kind: "github-mod",
      status: "succeeded",
      detail: { id, owner_repo: "o/r", version: "HEAD", asset_name: null },
    });
    expect((await api.listGithubMods()).items).toEqual([]);
    await expect(api.convertGithubMod("missing")).rejects.toMatchObject({ status: 404 });
  });

  it("排序任务 detail 按顺序是否变化标记 order_changed", async () => {
    const api = createMockApi();
    const { defaultQuery } = await import("../stores/mods.svelte");
    const active = await api.listMods(defaultQuery("active"));
    const ids = active.items.map((item) => item.id).reverse();
    await api.setActive(ids);

    const first = await api.startSort();
    const firstTask = (await api.listTasks()).items.find((item) => item.id === first.task_id);
    expect(firstTask?.detail).toMatchObject({ order_changed: true });

    const second = await api.startSort();
    const secondTask = (await api.listTasks()).items.find((item) => item.id === second.task_id);
    expect(secondTask?.detail).toMatchObject({ order_changed: false });
  });

  it("实例生命周期 mock 覆盖创建、克隆、备份、恢复、删除与保护规则（ADR 0030）", async () => {
    const api = createMockApi();
    const taskById = async (id: string) =>
      (await api.listTasks()).items.find((item) => item.id === id);

    await expect(api.createInstance({ name: "Default" })).rejects.toMatchObject({ status: 400 });
    await expect(api.createInstance({ name: "Demo" })).rejects.toMatchObject({ status: 409 });
    await expect(
      api.createInstance({ name: "Ghost", clone_from: "Missing" }),
    ).rejects.toMatchObject({ status: 404 });

    const createdRef = await api.createInstance({ name: "Blank" });
    expect(await taskById(createdRef.task_id)).toMatchObject({
      kind: "instance",
      status: "succeeded",
      detail: { action: "create", name: "Blank" },
    });
    const cloneRef = await api.createInstance({
      name: "Cloned",
      clone_from: "Demo",
      copy_local_mods: false,
      copy_workshop: true,
    });
    expect(await taskById(cloneRef.task_id)).toMatchObject({
      kind: "instance",
      detail: { action: "clone", name: "Cloned" },
    });
    expect((await api.listInstances()).items.map((item) => item.name)).toContain("Cloned");

    const backupRef = await api.backupInstance("Demo");
    const backupTask = await taskById(backupRef.task_id);
    expect(backupTask?.detail).toMatchObject({ action: "backup", name: "Demo" });
    const file = (backupTask?.detail as { file?: string } | undefined)?.file ?? "";
    expect(file.endsWith(".zip")).toBe(true);

    await expect(
      api.restoreInstance({ archive: file, name: "Demo" }),
    ).rejects.toMatchObject({ status: 409 });
    await expect(
      api.restoreInstance({ archive: file, name: "Demo", overwrite: true }),
    ).rejects.toMatchObject({ status: 409 });
    await expect(api.restoreInstance({ archive: "missing.zip" })).rejects.toMatchObject({
      status: 400,
    });
    const restoreRef = await api.restoreInstance({ archive: file, name: "Restored" });
    expect(await taskById(restoreRef.task_id)).toMatchObject({
      kind: "instance",
      status: "succeeded",
      detail: { action: "restore", name: "Restored" },
    });
    expect((await api.listInstances()).items.map((item) => item.name)).toContain("Restored");

    await expect(api.deleteInstance("Default")).rejects.toMatchObject({ status: 400 });
    await expect(api.deleteInstance("Demo")).rejects.toMatchObject({ status: 409 });
    const deleteRef = await api.deleteInstance("Alt");
    expect(await taskById(deleteRef.task_id)).toMatchObject({
      kind: "instance",
      detail: { action: "delete", name: "Alt" },
    });
    expect((await api.listInstances()).items.map((item) => item.name)).not.toContain("Alt");
  });
})
  it("P1 设置字段往返、备注开关与存档对比提示受开关控制（ADR 0030）", async () => {
    const api = createMockApi();
    const patched = await api.patchSettings({
      color_background_instead_of_text_toggle: false,
      include_mod_notes_in_mod_name_filter: true,
      enable_backup_before_update: false,
      enable_themes: false,
    });
    expect(patched).toMatchObject({
      color_background_instead_of_text_toggle: false,
      include_mod_notes_in_mod_name_filter: true,
      enable_backup_before_update: false,
      enable_themes: false,
    });
    const { defaultQuery } = await import("../stores/mods.svelte");
    const active = await api.listMods(defaultQuery("active"));
    expect(active.save_comparison).toMatchObject({ has_save: true, differs: true });
  });

  it("分隔线 mock 支持读写、校验与 after 属于激活列表（ADR 0030）", async () => {
    const api = createMockApi();
    const { defaultQuery } = await import("../stores/mods.svelte");
    const active = await api.listMods(defaultQuery("active"));
    const first = active.items[0];
    expect(first).toBeTruthy();
    const before = await api.getModDividers();
    expect(before.items.length).toBeGreaterThan(0);
    const saved = await api.putModDividers({
      items: [
        { id: "top", label: "最前", after: null },
        { id: "after-first", label: "第一项之后", after: first?.id ?? null },
      ],
    });
    expect(saved.items).toEqual([
      { id: "top", label: "最前", after: null },
      { id: "after-first", label: "第一项之后", after: first?.id ?? null },
    ]);
    expect((await api.getModDividers()).items).toEqual(saved.items);
    await expect(
      api.putModDividers({ items: [{ id: "bad", label: "x", after: "missing" }] }),
    ).rejects.toMatchObject({ status: 400 });
    await expect(
      api.putModDividers({
        items: [
          { id: "a", label: "x", after: null },
          { id: "a", label: "y", after: null },
        ],
      }),
    ).rejects.toMatchObject({ status: 400 });
    await expect(
      api.putModDividers({ items: [{ id: "long", label: "x".repeat(81), after: null }] }),
    ).rejects.toMatchObject({ status: 400 });
  });
;

describe("mockApi 分组、联动与标签（ADR 0031 / 0032）", () => {
  it("分组 CRUD、排序、批量设组与 group 筛选 / 排序", async () => {
    const api = createMockApi();
    const { defaultQuery } = await import("../stores/mods.svelte");
    const initial = await api.listGroups();
    expect(initial.items.length).toBeGreaterThan(0);

    const created = await api.createGroup({ name: "战斗", color: "#ff8800" });
    expect(created).toMatchObject({ name: "战斗", color: "#ff8800", count: 0 });
    expect(created.sort_order).toBeGreaterThan(0);
    await expect(api.createGroup({ name: "战斗" })).rejects.toMatchObject({ status: 400 });
    await expect(api.createGroup({ name: "   " })).rejects.toMatchObject({ status: 400 });
    await expect(
      api.createGroup({ name: "坏颜色", color: "red" as never }),
    ).rejects.toMatchObject({ status: 400 });

    const inactive = await api.listMods(defaultQuery("inactive"));
    const free = inactive.items.filter((item) => item.source !== "expansion").slice(-3);
    expect(free.length).toBe(3);
    const targetIds = free.map((item) => item.id);
    const updated = await api.setModGroup(targetIds, created.id);
    expect(updated).toEqual({ updated: 3 });

    const grouped = await api.listMods({ ...defaultQuery("inactive"), group: created.id });
    expect(grouped.items.map((item) => item.id).sort()).toEqual([...targetIds].sort());
    const ungrouped = await api.listMods({ ...defaultQuery("inactive"), group: "ungrouped" });
    expect(ungrouped.items.every((item) => item.group_id === null)).toBe(true);
    expect((await api.listGroups()).items.find((g) => g.id === created.id)?.count).toBe(3);

    const sorted = await api.listMods({ ...defaultQuery("inactive"), sort: "group", desc: false });
    const firstGrouped = sorted.items.findIndex((item) => item.group_id !== null);
    let lastUngrouped = -1;
    sorted.items.forEach((item, index) => {
      if (item.group_id === null) lastUngrouped = index;
    });
    if (firstGrouped >= 0 && lastUngrouped >= 0) {
      expect(firstGrouped).toBeLessThan(lastUngrouped);
    }

    const renamed = await api.updateGroup(created.id, { name: "战斗模组", color: null });
    expect(renamed).toMatchObject({ name: "战斗模组", color: null, count: 3 });
    await expect(api.updateGroup(created.id, { name: "核心框架" })).rejects.toMatchObject({
      status: 400,
    });
    await expect(api.updateGroup(created.id, {})).rejects.toMatchObject({ status: 400 });
    await expect(api.updateGroup(9999, { name: "x" })).rejects.toMatchObject({ status: 404 });

    const orderBefore = (await api.listGroups()).items.map((g) => g.id);
    const reversed = [...orderBefore].reverse();
    const reordered = await api.reorderGroups(reversed);
    expect(reordered.items.map((g) => g.id)).toEqual(reversed);
    await expect(api.reorderGroups([...orderBefore, orderBefore[0]!])).rejects.toMatchObject({
      status: 400,
    });
    await expect(api.reorderGroups([9999])).rejects.toMatchObject({ status: 404 });

    const expansion = inactive.items.find((item) => item.source === "expansion");
    expect(expansion).toBeTruthy();
    await expect(api.setModGroup([expansion!.id], created.id)).rejects.toMatchObject({
      status: 400,
    });
    await expect(api.setModGroup([free[0]!.id], 9999)).rejects.toMatchObject({ status: 404 });
    await expect(api.setModGroup(["missing"], created.id)).rejects.toMatchObject({ status: 400 });

    expect(await api.setModGroup(targetIds, null)).toEqual({ updated: 3 });
    expect((await api.listGroups()).items.find((g) => g.id === created.id)?.count).toBe(0);
    await expect(api.deleteGroup(created.id)).resolves.toEqual({ deleted: true });
    await expect(api.deleteGroup(created.id)).rejects.toMatchObject({ status: 404 });
  });

  it("联动集合建立、合并、取消与单成员清理", async () => {
    const api = createMockApi();
    const { defaultQuery } = await import("../stores/mods.svelte");
    const inactive = (await api.listMods(defaultQuery("inactive"))).items;
    const targets = inactive.filter((item) => item.source === "local").slice(0, 4);
    expect(targets.length).toBe(4);
    const ids = targets.map((item) => item.id);
    expect(targets.every((item) => item.link_id === null)).toBe(true);

    await expect(api.linkMods([ids[0]!])).rejects.toMatchObject({ status: 400 });
    await expect(api.linkMods([ids[0]!, ids[0]!])).rejects.toMatchObject({ status: 400 });

    const linked = await api.linkMods([ids[0]!, ids[1]!]);
    const set = linked.items.find((s) => s.ids.includes(ids[0]!));
    expect(set?.ids).toEqual([ids[0]!, ids[1]!].sort());

    // 与既有联动集合成员再联动 → 合并到同一个集合。
    const merged = await api.linkMods([ids[1]!, ids[2]!]);
    const mergedSet = merged.items.find((s) => s.ids.includes(ids[0]!));
    expect(mergedSet?.ids).toEqual([ids[0]!, ids[1]!, ids[2]!].sort());

    const afterUnlink = await api.unlinkMods([ids[2]!]);
    expect(afterUnlink.items.find((s) => s.ids.includes(ids[0]!))?.ids).toEqual(
      [ids[0]!, ids[1]!].sort(),
    );
    // 集内只剩 1 个成员 → 自动清空，不再出现在列表里。
    const afterMore = await api.unlinkMods([ids[1]!]);
    expect(afterMore.items.some((s) => s.ids.includes(ids[0]!))).toBe(false);
    const listed = await api.listMods(defaultQuery("inactive"));
    expect(listed.items.find((item) => item.id === ids[0]!)?.link_id).toBeNull();

    const expansion = inactive.find((item) => item.source === "expansion");
    await expect(api.linkMods([ids[0]!, expansion!.id])).rejects.toMatchObject({ status: 400 });
    await expect(api.unlinkMods([])).rejects.toMatchObject({ status: 400 });
  });

  it("标签列表、重命名合并与删除", async () => {
    const api = createMockApi();
    const { defaultQuery } = await import("../stores/mods.svelte");
    const before = await api.listTags();
    expect(before.items.length).toBeGreaterThan(1);
    const first = before.items[0]!;

    await expect(api.renameTag("  ", "x")).rejects.toMatchObject({ status: 400 });

    const renamed = await api.renameTag(first.tag, "Renamed-Tag");
    expect(renamed).toEqual({ renamed: first.count });
    const afterRename = await api.listTags();
    expect(afterRename.items.some((item) => item.tag === first.tag)).toBe(false);
    expect(afterRename.items.find((item) => item.tag === "renamed-tag")?.count).toBe(first.count);

    const deleted = await api.deleteTag("renamed-tag");
    expect(deleted).toEqual({ deleted: first.count });
    const afterDelete = await api.listTags();
    expect(afterDelete.items.some((item) => item.tag === "renamed-tag")).toBe(false);
    expect(await api.renameTag("missing", "x")).toEqual({ renamed: 0 });
    expect(await api.deleteTag("missing")).toEqual({ deleted: 0 });

    const second = afterDelete.items[1]!;
    const tagged = await api.listMods({ ...defaultQuery("inactive"), tags: [second.tag] });
    expect(tagged.items.every((item) => item.tags.includes(second.tag))).toBe(true);
  });
});

describe("mockApi 加载顺序历史 (ADR 0036)", () => {
  it("写回记录历史，恢复按备份顺序还原活动列表并生成 restore 任务", async () => {
    const api = createMockApi();
    const { defaultQuery } = await import("../stores/mods.svelte");
    const initial = (await api.listMods(defaultQuery("active"))).items.map((item) => item.id);
    expect(initial.length).toBeGreaterThan(2);
    expect((await api.listConfigBackups()).items).toEqual([]);

    await api.applySort();
    const { items } = await api.listConfigBackups();
    expect(items).toHaveLength(1);
    expect(items[0]!.mod_count).toBe(initial.length);

    const reordered = [...initial];
    [reordered[0], reordered[1]] = [reordered[1]!, reordered[0]!];
    await api.setActive(reordered);
    expect((await api.listMods(defaultQuery("active"))).items.map((item) => item.id)).toEqual(
      reordered,
    );

    const ref = await api.restoreConfigBackup(items[0]!.id);
    const task = (await api.listTasks()).items.find((item) => item.id === ref.task_id);
    expect(task).toMatchObject({ kind: "restore", status: "succeeded" });
    expect((await api.listMods(defaultQuery("active"))).items.map((item) => item.id)).toEqual(
      initial,
    );
    const after = await api.listConfigBackups();
    expect(after.items).toHaveLength(2);
    expect(after.items.some((item) => item.id === items[0]!.id)).toBe(true);

    await expect(api.restoreConfigBackup("ModsConfig-missing.xml")).rejects.toMatchObject({
      status: 404,
    });
  });

  it("差异预览对比备份与当前激活列表（ADR 0036 P1）", async () => {
    const api = createMockApi();
    const { defaultQuery } = await import("../stores/mods.svelte");
    const initial = (await api.listMods(defaultQuery("active"))).items.map((item) => item.id);
    expect(initial.length).toBeGreaterThan(3);
    await api.applySort();
    const backupId = (await api.listConfigBackups()).items[0]!.id;

    const same = await api.getConfigBackupDiff(backupId);
    expect(same).toMatchObject({
      id: backupId,
      added_count: 0,
      removed_count: 0,
      moved_count: 0,
      added: [],
      removed: [],
      moved: [],
    });

    const inactive = (await api.listMods(defaultQuery("inactive"))).items.find(
      (item) => item.valid,
    )!;
    const [first, second] = initial;
    const next = [second!, first!, ...initial.slice(2, -1), inactive.id];
    await api.setActive(next);
    const diff = await api.getConfigBackupDiff(backupId);
    // 备份有而当前未激活：刚被移出的 last（恢复后会重新启用）。
    expect(diff.added_count).toBe(1);
    expect(diff.added[0]).toMatchObject({
      id: initial[initial.length - 1],
      installed: true,
    });
    // 当前激活而备份没有：新加入的 inactive（恢复后会被停用）。
    expect(diff.removed_count).toBe(1);
    expect(diff.removed[0]).toMatchObject({
      id: inactive.id,
      package_id: inactive.package_id,
      name: inactive.name,
      installed: true,
    });
    expect(diff.moved_count).toBe(2);
    expect(diff.moved.map((item) => item.id)).toEqual([first, second]);

    await expect(api.getConfigBackupDiff("ModsConfig-missing.xml")).rejects.toMatchObject({
      status: 404,
    });
  });
});

describe("mockApi 列表追加与分享 (ADR 0039 P0)", () => {
  it("分享清单追加保留顺序、返回缺失元数据并可导出分享文本", async () => {
    const api = createMockApi();
    const { defaultQuery } = await import("../stores/mods.svelte");
    const activeBefore = (await api.listMods(defaultQuery("active"))).items;
    const inactive = (await api.listMods(defaultQuery("inactive"))).items.find((item) => item.valid)!;
    const already = activeBefore[0]!;
    const share = [
      "# riman-share-list v1",
      `- ${already.name} | ${already.package_id} | -`,
      `- ${inactive.name} | ${inactive.package_id} | https://steamcommunity.com/sharedfiles/filedetails/?id=444`,
      "- Ghost | ghost.mod | 555",
      "- Manual | manual.mod | -",
    ].join("\n");
    const result = await api.importModList("share", share, "append");
    expect(result.mode).toBe("append");
    expect(result.changed).toBe(true);
    expect(result.appended).toEqual([inactive.id]);
    expect(result.already_active).toEqual([already.id]);
    expect(result.missing).toEqual(["ghost.mod", "manual.mod"]);
    expect(result.missing_items).toEqual([
      { package_id: "ghost.mod", name: "Ghost", published_file_id: "555" },
      { package_id: "manual.mod", name: "Manual", published_file_id: null },
    ]);
    const activeAfter = (await api.listMods(defaultQuery("active"))).items.map((item) => item.id);
    expect(activeAfter).toEqual([...activeBefore.map((item) => item.id), inactive.id]);

    const again = await api.importModList("share", share, "append");
    expect(again.changed).toBe(false);
    expect(again.appended).toEqual([]);
    expect(again.already_active).toEqual([already.id, inactive.id]);

    const exported = await api.exportModList("share");
    expect(exported.content.startsWith("# riman-share-list v1\n")).toBe(true);
    expect(exported.content).toContain(`| ${already.package_id} | -`);
    await expect(api.importModList("share", "no entries", "append")).rejects.toMatchObject({
      status: 400,
    });
    await expect(api.importModList("share", share, "merge" as never)).rejects.toMatchObject({
      status: 400,
    });
    await expect(api.exportModList("zip" as never)).rejects.toMatchObject({ status: 400 });
  });
});

describe("mockApi 存档视图 (ADR 0039 P1)", () => {
  it("列表只含文件名元数据，详情给出四组、active_order 与缺失项，并拒绝未知存档", async () => {
    const api = createMockApi();
    const listed = await api.listSaves();
    expect(listed.available).toBe(true);
    expect(listed.items.map((item) => item.id)).toEqual([
      "Frontier (Permadeath).rws",
      "Crash Site.rws",
    ]);
    expect(listed.items[0]).toMatchObject({
      name: "Frontier (Permadeath)",
      colony: "Frontier",
      game_version: "1.5.4243",
    });
    expect(JSON.stringify(listed)).not.toContain("/");

    const detail = await api.getSaveDetail("Frontier (Permadeath).rws");
    expect(detail.mods.some((item) => item.group === "order_changed")).toBe(true);
    expect(detail.mods.some((item) => item.group === "missing" && item.path_hash === null)).toBe(
      true,
    );
    expect(detail.mods.find((item) => item.package_id === "ghost.example.mod")).toMatchObject({
      name: "Ghost Colony Mod",
      group: "missing",
      invalid: false,
    });
    const activeHashes = detail.mods
      .filter((item) => item.path_hash && item.group !== "missing")
      .map((item) => item.path_hash);
    expect(detail.active_order).toEqual(activeHashes);
    expect(detail.extra_active_count).toBeGreaterThanOrEqual(0);
    const crash = await api.getSaveDetail("Crash Site.rws");
    expect(crash.mods.every((item) => item.group === "same")).toBe(true);
    expect(crash.extra_active_count).toBeGreaterThanOrEqual(0);
    await expect(api.getSaveDetail("Missing.rws")).rejects.toMatchObject({ status: 404 });
  });
});

describe("mockApi 行内诊断与关系 (ADR 0040)", () => {
  it("诊断给出固定顺序问题码且至少覆盖活动与未活动行", async () => {
    const api = createMockApi();
    const response = await api.getModDiagnostics();
    expect(response.items.length).toBeGreaterThan(0);
    const kinds = new Set(response.items.flatMap((item) => item.kinds));
    expect(kinds.has("missing_dependency")).toBe(true);
    expect(kinds.has("duplicate")).toBe(true);
    for (const item of response.items) {
      expect(item.id).toBeTruthy();
      expect(item.kinds.length).toBeGreaterThan(0);
      expect(JSON.stringify(item)).not.toContain(":\\\\");
    }
  });

  it("关系返回同形集合、稳定排序、不包含自身，未知 id 返回 404", async () => {
    const api = createMockApi();
    const mods = await api.listMods({
      list: "active",
      query: "",
      field: "name",
      sources: [...ALL_SOURCES],
      type: "all",
      tags: [],
      tag_mode: "any",
      include_no_tags: false,
      todds: "all",
      group: null,
      sort: null,
      desc: false,
      offset: 0,
      limit: 40,
    });
    const selected = mods.items.find((item) => item.id !== undefined);
    expect(selected).toBeTruthy();
    const relations = await api.getModRelations(selected!.id);
    expect(relations.id).toBe(selected!.id);
    expect(relations.dependencies).not.toContain(selected!.id);
    expect(relations.dependents).not.toContain(selected!.id);
    expect(relations.linked).not.toContain(selected!.id);
    expect(relations.translations).not.toContain(selected!.id);
    const sorted = [...relations.dependencies].sort();
    expect(relations.dependencies).toEqual(sorted);
    await expect(api.getModRelations("missing-id")).rejects.toMatchObject({ status: 404 });
  });
});

describe("mockApi 纹理与显存 (ADR 0041)", () => {
  it("估算返回总字节、贴图数与逐模组项，总数与明细一致", async () => {
    const api = createMockApi();
    const estimate = await api.getTextureEstimate();
    expect(estimate.items.length).toBeGreaterThan(0);
    expect(estimate.total_bytes).toBe(
      estimate.items.reduce((sum, item) => sum + item.bytes, 0),
    );
    expect(estimate.texture_count).toBe(
      estimate.items.reduce((sum, item) => sum + item.texture_count, 0),
    );
    expect(estimate.skipped_count).toBeGreaterThanOrEqual(0);
    expect(JSON.stringify(estimate)).not.toContain("/home/");
  });

  it("清单列表与详情包含 created / overwritten，回滚置 rolled_back_at 且不可重复", async () => {
    const api = createMockApi();
    const listed = await api.listTextureManifests();
    expect(listed.items.length).toBe(2);
    expect(listed.items[0]?.id).toBe("m-1766000000-demo-1");
    expect(listed.items[0]?.rolled_back_at).toBeNull();

    const detail = await api.getTextureManifest("m-1766000000-demo-1");
    expect(detail.entries.map((entry) => entry.mode)).toEqual(["created", "overwritten"]);

    const { task_id } = await api.rollbackTextureManifest("m-1766000000-demo-1");
    expect(task_id).toContain("texture_rollback");
    const after = await api.getTextureManifest("m-1766000000-demo-1");
    expect(after.rolled_back_at).not.toBeNull();
    await expect(api.rollbackTextureManifest("m-1766000000-demo-1")).rejects.toMatchObject({
      status: 409,
    });
    await expect(api.getTextureManifest("m-missing")).rejects.toMatchObject({ status: 404 });
    await expect(api.getTextureManifest("Bad_ID")).rejects.toMatchObject({ status: 400 });
  });

  it("runTextureConvert 校验 max_edge 并拒绝 todds 缩放组合", async () => {
    const { defaultQuery } = await import("../stores/mods.svelte");
    const api = createMockApi();
    const active = (await api.listMods(defaultQuery("active"))).items;
    const target = active.find(
      (mod) =>
        mod.source !== "expansion" &&
        !mod.package_id.toLowerCase().startsWith("ludeon.rimworld"),
    )!;
    expect(target).toBeTruthy();

    await expect(
      api.runTextureConvert({
        ids: [target.id],
        options: { backend: "rust", max_edge: 1024 },
      }),
    ).resolves.toHaveProperty("task_id");
    await expect(
      api.runTextureConvert({
        ids: [target.id],
        options: { backend: "todds", max_edge: 1024 },
      }),
    ).rejects.toMatchObject({ status: 400 });
    await expect(
      api.runTextureConvert({
        ids: [target.id],
        options: { backend: "rust", max_edge: 999 as never },
      }),
    ).rejects.toMatchObject({ status: 400 });
  });
});
describe("mockApi ADR 0042", () => {
  it("二分排查开始、回报与取消保持同形并恢复活动顺序", async () => {
    const { defaultQuery } = await import("../stores/mods.svelte");
    const api = createMockApi();
    expect(await api.getBisect()).toEqual({ active: false, session: null });
    const before = (await api.listMods(defaultQuery("active"))).items.map((item) => item.id);

    const started = await api.startBisect();
    expect(started.id).not.toBe("");
    expect(started.result).toBeNull();
    expect(started.disabled.length).toBeGreaterThan(0);
    expect(started.remaining_count).toBeGreaterThan(started.disabled.length);
    expect(started.test_active.length).toBeLessThan(before.length);
    await expect(api.startBisect()).rejects.toMatchObject({ status: 409 });

    const cancelled = await api.cancelBisect();
    expect(cancelled).toEqual({ active: false, restored: true });
    expect(await api.cancelBisect()).toEqual({ active: false, restored: false });
    expect(await api.getBisect()).toEqual({ active: false, session: null });
    expect((await api.listMods(defaultQuery("active"))).items.map((item) => item.id)).toEqual(
      before,
    );

    const restarted = await api.startBisect();
    let resultKind: string | null = null;
    let round = restarted.round_number;
    for (let index = 0; index < 20; index += 1) {
      const step = await api.answerBisect(index % 2 === 0 ? "persists" : "gone");
      if (!step.active) {
        resultKind = step.result?.kind ?? null;
        expect(step.result?.mods.length).toBeGreaterThan(0);
        break;
      }
      expect(step.session?.round_number).toBeGreaterThan(round);
      round = step.session!.round_number;
    }
    expect(["single", "pair", "inconclusive"]).toContain(resultKind);
    expect(await api.getBisect()).toEqual({ active: false, session: null });
    expect((await api.listMods(defaultQuery("active"))).items.map((item) => item.id)).toEqual(
      before,
    );
  });

  it("加载耗时历史包含相邻增减与干净单增估算", async () => {
    const api = createMockApi();
    const history = await api.getLoadHistory(50);
    expect(history.available).toBe(true);
    expect(history.total).toBe(4);
    expect(history.entries).toHaveLength(4);
    expect(history.entries[0]?.added_count).toBe(0);
    expect(history.entries.at(-1)?.added_count).toBe(1);
    expect(history.mod_estimates).toHaveLength(1);
    expect(history.mod_estimates[0]?.sample_count).toBe(1);
    expect(history.mod_estimates[0]?.median_delta_ms).toBe(2400);

    const limited = await api.getLoadHistory(2);
    expect(limited.total).toBe(4);
    expect(limited.entries.map((entry) => entry.id)).toEqual([3, 4]);

    const sync = await api.syncLoadHistory();
    expect(sync.recorded).toBe(false);
    expect(sync.reason).toBe("missing_end");
  });
});
