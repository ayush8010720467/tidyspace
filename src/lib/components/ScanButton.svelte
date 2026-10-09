<script lang="ts">
  import { scan } from "$lib/scan.svelte";
</script>

{#if scan.running}
  <button class="btn" onclick={() => scan.cancel()}>Stop scan</button>
{:else}
  <button class="btn primary" onclick={() => scan.start()}>{scan.summary ? "Rescan" : "Scan my Mac"}</button>
{/if}

<style>
  .btn {
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-primary);
    border-radius: 7px;
    padding: 6px 14px;
  }
  .btn.primary {
    background: var(--accent);
    border-color: transparent;
    color: var(--accent-ink);
    font-weight: 600;
  }
  .btn:hover {
    filter: brightness(1.06);
  }
</style>
