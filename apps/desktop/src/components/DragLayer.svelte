<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { drag } from "$lib/stores/drag.svelte";
  import { groups } from "$lib/stores/groups.svelte";
  import { mods } from "$lib/stores/mods.svelte";

  const dragged = $derived.by(() => {
    const session = drag.session;
    if (!session) return null;
    const first = session.ids
      .map(
        (id) =>
          mods.active.items.find((item) => item.id === id) ??
          mods.inactive.items.find((item) => item.id === id),
      )
      .find(Boolean);
    const title = first?.name ?? t("list.selected", { count: session.ids.length });
    return { title, count: session.ids.length, linkId: first?.link_id ?? null };
  });

  const linkCount = $derived.by(() => {
    const linkId = dragged?.linkId ?? null;
    if (linkId === null) return 0;
    const members = groups.linkMemberIds(linkId);
    return members.length > 1 ? members.length : 0;
  });
</script>

{#if drag.session?.moved && dragged}
  <div class="drag-ghost" style:left={`${drag.session.point.x}px`} style:top={`${drag.session.point.y}px`}>
    <span class="drag-count">{dragged.count}</span>
    <span>{dragged.title}</span>
    {#if linkCount > 0}
      <span class="drag-link">{t("drag.link_label", { count: linkCount })}</span>
    {/if}
  </div>
{/if}