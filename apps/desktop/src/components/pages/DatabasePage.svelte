<script lang="ts">
  import DatabaseTab from "../tools/DatabaseTab.svelte";
  import { t } from "$lib/i18n/index.svelte";
</script>

<div class="page">
  <div class="page-header">
    <div class="page-heading">
      <h1 class="page-title">{t("nav.databases")}</h1>
      <p class="page-sub">{t("db.intro")}</p>
    </div>
  </div>
  <div class="page-card page-fill">
    <DatabaseTab />
  </div>
</div>