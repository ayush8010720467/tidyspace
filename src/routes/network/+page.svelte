<script lang="ts">
  import { onMount } from "svelte";
  import { networkConnections, networkHistory, networkLive, type AppTraffic, type Connection, type NetworkHistory } from "$lib/api";
  import { formatBytes, formatRate } from "$lib/format";
  import ColumnChart from "$lib/components/ColumnChart.svelte";
  import LineChart from "$lib/components/LineChart.svelte";
  import ServersByApp from "$lib/components/ServersByApp.svelte";
  import ConnectionLog from "$lib/components/ConnectionLog.svelte";

  let tab = $state<"usage" | "log">("usage");
  import StatTile from "$lib/components/StatTile.svelte";
  import Skeleton from "$lib/components/Skeleton.svelte";

  const WINDOW = 60; // seconds of live history
  let down = $state<number[]>([]);
  let up = $state<number[]>([]);
  let interfaces = $state<string[]>([]);
  let nowApps = $state<AppTraffic[]>([]);

  type Range = "today" | "week" | "month";
  const RANGES: { id: Range; label: string }[] = [
    { id: "today", label: "Today" },
    { id: "week", label: "7 days" },
    { id: "month", label: "30 days" },
  ];
  let range = $state<Range>("today");
  let history = $state<NetworkHistory | null>(null);
  let loading = $state(false);
  let open = $state<string | null>(null);
  let conns = $state<Connection[] | null>(null);

  function bounds(r: Range) {
    const midnight = new Date();
    midnight.setHours(0, 0, 0, 0);
    const today = midnight.getTime() / 1000;
    const tomorrow = today + 86_400;
    if (r === "today") return { from: today, to: tomorrow, bucket: 3600 };
    const days = r === "week" ? 7 : 30;
    return { from: today - (days - 1) * 86_400, to: tomorrow, bucket: 86_400 };
  }

  async function loadHistory() {
    loading = true;
    const b = bounds(range);
    history = await networkHistory(b.from, b.to, b.bucket).catch(() => null);
    loading = false;
  }

  let tick = 0;
  async function sample() {
    // Speed every second; per-app rates every other second (one nettop run).
    const withApps = tick++ % 2 === 0;
    const l = await networkLive(withApps);
    down = [...down, l.down].slice(-WINDOW);
    up = [...up, l.up].slice(-WINDOW);
    interfaces = l.interfaces;
    if (l.apps) nowApps = l.apps.filter((a) => a.bytesIn + a.bytesOut > 0);
  }

  onMount(() => {
    sample();
    loadHistory();
    const t = setInterval(sample, 1000);
    const h = setInterval(loadHistory, 60_000);
    return () => {
      clearInterval(t);
      clearInterval(h);
    };
  });

  async function toggle(key: string) {
    if (open === key) {
      open = null;
      return;
    }
    open = key;
    conns = null;
    conns = await networkConnections(key);
  }

  let liveLabels = $derived(down.map((_, i) => (i === down.length - 1 ? "now" : `${down.length - 1 - i}s ago`)));
  let rows = $derived(
    (history?.series ?? []).map((p) => {
      const d = new Date(p.t * 1000);
      const hourly = range === "today";
      return {
        label: hourly
          ? `${d.toLocaleTimeString([], { hour: "numeric" })}–${new Date((p.t + 3600) * 1000).toLocaleTimeString([], { hour: "numeric" })}`
          : d.toLocaleDateString([], { weekday: "short", month: "short", day: "numeric" }),
        short: hourly ? d.toLocaleTimeString([], { hour: "numeric" }) : d.toLocaleDateString([], { month: "numeric", day: "numeric" }),
        values: { in: p.bytesIn, out: p.bytesOut },
      };
    }),
  );
  let totalIn = $derived(history?.series.reduce((s, p) => s + p.bytesIn, 0) ?? 0);
  let totalOut = $derived(history?.series.reduce((s, p) => s + p.bytesOut, 0) ?? 0);
  let maxApp = $derived(Math.max(1, ...(history?.apps ?? []).map((a) => a.bytesIn + a.bytesOut)));
