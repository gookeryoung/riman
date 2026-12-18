<script lang="ts">
  import { onMount, tick } from "svelte";

  import { crashConfidenceLabel, crashReportToText } from "$lib/crashReport";
  import { formatBytes, formatUnix } from "$lib/format";
  import { i18n, t } from "$lib/i18n/index.svelte";
  import {
    buildLogModCandidates,
    filterLogByMod,
    highlightParts,
    logToText,
    scrubPaths,
  } from "$lib/logs";
  import { logs } from "$lib/stores/logs.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { navigation } from "$lib/stores/navigation.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { LogFilter } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  interface StatButton {
    id: LogFilter;
    label: string;
    count: number;
  }

  let modKey = $state("");
  let bookmarkOnly = $state(false);
  let focusLine = $state<number | null>(null);
  let flashLine = $state<number | null>(null);
  let flashTimer: ReturnType<typeof setTimeout> | null = null;

  const locale = $derived(i18n.locale === "zh" ? "zh-CN" : "en-US");
  const report = $derived(logs.report);
  const crash = $derived(logs.crashReport);
  const crashVisible = $derived(
    logs.crashLoading || logs.crashError !== null || logs.crashReport !== null,
  );
  const stats = $derived(report?.stats ?? null);
  const candidates = $derived(
    buildLogModCandidates([...mods.active.items, ...mods.inactive.items]),
  );
  const selectedMod = $derived(candidates.find((item) => item.key === modKey) ?? null);
  const bookmarkSet = $derived(new Set(logs.bookmarks));
  const modFiltered = $derived(filterLogByMod(logs.filtered, selectedMod));
  const filtered = $derived(
    bookmarkOnly
      ? modFiltered.filter((line) => bookmarkSet.has(line.number))
      : modFiltered,
  );
  const visible = $derived.by(() => {
    if (bookmarkOnly) return filtered;
    if (focusLine !== null) {
      const index = filtered.findIndex((line) => line.number === focusLine);
      if (index >= 0) {
        const start = Math.min(Math.max(0, index - 1000), Math.max(0, filtered.length - 2000));
        return filtered.slice(start, start + 2000);
      }
    }
    return filtered.slice(0, 2000);
  });
  const rendered = $derived(
    visible.map((line) => ({
      ...line,
      parts: highlightParts(scrubPaths(line.text), logs.query),
    })),
  );
  const lineByNumber = $derived(new Map((report?.lines ?? []).map((line) => [line.number, line])));
  const bookmarkEntries = $derived(
    logs.bookmarks.map((number) => ({ number, line: lineByNumber.get(number) ?? null })),
  );
  const statButtons = $derived.by((): StatButton[] => [
    { id: "all", label: "log.stat.all", count: stats?.total ?? 0 },
    { id: "info", label: "log.stat.info", count: stats?.info ?? 0 },
    { id: "keybind", label: "log.stat.keybind", count: stats?.keybind ?? 0 },
    { id: "mod_issue", label: "log.stat.mod_issue", count: stats?.mod_issue ?? 0 },
    { id: "warning", label: "log.stat.warning", count: stats?.warning ?? 0 },
    { id: "error", label: "log.stat.error", count: stats?.error ?? 0 },
    { id: "exception", label: "log.stat.exception", count: stats?.exception ?? 0 },
  ]);

  function selectLevel(id: LogFilter): void {
    bookmarkOnly = false;
    focusLine = null;
    logs.setFilter(id);
  }

  function exportLog(): void {
    const lines = filtered;
    if (lines.length === 0) return;
    const blob = new Blob([logToText(lines)], { type: "text/plain;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = "Player.filtered.log";
    anchor.click();
    URL.revokeObjectURL(url);
    toasts.push(t("log.exported", { count: lines.length }), "success");
  }

  function openCandidate(id: string): void {
    navigation.openMod(id);
  }

  async function copyCrashReport(): Promise<void> {
    if (!crash) return;
    try {
      await navigator.clipboard.writeText(crashReportToText(crash, i18n.locale));
      toasts.push(t("log.crash.copied"), "success");
    } catch {
      toasts.push(t("log.crash.copy_failed"), "error");
    }
  }

  async function jumpToBookmark(lineNumber: number): Promise<void> {
    bookmarkOnly = true;
    focusLine = null;
    logs.setFilter("all");
    logs.setQuery("");
    modKey = "";
    await tick();
    flashLineElement(lineNumber);
  }

  function flashLineElement(lineNumber: number): void {
    const element = document.getElementById(`log-line-${lineNumber}`);
    element?.scrollIntoView({ block: "center" });
    flashLine = lineNumber;
    if (flashTimer) clearTimeout(flashTimer);
    flashTimer = setTimeout(() => {
      flashLine = null;
      flashTimer = null;
    }, 1200);
  }

  /** 从崩溃排查的证据行定位到日志列表（ADR 0038 P1）：清空筛选并把行放入渲染窗口。 */
  async function locateLine(lineNumber: number): Promise<void> {
    if (!lineByNumber.has(lineNumber)) {
      toasts.push(t("log.crash.line_not_loaded", { line: lineNumber }), "error");
      return;
    }
    bookmarkOnly = false;
    logs.setFilter("all");
    logs.setQuery("");
    modKey = "";
    focusLine = lineNumber;
    await tick();
    flashLineElement(lineNumber);
  }

  onMount(() => {
    void logs.ensureLoaded();
    logs.startPolling();
    return () => {
      logs.stopPolling();
      if (flashTimer) clearTimeout(flashTimer);
    };
  });
</script>

<div class="log-panel">
  <div class="log-head">
    <div class="log-file">
      <Icon name="file-text" size={18} />
      <div>
        <div class="log-file-name">{report?.name ?? "Player.log"}</div>
        <div class="log-file-sub">
          {#if report}
            <span>{t("log.file", { name: report.name, size: formatBytes(report.size, locale) })}</span>
            {#if report.modified_at}
              <span class="meta-sep">·</span>
              <span>{t("log.modified", { time: formatUnix(report.modified_at, locale) })}</span>
            {/if}
          {:else}
            <span>{t("log.loading")}</span>
          {/if}
          <span class="meta-sep">·</span>
          <span>{t("log.path_hidden")}</span>
        </div>
      </div>
    </div>
    <div class="log-actions">
      <button
        class="btn"
        class:active={crashVisible}
        disabled={logs.crashLoading}
        title={t("log.crash.button")}
        onclick={() => void logs.loadCrashReport()}
      >
        <Icon name="warning" size={13} />
        {t("log.crash.button")}
      </button>
      <button
        class="btn"
        class:active={logs.autoRefresh}
        aria-pressed={logs.autoRefresh}
        title={t(logs.autoRefresh ? "log.auto_on" : "log.auto_off")}
        onclick={() => logs.setAutoRefresh(!logs.autoRefresh)}
      >
        <Icon name="refresh" size={13} />
        {t(logs.autoRefresh ? "log.auto_on" : "log.auto_off")}
      </button>
      <button class="btn" disabled={logs.loading} onclick={() => void logs.load()}>
        <Icon name="refresh" size={13} class={logs.loading ? "spin" : ""} />
        {t("log.reload")}
      </button>
      <button class="btn" disabled={!report?.available} onclick={exportLog}>
        <Icon name="download" size={13} />
        {t("log.export")}
      </button>
    </div>
  </div>

  {#if crashVisible}
    <section class="log-crash" aria-label={t("log.crash.title")}>
      <div class="log-crash-head">
        <div class="log-crash-title">
          <Icon name="warning" size={15} />
          <span>{t("log.crash.title")}</span>
          {#if !logs.crashLoading && crash}
            <span class="log-crash-status status-{crash.status}">
              {t(`log.crash.status.${crash.status}`)}
            </span>
          {/if}
        </div>
        <div class="log-crash-actions">
          <button class="btn" disabled={!crash || logs.crashLoading} onclick={() => void copyCrashReport()}>
            <Icon name="copy" size={13} />
            {t("log.crash.copy")}
          </button>
          <button class="btn" disabled={logs.crashLoading} onclick={() => void logs.loadCrashReport()}>
            <Icon name="refresh" size={13} class={logs.crashLoading ? "spin" : ""} />
            {t("log.crash.reanalyze")}
          </button>
        </div>
      </div>

      {#if logs.crashLoading && !crash}
        <div class="log-crash-note">{t("log.crash.loading")}</div>
      {:else if logs.crashError}
        <div class="rule-banner error">{t("log.crash.error", { message: logs.crashError })}</div>
      {:else if crash}
        {#if crash.available}
          <div class="log-crash-note">
            {t("log.crash.summary", { errors: crash.error_lines, bytes: formatBytes(crash.scanned_bytes, locale) })}
            {#if crash.truncated}
              <span class="log-crash-truncated">{t("log.crash.truncated")}</span>
            {/if}
          </div>
        {/if}

        {#if crash.candidates.length > 0}
          <div class="log-crash-section-title">{t("log.crash.candidates", { count: crash.candidates.length })}</div>
          <div class="log-crash-candidates">
            {#each crash.candidates as candidate (candidate.id)}
              <div class="log-crash-candidate">
                <div class="log-crash-candidate-head">
                  <button
                    class="log-crash-mod"
                    title={t("log.crash.open_mod")}
                    onclick={() => openCandidate(candidate.id)}
                  >
                    <span class="log-crash-mod-name">{candidate.name || candidate.package_id}</span>
                    <span class="log-crash-package">{candidate.package_id}</span>
                  </button>
                  <span class="log-crash-badge confidence-{candidate.confidence}">
                    {t("log.crash.confidence")} {crashConfidenceLabel(candidate.confidence, i18n.locale)}
                  </span>
                  <span class="log-crash-score">{t("log.crash.score", { score: candidate.score })}</span>
                </div>
                <div class="log-crash-evidence">
                  {#each candidate.evidence as evidence (evidence.line)}
                    <button
                      type="button"
                      class="log-crash-evidence-row"
                      title={t("log.crash.jump_line", { line: evidence.line })}
                      onclick={() => void locateLine(evidence.line)}
                    >
                      <span class="log-crash-line">L{evidence.line}</span>
                      <span class="log-crash-evidence-text">{evidence.text}</span>
                    </button>
                  {/each}
                </div>
              </div>
            {/each}
          </div>
        {:else if crash.status !== "unavailable" && crash.status !== "no_errors"}
          <div class="log-crash-note">{t("log.crash.no_candidates")}</div>
        {/if}

        {#if crash.recent_changes.backup_available}
          <div class="log-crash-section-title">
            {t("log.crash.recent_changes", {
              added: crash.recent_changes.added_count,
              removed: crash.recent_changes.removed_count,
            })}
          </div>
          <div class="log-crash-changes">
            {#if crash.recent_changes.added.length > 0}
              <div class="log-crash-change-group">
                <span class="log-crash-change-label">{t("log.crash.added")}</span>
                <ul>
                  {#each crash.recent_changes.added as item (item.package_id)}
                    <li>
                      {item.name || item.package_id}
                      <span class="log-crash-package">{item.package_id}</span>
                    </li>
                  {/each}
                </ul>
              </div>
            {/if}
            {#if crash.recent_changes.removed.length > 0}
              <div class="log-crash-change-group">
                <span class="log-crash-change-label">{t("log.crash.removed")}</span>
                <ul>
                  {#each crash.recent_changes.removed as item (item.package_id)}
                    <li>
                      {item.name || item.package_id}
                      <span class="log-crash-package">{item.package_id}</span>
                    </li>
                  {/each}
                </ul>
              </div>
            {/if}
          </div>
        {/if}

        {#if crash.latest_save.available}
          <div class="log-crash-section-title">
            {t("log.crash.latest_save", {
              added: crash.latest_save.added_count,
              removed: crash.latest_save.removed_count,
            })}
          </div>
          <div class="log-crash-save-meta">
            {t("log.crash.latest_save_meta", {
              id: crash.latest_save.save_id ?? "-",
              time: crash.latest_save.modified_at
                ? formatUnix(crash.latest_save.modified_at, locale)
                : "-",
              mods: crash.latest_save.mod_count,
            })}
            {#if crash.latest_save.order_changed}
              <span class="log-crash-order-changed">{t("log.crash.save_order_changed")}</span>
            {/if}
          </div>
          <div class="log-crash-changes">
            {#if crash.latest_save.added.length > 0}
              <div class="log-crash-change-group">
                <span class="log-crash-change-label">{t("log.crash.added")}</span>
                <ul>
                  {#each crash.latest_save.added as item (item.package_id)}
                    <li>
                      {item.name || item.package_id}
                      <span class="log-crash-package">{item.package_id}</span>
                    </li>
                  {/each}
                </ul>
              </div>
            {/if}
            {#if crash.latest_save.removed.length > 0}
              <div class="log-crash-change-group">
                <span class="log-crash-change-label">{t("log.crash.removed")}</span>
                <ul>
                  {#each crash.latest_save.removed as item (item.package_id)}
                    <li>
                      {item.name || item.package_id}
                      <span class="log-crash-package">{item.package_id}</span>
                    </li>
                  {/each}
                </ul>
              </div>
            {/if}
          </div>
        {/if}
      {/if}
    </section>
  {/if}

  <div class="log-body">
    <aside class="log-sidebar">
      {#each statButtons as item (item.id)}
        <button
          class="log-stat"
          class:active={!bookmarkOnly && logs.filter === item.id}
          onclick={() => selectLevel(item.id)}
        >
          <span class="log-stat-label">{t(item.label)}</span>
          <span class="log-stat-count">{item.count}</span>
        </button>
      {/each}

      <div class="log-sidebar-divider"></div>
      <button
        class="log-stat"
        class:active={bookmarkOnly}
        aria-pressed={bookmarkOnly}
        onclick={() => (bookmarkOnly = !bookmarkOnly)}
      >
        <span class="log-stat-label">{t("log.bookmarks")}</span>
        <span class="log-stat-count">{logs.bookmarks.length}</span>
      </button>
      <div class="log-bookmark-list">
        {#if bookmarkEntries.length === 0}
          <div class="log-bookmark-empty">{t("log.bookmarks_empty")}</div>
        {:else}
          {#each bookmarkEntries as entry (entry.number)}
            <button
              class="log-bookmark-item"
              title={t("log.bookmark_jump", { line: entry.number })}
              onclick={() => void jumpToBookmark(entry.number)}
            >
              <span class="log-bookmark-no">#{entry.number}</span>
              <span class="log-bookmark-text">
                {entry.line ? scrubPaths(entry.line.text).slice(0, 40) : ""}
              </span>
            </button>
          {/each}
        {/if}
      </div>
    </aside>

    <section class="log-main">
      <div class="log-toolbar">
        <label class="rule-search log-search">
          <Icon name="search" size={14} />
          <input
            value={logs.query}
            oninput={(event) => {
              focusLine = null;
              logs.setQuery(event.currentTarget.value);
            }}
            placeholder={t("log.search")}
            aria-label={t("log.search")}
          />
          {#if logs.query}
            <button
              class="icon-btn tiny"
              aria-label={t("action.clear")}
              onclick={() => {
                focusLine = null;
                logs.setQuery("");
              }}
            >
              <Icon name="close" size={12} />
            </button>
          {/if}
        </label>
        <label class="log-mod-filter">
          <Icon name="filter" size={13} />
          <select
            value={modKey}
            onchange={(event) => {
              focusLine = null;
              modKey = event.currentTarget.value;
            }}
            aria-label={t("log.mod_filter")}
            title={t("log.mod_filter")}
          >
            <option value="">{t("log.mod_filter_all")}</option>
            {#each candidates as candidate (candidate.key)}
              <option value={candidate.key}>{candidate.label}</option>
            {/each}
          </select>
        </label>
        <span class="log-count">
          {t("log.lines", { shown: visible.length, total: report?.lines.length ?? 0 })}
        </span>
      </div>

      {#if logs.loading && !report}
        <div class="rule-placeholder tall">{t("log.loading")}</div>
      {:else if logs.error}
        <div class="rule-banner error">{t("log.error", { message: logs.error })}</div>
      {:else if !report?.available}
        <div class="rule-placeholder tall">{t("log.unavailable")}</div>
      {:else if rendered.length === 0}
        <div class="rule-placeholder tall">{t("log.empty")}</div>
      {:else}
        <div class="log-lines">
          {#each rendered as line (line.number)}
            <div
              id={`log-line-${line.number}`}
              class="log-line level-{line.level}"
              class:bookmarked={bookmarkSet.has(line.number)}
              class:flash={flashLine === line.number}
            >
              <button
                class="log-bookmark-btn"
                class:active={bookmarkSet.has(line.number)}
                aria-label={t(bookmarkSet.has(line.number) ? "log.bookmark_remove" : "log.bookmark_add")}
                aria-pressed={bookmarkSet.has(line.number)}
                onclick={() => logs.toggleBookmark(line.number)}
              >
                <Icon name="bookmark" size={11} />
              </button>
              <span class="log-no">{line.number}</span>
              <span class="log-level">{t(`log.level.${line.level}`)}</span>
              <span class="log-text">
                {#each line.parts as part, index (index)}
                  {#if part.match}<mark>{part.text}</mark>{:else}{part.text}{/if}
                {/each}
              </span>
            </div>
          {/each}
        </div>
      {/if}
    </section>
  </div>
</div>