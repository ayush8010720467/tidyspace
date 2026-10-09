<script lang="ts">
  import type { Result } from "$lib/hw.svelte";

  let { result }: { result: Result | undefined } = $props();
</script>

<!-- Status colors always come with an icon and a word. -->
{#if result?.outcome === "pass"}
  <span class="status pass"><span class="icon" aria-hidden="true">✓</span>Working</span>
{:else if result?.outcome === "issue"}
  <span class="status issue"><span class="icon" aria-hidden="true">!</span>Check this</span>
{:else}
  <span class="status idle">Not checked</span>
{/if}

<style>
  .status {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--text-secondary);
    white-space: nowrap;
  }
  .icon {
    display: inline-grid;
    place-items: center;
    width: 15px;
    height: 15px;
    border-radius: 50%;
    font-size: 9px;
    font-weight: 700;
  }
  .pass .icon {
    background: var(--status-good);
    color: #fff;
  }
  .issue .icon {
    background: var(--status-warning);
    color: #0b0b0b;
  }
  .idle {
    color: var(--text-muted);
  }
</style>
