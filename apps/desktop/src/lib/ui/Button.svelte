<script lang="ts">
  import type { Snippet } from "svelte";

  interface Props {
    variant?: "default" | "primary" | "ghost" | "danger";
    title?: string;
    disabled?: boolean;
    type?: "button" | "submit";
    onclick?: (event: MouseEvent) => void;
    children: Snippet;
  }

  let {
    variant = "default",
    title = "",
    disabled = false,
    type = "button",
    onclick,
    children,
  }: Props = $props();
</script>

<button class="btn {variant}" {title} {disabled} {type} {onclick}>
  {@render children()}
</button>