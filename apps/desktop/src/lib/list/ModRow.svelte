<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { BASE_GAME_PACKAGE_ID } from "$lib/clear";
  import { formatVersionTag, safeCssColor } from "$lib/format";
  import { groups } from "$lib/stores/groups.svelte";
  import type { ModSource, ModSummary } from "$lib/types";
  import Icon from "$lib/ui/Icon.svelte";
  import { hasVersionMismatch } from "./issues";
  import type { LinkRailPosition } from "./linkedView";

  interface Props {
    mod: ModSummary;
    index: number;
    selected: boolean;
    showTags: boolean;
    showKind: boolean;
    colorBackground: boolean;
    /** 联动成员在活动列表里不连续（松散联动，ADR 0032 D4）。 */
    loose?: boolean;
    /** 联动视图下该行在所属联动连线中的位置（ADR 0035）。 */
    rail?: LinkRailPosition | null;
    /** 是否处于联动视图（徽标显示成员数）。 */
    linkedView?: boolean;
  }

  let {
    mod,
    index,
    selected,
    showTags,
    showKind,
    colorBackground,
    loose = false,
    rail = null,
    linkedView = false,
  }: Props = $props();

  const SOURCE_SHORT: Record<ModSource, string> = {
    workshop: "WS",
    local: "L",
    expansion: "EX",
    steamcmd: "CMD",
    git: "GIT",
    unknown: "?",
  };

  const ownColor = $derived(safeCssColor(mod.color));
  const group = $derived(groups.groupById(mod.group_id));
  // 模组自己没有设色时，行回退到所属分组的颜色（ADR 0032 D3）。
  const groupColor = $derived(ownColor ? null : safeCssColor(group?.color ?? null));
  const color = $derived(ownColor ?? groupColor);
  const linkCount = $derived(mod.link_id === null ? 0 : groups.linkMemberIds(mod.link_id).length);
  const versionTag = $derived(formatVersionTag(mod.version));
  // 支持的版本与当前游戏版本不一致：模组名与警告徽标统一用红色提醒。
  const versionMismatch = $derived(hasVersionMismatch(mod.warnings));
  // 官方本体 / DLC（来自 `<game_folder>/Data`）在列表里单独标记；DLC 可从活动列表移出以不载入。
  const isOfficial = $derived(mod.source === "expansion");
  const isBaseGame = $derived(
    isOfficial && mod.package_id.toLowerCase() === BASE_GAME_PACKAGE_ID,
  );
  const rowTitle = $derived(
    [
      mod.name,
      isOfficial ? t("list.source.expansion") : null,
      `${t("detail.package_id")}: ${mod.package_id}`,
      mod.authors.length > 0 ? `${t("detail.authors")}: ${mod.authors.join(", ")}` : null,
      mod.version ? `${t("detail.version")}: ${mod.version}` : null,
      mod.supported_versions.length > 0
        ? `${t("detail.supported")}: ${mod.supported_versions.join(" / ")}`
        : null,
      mod.tags.length > 0 ? `${t("detail.tags")}: ${mod.tags.join(", ")}` : null,
      group ? `${t("filter.group")}: ${group.name}` : null,
    ]
      .filter(Boolean)
      .join("\n"),
  );
  const warningTitle = $derived(
    mod.warnings
      .map((code) => {
        const key = `warning.${code}`;
        const label = t(key);
        return label === key ? code : label;
      })
      .join(" · "),
  );
</script>

<div
  class="mod-row {selected ? 'selected' : ''} {mod.valid ? '' : 'invalid'}"
  class:official={isOfficial}
  class:version-mismatch={versionMismatch}
  class:color-bg={Boolean(color) && colorBackground}
  class:color-text={Boolean(color) && !colorBackground}
  class:group-color={Boolean(groupColor)}
  style={color ? `--mod-color: ${color}` : undefined}
  role="option"
  aria-selected={selected}
  data-id={mod.id}
  data-index={index}
  title={rowTitle}
>
  {#if rail}
    <span class="link-rail {rail}" aria-hidden="true"></span>
  {/if}
  {#if color}
    <span class="mod-color" style:background={color}></span>
  {/if}
  {#if isOfficial}
    <span class="badge kind source official-badge" title={t("list.source.expansion")}>
      {isBaseGame ? "CORE" : "DLC"}
    </span>
  {:else if mod.source !== "workshop"}
    <span class="badge kind source" title={t(`list.source.${mod.source}`)}>
      {SOURCE_SHORT[mod.source]}
    </span>
  {/if}
  <span class="mod-name">{mod.name}</span>
  <div class="row-badges">
    {#if versionTag}
      <span class="badge version" title={t("detail.version")}>{versionTag}</span>
    {/if}
    {#if mod.link_id !== null}
      <span
        class="badge link-badge"
        class:loose
        title={t(loose ? "list.link_loose" : "list.link_badge", { count: linkCount })}
        aria-label={t(loose ? "list.link_loose" : "list.link_badge", { count: linkCount })}
      >
        <Icon name="layers" size={11} />
        {#if linkedView}
          <span class="link-count">{linkCount}</span>
        {/if}
      </span>
    {/if}
    {#if mod.todds_converted}
      <span class="badge todds" title={t("mods.todds_converted_hint")}>TODDS</span>
    {/if}
    {#if mod.translation_missing}
      <span class="badge translation-missing" title={t("list.translation_missing")}>
        {t("list.translation_missing_badge")}
      </span>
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
      <span class="badge {versionMismatch ? 'mismatch' : 'warn'}" title={warningTitle}>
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

<style>
  :global(.mod-row.official:not(.selected)) {
    background: linear-gradient(
      90deg,
      color-mix(in srgb, var(--accent) 12%, transparent),
      transparent 58%
    );
  }

  :global(.mod-row.official:not(.selected):hover) {
    background: linear-gradient(
      90deg,
      color-mix(in srgb, var(--accent) 18%, transparent),
      var(--hover) 58%
    );
  }

  :global(.mod-row.official .mod-name) {
    font-weight: 600;
  }

  :global(.badge.official-badge) {
    background: color-mix(in srgb, var(--accent) 18%, transparent);
    border: 1px solid color-mix(in srgb, var(--accent) 38%, transparent);
    color: var(--accent);
    font-weight: 600;
    letter-spacing: 0.03em;
  }

  :global(.badge.todds) {
    background: var(--ok-soft);
    border: 1px solid color-mix(in srgb, var(--ok) 36%, transparent);
    color: var(--ok);
    font-weight: 600;
    letter-spacing: 0.03em;
  }
</style>