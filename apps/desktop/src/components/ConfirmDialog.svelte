<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import Modal from "$lib/ui/Modal.svelte";

  interface Props {
    title: string;
    message: string;
    confirmLabel: string;
    danger?: boolean;
    onconfirm: () => void;
    oncancel: () => void;
  }

  let { title, message, confirmLabel, danger = false, onconfirm, oncancel }: Props = $props();
</script>

{#snippet footer()}
  <button class="btn ghost" type="button" onclick={oncancel}>{t("action.cancel")}</button>
  <button class="btn {danger ? 'danger' : 'primary'}" type="button" onclick={onconfirm}>
    {confirmLabel}
  </button>
{/snippet}

<Modal {title} onclose={oncancel} small footer={footer}>
  <p class="confirm-text">{message}</p>
</Modal>

<style>
  .confirm-text {
    margin: 0;
    color: var(--text);
    font-size: 12.5px;
    line-height: 1.65;
  }
</style>