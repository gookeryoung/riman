<script lang="ts">
  import { onMount } from "svelte";

  import { getApi } from "$lib/client";
  import { errorMessage } from "$lib/errors";
  import { formatBytes, formatUnix } from "$lib/format";
  import { i18n, t } from "$lib/i18n/index.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import type { AcfEntry, AcfLogReport } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  type SortKey = "time" | "name" | "pfid";

  const locale = $derived(i18n.locale === "zh" ? "zh-CN" : "en-US");
  let report = $state<AcfLogReport | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let query = $state("");
  let sort = $state<SortKey>("time");
  let opening = $state<string | null>(null);

  const visible = $derived.by((): AcfEntry[] => {
    const needle = query.trim().toLowerCase();
    const list = (report?.items ?? []).filter((item) => {
      if (!needle) return true;
      return (
        item.pfid.includes(needle) ||
        (item.name ?? "").toLowerCase().includes(needle) ||
        (item.package_id ?? "").toLowerCase().includes(needle) ||
        item.authors.some((author) => author.toLowerCase().includes(needle)) ||
        item.sources.some((source) => t(`acf.source.${source}`).toLowerCase().includes(needle))
      );
    });
    return [...list].sort((left, right) => {
      if (sort === "name") {
        return (
          (left.name ?? "").localeCompare(right.name ?? "") || left.pfid.localeCompare(right.pfid)
        );
      }
      if (sort === "pfid") {
        return left.pfid.localeCompare(right.pfid, undefined, { numeric: true });
      }
      return (
        (right.time_updated ?? 0) - (left.time_updated ?? 0) || left.pfid.localeCompare(right.pfid)
      );
    });
  });

  async function load(): Promise<void> {
    loading = true;
    error = null;
    try {
      report = await getApi().getAcfLog();
    } catch (cause) {
      error = errorMessage(cause);
      report = null;
    } finally {
      loading = false;
    }
  }

  async function openFolder(token: string): Promise<void> {
    opening = token;
    try {
      await getApi().openFile(token, false);
    } catch (cause) {
      toasts.push(errorMessage(cause), "error");
    } finally {
      opening = null;
    }
  }

  function exportCsv(): void {
    if (visible.length === 0) return;
    const cell = (value: string | number | null): string => {
      const text = value === null ? "" : String(value);
      return /[",\n\r]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text;
    };
    const header = [
      t("acf.col.name"),
      t("acf.col.authors"),
      t("acf.col.package"),
      t("acf.col.pfid"),
      t("acf.col.sources"),
      t("acf.col.updated"),
      t("acf.col.size"),
      "Active",
    ];
    const rows = visible.map((item) =>
      [
        item.name ?? t("acf.unknown", { pfid: item.pfid }),
        item.authors.join(", "),
        item.package_id ?? "",
        item.pfid,
        item.sources.map((source) => t(`acf.source.${source}`)).join(" / "),
        item.time_updated === null ? "" : formatUnix(item.time_updated, locale),
        item.size === null ? "" : formatBytes(item.size, locale),
        item.active ? "true" : "false",
      ]
        .map(cell)
        .join(","),
    );
    const blob = new Blob([`\uFEFF${[header.map(cell).join(","), ...rows].join("\r\n")}\r\n`], {
      type: "text/csv;charset=utf-8",
    });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = "acf-workshop-items.csv";
    anchor.click();
    URL.revokeObjectURL(url);
    toasts.push(t("acf.exported", { count: visible.length }), "success");
  }

  onMount(() => {
    void load();
  });
</script>

<div class="tool-panel">
  <div class="tool-head">
    <div class="tool-title-group">
      <span class="tool-title">{t("acf.title")}</span>
      {#each report?.sources ?? [] as source (source.key)}
        <span
          class="badge source"
          class:acf-source-missing={!source.available}
          title={source.error ?? undefined}
        >
          {t(`acf.source.${source.key}`)}
          {source.available ? ` · ${source.count}` : ` · ${source.error ?? t("acf.source.missing")}`}
        </span>
      {/each}
    </div>
    <div class="tool-actions">
      <label class="rule-search tool-search">
        <Icon name="search" size={14} />
        <input
          value={query}
          oninput={(event) => (query = event.currentTarget.value)}
          placeholder={t("acf.search")}
          aria-label={t("acf.search")}
        />
        {#if query}
          <button
            type="button"
            class="icon-btn tiny"
            aria-label={t("action.clear")}
            onclick={() => (query = "")}
          >
            <Icon name="close" size={12} />
          </button>
        {/if}
      </label>
      <select
        class="tool-select"
        value={sort}
        onchange={(event) => (sort = event.currentTarget.value as SortKey)}
        aria-label={t("acf.sort.time")}
      >
        <option value="time">{t("acf.sort.time")}</option>
        <option value="name">{t("acf.sort.name")}</option>
        <option value="pfid">{t("acf.sort.pfid")}</option>
      </select>
      <button type="button" class="btn" disabled={visible.length === 0} onclick={exportCsv}>
        <Icon name="download" size={13} />
        {t("acf.export")}
      </button>
      <button type="button" class="btn" disabled={loading} onclick={() => void load()}>
        <Icon name="refresh" size={13} class={loading ? "spin" : ""} />
        {t("log.reload")}
      </button>
    </div>
  </div>

  {#if error}
    <div class="rule-banner error">{t("acf.error", { message: error })}</div>
  {/if}

  {#if loading && !report}
    <div class="tool-empty">
      <Icon name="refresh" size={16} class="spin" />
      <span>{t("acf.loading")}</span>
    </div>
  {:else if !report}
    <div class="tool-empty">{t("acf.empty")}</div>
  {:else if visible.length === 0}
    <div class="tool-empty">{t("acf.empty")}</div>
  {:else}
    <div class="tool-table-wrap">
      <table class="tool-table acf-table">
        <thead>
          <tr>
            <th>{t("acf.col.name")}</th>
            <th>{t("acf.col.authors")}</th>
            <th>{t("acf.col.package")}</th>
            <th>{t("acf.col.pfid")}</th>
            <th>{t("acf.col.sources")}</th>
            <th>{t("acf.col.updated")}</th>
            <th>{t("acf.col.size")}</th>
            <th aria-label={t("acf.workshop")}></th>
          </tr>
        </thead>
        <tbody>
          {#each visible as item (item.pfid)}
            <tr class:active-row={item.active}>
              <td>
                <div class="cell-main">
                  {item.name ?? t("acf.unknown", { pfid: item.pfid })}
                  {#if item.mod_id}
                    <span class="badge" class:acf-badge-active={item.active}>
                      {item.active ? t("acf.active") : t("acf.inactive")}
                    </span>
                  {:else}
                    <span class="badge source">{t("acf.unmatched")}</span>
                  {/if}
                </div>
              </td>
              <td>{item.authors.length > 0 ? item.authors.join(", ") : "—"}</td>
              <td><code>{item.package_id ?? "—"}</code></td>
              <td class="mono">{item.pfid}</td>
              <td>
                <div class="cell-badges">
                  {#each item.sources as source (source)}
                    <span class="badge source">{t(`acf.source.${source}`)}</span>
                  {/each}
                </div>
              </td>
              <td>{item.time_updated === null ? "—" : formatUnix(item.time_updated, locale)}</td>
              <td>{formatBytes(item.size, locale)}</td>
              <td>
                <div class="row-actions">
                  <a
                    class="icon-btn"
                    href={item.workshop_url}
                    target="_blank"
                    rel="noreferrer"
                    title={t("acf.workshop")}
                    aria-label={t("acf.workshop")}
                  >
                    <Icon name="external" size={13} />
                  </a>
                  {#if item.folder_token}
                    <button
                      type="button"
                      class="icon-btn"
                      disabled={opening === item.folder_token}
                      title={t("acf.open_folder")}
                      aria-label={t("acf.open_folder")}
                      onclick={() => {
                        if (item.folder_token) void openFolder(item.folder_token);
                      }}
                    >
                      <Icon name="folder" size={13} />
                    </button>
                  {/if}
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    <div class="tool-foot">
      {t("acf.count", { shown: visible.length, total: report.items.length })}
    </div>
  {/if}
</div>