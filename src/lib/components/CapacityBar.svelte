<script module lang="ts">
  export interface Segment {
    key: string;
    label: string;
    bytes: number;
    color: string;
  }
</script>

<script lang="ts">
  import Tooltip from "./Tooltip.svelte";
  import { formatBytes } from "$lib/format";


  let { segments, total }: { segments: Segment[]; total: number } = $props();

  let hover = $state<{ seg: Segment; x: number; y: number } | null>(null);
  let visible = $derived(segments.filter((s) => s.bytes > 0));
</script>

<!-- Part-to-whole: one stacked bar, 2px surface gaps between segments, legend always present. -->
<div class="bar" role="img" aria-label="Disk usage by category">
  {#each visible as seg (seg.key)}
    <div
      class="seg"
      style:flex-grow={seg.bytes}
      style:background={seg.color}
      onpointermove={(e) => (hover = { seg, x: e.clientX, y: e.clientY })}
      onpointerleave={() => (hover = null)}
      role="presentation"
    ></div>
  {/each}
</div>

<ul class="legend">
  {#each visible as seg (seg.key)}
    <li>
      <span class="swatch" style:background={seg.color}></span>
      <span class="name">{seg.label}</span>
      <span class="val">{formatBytes(seg.bytes)}</span>
    </li>
  {/each}
</ul>

{#if hover}
  <Tooltip x={hover.x} y={hover.y}>
    <strong>{formatBytes(hover.seg.bytes)}</strong>
    <div><span class="key" style:background={hover.seg.color}></span>{hover.seg.label}</div>
    <div>{((hover.seg.bytes / total) * 100).toFixed(1)}% of disk</div>
  </Tooltip>
{/if}

<style>
  .bar {
    display: flex;
    gap: 2px;
    height: 24px;
    background: var(--surface-1);
  }
  .seg {
    flex-basis: 0;
    min-width: 3px;
    transition: filter 0.12s;
  }
  .seg:first-child {
    border-radius: 4px 0 0 4px;
  }
  .seg:last-child {
    border-radius: 0 4px 4px 0;
  }
  .seg:hover {
    filter: brightness(1.12);
  }
  .legend {
    list-style: none;
    margin: 14px 0 0;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 6px 24px;
    font-size: 13px;
  }
  .legend li {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .swatch {
    width: 10px;
    height: 10px;
    border-radius: 2px;
    flex: none;
  }
  .name {
    color: var(--text-secondary);
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .val {
    color: var(--text-primary);
    font-variant-numeric: tabular-nums;
  }
</style>
