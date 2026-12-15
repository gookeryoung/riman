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
  <button class="btn" onclick={oncancel}>{t("action.cancel")}</button>
  <button class="btn {danger ? 'danger' : 'primary'}" onclick={onconfirm}>{confirmLabel}</button>
{/snippet}

<Modal {title} onclose={oncancel} small footer={footer}>
  <p>{message}</p>
</Modal>