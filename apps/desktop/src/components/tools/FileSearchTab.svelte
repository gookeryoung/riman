<script lang="ts">
  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { t } from "$lib/i18n/index.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { FileSearchReport, FileSearchScope } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  const SEARCH_LIMIT = 200;

  let query = $state("");
  let scope = $state<FileSearchScope>("all");
  let caseSensitive = $state(false);
  let useRegex = $state(false);
  let xmlOnly = $state(true);
  let skipTranslations = $state(true);
  let skipGit = $state(true);
  let skipSource = $state(true);
  let skipTextures = $state(true);
  let report = $state<FileSearchReport | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let searchedQuery = $state("");
  let opening = $state<string | null>(null);

  const scopes: Array<{ id: FileSearchScope; label: string }> = [
    { id: "all", label: "search.scope.all" },
    { id: "active", label: "search.scope.active" },
    { id: "inactive", label: "search.scope.inactive" },
    { id: "configs", label: "search.scope.configs" },
  ];

  const checkboxes = $derived([
    { label: "search.case_sensitive", checked: caseSensitive, set: (value: boolean) => (caseSensitive = value) },
    { label: "search.use_regex", checked: useRegex, set: (value: boolean) => (useRegex = value) },
    { label: "search.xml_only", checked: xmlOnly, set: (value: boolean) => (xmlOnly = value) },
    {
      label: "search.skip_translations",
      checked: skipTranslations,
      set: (value: boolean) => (skipTranslations = value),
    },
    { label: "search.skip_git", checked: skipGit, set: (value: boolean) => (skipGit = value) },
    { label: "search.skip_source", checked: skipSource, set: (value: boolean) => (skipSource = value) },
    {
      label: "search.skip_textures",
      checked: skipTextures,
      set: (value: boolean) => (skipTextures = value),
    },
  ]);

  async function submit(): Promise<void> {
    const trimmed = query.trim();
    if (!trimmed) {
      error = t("search.query_required");
      report = null;
      return;
    }
    loading = true;
    error = null;
    try {
      const result = await getApi().searchFiles({
        query: trimmed,
        scope,
        case_sensitive: caseSensitive,
        use_regex: useRegex,
        xml_only: xmlOnly,
        skip_translations: skipTranslations,
        skip_git: skipGit,
        skip_source: skipSource,
        skip_textures: skipTextures,
        limit: SEARCH_LIMIT,
      });
      report = result;
      searchedQuery = trimmed;
    } catch (cause) {
      error = errorMessage(cause);
      report = null;
    } finally {
      loading = false;
    }
  }

  async function openFile(token: string, reveal: boolean): Promise<void> {
    opening = token;
    try {
      await getApi().openFile(token, reveal);
    } catch (cause) {
      toasts.push(errorMessage(cause), "error");
    } finally {
      opening = null;
    }
  }
</script>

<div class="tool-panel">
  <form
    class="search-form"
    onsubmit={(event) => {
      event.preventDefault();
      void submit();
    }}
  >
    <div class="search-controls">
      <label class="rule-search search-query">
        <Icon name="search" size={14} />
        <input
          value={query}
          oninput={(event) => (query = event.currentTarget.value)}
          placeholder={t("search.query")}
          aria-label={t("search.query")}
        />
        {#if query}
          <button
            type="button"
            class="icon-btn tiny"
            aria-label={t("action.clear")}
            onclick={() => {
              query = "";
              report = null;
              error = null;
            }}
          >
            <Icon name="close" size={12} />
          </button>
        {/if}
      </label>
      <select
        class="tool-select"
        value={scope}
        onchange={(event) => (scope = event.currentTarget.value as FileSearchScope)}
        aria-label={t("search.scope")}
      >
        {#each scopes as item (item.id)}
          <option value={item.id}>{t(item.label)}</option>
        {/each}
      </select>
      <button type="submit" class="btn primary" disabled={loading}>
        <Icon name="search" size={13} />
        {loading ? t("search.loading") : t("search.submit")}
      </button>
    </div>
    <div class="search-options">
      {#each checkboxes as item, index (item.label)}
        <label class="check-row">
          <input
            type="checkbox"
            checked={item.checked}
            onchange={(event) => item.set(event.currentTarget.checked)}
            aria-label={t(item.label)}
          />
          <span>{t(item.label)}</span>
        </label>
        {#if index === 1 && useRegex}
          <span class="search-regex-hint">{t("search.regex_hint")}</span>
        {/if}
      {/each}
    </div>
  </form>

  {#if error}
    <div class="rule-banner error">{error}</div>
  {/if}

  {#if report}
    <div class="search-meta">
      <span>
        {t("search.stats", {
          hits: report.results.length,
          scanned: report.scanned_files,
          skipped: report.skipped_files,
          ms: report.took_ms,
        })}
      </span>
      {#if searchedQuery}
        <span class="meta-sep">·</span>
        <code>{searchedQuery}</code>
      {/if}
    </div>
    {#if report.truncated}
      <div class="rule-banner">{t("search.truncated", { limit: SEARCH_LIMIT })}</div>
    {/if}
    {#if report.results.length === 0}
      <div class="tool-empty">{t("search.empty")}</div>
    {:else}
      <div class="search-hits">
        {#each report.results as hit, index (`${hit.file_token}-${index}`)}
          <article class="search-hit">
            <div class="search-hit-head">
              <div class="search-hit-meta">
                <span class="badge source">{hit.root_name}</span>
                <code class="search-hit-path">{hit.relative_path}</code>
                <span class="meta-sep">·</span>
                <span>{t("search.line", { line: hit.line_number })}</span>
              </div>
              <div class="row-actions">
                <button
                  type="button"
                  class="btn sm"
                  disabled={opening === hit.file_token}
                  onclick={() => void openFile(hit.file_token, false)}
                >
                  <Icon name="file-text" size={12} />
                  {t("search.open_file")}
                </button>
                <button
                  type="button"
                  class="btn sm"
                  disabled={opening === hit.folder_token}
                  onclick={() => void openFile(hit.folder_token, false)}
                >
                  <Icon name="folder" size={12} />
                  {t("search.open_folder")}
                </button>
              </div>
            </div>
            <div class="search-hit-preview">{hit.preview}</div>
          </article>
        {/each}
      </div>
    {/if}
  {:else if !loading && !error}
    <div class="tool-empty search-hint">
      <Icon name="search" size={18} />
      <span>{t("search.hint")}</span>
    </div>
  {/if}
</div>