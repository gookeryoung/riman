<script lang="ts">
  import { onMount, type Snippet } from "svelte";

  import { t } from "$lib/i18n/index.svelte";
  import Icon from "./Icon.svelte";

  interface Props {
    title: string;
    description?: string;
    onclose: () => void;
    small?: boolean;
    wide?: boolean;
    width?: string;
    children: Snippet;
    footer?: Snippet;
  }

  let {
    title,
    description = "",
    onclose,
    small = false,
    wide = false,
    width = "",
    children,
    footer,
  }: Props = $props();

  let dialog = $state<HTMLDivElement | null>(null);
  let previousFocus: HTMLElement | null = null;
  const titleId = `modal-title-${Math.random().toString(36).slice(2, 9)}`;

  function onWindowKeydown(event: KeyboardEvent): void {
    if (event.key === "Escape") {
      event.preventDefault();
      onclose();
    }
  }

  onMount(() => {
    previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const target =
      dialog?.querySelector<HTMLElement>(
        "input:not([disabled]), textarea:not([disabled]), select:not([disabled])",
      ) ??
      dialog?.querySelector<HTMLElement>(".modal-foot .btn.primary") ??
      dialog?.querySelector<HTMLElement>("button");
    if (target) target.focus();
    else dialog?.focus();
    return () => previousFocus?.focus();
  });
</script>

<svelte:window onkeydown={onWindowKeydown} />

<div
  class="modal-overlay"
  role="presentation"
  onclick={(event) => {
    if (event.target === event.currentTarget) onclose();
  }}
