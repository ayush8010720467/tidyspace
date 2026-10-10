<script module lang="ts">
  export interface Series {
    key: string;
    label: string;
    color: string;
    values: number[];
  }
</script>

<script lang="ts">
  import { niceTicks } from "$lib/ticks";
  import Tooltip from "./Tooltip.svelte";

  let {
    series,
    labels,
    format,
    height = 180,
  }: { series: Series[]; labels: string[]; format: (v: number) => string; height?: number } = $props();

  let width = $state(600);
  const PAD = { top: 10, right: 72, bottom: 22, left: 64 };
  let n = $derived(labels.length);
  let max = $derived(Math.max(1, ...series.flatMap((s) => s.values)));
  let ticks = $derived(niceTicks(max));
  let top = $derived(ticks[ticks.length - 1]);
  let innerW = $derived(Math.max(10, width - PAD.left - PAD.right));
  let innerH = $derived(height - PAD.top - PAD.bottom);
  const x = (i: number) => PAD.left + (n <= 1 ? 0 : (i / (n - 1)) * innerW);
  const y = (v: number) => PAD.top + innerH - (v / top) * innerH;
  const path = (vals: number[]) => vals.map((v, i) => `${i ? "L" : "M"}${x(i).toFixed(1)},${y(v).toFixed(1)}`).join("");

  let hover = $state<{ i: number; cx: number; cy: number } | null>(null);
  function move(e: PointerEvent) {
    const r = (e.currentTarget as SVGElement).getBoundingClientRect();
    const i = Math.round(((e.clientX - r.left - PAD.left) / innerW) * (n - 1));
    hover = i >= 0 && i < n ? { i, cx: e.clientX, cy: e.clientY } : null;
  }
</script>

<!-- Trend over time: 2px lines, recessive grid, crosshair snaps to the nearest sample. -->
<div class="chart" bind:clientWidth={width}>
  <svg {width} {height} role="img" aria-label={series.map((s) => `${s.label}: ${format(s.values[s.values.length - 1] ?? 0)}`).join(", ")}
    onpointermove={move} onpointerleave={() => (hover = null)}>
    {#each ticks as t (t)}
      <line class="grid" x1={PAD.left} x2={PAD.left + innerW} y1={y(t)} y2={y(t)} />
      <text class="tick" x={PAD.left - 8} y={y(t) + 4} text-anchor="end">{format(t)}</text>
    {/each}
    {#if n > 1}
      <text class="tick" x={PAD.left} y={height - 4}>{labels[0]}</text>
      <text class="tick" x={PAD.left + innerW} y={height - 4} text-anchor="end">{labels[n - 1]}</text>
    {/if}
    {#each series as s (s.key)}
      <path d={path(s.values)} fill="none" stroke={s.color} stroke-width="2" stroke-linejoin="round" stroke-linecap="round" />
      {@const last = s.values[s.values.length - 1] ?? 0}
      <circle cx={x(n - 1)} cy={y(last)} r="4" fill={s.color} stroke="var(--surface-1)" stroke-width="2" />
      <text class="end" x={x(n - 1) + 8} y={y(last) + 4}>{format(last)}</text>
    {/each}
    {#if hover}
      <line class="cross" x1={x(hover.i)} x2={x(hover.i)} y1={PAD.top} y2={PAD.top + innerH} />
    {/if}
  </svg>
  <ul class="legend">
    {#each series as s (s.key)}<li><span class="key" style:background={s.color}></span>{s.label}</li>{/each}
  </ul>
</div>

{#if hover}
  <Tooltip x={hover.cx} y={hover.cy}>
    <div>{labels[hover.i]}</div>
    {#each series as s (s.key)}
      <div><span class="key" style:background={s.color}></span><strong>{format(s.values[hover.i] ?? 0)}</strong> {s.label}</div>
    {/each}
  </Tooltip>
{/if}

<style>
  .chart {
    width: 100%;
  }
  svg {
    display: block;
    overflow: visible;
  }
  .grid {
    stroke: var(--gridline);
    stroke-width: 1;
  }
  .cross {
    stroke: var(--baseline);
    stroke-width: 1;
  }
  .tick {
    font-size: 11px;
    fill: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }
  .end {
    font-size: 11px;
    fill: var(--text-secondary);
    font-variant-numeric: tabular-nums;
  }
  .legend {
    list-style: none;
    display: flex;
    gap: 16px;
    margin: 6px 0 0;
    padding: 0 0 0 64px;
    font-size: 12px;
    color: var(--text-secondary);
  }
  .key {
    display: inline-block;
    width: 12px;
    height: 2px;
    border-radius: 1px;
    vertical-align: middle;
    margin-right: 6px;
  }
</style>
