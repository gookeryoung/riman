<script lang="ts">
  import DatabaseTab from "../tools/DatabaseTab.svelte";
  import DbBuilderTab from "../tools/DbBuilderTab.svelte";
  import { t } from "$lib/i18n/index.svelte";

  let tab = $state<"databases" | "builder">("databases");
</script>

<div class="page">
  <div class="page-header">
    <div class="page-heading">
      <h1 class="page-title">{t("nav.databases")}</h1>
      <p class="page-sub">{t("db.intro")}</p>
    </div>
    <div class="settings-segmented" role="tablist" aria-label={t("nav.databases")}>
      <button
        type="button"
        role="tab"
        aria-selected={tab === "databases"}
        class:active={tab === "databases"}
        onclick={() => (tab = "databases")}
      >
        {t("db.tab.databases")}
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={tab === "builder"}
        class:active={tab === "builder"}
        onclick={() => (tab = "builder")}
      >
        {t("db.tab.builder")}
      </button>
    </div>
  </div>
  <div class="page-card page-fill">
    {#if tab === "databases"}
      <DatabaseTab />
    {:else}
      <DbBuilderTab />
    {/if}
  </div>
</div>