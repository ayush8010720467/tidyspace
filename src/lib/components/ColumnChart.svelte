<script module lang="ts">
  export interface Stack {
    key: string;
    label: string;
    color: string;
  }
</script>

<script lang="ts">
  import { niceTicks } from "$lib/ticks";
  import Tooltip from "./Tooltip.svelte";

  let {
    stacks,
    rows,
    format,
    height = 200,
  }: {
    stacks: Stack[];
    /** One column per row: its label and a value per stack key. */
    rows: { label: string; short: string; values: Record<string, number> }[];
    format: (v: number) => string;
    height?: number;
  } = $props();

  let width = $state(600);
  const PAD = { top: 10, right: 8, bottom: 22, left: 64 };
  const GAP = 2;
  let totals = $derived(rows.map((r) => stacks.reduce((s, k) => s + (r.values[k.key] ?? 0), 0)));
  let ticks = $derived(niceTicks(Math.max(1, ...totals)));
  let top = $derived(ticks[ticks.length - 1]);
  let innerW = $derived(Math.max(10, width - PAD.left - PAD.right));
  let innerH = $derived(height - PAD.top - PAD.bottom);
  let band = $derived(innerW / Math.max(1, rows.length));
  let barW = $derived(Math.min(24, Math.max(2, band * 0.7)));
  const y = (v: number) => PAD.top + innerH - (v / top) * innerH;
  // Label every k-th column so labels never collide.
  let every = $derived(Math.max(1, Math.ceil(rows.length / Math.max(1, Math.floor(innerW / 44)))));

  let hover = $state<{ i: number; cx: number; cy: number } | null>(null);
</script>

<!-- Stacked columns: <=24px wide, 2px surface gap between segments, rounded data end. -->
<div class="chart" bind:clientWidth={width}>
  <svg {width} {height} role="img" aria-label="Traffic per period; the table below has exact values">
    {#each ticks as t (t)}
      <line class="grid" x1={PAD.left} x2={PAD.left + innerW} y1={y(t)} y2={y(t)} />
      <text class="tick" x={PAD.left - 8} y={y(t) + 4} text-anchor="end">{format(t)}</text>
    {/each}
    {#each rows as r, i (r.label)}
      {@const cx = PAD.left + band * i + band / 2}
      {@const segs = stacks.map((k) => ({ k, v: r.values[k.key] ?? 0 })).filter((s) => s.v > 0)}
      {#each segs as s, j (s.k.key)}
        {@const below = segs.slice(0, j).reduce((a, b) => a + b.v, 0)}
        {@const y0 = y(below) - (j > 0 ? GAP : 0)}
        {@const y1 = y(below + s.v)}
        {#if y0 - y1 > 0.5}
          <path
            d={j === segs.length - 1 && y0 - y1 > 4
              ? `M${cx - barW / 2},${y0} V${y1 + 4} Q${cx - barW / 2},${y1} ${cx - barW / 2 + 4},${y1} H${cx + barW / 2 - 4} Q${cx + barW / 2},${y1} ${cx + barW / 2},${y1 + 4} V${y0} Z`
              : `M${cx - barW / 2},${y0} V${y1} H${cx + barW / 2} V${y0} Z`}
            fill={s.k.color}
            opacity={hover && hover.i !== i ? 0.55 : 1}
          />
        {/if}
      {/each}
      <rect class="hit" x={PAD.left + band * i} y={PAD.top} width={band} height={innerH} role="presentation"
        onpointermove={(e) => (hover = { i, cx: e.clientX, cy: e.clientY })} onpointerleave={() => (hover = null)} />
      {#if i % every === 0}
        <text class="tick" x={cx} y={height - 4} text-anchor="middle">{r.short}</text>
      {/if}
    {/each}
    <line class="base" x1={PAD.left} x2={PAD.left + innerW} y1={y(0)} y2={y(0)} />
  </svg>
  <ul class="legend">
    {#each stacks as s (s.key)}<li><span class="swatch" style:background={s.color}></span>{s.label}</li>{/each}
  </ul>
</div>

{#if hover}
  {@const r = rows[hover.i]}
  <Tooltip x={hover.cx} y={hover.cy}>
    <div>{r.label}</div>
    {#each stacks as s (s.key)}
      <div><span class="key" style:background={s.color}></span><strong>{format(r.values[s.key] ?? 0)}</strong> {s.label}</div>
    {/each}
  </Tooltip>
{/if}

<style>
  .chart {
    width: 100%;
  }
  svg {
    display: block;
  }
  .grid {
    stroke: var(--gridline);
  }
  .base {
    stroke: var(--baseline);
  }
  .hit {
    fill: transparent;
  }
  .tick {
    font-size: 11px;
    fill: var(--text-muted);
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
  .swatch {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 2px;
    vertical-align: middle;
    margin-right: 6px;
  }
</style>
