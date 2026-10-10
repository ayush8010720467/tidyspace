<script lang="ts">
  import { onMount } from "svelte";
  import { devicesOverview, type DeviceEvent, type DeviceKind, type DeviceRow } from "$lib/api";
  import { formatAgo } from "$lib/format";
  import Skeleton from "$lib/components/Skeleton.svelte";
  import Tooltip from "$lib/components/Tooltip.svelte";

  const KINDS: { id: DeviceKind; label: string }[] = [
    { id: "usb", label: "USB" },
    { id: "bluetooth", label: "Bluetooth" },
    { id: "display", label: "Displays" },
    { id: "storage", label: "Drives & shares" },
    { id: "audio", label: "Audio" },
    { id: "network", label: "Network adapters" },
    { id: "power", label: "Chargers" },
  ];
  const kindLabel = (k: DeviceKind) => KINDS.find((x) => x.id === k)?.label ?? k;
  const PERIODS = [
    { secs: 86_400, label: "24 hours" },
    { secs: 7 * 86_400, label: "7 days" },
    { secs: 30 * 86_400, label: "30 days" },
  ];

  let devices = $state<DeviceRow[] | null>(null);
  let events = $state<DeviceEvent[]>([]);
  let showBuiltIn = $state(false);
  let period = $state(86_400);
  let kindFilter = $state<DeviceKind | "all">("all");
  let query = $state("");
  let now = $state(Date.now() / 1000);

  async function load() {
    now = Date.now() / 1000;
    const r = await devicesOverview(now - Math.max(period, 86_400), now + 1).catch(() => null);
    if (r) [devices, events] = [r.devices, r.events];
  }
  onMount(() => {
    load();
    const t = setInterval(load, 5000);
    return () => clearInterval(t);
  });
  $effect(() => {
    void period;
    load();
  });

  let visible = $derived((devices ?? []).filter((d) => showBuiltIn || !d.builtIn));
  let connected = $derived(KINDS.map((k) => ({ ...k, items: visible.filter((d) => d.connected && d.kind === k.id) })).filter((g) => g.items.length > 0));
  // "New": first seen in the last 7 days, and not just already plugged in when tracking began.
  const isNew = (d: DeviceRow) => !d.initial && now - d.firstSeen < 7 * 86_400;

  // 24 h timeline: connected spans per device from attach/detach events.
  let lanes = $derived.by(() => {
    const from = now - 86_400;
    const byDevice = new Map<number, { name: string; kind: DeviceKind; spans: [number, number][] }>();
    const sorted = [...events].filter((e) => showBuiltIn || !e.builtIn).sort((a, b) => a.at - b.at);
    const open = new Map<number, number>();
    for (const e of sorted) {
      if (!byDevice.has(e.deviceId)) byDevice.set(e.deviceId, { name: e.name, kind: e.kind, spans: [] });
      if (e.event === "detached") {
        const start = open.get(e.deviceId) ?? from;
        if (e.at > from) byDevice.get(e.deviceId)!.spans.push([Math.max(start, from), e.at]);
        open.delete(e.deviceId);
      } else {
        open.set(e.deviceId, e.at);
      }
    }
    for (const d of devices ?? []) {
      if (d.connected && (showBuiltIn || !d.builtIn)) {
        if (!byDevice.has(d.id)) byDevice.set(d.id, { name: d.name, kind: d.kind, spans: [] });
        byDevice.get(d.id)!.spans.push([Math.max(open.get(d.id) ?? from, from), now]);
      }
    }
    return [...byDevice.values()].filter((l) => l.spans.some(([, b]) => b > from)).sort((a, b) => a.name.localeCompare(b.name));
  });
  const pct = (t: number) => Math.max(0, Math.min(100, ((t - (now - 86_400)) / 86_400) * 100));
  let hover = $state<{ name: string; a: number; b: number; x: number; y: number } | null>(null);

  let log = $derived(
    [...events].sort((a, b) => b.at - a.at || b.id - a.id).filter(
      (e) =>
        e.at >= now - period &&
        e.event !== "present" &&
        (showBuiltIn || !e.builtIn) &&
        (kindFilter === "all" || e.kind === kindFilter) &&
        (!query || e.name.toLowerCase().includes(query.toLowerCase())),
    ),
  );
  // How long each attach lasted: the next detach of the same device.
  function duration(e: DeviceEvent): string {
    if (e.event !== "attached") return "";
    const next = events.filter((x) => x.deviceId === e.deviceId && x.at > e.at && x.event === "detached").sort((a, b) => a.at - b.at)[0];
    const s = (next?.at ?? now) - e.at;
    const text = s < 60 ? `${Math.round(s)} s` : s < 3600 ? `${Math.round(s / 60)} min` : `${(s / 3600).toFixed(1)} h`;
    return next ? text : `${text} so far`;
  }
  const time = (t: number) => new Date(t * 1000).toLocaleString([], { weekday: "short", hour: "numeric", minute: "2-digit" });
