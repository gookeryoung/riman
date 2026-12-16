<script lang="ts">
  import { resolveMediaUrl } from "$lib/api";
  import { errorMessage } from "$lib/errors";
  import { formatBytes, formatUnix, formatVersionTag } from "$lib/format";
  import { t } from "$lib/i18n/index.svelte";
  import { formatTagsInput, isValidHexColor, parseTagsInput } from "$lib/modaux";
  import { unityRichTextToHtml } from "$lib/richtext";
  import { app } from "$lib/stores/app.svelte";
  import { mods } from "$lib/stores/mods.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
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
  let previewFailed = $state(false);
  let savingAux = $state(false);
  let colorEnabled = $state(false);
  let colorDraft = $state("#4c9aff");
  let tagsDraft = $state("");
  let notesDraft = $state("");
  let ignoreWarningsDraft = $state(false);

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
  });

  async function saveAux(): Promise<void> {
    if (!detail || settings.readOnly || savingAux) return;
    const color = colorEnabled ? colorDraft.trim() : null;
    if (color !== null && !isValidHexColor(color)) {
      toasts.push(t("detail.aux.invalid_color"), "error");
      return;
    }
    savingAux = true;
    try {
      await mods.patchAux(detail.id, {
        color,
        tags: parseTagsInput(tagsDraft),
        notes: notesDraft,
        ignore_warnings: ignoreWarningsDraft,
      });
      toasts.push(t("detail.aux.saved"), "success", 1800);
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
          <span class="tag-chip source" title={t("filter.source")}>
            {t(`list.source.${detail.source}`)}
          </span>
          <span class="tag-chip soft mono" title={t("filter.type")}>
            {detail.kind === "csharp" ? "C#" : "XML"}
          </span>
          <span class="tag-chip {detail.active ? 'ok' : 'muted'}">
            {t(detail.active ? "detail.status.active" : "detail.status.inactive")}
          </span>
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
    </div>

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

      {#if hasIssues}
        <div class="detail-alert" class:error={!detail.valid} class:warning={detail.valid} role="status">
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
                <span class="tag-chip warning" title={warning}>{warning}</span>
              {/each}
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
        </div>
      </div>

      <div class="detail-section">
        <div class="section-title">{t("detail.aux.title")}</div>
        {#if settings.readOnly}
          <span class="empty-note">{t("detail.aux.read_only")}</span>
        {/if}
        <div class="aux-form">
          <div class="aux-color-row">
            <label class="check-row">
              <input
                type="checkbox"
                bind:checked={colorEnabled}
                disabled={settings.readOnly || savingAux}
              />
              <span>{t("detail.aux.color_enable")}</span>
            </label>
            <input
              type="color"
              aria-label={t("detail.aux.color")}
              bind:value={colorDraft}
              disabled={!colorEnabled || settings.readOnly || savingAux}
            />
            {#if colorEnabled}
              <button
                class="btn sm"
                onclick={() => (colorEnabled = false)}
                disabled={settings.readOnly || savingAux}
              >
                {t("detail.aux.clear_color")}
              </button>
            {/if}
          </div>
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