<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { drag } from "$lib/stores/drag.svelte";
  import { mods } from "$lib/stores/mods.svelte";

  const title = $derived.by(() => {
    const session = drag.session;
    if (!session) return "";
    const first = session.ids
      .map((id) => mods.active.items.find((item) => item.id === id) ?? mods.inactive.items.find((item) => item.id === id))
      .find(Boolean);
    return first?.name ?? t("list.selected", { count: session.ids.length });
  });
</script>

{#if drag.session?.moved}
  <div class="drag-ghost" style:left={`${drag.session.point.x}px`} style:top={`${drag.session.point.y}px`}>
    <span class="drag-count">{drag.session.ids.length}</span>
    <span>{title}</span>
  </div>
{/if}