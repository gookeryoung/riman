<script lang="ts">
  import type { Snippet } from "svelte";

  import { t } from "$lib/i18n/index.svelte";
  import Icon from "./Icon.svelte";

  interface Props {
    title: string;
    onclose: () => void;
    small?: boolean;
    wide?: boolean;
    children: Snippet;
    footer?: Snippet;
  }

  let { title, onclose, small = false, wide = false, children, footer }: Props = $props();

  let overlay: HTMLDivElement | null = $state(null);

  function onWindowClick(event: MouseEvent): void {
    if (event.target === overlay) onclose();
  }

  function onWindowKeydown(event: KeyboardEvent): void {
    if (event.key === "Escape") {
      event.preventDefault();
      onclose();
    }
  }
</script>

<svelte:window onclick={onWindowClick} onkeydown={onWindowKeydown} />

<div class="overlay" bind:this={overlay}>
  <div
    class="dialog {small ? 'small' : ''} {wide ? 'wide' : ''}"
    role="dialog"
    aria-modal="true"
    aria-label={title}
  >
    <div class="dialog-head">
      <div class="dialog-title">{title}</div>
      <button class="icon-btn" aria-label={t("action.close")} title={t("action.close")} onclick={onclose}>
        <Icon name="close" size={16} />
      </button>
    </div>
    <div class="dialog-body">
      {@render children()}
    </div>
    {#if footer}
      <div class="dialog-foot">{@render footer()}</div>
    {/if}
  </div>
</div>