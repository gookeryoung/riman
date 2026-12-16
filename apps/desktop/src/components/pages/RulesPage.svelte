<script lang="ts">
  import RuleEditorTab from "../tools/RuleEditorTab.svelte";
  import { t } from "$lib/i18n/index.svelte";
</script>

<div class="page">
  <div class="page-header">
    <div class="page-heading">
      <h1 class="page-title">{t("nav.rules")}</h1>
    </div>
  </div>
  <div class="page-card page-fill">
    <RuleEditorTab />
  </div>
</div>