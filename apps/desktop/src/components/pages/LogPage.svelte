<script lang="ts">
  import LogTab from "../tools/LogTab.svelte";
  import { t } from "$lib/i18n/index.svelte";
</script>

<div class="page">
  <div class="page-header">
    <div class="page-heading">
      <h1 class="page-title">{t("nav.log")}</h1>
    </div>
  </div>
  <div class="page-card page-fill">
    <LogTab />
  </div>
</div>