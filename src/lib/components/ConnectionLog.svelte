<script lang="ts">
  import { onMount } from "svelte";
  import { clearNetworkLog, networkLog, type LogRow } from "$lib/api";
  import { formatBytes } from "$lib/format";

  const WINDOWS = [
    { secs: 15 * 60, label: "15 min" },
    { secs: 3600, label: "1 hour" },
    { secs: 86_400, label: "24 hours" },
  ];
  const SERVICES = [
    { id: "all", label: "All" },
    { id: "https", label: "HTTPS" },
    { id: "quic", label: "QUIC" },
    { id: "dns", label: "DNS" },
    { id: "other", label: "Other" },
  ];
  // Color follows the service type (fixed order, legend below).
  const COLOR: Record<string, string> = { https: "var(--series-1)", quic: "var(--series-2)", dns: "var(--series-3)", other: "var(--neutral-other)" };
  const kind = (r: LogRow) =>
    r.service === "HTTPS" ? "https" : r.service === "HTTPS (QUIC)" ? "quic" : r.service.startsWith("DNS") ? "dns" : "other";

  let windowSecs = $state(15 * 60);
  let query = $state("");
  let appKey = $state<string | null>(null);
  let service = $state("all");
  let openOnly = $state(false);
  let paused = $state(false);
  let rows = $state<LogRow[]>([]);
  let apps = $state(new Map<string, string>());
  let selected = $state<LogRow | null>(null);
  let loaded = $state(false);
  let now = $state(Date.now() / 1000);

  async function load() {
    now = Date.now() / 1000;
    rows = await networkLog({ from: now - windowSecs, to: now + 1, query, appKey, service, openOnly, limit: 1000 }).catch(() => rows);
    // Remember every app seen so the filter list doesn't shrink while filtering.
    const next = new Map(apps);
    for (const r of rows) next.set(r.appKey, r.appName);
    apps = next;
    if (selected) selected = rows.find((r) => r.id === selected!.id) ?? selected;
    loaded = true;
  }

  onMount(() => {
    load();
    const t = setInterval(() => !paused && load(), 2000);
    return () => clearInterval(t);
  });

  let timer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    void windowSecs;
    void query;
    void appKey;
    void service;
    void openOnly;
    clearTimeout(timer);
    timer = setTimeout(load, 200);
  });

  let from = $derived(now - windowSecs);
  const pct = (t: number) => Math.max(0, Math.min(100, ((t - from) / windowSecs) * 100));
  const dur = (r: LogRow) => {
    const s = Math.max(0, (r.closedAt ?? now) - r.openedAt);
    return s < 60 ? `${Math.round(s)} s` : s < 3600 ? `${Math.round(s / 60)} min` : `${(s / 3600).toFixed(1)} h`;
  };
  const time = (t: number) => new Date(t * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  const status = (r: LogRow) => (r.closedAt ? "Closed" : r.state || "Open");
  let totalIn = $derived(rows.reduce((s, r) => s + r.bytesIn, 0));
  let totalOut = $derived(rows.reduce((s, r) => s + r.bytesOut, 0));
  let openCount = $derived(rows.filter((r) => !r.closedAt).length);

  async function clear() {
    await clearNetworkLog();
    selected = null;
    await load();
  }
</script>

<div class="log">
  <div class="toolbar">
    <span class="rec" class:paused title={paused ? "Paused" : "Recording every 2 seconds while this tab is open"}>
      <span class="dot" aria-hidden="true"></span>{paused ? "Paused" : "Recording"}
    </span>
    <button class="btn" onclick={() => (paused = !paused)}>{paused ? "Resume" : "Pause"}</button>
    <input type="search" placeholder="Filter: server, app, IP, port, state…" bind:value={query} aria-label="Filter connections" />
    <select bind:value={appKey} aria-label="App">
      <option value={null}>All apps</option>
      {#each [...apps.entries()].sort((a, b) => a[1].localeCompare(b[1])) as [k, n] (k)}<option value={k}>{n}</option>{/each}
    </select>
    <div class="seg" role="radiogroup" aria-label="Service">
      {#each SERVICES as s (s.id)}
        <button role="radio" aria-checked={service === s.id} class:on={service === s.id} onclick={() => (service = s.id)}>{s.label}</button>
      {/each}
    </div>
    <label class="check"><input type="checkbox" bind:checked={openOnly} /> Open only</label>
    <select bind:value={windowSecs} aria-label="Time window">
      {#each WINDOWS as w (w.secs)}<option value={w.secs}>Last {w.label}</option>{/each}
    </select>
    <button class="btn" onclick={clear}>Clear log</button>
  </div>

  <div class="body" class:with-detail={selected}>
    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th class="c-server">Server</th>
            <th class="c-app">App</th>
            <th class="c-svc">Service</th>
            <th class="c-status">Status</th>
            <th class="c-num">↓ Received</th>
            <th class="c-num">↑ Sent</th>
            <th class="c-time">Opened</th>
            <th class="c-num">Time</th>
            <th class="c-fall">Waterfall</th>
          </tr>
        </thead>
        <tbody>
          {#each rows as r (r.id)}
            <tr class:sel={selected?.id === r.id} class:closed={r.closedAt} onclick={() => (selected = r)}>
              <td class="c-server" title={`${r.host ?? r.ip}:${r.port}`}>{r.host ?? r.ip}<span class="muted">:{r.port}</span></td>
              <td class="c-app">{r.appName}</td>
              <td class="c-svc">{r.service || r.protocol}</td>
              <td class="c-status">{status(r)}</td>
              <td class="c-num">{formatBytes(r.bytesIn)}</td>
              <td class="c-num">{formatBytes(r.bytesOut)}</td>
              <td class="c-time">{r.preexisting ? "before" : time(r.openedAt)}</td>
              <td class="c-num">{r.preexisting && !r.closedAt ? "—" : dur(r)}</td>
              <td class="c-fall">
                <span class="lane">
                  <span
                    class="bar"
                    class:fade={r.preexisting}
                    style:left="{pct(r.openedAt)}%"
                    style:width="max(2px, {pct(r.closedAt ?? now) - pct(r.openedAt)}%)"
                    style:background={COLOR[kind(r)]}
                  ></span>
                </span>
              </td>
            </tr>
          {:else}
            <tr><td colspan="9" class="empty">{#if !loaded}Loading…{:else}No connections in this window yet. Open an app that uses the internet and they'll appear within 2 seconds.{/if}</td></tr>
          {/each}
        </tbody>
      </table>
    </div>

    {#if selected}
      {@const r = selected}
      <aside class="detail" aria-label="Connection details">
        <div class="detail-head">
          <strong>{r.host ?? r.ip}</strong>
          <button class="x" aria-label="Close details" onclick={() => (selected = null)}>×</button>
        </div>
        <dl>
          <dt>App</dt><dd>{r.appName}{r.system ? " (macOS)" : ""}</dd>
          <dt>Remote</dt><dd class="mono">{r.ip}:{r.port}</dd>
          <dt>Local</dt><dd class="mono">{r.local}</dd>
          <dt>Protocol</dt><dd>{r.protocol}{r.service ? ` · ${r.service}` : ""}</dd>
          {#if r.provider}<dt>Run by</dt><dd>{r.provider}</dd>{/if}
          <dt>Status</dt><dd>{status(r)}</dd>
          <dt>Opened</dt><dd>{r.preexisting ? "Before recording started" : new Date(r.openedAt * 1000).toLocaleString()}</dd>
          {#if r.closedAt}<dt>Closed</dt><dd>{new Date(r.closedAt * 1000).toLocaleString()}</dd>{/if}
          <dt>Duration</dt><dd>{dur(r)}</dd>
          <dt>Received</dt><dd>{formatBytes(r.bytesIn)} ({r.bytesIn.toLocaleString()} bytes)</dd>
          <dt>Sent</dt><dd>{formatBytes(r.bytesOut)} ({r.bytesOut.toLocaleString()} bytes)</dd>
        </dl>
        <p class="note">Sizes and timing come from macOS's network statistics, sampled every 2 seconds; contents aren't read.</p>
      </aside>
    {/if}
  </div>

  <div class="footer">
    <span>{rows.length.toLocaleString()} connections · {openCount} open</span>
    <span>↓ {formatBytes(totalIn)} received · ↑ {formatBytes(totalOut)} sent</span>
    <span class="legend">
      {#each Object.entries(COLOR) as [k, c] (k)}<span><span class="swatch" style:background={c}></span>{k === "https" ? "HTTPS" : k === "quic" ? "QUIC" : k === "dns" ? "DNS" : "Other"}</span>{/each}
    </span>
  </div>
</div>

<style>
  .log {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    display: grid;
    grid-template-rows: auto 1fr auto;
    min-height: 520px;
    overflow: hidden;
  }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
    padding: 10px 12px;
    border-bottom: 1px solid var(--gridline);
    font-size: 12px;
  }
  .rec {
    display: inline-flex;
    gap: 6px;
    align-items: center;
    color: var(--text-secondary);
  }
  .rec .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--critical);
    animation: pulse 1.6s ease-in-out infinite;
  }
  .rec.paused .dot {
    background: var(--baseline);
    animation: none;
  }
  @keyframes pulse {
    50% {
      opacity: 0.35;
    }
  }
  input[type="search"] {
    font: inherit;
    flex: 1;
    min-width: 180px;
    padding: 4px 8px;
    border-radius: 6px;
    border: 1px solid var(--border);
    background: var(--page);
    color: var(--text-primary);
  }
  select {
    font: inherit;
    font-size: 12px;
    max-width: 180px;
  }
  .seg {
    display: flex;
  }
  .seg button {
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-secondary);
    padding: 3px 8px;
    font-size: 12px;
  }
  .seg button:first-child {
    border-radius: 6px 0 0 6px;
  }
  .seg button:last-child {
    border-radius: 0 6px 6px 0;
  }
  .seg button.on {
    background: var(--accent);
    color: var(--accent-ink);
    border-color: transparent;
  }
  .check {
    display: flex;
    gap: 4px;
    align-items: center;
    color: var(--text-secondary);
  }
  .btn {
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-primary);
    border-radius: 6px;
    padding: 3px 10px;
    font-size: 12px;
  }
  .body {
    display: grid;
    grid-template-columns: 1fr;
    min-height: 0;
  }
  .body.with-detail {
    grid-template-columns: 1fr 300px;
  }
  .table-wrap {
    overflow: auto;
    max-height: 560px;
  }
  table {
    width: 100%;
    /* Columns stay readable; the table scrolls sideways when the details panel is open. */
    min-width: 980px;
    border-collapse: collapse;
    font-size: 12px;
    table-layout: fixed;
  }
  thead th {
    position: sticky;
    top: 0;
    background: var(--surface-1);
    text-align: left;
    font-weight: 500;
    color: var(--text-muted);
    padding: 6px 8px;
    border-bottom: 1px solid var(--gridline);
    white-space: nowrap;
  }
  td {
    padding: 4px 8px;
    border-bottom: 1px solid var(--gridline);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  tbody tr {
    cursor: pointer;
  }
  tbody tr:hover {
    background: var(--border);
  }
  tr.sel {
    background: color-mix(in srgb, var(--accent) 18%, transparent);
  }
  tr.closed td {
    color: var(--text-secondary);
  }
  .c-server {
    width: 26%;
  }
  .c-app {
    width: 13%;
  }
  .c-svc {
    width: 9%;
  }
  .c-status {
    width: 9%;
  }
  .c-num {
    width: 8%;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .c-time {
    width: 8%;
    font-variant-numeric: tabular-nums;
  }
  .c-fall {
    width: 14%;
  }
  .lane {
    display: block;
    position: relative;
    height: 8px;
    background: var(--gridline);
    border-radius: 2px;
  }
  .bar {
    position: absolute;
    top: 0;
    bottom: 0;
    border-radius: 2px;
  }
  .bar.fade {
    opacity: 0.5;
  }
  .empty {
    text-align: center;
    color: var(--text-muted);
    padding: 40px 0;
    white-space: normal;
  }
  .muted {
    color: var(--text-muted);
  }
  .detail {
    border-left: 1px solid var(--gridline);
    padding: 12px 14px;
    font-size: 12px;
    overflow: auto;
    max-height: 560px;
  }
  .detail-head {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 8px;
    word-break: break-all;
  }
  .x {
    border: none;
    background: none;
    color: var(--text-muted);
    font-size: 16px;
    line-height: 1;
  }
  dl {
    display: grid;
    grid-template-columns: 74px 1fr;
    gap: 5px 10px;
    margin: 0;
  }
  dt {
    color: var(--text-muted);
  }
  dd {
    margin: 0;
    word-break: break-all;
  }
  .mono {
    font-family: ui-monospace, Menlo, monospace;
  }
  .note {
    color: var(--text-muted);
    margin-top: 12px;
  }
  .footer {
    display: flex;
    gap: 20px;
    align-items: center;
    padding: 8px 12px;
    border-top: 1px solid var(--gridline);
    font-size: 12px;
    color: var(--text-secondary);
  }
  .legend {
    margin-left: auto;
    display: flex;
    gap: 12px;
  }
  .swatch {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 2px;
    margin-right: 5px;
    vertical-align: middle;
  }
</style>
