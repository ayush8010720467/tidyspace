<script lang="ts">
  import type { Snippet } from "svelte";
  import { hw, type CheckId } from "$lib/hw.svelte";
  import Status from "./Status.svelte";

  let { id, title, subtitle = "", children }: { id: CheckId; title: string; subtitle?: string; children: Snippet } = $props();
</script>

<section class="card" id="check-{id}">
  <header>
    <div>
      <h2>{title}</h2>
      {#if subtitle}<p class="sub">{subtitle}</p>{/if}
    </div>
    <Status result={hw.results[id]} />
  </header>
  {@render children()}
  {#if hw.results[id]?.note}
    <p class="note">{hw.results[id]?.note}</p>
  {/if}
</section>

<style>
  .card {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 16px 20px;
    display: grid;
    gap: 12px;
    align-content: start;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 12px;
  }
  h2 {
    font-size: 14px;
    margin: 0;
  }
  .sub {
    margin: 2px 0 0;
    font-size: 12px;
    color: var(--text-muted);
  }
  .note {
    margin: 0;
    font-size: 12px;
    color: var(--text-secondary);
  }
  :global(.hw-btn) {
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-primary);
    border-radius: 7px;
    padding: 5px 12px;
    font-size: 13px;
  }
  :global(.hw-btn.primary) {
    background: var(--accent);
    color: var(--accent-ink);
    border-color: transparent;
    font-weight: 600;
  }
  :global(.hw-btn:disabled) {
    opacity: 0.45;
  }
  :global(.hw-row) {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    align-items: center;
  }
  :global(.hw-facts) {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 16px;
    margin: 0;
    font-size: 13px;
  }
  :global(.hw-facts dt) {
    color: var(--text-muted);
  }
  :global(.hw-facts dd) {
    margin: 0;
    font-variant-numeric: tabular-nums;
  }
  :global(.hw-ask) {
    font-size: 13px;
    color: var(--text-secondary);
  }
</style>
