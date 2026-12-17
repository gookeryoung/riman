<script lang="ts">
  import { onMount } from "svelte";

  import ConfirmDialog from "./ConfirmDialog.svelte";
  import { resolveMediaUrl } from "$lib/api";
  import { BASE_GAME_PACKAGE_ID } from "$lib/clear";
  import { errorMessage } from "$lib/errors";
  import { formatBytes, formatUnix, formatVersionTag } from "$lib/format";
  import { t } from "$lib/i18n/index.svelte";
  import { hasVersionMismatch, VERSION_MISMATCH_WARNING } from "$lib/list/issues";
  import {
    COLOR_PRESETS,
    formatTagsInput,
    isPresetSelected,
    isValidHexColor,
    parseTagsInput,
  } from "$lib/modaux";
  import { unityRichTextToHtml } from "$lib/richtext";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { selection } from "$lib/stores/selection.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { steamStatus } from "$lib/stores/steam.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
  import {
    runSteamSubscription,
    subscriptionConfirmKey,
    subscriptionMessageKey,
    subscriptionTitleKey,
  } from "$lib/steamSubscriptions";
  import type { ModAuxPatch } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();

  const detail = $derived(mods.selectedDetail);
  const locale = $derived(settings.data.locale === "zh" ? "zh-CN" : "en-US");
  const preview = $derived(detail ? resolveMediaUrl(app.baseUrl, detail.preview_url) : null);
  const versionTag = $derived(detail ? formatVersionTag(detail.version) : null);
  const hasIssues = $derived(
    Boolean(detail && (detail.errors.length > 0 || detail.warnings.length > 0)),
  );
  // 支持的版本与当前游戏版本不一致：警告区与对应 chip 用红色提醒。
  const versionMismatch = $derived(detail ? hasVersionMismatch(detail.warnings) : false);
  const isOfficial = $derived(detail?.source === "expansion");
  const officialBadge = $derived(
    isOfficial ? (detail?.package_id.toLowerCase() === BASE_GAME_PACKAGE_ID ? "CORE" : "DLC") : null,
  );
  // 多选时（且当前详情属于所选集合）颜色标记应用到全部所选模组。
  const bulkColorTargets = $derived(
    detail && selection.count > 1 && selection.has(detail.id) ? [...selection.ids] : [],
  );
  const steamReady = $derived(steamStatus.canSubscribe);
  const canSteamAction = $derived(steamReady && Boolean(detail?.published_file_id));
  const steamActionHint = $derived(
    steamReady
      ? t("integrations.steam.subscribe.no_pfid")
      : t(steamStatus.subscriptionHint),
  );
  let confirmSub = $state<"unsubscribe" | "resubscribe" | null>(null);
  let previewFailed = $state(false);
  let savingAux = $state(false);
  let colorEnabled = $state(false);
  let colorDraft = $state("#4c9aff");
  let colorTouched = $state(false);
  let tagsDraft = $state("");
  let notesDraft = $state("");
  let ignoreWarningsDraft = $state(false);

  function pickPresetColor(preset: string): void {
    colorDraft = preset;
    colorTouched = true;
  }

  $effect(() => {
    // 换一个模组时重置图片失败状态。
    void mods.selectedId;
    previewFailed = false;
  });

  $effect(() => {
    // 选中模组或保存成功返回新详情时，把编辑控件同步为服务端值。
    const current = detail;
    if (!current) return;
    const color = current.color ?? "";
    colorEnabled = color.length > 0;
    colorDraft = color.length > 0 ? color : "#4c9aff";
    tagsDraft = formatTagsInput(current.tags);
    notesDraft = current.notes;
    ignoreWarningsDraft = current.ignore_warnings;
    colorTouched = false;
  });

  function normalizedColor(value: string | null): string | null {
    return value ? value.toLowerCase() : null;
  }

  function sameTags(left: readonly string[], right: readonly string[]): boolean {
    return left.length === right.length && left.every((tag, index) => tag === right[index]);
  }

  async function saveAux(): Promise<void> {
    const current = detail;
    if (!current || settings.readOnly || savingAux) return;
    const color = colorEnabled ? colorDraft.trim() : null;
    if (color !== null && !isValidHexColor(color)) {
      toasts.push(t("detail.aux.invalid_color"), "error");
      return;
    }
    const colorChanged = normalizedColor(color) !== normalizedColor(current.color);
    const bulkColor = bulkColorTargets.length > 1 && (colorTouched || colorChanged);
    const tags = parseTagsInput(tagsDraft);
    const patch: ModAuxPatch = {};
    if (!bulkColor && colorChanged) patch.color = color;
    if (!sameTags(tags, current.tags)) patch.tags = tags;
    if (notesDraft !== current.notes) patch.notes = notesDraft;
    if (ignoreWarningsDraft !== current.ignore_warnings) patch.ignore_warnings = ignoreWarningsDraft;

    savingAux = true;
    try {
      if (bulkColor) await mods.patchAuxMany(bulkColorTargets, { color });
      if (Object.keys(patch).length > 0) await mods.patchAux(current.id, patch);
      if (bulkColor) {
        toasts.push(t("detail.aux.saved_many", { count: bulkColorTargets.length }), "success", 1800);
      } else {
        toasts.push(t("detail.aux.saved"), "success", 1800);
      }
    } catch (error) {
      toasts.push(errorMessage(error), "error");
    } finally {
      savingAux = false;
    }
  }

  function reasonLabel(code: string): string {
    const key = `detail.reason.${code}`;
    const label = t(key);
    return label === key ? code : label;
  }

  function warningLabel(code: string): string {
    const key = `warning.${code}`;
    const label = t(key);
    return label === key ? code : label;
  }

  async function copyText(text: string): Promise<void> {
    try {
      await navigator.clipboard.writeText(text);
      toasts.push(t("action.copied"), "success", 1600);
    } catch {
      toasts.push(t("status.failed", { message: text }), "error");
    }
  }

  function moveTo(edge: "top" | "bottom"): void {
    if (!detail) return;
    void mods.moveToEdge(detail.id, detail.active, edge);
  }

  onMount(() => {
    void steamStatus.load();
  });

  let lastSteamCheckedId: string | null = null;
  $effect(() => {
    const id = detail?.id ?? null;
    const pfid = detail?.published_file_id ?? null;
    if (!id || !pfid || id === lastSteamCheckedId) return;
    lastSteamCheckedId = id;
    void steamStatus.refreshIfNeeded();
  });

  async function requestSteamAction(action: "unsubscribe" | "resubscribe"): Promise<void> {
    if (!detail) return;
    if (!(await steamStatus.refreshIfNeeded())) {
      toasts.push(t(steamStatus.subscriptionHint), "error", 2600);
      return;
    }
    if (!detail.published_file_id) {
      toasts.push(t("integrations.steam.subscribe.no_pfid"), "error", 2600);
      return;
    }
    confirmSub = action;
  }

  function confirmSubscription(): void {
    const action = confirmSub;
    confirmSub = null;
    const pfid = detail?.published_file_id;
    if (action && pfid) void runSteamSubscription(action, [pfid]);
  }
