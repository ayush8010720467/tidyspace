<script lang="ts">
  import type { SensorSession } from "$lib/api";
  import Tooltip from "./Tooltip.svelte";

  let { sessions, days = 7 }: { sessions: SensorSession[]; days?: number } = $props();

  // Minutes of camera or microphone use per (day, hour), local time.
  let grid = $derived.by(() => {
    const start = new Date();
    start.setHours(0, 0, 0, 0);
    start.setDate(start.getDate() - (days - 1));
    const t0 = start.getTime() / 1000;
    const cells = Array.from({ length: days }, () => new Array(24).fill(0));
    const now = Date.now() / 1000;
    for (const s of sessions) {
      let a = Math.max(s.startedAt, t0);
      const b = Math.min(s.endedAt ?? now, t0 + days * 86_400);
      while (a < b) {
        const d = new Date(a * 1000);
        const day = Math.floor((new Date(d).setHours(0, 0, 0, 0) / 1000 - t0) / 86_400);
        const hourEnd = new Date(d).setMinutes(60, 0, 0) / 1000;
        const until = Math.min(b, hourEnd);
        if (day >= 0 && day < days) cells[day][d.getHours()] += (until - a) / 60;
        a = until;
      }
    }
    return { t0, cells };
  });

  // Sequential, one hue: empty is the surface step; 5 steps up to a full hour.
  const STEPS = [1, 5, 15, 30, 45];
  const color = (m: number) => (m <= 0 ? "var(--gridline)" : `var(--seq-${STEPS.filter((s) => m >= s).length || 1})`);
  const dayLabel = (i: number) => new Date((grid.t0 + i * 86_400) * 1000).toLocaleDateString([], { weekday: "short", day: "numeric" });
  let hover = $state<{ d: number; h: number; x: number; y: number } | null>(null);
</script>

<div class="heatmap" role="img" aria-label="Minutes of camera and microphone use by day and hour">
  <div class="hours">
    <span></span>
    {#each Array.from({ length: 24 }, (_, h) => h) as h (h)}<span>{h % 6 === 0 ? `${h}` : ""}</span>{/each}
  </div>
  {#each grid.cells as row, d (d)}
    <div class="row">
      <span class="day">{dayLabel(d)}</span>
      {#each row as m, h (h)}
        <span
          class="cell"
          style:background={color(m)}
          onpointermove={(e) => (hover = { d, h, x: e.clientX, y: e.clientY })}
          onpointerleave={() => (hover = null)}
          role="presentation"
        ></span>
      {/each}
    </div>
  {/each}
  <div class="legend">
    <span>Less</span>
    {#each [0, 1, 5, 15, 30, 45] as m (m)}<span class="cell" style:background={color(m)}></span>{/each}
    <span>More (minutes per hour)</span>
  </div>
</div>

{#if hover}
  <Tooltip x={hover.x} y={hover.y}>
    <strong>{Math.round(grid.cells[hover.d][hover.h])} min</strong>
    <div>{dayLabel(hover.d)}, {hover.h}:00–{hover.h + 1}:00</div>
  </Tooltip>
{/if}

<style>
  .heatmap {
    display: grid;
    gap: 3px;
    font-size: 11px;
    color: var(--text-muted);
  }
  .hours,
  .row {
    display: grid;
    grid-template-columns: 64px repeat(24, 1fr);
    gap: 3px;
    align-items: center;
  }
  .day {
    white-space: nowrap;
  }
  .cell {
    display: block;
    height: 16px;
    border-radius: 3px;
  }
  .legend {
    display: flex;
    align-items: center;
    gap: 4px;
    margin-top: 6px;
    padding-left: 67px;
  }
  .legend .cell {
    width: 16px;
  }
</style>