>
  <div
    class="modal {small ? 'small' : ''} {wide ? 'wide' : ''}"
    style={width ? `--modal-width: ${width}` : undefined}
    bind:this={dialog}
    role="dialog"
    aria-modal="true"
    aria-labelledby={titleId}
    tabindex="-1"
  >
    <header class="modal-head">
      <div class="modal-heading">
        <h2 id={titleId}>{title}</h2>
        {#if description}
          <p>{description}</p>
        {/if}
      </div>
      <button
        class="modal-close"
        type="button"
        aria-label={t("action.close")}
        title={t("action.close")}
        onclick={onclose}
      >
        <Icon name="close" size={16} />
      </button>
    </header>
    <div class="modal-body">
      {@render children()}
    </div>
    {#if footer}
      <footer class="modal-foot">{@render footer()}</footer>
    {/if}
  </div>
</div>

<style>
  .modal-overlay {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: grid;
    place-items: center;
    padding: 20px;
    background: color-mix(in srgb, #000 45%, transparent);
  }

  .modal {
    display: flex;
    flex-direction: column;
    width: min(var(--modal-width, 560px), 100%);
    max-height: 86vh;
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: 12px;
    background: var(--elevated);
    box-shadow: var(--shadow);
  }

  .modal.small {
    --modal-width: 420px;
  }

  .modal.wide {
    --modal-width: 860px;
  }

  .modal:focus {
    outline: none;
  }

  .modal-head {
    flex-shrink: 0;
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 18px 18px 0;
  }

  .modal-heading {
    flex: 1 1 auto;
    min-width: 0;
  }

  .modal-heading h2 {
    margin: 0;
    font-size: 15px;
    font-weight: 650;
    line-height: 1.35;
    letter-spacing: -0.01em;
  }

  .modal-heading p {
    margin: 6px 0 0;
    color: var(--muted);
    font-size: 12px;
    line-height: 1.55;
  }

  .modal-close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: 0 0 auto;
    width: 28px;
    height: 28px;
    margin: -4px -4px 0 0;
    padding: 0;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--muted);
    transition:
      background 120ms ease,
      color 120ms ease;
  }

  .modal-close:hover {
    background: var(--hover);
    color: var(--text);
  }

  .modal-body {
    flex: 1 1 auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 14px 18px 16px;
    overflow-y: auto;
  }

  .modal-foot {
    flex-shrink: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    padding: 12px 18px 16px;
    border-top: 1px solid var(--border);
  }

  /* 对话框内共用控件样式：对齐 WSLMAN 的向导式弹窗（分段标签、字段、预览面板、提示条）。 */

  .modal-body :global(.dlg-tabs) {
    display: flex;
    gap: 4px;
    padding: 3px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: color-mix(in srgb, var(--bg) 60%, transparent);
  }

  .modal-body :global(.dlg-tab) {
    flex: 1 1 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    min-width: 0;
    padding: 7px 10px;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--muted);
    font-size: 12px;
    font-weight: 500;
    line-height: 1.3;
    cursor: pointer;
    transition:
      background 120ms ease,
      color 120ms ease;
  }

  .modal-body :global(.dlg-tab:hover) {
    color: var(--text);
  }

  .modal-body :global(.dlg-tab.active) {
    background: var(--panel);
    color: var(--text);
    font-weight: 600;
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 30%, transparent);
  }

  .modal-body :global(.dlg-tab:focus-visible) {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .modal-body :global(.dlg-tab .icon) {
    flex: 0 0 auto;
  }

  .modal-body :global(.dlg-hint) {
    margin: 0;
    color: var(--muted);
    font-size: 11.5px;
    line-height: 1.55;
  }

  .modal-body :global(.dlg-field) {
    display: flex;
    flex-direction: column;
    gap: 5px;
    min-width: 0;
    color: var(--muted);
    font-size: 11.5px;
  }

  .modal-body :global(.dlg-field > span) {
    line-height: 1.3;
  }

  .modal-body :global(.dlg-field-row) {
    display: flex;
    align-items: stretch;
    gap: 6px;
    min-width: 0;
  }

  .modal-body :global(.dlg-field-row > .dlg-input) {
    flex: 1 1 auto;
    min-width: 0;
  }

  .modal-body :global(.dlg-input),
  .modal-body :global(.dlg-textarea) {
    width: 100%;
    min-width: 0;
    border: 1px solid var(--border);
    border-radius: 8px;
    background-color: var(--bg);
    color: var(--text);
    font-size: 12px;
    transition:
      border-color 120ms ease,
      box-shadow 120ms ease;
  }

  .modal-body :global(.dlg-input) {
    height: 32px;
    padding: 0 10px;
  }

  .modal-body :global(.dlg-textarea) {
    min-height: 96px;
    padding: 8px 10px;
    line-height: 1.55;
    resize: vertical;
  }

  .modal-body :global(.dlg-input:hover:not(:disabled)),
  .modal-body :global(.dlg-textarea:hover:not(:disabled)) {
    border-color: color-mix(in srgb, var(--accent) 35%, var(--border));
  }

  .modal-body :global(.dlg-input:focus),
  .modal-body :global(.dlg-textarea:focus) {
    outline: none;
    border-color: var(--accent);
    box-shadow: 0 0 0 2px var(--accent-soft);
  }

  .modal-body :global(.dlg-input:disabled),
  .modal-body :global(.dlg-textarea:disabled) {
    opacity: 0.55;
    cursor: not-allowed;
  }

  .modal-body :global(.dlg-mono) {
    font-family: var(--mono);
    font-size: 11px;
  }

  .modal-body :global(.dlg-panel) {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--panel-2);
    font-size: 12px;
  }

  .modal-body :global(.dlg-panel-head) {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 12.5px;
    font-weight: 650;
    color: var(--text);
  }

  .modal-body :global(.dlg-result-head) {
    display: flex;
    align-items: center;
    gap: 7px;
  }

  .modal-body :global(.dlg-result-mark) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: 0 0 auto;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: var(--ok-soft);
    color: var(--ok);
  }

  .modal-body :global(.dlg-result-title) {
    font-size: 12.5px;
    font-weight: 650;
    color: var(--text);
  }

  .modal-body :global(.dlg-summary) {
    margin: 0;
    color: var(--text);
    line-height: 1.55;
    font-variant-numeric: tabular-nums;
  }

  .modal-body :global(.dlg-list) {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .modal-body :global(.dlg-list-label) {
    color: var(--muted);
    font-size: 11px;
  }

  .modal-body :global(.dlg-code) {
    display: block;
    max-height: 110px;
    overflow-y: auto;
    margin: 0;
    padding: 7px 9px;
    border: 1px solid var(--border-soft);
    border-radius: 7px;
    background: var(--bg);
    color: var(--text);
    font-family: var(--mono);
    font-size: 11px;
    line-height: 1.45;
    overflow-wrap: anywhere;
  }

  .modal-body :global(.dlg-note) {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    margin: 0;
    color: var(--muted);
    font-size: 11.5px;
    line-height: 1.5;
  }

  .modal-body :global(.dlg-notice) {
    display: flex;
    align-items: flex-start;
    gap: 7px;
    margin: 0;
    padding: 9px 11px;
    border: 1px solid var(--border-soft);
    border-radius: 8px;
    background: var(--panel-2);
    color: var(--text);
    font-size: 12px;
    line-height: 1.5;
  }

  .modal-body :global(.dlg-notice.warning) {
    border-color: color-mix(in srgb, var(--warning) 25%, transparent);
    background: var(--warning-soft);
    color: var(--warning);
  }

  .modal-body :global(.dlg-notice.info) {
    border-color: color-mix(in srgb, var(--accent) 22%, transparent);
    background: var(--accent-soft);
    color: var(--accent);
  }

  .modal-body :global(.dlg-notice.success) {
    border-color: color-mix(in srgb, var(--ok) 25%, transparent);
    background: var(--ok-soft);
    color: var(--ok);
  }

  .modal-body :global(.dlg-error) {
    display: flex;
    align-items: flex-start;
    gap: 7px;
    margin: 0;
    padding: 9px 11px;
    border: 1px solid color-mix(in srgb, var(--danger) 35%, var(--border));
    border-radius: 9px;
    background: color-mix(in srgb, var(--danger) 8%, transparent);
    color: var(--danger);
    font-size: 12px;
    line-height: 1.5;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .modal-body :global(.dlg-notice .icon),
  .modal-body :global(.dlg-error .icon),
  .modal-body :global(.dlg-note .icon) {
    flex: 0 0 auto;
    margin-top: 1px;
  }

  .modal-body :global(.dlg-row) {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .modal-body :global(.dlg-actions) {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
  }

  @media (max-width: 900px) {
    .modal-overlay {
      padding: 12px;
    }

    .modal {
      max-height: 92vh;
    }
  }
</style>