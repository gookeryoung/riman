<script lang="ts">
  import { onMount, tick } from "svelte";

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
  let flashLine = $state<number | null>(null);
  let flashTimer: ReturnType<typeof setTimeout> | null = null;

  const locale = $derived(i18n.locale === "zh" ? "zh-CN" : "en-US");
  const report = $derived(logs.report);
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
  const visible = $derived(bookmarkOnly ? filtered : filtered.slice(0, 2000));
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

  async function jumpToBookmark(lineNumber: number): Promise<void> {
    bookmarkOnly = true;
    logs.setFilter("all");
    logs.setQuery("");
    modKey = "";
    await tick();
    const element = document.getElementById(`log-line-${lineNumber}`);
    element?.scrollIntoView({ block: "center" });
    flashLine = lineNumber;
    if (flashTimer) clearTimeout(flashTimer);
    flashTimer = setTimeout(() => {
      flashLine = null;
      flashTimer = null;
    }, 1200);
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
            oninput={(event) => logs.setQuery(event.currentTarget.value)}
            placeholder={t("log.search")}
            aria-label={t("log.search")}
          />
          {#if logs.query}
            <button class="icon-btn tiny" aria-label={t("action.clear")} onclick={() => logs.setQuery("")}>
              <Icon name="close" size={12} />
            </button>
          {/if}
        </label>
        <label class="log-mod-filter">
          <Icon name="filter" size={13} />
          <select
            value={modKey}
            onchange={(event) => (modKey = event.currentTarget.value)}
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