<script lang="ts">
  import type { Snippet } from "svelte";

  let { x, y, children }: { x: number; y: number; children: Snippet } = $props();

  let el = $state<HTMLDivElement>();
  // Flip to the other side of the pointer near the window edge.
  let left = $derived(el && x + 16 + el.offsetWidth > window.innerWidth ? x - 16 - el.offsetWidth : x + 16);
  let top = $derived(el && y + 16 + el.offsetHeight > window.innerHeight ? y - 16 - el.offsetHeight : y + 16);
</script>

<div class="tooltip" bind:this={el} style:left="{left ?? x + 16}px" style:top="{top ?? y + 16}px" role="tooltip">
  {@render children()}
</div>

<style>
  .tooltip {
    position: fixed;
    z-index: 10;
    pointer-events: none;
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 8px;
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.12);
    padding: 8px 10px;
    font-size: 12px;
    line-height: 1.45;
    color: var(--text-secondary);
    max-width: 320px;
  }
  .tooltip :global(strong) {
    color: var(--text-primary);
    font-size: 14px;
    font-weight: 600;
  }
  .tooltip :global(.key) {
    display: inline-block;
    width: 12px;
    height: 2px;
    border-radius: 1px;
    vertical-align: middle;
    margin-right: 6px;
  }
</style>
