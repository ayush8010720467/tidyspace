<script lang="ts">
  import type { SensorSession } from "$lib/api";
  import { formatAgo } from "$lib/format";
  import Tooltip from "./Tooltip.svelte";

  let { sessions, from, to }: { sessions: SensorSession[]; from: number; to: number } = $props();

  // One lane per app and sensor; bars where it was on.
  let lanes = $derived.by(() => {
    const map = new Map<string, { label: string; sensor: string; exact: boolean; items: SensorSession[] }>();
    for (const s of sessions) {
      const k = `${s.appKey}|${s.sensor}`;
      if (!map.has(k)) map.set(k, { label: s.appName, sensor: s.sensor, exact: s.exact, items: [] });
      map.get(k)!.items.push(s);
    }
    return [...map.values()].sort((a, b) => a.label.localeCompare(b.label) || a.sensor.localeCompare(b.sensor));
  });

  const now = () => Date.now() / 1000;
  const pct = (t: number) => ((Math.min(Math.max(t, from), to) - from) / (to - from)) * 100;
  const span = (s: SensorSession) => `${new Date(s.startedAt * 1000).toLocaleString([], { weekday: "short", hour: "numeric", minute: "2-digit" })} – ${s.endedAt ? new Date(s.endedAt * 1000).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }) : "now"}`;
  const minutes = (s: SensorSession) => Math.max(1, Math.round(((s.endedAt ?? now()) - s.startedAt) / 60));
  let ticks = $derived(Array.from({ length: 5 }, (_, i) => from + ((to - from) * i) / 4));
  let hover = $state<{ s: SensorSession; x: number; y: number } | null>(null);
</script>

{#if lanes.length === 0}
  <p class="muted">No camera or microphone use recorded in this period.</p>
{:else}
  <div class="timeline">
    {#each lanes as lane (lane.label + lane.sensor)}
      <div class="lane">
        <span class="label">
          {lane.label}<span class="muted-inline">&nbsp;· {lane.sensor === "camera" ? "Camera" : "Microphone"}{lane.sensor === "camera" && !lane.exact ? " (likely)" : ""}</span>
        </span>
        <span class="track">
          {#each lane.items as s (s.startedAt)}
            <span
              class="bar {lane.sensor}"
              style:left="{pct(s.startedAt)}%"
              style:width="max(3px, {pct(s.endedAt ?? now()) - pct(s.startedAt)}%)"
              onpointermove={(e) => (hover = { s, x: e.clientX, y: e.clientY })}
              onpointerleave={() => (hover = null)}
              role="presentation"
            ></span>
          {/each}
        </span>
      </div>
    {/each}
    <div class="axis">
      <span></span>
      <span class="ticks">
        {#each ticks as t, i (i)}<span style:left="{(i / 4) * 100}%">{i === 4 ? "now" : formatAgo(t)}</span>{/each}
      </span>
    </div>
    <ul class="legend">
      <li><span class="swatch camera"></span>Camera</li>
      <li><span class="swatch microphone"></span>Microphone</li>
    </ul>
  </div>
{/if}

{#if hover}
  <Tooltip x={hover.x} y={hover.y}>
    <strong>{minutes(hover.s)} min</strong>
    <div>{hover.s.appName} · {hover.s.sensor === "camera" ? "Camera" : "Microphone"}{hover.s.exact ? "" : " (likely app)"}</div>
    <div>{span(hover.s)}</div>
  </Tooltip>
{/if}

<style>
  .timeline {
    display: grid;
    gap: 6px;
    font-size: 12px;
  }
  .lane,
  .axis {
    display: grid;
    grid-template-columns: 200px 1fr;
    gap: 12px;
    align-items: center;
  }
  .label {
    color: var(--text-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .muted-inline {
    color: var(--text-muted);
  }
  .track {
    position: relative;
    height: 14px;
    background: var(--gridline);
    border-radius: 3px;
  }
  .bar {
    position: absolute;
    top: 0;
    bottom: 0;
    border-radius: 3px;
  }
  .camera {
    background: var(--series-1);
  }
  .microphone {
    background: var(--series-2);
  }
  .ticks {
    position: relative;
    height: 14px;
    color: var(--text-muted);
    font-size: 11px;
  }
  .ticks span {
    position: absolute;
    transform: translateX(-50%);
    white-space: nowrap;
  }
  .ticks span:first-child {
    transform: none;
  }
  .ticks span:last-child {
    transform: translateX(-100%);
  }
  .legend {
    list-style: none;
    display: flex;
    gap: 16px;
    margin: 4px 0 0 212px;
    padding: 0;
    color: var(--text-secondary);
  }
  .swatch {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 2px;
    margin-right: 6px;
    vertical-align: middle;
  }
  .muted {
    color: var(--text-muted);
    font-size: 13px;
  }
</style>
