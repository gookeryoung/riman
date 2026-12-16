<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { formatVersionTag, safeCssColor } from "$lib/format";
  import type { ModSource, ModSummary } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";

  interface Props {
    mod: ModSummary;
    index: number;
    selected: boolean;
    showTags: boolean;
    showKind: boolean;
  }

  let { mod, index, selected, showTags, showKind }: Props = $props();

  const SOURCE_SHORT: Record<ModSource, string> = {
    workshop: "WS",
    local: "L",
    expansion: "EX",
    steamcmd: "CMD",
    git: "GIT",
    unknown: "?",
  };

  const color = $derived(safeCssColor(mod.color));
  const versionTag = $derived(formatVersionTag(mod.version));
  const rowTitle = $derived(
    [
      mod.name,
      `${t("detail.package_id")}: ${mod.package_id}`,
      mod.authors.length > 0 ? `${t("detail.authors")}: ${mod.authors.join(", ")}` : null,
      mod.version ? `${t("detail.version")}: ${mod.version}` : null,
      mod.supported_versions.length > 0
        ? `${t("detail.supported")}: ${mod.supported_versions.join(" / ")}`
        : null,
      mod.tags.length > 0 ? `${t("detail.tags")}: ${mod.tags.join(", ")}` : null,
    ]
      .filter(Boolean)
      .join("\n"),
  );
</script>

<div
  class="mod-row {selected ? 'selected' : ''} {mod.valid ? '' : 'invalid'}"
  role="option"
  aria-selected={selected}
  data-id={mod.id}
  data-index={index}
  title={rowTitle}
>
  {#if color}
    <span class="mod-color" style:background={color}></span>
  {/if}
  {#if mod.source !== "workshop"}
    <span class="badge kind source" title={t(`list.source.${mod.source}`)}>
      {SOURCE_SHORT[mod.source]}
    </span>
  {/if}
  <span class="mod-name">{mod.name}</span>
  <div class="row-badges">
    {#if versionTag}
      <span class="badge version" title={t("detail.version")}>{versionTag}</span>
    {/if}
    {#if showTags}
      {#each mod.tags.slice(0, 2) as tag (tag)}
        <span class="badge tag" title={tag}>{tag}</span>
      {/each}
    {/if}
    {#if showKind}
      <span class="badge kind" title={mod.kind === "csharp" ? "C#" : "XML"}>
        {mod.kind === "csharp" ? "C#" : "XML"}
      </span>
    {/if}
    {#if mod.warnings.length > 0}
      <span class="badge warn" title={mod.warnings.join(" · ")}>
        <Icon name="warning" size={11} />
        {mod.warnings.length}
      </span>
    {/if}
    {#if mod.errors.length > 0}
      <span class="badge error" title={mod.errors.join(" · ")}>
        <Icon name="error" size={11} />
        {mod.errors.length}
      </span>
    {/if}
  </div>
</div>