</script>

<div class="page">
  <header>
    <div>
      <h1>Devices</h1>
      <p class="sub">Everything connected to this Mac, and when it was plugged in or removed. Recorded since TidySpace was installed.</p>
    </div>
    <label class="toggle"><input type="checkbox" bind:checked={showBuiltIn} /> Show built-in</label>
  </header>

  {#if !devices}
    <Skeleton height={120} radius={10} />
    <Skeleton height={180} radius={10} />
    <Skeleton height={260} radius={10} />
  {:else}
    <section class="card">
      <h2>Connected now</h2>
      {#if connected.length === 0}
        <p class="muted">Nothing external is connected. Plug something in and it appears here within 5 seconds.</p>
      {:else}
        <div class="groups">
          {#each connected as g (g.id)}
            <div class="group">
              <h3>{g.label}</h3>
              <ul>
                {#each g.items as d (d.id)}
                  <li>
                    <span class="dot" aria-hidden="true"></span>
                    <span class="name">{d.name}{#if isNew(d)}<span class="new">New</span>{/if}</span>
                    <span class="muted">{[d.vendor, d.details].filter(Boolean).join(" · ")}</span>
                  </li>
                {/each}
              </ul>
            </div>
          {/each}
        </div>
      {/if}
    </section>

    <section class="card">
      <h2>Last 24 hours</h2>
      {#if lanes.length === 0}
        <p class="muted">No connections in the last 24 hours.</p>
      {:else}
        <div class="timeline">
          {#each lanes as l (l.name + l.kind)}
            <div class="lane">
              <span class="label">{l.name}<span class="muted">&nbsp;· {kindLabel(l.kind)}</span></span>
              <span class="track">
                {#each l.spans as [a, b], i (i)}
                  <span
                    class="bar"
                    style:left="{pct(a)}%"
                    style:width="max(3px, {pct(b) - pct(a)}%)"
                    onpointermove={(e) => (hover = { name: l.name, a, b, x: e.clientX, y: e.clientY })}
                    onpointerleave={() => (hover = null)}
                    role="presentation"
                  ></span>
                {/each}
              </span>
            </div>
          {/each}
          <div class="lane axis"><span></span><span class="ticks"><span>24 h ago</span><span>12 h ago</span><span>now</span></span></div>
        </div>
      {/if}
    </section>

    <section class="card">
      <div class="head">
        <h2>Connection log</h2>
        <div class="filters">
          <input type="search" placeholder="Search devices…" bind:value={query} aria-label="Search devices" />
          <select bind:value={kindFilter} aria-label="Kind">
            <option value="all">All kinds</option>
            {#each KINDS as k (k.id)}<option value={k.id}>{k.label}</option>{/each}
          </select>
          <select bind:value={period} aria-label="Period">
            {#each PERIODS as p (p.secs)}<option value={p.secs}>Last {p.label}</option>{/each}
          </select>
        </div>
      </div>
      {#if log.length === 0}
        <p class="muted">No devices were connected or removed in this period.</p>
      {:else}
        <table>
          <thead><tr><th>When</th><th>Device</th><th>Kind</th><th>Event</th><th>Connected for</th></tr></thead>
          <tbody>
            {#each log.slice(0, 300) as e (e.id)}
              <tr>
                <td class="muted">{time(e.at)}</td>
                <td>{e.name}</td>
                <td class="muted">{kindLabel(e.kind)}</td>
                <td><span class="ev {e.event}">{e.event === "attached" ? "Connected" : "Removed"}</span></td>
                <td class="muted">{duration(e)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </section>

    <section class="card">
      <h2>Every device seen</h2>
      <table>
        <thead><tr><th>Device</th><th>Kind</th><th>First seen</th><th>Last seen</th><th class="num">Times connected</th></tr></thead>
        <tbody>
          {#each visible as d (d.id)}
            <tr>
              <td>
                <span class="name">{d.name}{#if isNew(d)}<span class="new">New</span>{/if}</span>
                {#if d.connected}<span class="muted"> · connected</span>{/if}
              </td>
              <td class="muted">{kindLabel(d.kind)}</td>
              <td class="muted">{d.initial ? `before ${formatAgo(d.firstSeen)}` : formatAgo(d.firstSeen)}</td>
              <td class="muted">{d.connected ? "now" : formatAgo(d.lastSeen)}</td>
              <td class="num">{d.timesConnected}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </section>
  {/if}
</div>

{#if hover}
  <Tooltip x={hover.x} y={hover.y}>
    <strong>{hover.name}</strong>
    <div>{time(hover.a)} – {hover.b >= now - 1 ? "now" : time(hover.b)}</div>
  </Tooltip>
{/if}

<style>
  .page {
    padding: 28px 32px 40px;
    display: grid;
    gap: 16px;
    max-width: 1080px;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 20px;
  }
  h1 {
    font-size: 22px;
    font-weight: 600;
    margin: 0;
  }
  h2 {
    font-size: 14px;
    margin: 0;
  }
  h3 {
    font-size: 12px;
    color: var(--text-muted);
    font-weight: 500;
    margin: 0 0 6px;
  }
  .sub {
    margin: 4px 0 0;
    color: var(--text-muted);
    font-size: 13px;
  }
  .toggle {
    display: flex;
    gap: 6px;
    align-items: center;
    font-size: 12px;
    color: var(--text-secondary);
    white-space: nowrap;
  }
  .card {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 16px 20px;
    display: grid;
    gap: 12px;
  }
  .groups {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
    gap: 16px;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 6px;
  }
  li {
    display: grid;
    grid-template-columns: 10px 1fr;
    column-gap: 8px;
    font-size: 13px;
  }
  li .muted {
    grid-column: 2;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--status-good);
    margin-top: 5px;
  }
  .new {
    margin-left: 6px;
    font-size: 10px;
    font-weight: 600;
    padding: 1px 6px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--accent) 20%, transparent);
    color: var(--text-primary);
  }
  .timeline {
    display: grid;
    gap: 6px;
    font-size: 12px;
  }
  .lane {
    display: grid;
    grid-template-columns: 220px 1fr;
    gap: 12px;
    align-items: center;
  }
  .label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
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
    background: var(--series-1);
  }
  .ticks {
    display: flex;
    justify-content: space-between;
    color: var(--text-muted);
    font-size: 11px;
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
  }
  .filters {
    display: flex;
    gap: 8px;
  }
  input[type="search"] {
    font: inherit;
    font-size: 12px;
    padding: 4px 8px;
    border-radius: 6px;
    border: 1px solid var(--border);
    background: var(--page);
    color: var(--text-primary);
    width: 200px;
  }
  select {
    font: inherit;
    font-size: 12px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
  }
  th {
    text-align: left;
    color: var(--text-muted);
    font-weight: 500;
    font-size: 12px;
    padding: 6px 8px;
    border-bottom: 1px solid var(--gridline);
  }
  td {
    padding: 6px 8px;
    border-bottom: 1px solid var(--gridline);
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .ev {
    font-size: 12px;
  }
  .ev.detached {
    color: var(--text-muted);
  }
  .muted {
    color: var(--text-muted);
    font-size: 12px;
  }
</style>
