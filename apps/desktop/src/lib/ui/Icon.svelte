<script lang="ts">
  export type IconName =
    | "refresh"
    | "settings"
    | "filter"
    | "search"
    | "close"
    | "chevron-down"
    | "chevron-up"
    | "chevron-left"
    | "chevron-right"
    | "warning"
    | "error"
    | "check"
    | "external"
    | "folder"
    | "tag"
    | "drag"
    | "sort"
    | "eye"
    | "copy"
    | "info";

  interface Props {
    name: IconName;
    size?: number;
    class?: string;
  }

  let { name, size = 16, class: className = "" }: Props = $props();
</script>

<svg
  class="icon {className}"
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.8"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  {#if name === "refresh"}
    <path d="M20 11a8 8 0 1 0 .3 3.6" />
    <path d="M20 4v7h-7" />
  {:else if name === "settings"}
    <path d="M4 7h9M17 7h3M4 17h3M11 17h9" />
    <circle cx="15" cy="7" r="2" />
    <circle cx="9" cy="17" r="2" />
  {:else if name === "filter"}
    <path d="M3 5h18l-7 8.2V19l-4 2v-7.8z" />
  {:else if name === "search"}
    <circle cx="11" cy="11" r="7" />
    <path d="m20 20-3.6-3.6" />
  {:else if name === "close"}
    <path d="M6 6l12 12M18 6 6 18" />
  {:else if name === "chevron-down"}
    <path d="m6 9 6 6 6-6" />
  {:else if name === "chevron-up"}
    <path d="m6 15 6-6 6 6" />
  {:else if name === "chevron-left"}
    <path d="m15 6-6 6 6 6" />
  {:else if name === "chevron-right"}
    <path d="m9 6 6 6-6 6" />
  {:else if name === "warning"}
    <path d="M12 3 2.7 20h18.6z" />
    <path d="M12 9v5" />
    <path d="M12 17.2v.1" />
  {:else if name === "error"}
    <circle cx="12" cy="12" r="9" />
    <path d="M12 7v6" />
    <path d="M12 17.2v.1" />
  {:else if name === "check"}
    <path d="m5 12.5 4.5 4.5L20 7" />
  {:else if name === "external"}
    <path d="M14 4h6v6" />
    <path d="M20 4 10 14" />
    <path d="M19 14v5a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5" />
  {:else if name === "folder"}
    <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
  {:else if name === "tag"}
    <path d="M20 12 12 20 3 11V4h7z" />
    <circle cx="7.5" cy="7.5" r="1.2" />
  {:else if name === "drag"}
    <circle cx="9" cy="6" r="1.2" fill="currentColor" />
    <circle cx="15" cy="6" r="1.2" fill="currentColor" />
    <circle cx="9" cy="12" r="1.2" fill="currentColor" />
    <circle cx="15" cy="12" r="1.2" fill="currentColor" />
    <circle cx="9" cy="18" r="1.2" fill="currentColor" />
    <circle cx="15" cy="18" r="1.2" fill="currentColor" />
  {:else if name === "sort"}
    <path d="M8 5v14" />
    <path d="m4 15 4 4 4-4" />
    <path d="M16 19V5" />
    <path d="m12 9 4-4 4 4" />
  {:else if name === "eye"}
    <path d="M2 12s3.6-6 10-6 10 6 10 6-3.6 6-10 6S2 12 2 12z" />
    <circle cx="12" cy="12" r="2.6" />
  {:else if name === "copy"}
    <rect x="9" y="9" width="11" height="11" rx="2" />
    <path d="M5 15V5a1 1 0 0 1 1-1h10" />
  {:else}
    <circle cx="12" cy="12" r="9" />
    <path d="M12 11v5" />
    <path d="M12 8v.1" />
  {/if}
</svg>