</script>

<div class="page">
  <header>
    <h1>Network</h1>
    <p class="sub">Which apps use your connection, and how much. Recorded on this Mac only, from when TidySpace was installed.</p>
  </header>

  <div class="tabs" role="tablist">
    <button role="tab" aria-selected={tab === "usage"} class:on={tab === "usage"} onclick={() => (tab = "usage")}>Usage</button>
    <button role="tab" aria-selected={tab === "log"} class:on={tab === "log"} onclick={() => (tab = "log")}>Connections log</button>
  </div>

  {#if tab === "log"}
    <ConnectionLog />
  {:else}

  <section class="card live">
    <div class="tiles">
      <StatTile label="Download now" value={formatRate(down[down.length - 1] ?? 0)} />
      <StatTile label="Upload now" value={formatRate(up[up.length - 1] ?? 0)} note={interfaces.length ? `via ${interfaces.join(", ")}` : ""} />
    </div>
    <LineChart
      labels={liveLabels}
      format={formatRate}
      height={150}
      series={[
        { key: "down", label: "Download", color: "var(--series-1)", values: down },
        { key: "up", label: "Upload", color: "var(--series-2)", values: up },
      ]}
    />
  </section>

  <!-- Always shown with room for five apps: rows come and go every 2 s, the card doesn't. -->
  <section class="card now">
    <h2>Using the network right now</h2>
    {#if nowApps.length === 0}
      <p class="muted quiet">No app is sending or receiving right now.</p>
    {:else}
      <table>
        <tbody>
          {#each nowApps.slice(0, 5) as a (a.key)}
            <tr>
              <td>{a.name}{#if a.system}<span class="muted"> · macOS</span>{/if}</td>
              <td class="num">↓ {formatRate(a.bytesIn)}</td>
              <td class="num">↑ {formatRate(a.bytesOut)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </section>

  <!-- One filter row above the charts it scopes. -->
  <div class="filters" role="radiogroup" aria-label="Period">
    {#each RANGES as r (r.id)}
      <button role="radio" aria-checked={range === r.id} class:on={range === r.id} onclick={() => { range = r.id; loadHistory(); }}>{r.label}</button>
    {/each}
    <span class="muted">↓ {formatBytes(totalIn)} downloaded · ↑ {formatBytes(totalOut)} uploaded</span>
  </div>

  <section class="card" class:dim={loading}>
    <h2>Traffic {range === "today" ? "by hour" : "by day"}</h2>
    <ColumnChart
      {rows}
      format={formatBytes}
      stacks={[
        { key: "in", label: "Downloaded", color: "var(--series-1)" },
        { key: "out", label: "Uploaded", color: "var(--series-2)" },
      ]}
    />
  </section>

  <section class="card" class:dim={loading}>
    <h2>Apps</h2>
    {#if !history}
      <div aria-busy="true" style="display: grid; gap: 8px">
        {#each Array.from({ length: 5 }) as _, i (i)}<Skeleton height={20} />{/each}
      </div>
    {:else if history.apps.length === 0}
      <p class="muted">Nothing recorded for this period yet. TidySpace records traffic every minute while it runs.</p>
    {:else}
      <table class="apps">
        <thead><tr><th>App</th><th class="bar-col">Traffic</th><th class="num">Downloaded</th><th class="num">Uploaded</th><th></th></tr></thead>
        <tbody>
          {#each history.apps as a (a.key)}
            <tr>
              <td>{a.name}{#if a.system}<span class="muted"> · macOS</span>{/if}</td>
              <td class="bar-col">
                <div class="bar">
                  <span style:width="{(a.bytesIn / maxApp) * 100}%" style:background="var(--series-1)"></span>
                  <span style:width="{(a.bytesOut / maxApp) * 100}%" style:background="var(--series-2)"></span>
                </div>
              </td>
              <td class="num">{formatBytes(a.bytesIn)}</td>
              <td class="num">{formatBytes(a.bytesOut)}</td>
              <td class="actions"><button class="link" onclick={() => toggle(a.key)}>{open === a.key ? "Hide" : "Connections"}</button></td>
            </tr>
            {#if open === a.key}
              <tr class="conns">
                <td colspan="5">
                  {#if conns === null}
                    <span class="muted">Looking…</span>
                  {:else if conns.length === 0}
                    <span class="muted">No open connections right now.</span>
                  {:else}
                    <ul>
                      {#each conns.slice(0, 20) as c, i (i)}
                        <li><span class="mono">{c.remote}</span><span class="muted">{c.protocol}{c.state ? ` · ${c.state}` : ""}</span></li>
                      {/each}
                    </ul>
                  {/if}
                </td>
              </tr>
            {/if}
          {/each}
        </tbody>
      </table>
      <p class="legend"><span class="swatch" style:background="var(--series-1)"></span>Downloaded <span class="swatch" style:background="var(--series-2)"></span>Uploaded</p>
    {/if}
  </section>

  <ServersByApp from={bounds(range).from} to={bounds(range).to} />
  {/if}
</div>

<style>
  .page {
    padding: 28px 32px 40px;
    display: grid;
    gap: 16px;
    max-width: 1080px;
  }
  h1 {
    font-size: 22px;
    font-weight: 600;
    margin: 0;
  }
  h2 {
    font-size: 14px;
    margin: 0 0 10px;
  }
  .sub {
    margin: 4px 0 0;
    color: var(--text-muted);
    font-size: 13px;
  }
  .tabs {
    display: flex;
    gap: 4px;
    border-bottom: 1px solid var(--gridline);
  }
  .tabs button {
    border: none;
    background: none;
    color: var(--text-secondary);
    padding: 6px 12px;
    font-size: 13px;
    border-bottom: 2px solid transparent;
    margin-bottom: -1px;
  }
  .tabs button.on {
    color: var(--text-primary);
    border-bottom-color: var(--accent);
    font-weight: 600;
  }
  .card {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 16px 20px;
    transition: opacity 0.15s;
  }
  .dim {
    opacity: 0.55;
  }
  .now {
    /* Title + five rows: the card keeps this height whatever is in it. */
    min-height: 224px;
    align-content: start;
  }
  .quiet {
    margin: 8px 0 0;
  }
  .live {
    display: grid;
    gap: 12px;
  }
  .tiles {
    display: flex;
    gap: 48px;
  }
  .filters {
    display: flex;
    align-items: center;
    gap: 2px;
    font-size: 13px;
  }
  .filters button {
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-secondary);
    padding: 4px 12px;
  }
  .filters button:first-child {
    border-radius: 6px 0 0 6px;
  }
  .filters button:nth-child(3) {
    border-radius: 0 6px 6px 0;
  }
  .filters button.on {
    background: var(--accent);
    color: var(--accent-ink);
    border-color: transparent;
  }
  .filters .muted {
    margin-left: 16px;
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
    padding: 7px 8px;
    border-bottom: 1px solid var(--gridline);
  }
  tr:last-child td {
    border-bottom: none;
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .bar-col {
    width: 34%;
  }
  .bar {
    display: flex;
    gap: 2px;
    height: 8px;
  }
  .bar span {
    display: block;
    height: 100%;
    min-width: 1px;
  }
  .bar span:last-child {
    border-radius: 0 3px 3px 0;
  }
  .actions {
    text-align: right;
  }
  .link {
    border: none;
    background: none;
    color: var(--accent);
    font-size: 12px;
    padding: 0;
  }
  .conns td {
    background: var(--page);
  }
  .conns ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 4px;
  }
  .conns li {
    display: flex;
    gap: 12px;
  }
  .mono {
    font-family: ui-monospace, "SF Mono", Menlo, monospace;
    font-size: 12px;
  }
  .muted {
    color: var(--text-muted);
    font-size: 12px;
  }
  .legend {
    font-size: 12px;
    color: var(--text-secondary);
    margin: 10px 0 0;
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .swatch {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 2px;
    margin-left: 10px;
  }
  .swatch:first-child {
    margin-left: 0;
  }
</style>
