<script lang="ts">
  import { resolveMediaUrl } from "$lib/api";
  import { formatBytes, formatUnix } from "$lib/format";
  import { t } from "$lib/i18n/index.svelte";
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
  let previewFailed = $state(false);

  $effect(() => {
    // 换一个模组时重置图片失败状态。
    void mods.selectedId;
    previewFailed = false;
  });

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
      <div class="detail-thumb">
        {#if preview && !previewFailed}
          <img
            src={preview}
            alt={t("detail.preview_alt", { name: detail.name })}
            onerror={() => (previewFailed = true)}
          />
        {:else}
          <Icon name="layers" size={22} />
        {/if}
      </div>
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
      <div class="info-grid">
        <span class="info-label">{t("detail.authors")}</span>
        <span class="info-value">{detail.authors.join(", ") || t("detail.unknown")}</span>

        <span class="info-label">{t("detail.version")}</span>
        <span class="info-value">{detail.version || t("detail.unknown")}</span>

        <span class="info-label">{t("detail.supported")}</span>
        <span class="info-value">
          {detail.supported_versions.join(" / ") || t("detail.unknown")}
        </span>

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

      <div class="chips">
        {#if detail.tags.length === 0}
          <span class="info-value">{t("detail.unknown")}</span>
        {:else}
          {#each detail.tags as tag (tag)}
            <span class="chip active">{tag}</span>
          {/each}
        {/if}
      </div>

      {#if detail.notes}
        <div class="section-title">{t("detail.notes")}</div>
        <div class="notes">{detail.notes}</div>
      {/if}

      <div class="section-title">
        {t("detail.dependencies", { count: detail.dependencies.length })}
      </div>
      {#if detail.dependencies.length === 0}
        <span class="info-value">{t("detail.no_dependencies")}</span>
      {:else}
        <div class="dep-list">
          {#each detail.dependencies as dep (dep.package_id)}
            {#if dep.id}
              <button class="dep-item" onclick={() => void mods.select(dep.id)}>
                <Icon name="tag" size={12} />
                <span class="dep-name">{dep.name}</span>
              </button>
            {:else}
              <div class="dep-item missing">
                <Icon name="warning" size={12} />
                <span class="dep-name">{dep.name}</span>
                <span class="dep-package">{t("detail.missing")}</span>
              </div>
            {/if}
          {/each}
        </div>
      {/if}

      {#if detail.dependents.length > 0}
        <div class="section-title">
          {t("detail.dependents", { count: detail.dependents.length })}
        </div>
        <div class="dep-list">
          {#each detail.dependents as dep (dep.package_id)}
            {#if dep.id}
              <button class="dep-item" onclick={() => void mods.select(dep.id)}>
                <Icon name="chevron-right" size={12} />
                <span class="dep-name">{dep.name}</span>
              </button>
            {:else}
              <div class="dep-item missing">
                <span class="dep-name">{dep.name}</span>
                <span class="dep-package">{t("detail.missing")}</span>
              </div>
            {/if}
          {/each}
        </div>
      {/if}

      <div class="section-title">{t("detail.description")}</div>
      <!-- 输入先经 richtext.ts 白名单转换，只有 b/i/u/span/br 等安全标签会进入 DOM。 -->
      <div class="description">{@html unityRichTextToHtml(detail.description)}</div>
    </div>
  {/if}
</aside>