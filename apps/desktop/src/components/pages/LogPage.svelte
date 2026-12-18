<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";

  import AcfReaderTab from "../tools/AcfReaderTab.svelte";
  import FileSearchTab from "../tools/FileSearchTab.svelte";
  import LoadTimeTab from "../tools/LoadTimeTab.svelte";
  import LogTab from "../tools/LogTab.svelte";
  import TroubleshootTab from "../tools/TroubleshootTab.svelte";

  type LogSubTab = "player" | "acf" | "search" | "load" | "troubleshoot";

  let tab = $state<LogSubTab>("player");
  const tabs: Array<{ id: LogSubTab; label: string }> = [
    { id: "player", label: "log.tab.player" },
    { id: "acf", label: "log.tab.acf" },
    { id: "search", label: "log.tab.search" },
    { id: "load", label: "log.tab.load" },
    { id: "troubleshoot", label: "log.tab.troubleshoot" },
  ];
</script>

<div class="page">
  <div class="page-header">
    <div class="page-heading">
      <h1 class="page-title">{t("nav.log")}</h1>
    </div>
    <div class="page-actions">
      <div class="segmented" role="tablist" aria-label={t("nav.log")}>
        {#each tabs as item (item.id)}
          <button
            type="button"
            class="segmented-item"
            class:active={tab === item.id}
            role="tab"
            aria-selected={tab === item.id}
            onclick={() => (tab = item.id)}
          >
            {t(item.label)}
          </button>
        {/each}
      </div>
    </div>
  </div>
  <div class="page-card page-fill">
    {#if tab === "player"}
      <LogTab />
    {:else if tab === "acf"}
      <AcfReaderTab />
    {:else if tab === "search"}
      <FileSearchTab />
    {:else if tab === "load"}
      <LoadTimeTab />
    {:else}
      <TroubleshootTab />
    {/if}
  </div>
</div>