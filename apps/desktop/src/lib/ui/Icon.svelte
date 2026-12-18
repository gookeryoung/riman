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
    | "info"
    | "wrench"
    | "database"
    | "file-text"
    | "plus"
    | "trash"
    | "download"
    | "upload"
    | "layers"
    | "sun"
    | "moon"
    | "play"
    | "archive"
    | "undo"
    | "redo"
    | "bookmark"
    | "link"
    | "history";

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
  {:else if name === "wrench"}
    <path d="M14.7 6.3a4 4 0 0 0-5.4 5.4L3 18v3h3l6.3-6.3a4 4 0 0 0 5.4-5.4l-2.4 2.4-2.9-2.9z" />
  {:else if name === "database"}
    <ellipse cx="12" cy="5.5" rx="8" ry="3" />
    <path d="M4 5.5v6c0 1.7 3.6 3 8 3s8-1.3 8-3v-6" />
    <path d="M4 11.5v6c0 1.7 3.6 3 8 3s8-1.3 8-3v-6" />
  {:else if name === "file-text"}
    <path d="M6 3h8l4 4v14H6z" />
    <path d="M14 3v4h4" />
    <path d="M9 12h6M9 16h6" />
  {:else if name === "plus"}
    <path d="M12 5v14M5 12h14" />
  {:else if name === "trash"}
    <path d="M4 7h16M9 7V4h6v3M6 7l1 14h10l1-14" />
    <path d="M10 11v6M14 11v6" />
  {:else if name === "download"}
    <path d="M12 4v11" />
    <path d="m7 10 5 5 5-5" />
    <path d="M4 19h16" />
  {:else if name === "upload"}
    <path d="M12 16V5" />
    <path d="m7 10 5-5 5 5" />
    <path d="M4 19h16" />
  {:else if name === "layers"}
    <path d="M12 3 3 7.5 12 12l9-4.5z" />
    <path d="m3 12 9 4.5 9-4.5" />
    <path d="m3 16.5 9 4.5 9-4.5" />
  {:else if name === "sun"}
    <circle cx="12" cy="12" r="4" />
    <path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" />
  {:else if name === "moon"}
    <path d="M20 14.5A8.5 8.5 0 0 1 9.5 4a8.5 8.5 0 1 0 10.5 10.5z" />
  {:else if name === "play"}
    <path d="M7 5v14l12-7z" />
  {:else if name === "archive"}
    <rect x="3" y="4" width="18" height="5" rx="1" />
    <path d="M5 9v9a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V9" />
    <path d="M10 13h4" />
  {:else if name === "undo"}
    <path d="M9 14 4 9l5-5" />
    <path d="M4 9h10a6 6 0 0 1 0 12h-3" />
  {:else if name === "redo"}
    <path d="m15 14 5-5-5-5" />
    <path d="M20 9H10a6 6 0 0 0 0 12h3" />
  {:else if name === "bookmark"}
    <path d="M6 3h12v18l-6-4-6 4z" />
  {:else if name === "link"}
    <path d="M10 13.5a4.5 4.5 0 0 0 6.4 0l2-2a4.5 4.5 0 0 0-6.4-6.4l-1 1" />
    <path d="M14 10.5a4.5 4.5 0 0 0-6.4 0l-2 2a4.5 4.5 0 0 0 6.4 6.4l1-1" />
  {:else if name === "history"}
    <path d="M3 12a9 9 0 1 0 3-6.7L3 8" />
    <path d="M3 4v4h4" />
    <path d="M12 7v5l3 2" />
  {:else}
    <circle cx="12" cy="12" r="9" />
    <path d="M12 11v5" />
    <path d="M12 8v.1" />
  {/if}
</svg>