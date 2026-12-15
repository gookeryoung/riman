<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { app } from "$lib/stores/app.svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import Modal from "$lib/ui/Modal.svelte";

  import DatabaseTab from "./tools/DatabaseTab.svelte";
  import LogTab from "./tools/LogTab.svelte";
  import RuleEditorTab from "./tools/RuleEditorTab.svelte";

  type ToolTab = "rules" | "databases" | "log";

  interface Props {
    onclose: () => void;
  }

  let { onclose }: Props = $props();
  let tab = $state<ToolTab>("rules");

  const tabs: readonly { id: ToolTab; label: string; icon: "wrench" | "database" | "file-text" }[] = [
    { id: "rules", label: "tools.tab.rules", icon: "wrench" },
    { id: "databases", label: "tools.tab.databases", icon: "database" },
    { id: "log", label: "tools.tab.log", icon: "file-text" },
  ];
</script>

<Modal title={t("tools.title")} {onclose} wide>
  <div class="tools">
    <div class="tool-tabs" role="tablist" aria-label={t("tools.title")}>
      {#each tabs as item (item.id)}
        <button
          class="tool-tab"
          class:active={tab === item.id}
          role="tab"
          aria-selected={tab === item.id}
          onclick={() => (tab = item.id)}
        >
          <Icon name={item.icon} size={15} />
          <span>{t(item.label)}</span>
        </button>
      {/each}
      {#if app.demo}
        <span class="tool-demo">{t("tools.demo_hint")}</span>
      {/if}
    </div>

    <div class="tool-panel">
      {#if tab === "rules"}
        <RuleEditorTab />
      {:else if tab === "databases"}
        <DatabaseTab />
      {:else}
        <LogTab />
      {/if}
    </div>
  </div>
</Modal>