</script>

<aside class="detail-drawer" aria-label={t("view.detail")}>
  {#if !detail && mods.detailLoading}
    <div class="detail-empty">{t("detail.loading")}</div>
  {:else if !detail && mods.detailError}
    <div class="detail-empty">{t("detail.error", { message: mods.detailError })}</div>
  {:else if !detail}
    <div class="detail-empty">{t("detail.empty")}</div>
  {:else}
    <div class="detail-hero">
      <div class="detail-hero-main">
        <div class="detail-name" title={detail.name}>{detail.name}</div>
        <div class="detail-package">
          <span title={detail.package_id}>{detail.package_id}</span>
          <button
            class="icon-btn tiny"
            title={t("action.copy")}
            aria-label={t("action.copy")}
            onclick={() => copyText(detail.package_id)}
          >
            <Icon name="copy" size={13} />
          </button>
        </div>
        <div class="detail-chip-row">
          {#if versionTag}
            <span class="tag-chip version" title={t("detail.version")}>{versionTag}</span>
          {:else}
            <span class="tag-chip muted" title={t("detail.version")}>{t("detail.unknown")}</span>
          {/if}
          {#if detail.supported_versions.length === 0}
            <span class="tag-chip muted" title={t("detail.supported")}>{t("detail.unknown")}</span>
          {:else}
            {#each detail.supported_versions as supported (supported)}
              <span class="tag-chip soft" title={t("detail.supported")}>{supported}</span>
            {/each}
          {/if}
          <span class="tag-chip source" class:official={isOfficial} title={t("filter.source")}>
            {officialBadge ?? t(`list.source.${detail.source}`)}
          </span>
          <span class="tag-chip soft mono" title={t("filter.type")}>
            {detail.kind === "csharp" ? "C#" : "XML"}
          </span>
          <span class="tag-chip {detail.active ? 'ok' : 'muted'}">
            {t(detail.active ? "detail.status.active" : "detail.status.inactive")}
          </span>
          {#if detail.todds_converted}
            <span class="tag-chip todds" title={t("mods.todds_converted_hint")}>
              {t("mods.todds_converted")}
            </span>
          {/if}
        </div>
      </div>
      <button
        class="icon-btn detail-close"
        aria-label={t("detail.close")}
        title={t("detail.close")}
        onclick={onclose}
      >
        <Icon name="close" size={16} />
      </button>
    </div>

    <div class="detail-actions" aria-label={t("detail.actions")}>
      <button class="btn sm" onclick={() => void mods.toggleActive(detail.id)}>
        <Icon name={detail.active ? "close" : "check"} size={13} />
        {t(detail.active ? "detail.disable" : "detail.enable")}
      </button>
      <button class="btn sm" onclick={() => moveTo("top")}>
        <Icon name="chevron-up" size={13} />
        {t("detail.move_top")}
      </button>
      <button class="btn sm" onclick={() => moveTo("bottom")}>
        <Icon name="chevron-down" size={13} />
        {t("detail.move_bottom")}
      </button>
      <button
        class="btn sm"
        disabled={!canSteamAction}
        title={canSteamAction ? undefined : steamActionHint}
        onclick={() => void requestSteamAction("unsubscribe")}
      >
        {t("integrations.steam.unsubscribe")}
      </button>
      <button
        class="btn sm"
        disabled={!canSteamAction}
        title={canSteamAction ? undefined : steamActionHint}
        onclick={() => void requestSteamAction("resubscribe")}
      >
        {t("integrations.steam.resubscribe")}
      </button>
    </div>
    {#if !steamReady}
      <p class="field-hint detail-steam-hint">{t(steamStatus.subscriptionHint)}</p>
    {/if}

    <div class="detail-scroll">
      <div class="preview" class:empty={!preview || previewFailed}>
        {#if preview && !previewFailed}
          <img
            src={preview}
            alt={t("detail.preview_alt", { name: detail.name })}
            onerror={() => (previewFailed = true)}
          />
        {:else}
          <div class="preview-empty">
            <Icon name="layers" size={26} />
            <span>{t("detail.no_preview")}</span>
          </div>
        {/if}
      </div>

      {#if detail.translation_missing}
        <div class="detail-alert warning" role="status">
          <Icon name="info" size={14} />
          <div class="detail-alert-body">
            <div class="detail-alert-title">{t("detail.translation_missing_title")}</div>
            <div class="settings-hint">{t("detail.translation_missing_hint")}</div>
          </div>
        </div>
      {/if}

      {#if hasIssues}
        <div
          class="detail-alert"
          class:error={!detail.valid}
          class:warning={detail.valid && !versionMismatch}
          role="status"
        >
          <Icon name={detail.valid ? "warning" : "error"} size={14} />
          <div class="detail-alert-body">
            <div class="detail-alert-title">
              {t(detail.valid ? "detail.notice" : "detail.invalid")}
            </div>
            <div class="chips">
              {#each detail.errors as code (code)}
                <span class="tag-chip danger" title={code}>{reasonLabel(code)}</span>
              {/each}
              {#each detail.warnings as warning (warning)}
                <span
                  class="tag-chip {warning === VERSION_MISMATCH_WARNING ? 'danger' : 'warning'}"
                  title={warning}
                >
                  {warningLabel(warning)}
                </span>
              {/each}
            </div>
          </div>
        </div>
      {/if}

      {#if detail.replacement}
        {@const replacement = detail.replacement}
        <div class="detail-section">
          <div class="section-title">{t("detail.replacement")}</div>
          <div class="detail-alert warning replacement">
            <Icon name="warning" size={14} />
            <div class="detail-alert-body">
              <div class="detail-alert-title">{t("warning.use_this_instead")}</div>
              <div class="info-grid">
                <span class="info-label">{t("detail.replacement.name")}</span>
                <span class="info-value">{replacement.name || t("detail.unknown")}</span>
                <span class="info-label">{t("detail.replacement.author")}</span>
                <span class="info-value">
                  {replacement.author || t("detail.unknown")}
                </span>
                <span class="info-label">{t("detail.replacement.package_id")}</span>
                <span class="info-value mono">{replacement.package_id || t("detail.unknown")}</span>
                {#if replacement.versions.length > 0}
                  <span class="info-label">{t("detail.replacement.versions")}</span>
                  <span class="info-value">{replacement.versions.join(" / ")}</span>
                {/if}
                {#if replacement.workshop_id}
                  <span class="info-label">{t("detail.replacement.workshop")}</span>
                  <span class="info-value">
                    <a
                      class="link"
                      href={`https://steamcommunity.com/sharedfiles/filedetails/?id=${replacement.workshop_id}`}
                      target="_blank"
                      rel="noopener noreferrer"
                    >
                      {replacement.workshop_id}
                      <Icon name="external" size={11} />
                    </a>
                  </span>
                {/if}
              </div>
            </div>
          </div>
        </div>
      {/if}

      <div class="detail-section">
        <div class="section-title">{t("detail.section_info")}</div>
        <div class="info-grid">
          <span class="info-label">{t("detail.authors")}</span>
          <span class="info-value">{detail.authors.join(", ") || t("detail.unknown")}</span>

          <span class="info-label">{t("detail.folder_size")}</span>
          <span class="info-value">{formatBytes(detail.folder_size, locale)}</span>

          <span class="info-label">{t("detail.folder")}</span>
          <span class="info-value mono">{detail.folder || t("detail.unknown")}</span>

          {#if detail.steam_url}
            <span class="info-label">{t("detail.steam_url")}</span>
            <span class="info-value">
              <a
                class="link"
                href={detail.steam_url}
                target="_blank"
                rel="noopener noreferrer"
              >
                {t("detail.open_steam")}
                <Icon name="external" size={11} />
              </a>
            </span>
          {/if}

          <span class="info-label">{t("detail.last_touched")}</span>
          <span class="info-value">{formatUnix(detail.last_touched, locale)}</span>

          <span class="info-label">{t("detail.modified")}</span>
          <span class="info-value">{formatUnix(detail.filesystem_modified, locale)}</span>

          <span class="info-label">{t("detail.workshop_updated")}</span>
          <span class="info-value">{formatUnix(detail.workshop_updated, locale)}</span>

          {#if detail.todds_converted}
            <span class="info-label">{t("detail.todds_converted_at")}</span>
            <span class="info-value">{formatUnix(detail.todds_converted_at, locale)}</span>
            {#if detail.todds_converted_source}
              <span class="info-label">{t("detail.todds_converted_source")}</span>
              <span class="info-value">{t(`mods.todds_source.${detail.todds_converted_source}`)}</span>
            {/if}
          {/if}
        </div>
      </div>

      <div class="detail-section">
        <div class="section-title">{t("detail.aux.title")}</div>
        {#if settings.readOnly}
          <span class="empty-note">{t("detail.aux.read_only")}</span>
        {/if}
        {#if bulkColorTargets.length > 1}
          <p class="aux-bulk-hint">
            <Icon name="layers" size={13} />
            <span>{t("detail.aux.bulk_color_hint", { count: bulkColorTargets.length })}</span>
          </p>
        {/if}
        <div class="aux-form">
          <div class="aux-color-row">
            <label class="check-row">
              <input
                type="checkbox"
                bind:checked={colorEnabled}
                onchange={() => (colorTouched = true)}
                disabled={settings.readOnly || savingAux}
              />
              <span>{t("detail.aux.color_enable")}</span>
            </label>
            <input
              type="color"
              aria-label={t("detail.aux.color")}
              bind:value={colorDraft}
              oninput={() => (colorTouched = true)}
              disabled={!colorEnabled || settings.readOnly || savingAux}
            />
            {#if colorEnabled}
              <button
                class="btn sm"
                onclick={() => {
                  colorEnabled = false;
                  colorTouched = true;
                }}
                disabled={settings.readOnly || savingAux}
              >
                {t("detail.aux.clear_color")}
              </button>
            {/if}
          </div>
          {#if colorEnabled}
            <div
              class="aux-color-presets"
              role="group"
              aria-label={t("detail.aux.color_presets")}
            >
              {#each COLOR_PRESETS as preset (preset)}
                <button
                  type="button"
                  class="color-swatch"
                  class:selected={isPresetSelected(colorDraft, preset)}
                  style:--swatch-color={preset}
                  title={preset}
                  aria-label={preset}
                  aria-pressed={isPresetSelected(colorDraft, preset)}
                  onclick={() => pickPresetColor(preset)}
                  disabled={settings.readOnly || savingAux}
                ></button>
              {/each}
            </div>
          {/if}
          <div class="field">
            <label for="aux-tags">{t("detail.aux.tags")}</label>
            <input
              id="aux-tags"
              type="text"
              spellcheck="false"
              autocomplete="off"
              placeholder={t("detail.aux.tags_placeholder")}
              bind:value={tagsDraft}
              disabled={settings.readOnly || savingAux}
            />
          </div>
          <div class="field">
            <label for="aux-notes">{t("detail.aux.notes")}</label>
            <textarea
              id="aux-notes"
              rows="3"
              placeholder={t("detail.aux.notes_placeholder")}
              bind:value={notesDraft}
              disabled={settings.readOnly || savingAux}
            ></textarea>
          </div>
          <label class="check-row">
            <input
              type="checkbox"
              bind:checked={ignoreWarningsDraft}
              disabled={settings.readOnly || savingAux}
            />
            <span>{t("detail.aux.ignore_warnings")}</span>
          </label>
          <div class="aux-actions">
            <button
              class="btn sm primary"
              onclick={() => void saveAux()}
              disabled={settings.readOnly || savingAux}
            >
              <Icon name="check" size={13} />
              {t("detail.aux.save")}
            </button>
          </div>
        </div>
      </div>

      <div class="detail-section">
        <div class="section-title">
          {t("detail.dependencies", { count: detail.dependencies.length })}
        </div>
        {#if detail.dependencies.length === 0}
          <span class="empty-note">{t("detail.no_dependencies")}</span>
        {:else}
          <div class="dep-tags">
            {#each detail.dependencies as dep, index (`${dep.package_id}#${index}`)}
              {#if dep.id}
                <button
                  class="dep-tag"
                  title={dep.package_id}
                  onclick={() => void mods.select(dep.id)}
                >
                  <Icon name="tag" size={11} />
                  <span>{dep.name}</span>
                </button>
              {:else}
                <span class="dep-tag missing" title={dep.package_id}>
                  <Icon name="warning" size={11} />
                  <span>{dep.name}</span>
                  <em>{t("detail.missing")}</em>
                </span>
              {/if}
            {/each}
          </div>
        {/if}
      </div>

      {#if detail.dependents.length > 0}
        <div class="detail-section">
          <div class="section-title">
            {t("detail.dependents", { count: detail.dependents.length })}
          </div>
          <div class="dep-tags">
            {#each detail.dependents as dep, index (`${dep.package_id}#${index}`)}
              {#if dep.id}
                <button
                  class="dep-tag subtle"
                  title={dep.package_id}
                  onclick={() => void mods.select(dep.id)}
                >
                  <Icon name="layers" size={11} />
                  <span>{dep.name}</span>
                </button>
              {:else}
                <span class="dep-tag missing" title={dep.package_id}>
                  <Icon name="warning" size={11} />
                  <span>{dep.name}</span>
                  <em>{t("detail.missing")}</em>
                </span>
              {/if}
            {/each}
          </div>
        </div>
      {/if}

      <div class="detail-section">
        <div class="section-title">{t("detail.description")}</div>
        {#if detail.description.trim()}
          <!-- 输入先经 richtext.ts 白名单转换，只有 b/i/u/span/br 等安全标签会进入 DOM。 -->
          <div class="description">{@html unityRichTextToHtml(detail.description)}</div>
        {:else}
          <span class="empty-note">{t("detail.no_description")}</span>
        {/if}
      </div>
    </div>
  {/if}
</aside>

{#if confirmSub}
  <ConfirmDialog
    title={t(subscriptionTitleKey(confirmSub))}
    message={t(subscriptionMessageKey(confirmSub), { count: 1 })}
    confirmLabel={t(subscriptionConfirmKey(confirmSub))}
    onconfirm={confirmSubscription}
    oncancel={() => (confirmSub = null)}
  />
{/if}

<style>
  .detail-steam-hint {
    margin: 4px 2px 0;
  }
  :global(.tag-chip.source.official) {
    color: var(--accent);
    border-color: color-mix(in srgb, var(--accent) 40%, transparent);
    background: color-mix(in srgb, var(--accent) 14%, transparent);
    font-weight: 600;
    letter-spacing: 0.02em;
  }
  :global(.tag-chip.todds) {
    color: var(--ok);
    border-color: color-mix(in srgb, var(--ok) 36%, transparent);
    background: var(--ok-soft);
    font-weight: 600;
    letter-spacing: 0.02em;
  }
</style>