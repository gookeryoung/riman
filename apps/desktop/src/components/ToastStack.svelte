<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { toasts } from "$lib/stores/toast.svelte";
</script>

<div class="toast-stack" aria-live="polite" aria-atomic="false">
  {#each toasts.items as toast (toast.id)}
    <div class="toast {toast.kind}" role="status">
      <span>{toast.message}</span>
      <button
        class="icon-btn"
        style:width="18px"
        style:height="18px"
        aria-label={t("action.close")}
        onclick={() => toasts.dismiss(toast.id)}
      >
        ×
      </button>
    </div>
  {/each}
</div>