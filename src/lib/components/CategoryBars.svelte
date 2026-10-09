<script module lang="ts">
  export interface BarRow {
    key: string;
    label: string;
    bytes: number;
    files: number;
    color: string;
  }
</script>

<script lang="ts">
  import Tooltip from "./Tooltip.svelte";
  import { formatBytes, formatCount } from "$lib/format";


  let { rows }: { rows: BarRow[] } = $props();

  // Ranking many categories → horizontal bars, largest first, value at the tip.
  let sorted = $derived([...rows].filter((r) => r.bytes > 0).sort((a, b) => b.bytes - a.bytes));
  let max = $derived(sorted[0]?.bytes ?? 1);
  let hover = $state<{ row: BarRow; x: number; y: number } | null>(null);
</script>

<div class="bars">
  {#each sorted as row (row.key)}
    <div
      class="row"
      onpointermove={(e) => (hover = { row, x: e.clientX, y: e.clientY })}
      onpointerleave={() => (hover = null)}
      role="presentation"
    >
      <span class="label">{row.label}</span>
      <span class="track">
        <span class="fill" style:width="{(row.bytes / max) * 100}%" style:background={row.color}></span>
        <span class="val">{formatBytes(row.bytes)}</span>
      </span>
    </div>
  {/each}
</div>

{#if hover}
  <Tooltip x={hover.x} y={hover.y}>
    <strong>{formatBytes(hover.row.bytes)}</strong>
    <div><span class="key" style:background={hover.row.color}></span>{hover.row.label}</div>
    <div>{formatCount(hover.row.files)} files</div>
  </Tooltip>
{/if}

<style>
  .bars {
    display: grid;
    gap: 6px;
  }
  .row {
    display: grid;
    grid-template-columns: 190px 1fr;
    align-items: center;
    gap: 12px;
    padding: 2px 0;
  }
  .label {
    color: var(--text-secondary);
    font-size: 13px;
    text-align: right;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .track {
    display: flex;
    align-items: center;
    gap: 8px;
    border-left: 1px solid var(--baseline);
    height: 20px;
  }
  .fill {
    height: 16px;
    min-width: 2px;
    border-radius: 0 4px 4px 0;
    transition: filter 0.12s;
  }
  .row:hover .fill {
    filter: brightness(1.12);
  }
  .val {
    color: var(--text-primary);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
</style>
