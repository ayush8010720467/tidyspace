<script lang="ts">
  import { networkEndpoints, type EndpointRow } from "$lib/api";
  import { formatAgo, formatBytes } from "$lib/format";
  import Skeleton from "./Skeleton.svelte";

  let { from, to }: { from: number; to: number } = $props();

  let query = $state("");
  let rows = $state<EndpointRow[]>([]);
  let loading = $state(false);
  let loaded = $state(false);
  let open = $state(new Set<string>());

  let timer: ReturnType<typeof setTimeout> | undefined;
  async function load() {
    loading = true;
    rows = await networkEndpoints(from, to, query).catch(() => []);
    loading = false;
    loaded = true;
  }
  $effect(() => {
    void from;
    void to;
    void query;
    clearTimeout(timer);
    timer = setTimeout(load, 250); // debounce typing
  });

  let groups = $derived.by(() => {
    const map = new Map<string, { name: string; system: boolean; rows: EndpointRow[]; total: number }>();
    for (const r of rows) {
      if (!map.has(r.appKey)) map.set(r.appKey, { name: r.appName, system: r.system, rows: [], total: 0 });
      const g = map.get(r.appKey)!;
      g.rows.push(r);
      g.total += r.bytesIn + r.bytesOut;
    }
    return [...map.entries()].sort((a, b) => b[1].total - a[1].total);
  });

  function toggle(k: string) {
    const n = new Set(open);
    n.has(k) ? n.delete(k) : n.add(k);
    open = n;
  }
  // While searching, show every match without needing to expand.
  const expanded = (k: string) => open.has(k) || query.trim().length > 0;
</script>

<section class="card" class:dim={loading}>
  <div class="head">
    <div>
      <h2>Servers each app talks to</h2>
      <p class="explain">
        Named from the server's address (reverse DNS) and the network that runs it. Contents of connections are never read.
      </p>
    </div>
    <input type="search" placeholder="Search apps, servers, providers, IPs…" bind:value={query} aria-label="Search servers" />
  </div>

  {#if !loaded}
    <div aria-busy="true" style="display: grid; gap: 8px">
      {#each Array.from({ length: 4 }) as _, i (i)}<Skeleton height={22} />{/each}
    </div>
  {:else if groups.length === 0}
    <p class="muted">{query ? "No matches." : "Nothing recorded for this period yet. TidySpace records connections every minute while it runs."}</p>
  {:else}
    {#each groups as [key, g] (key)}
      <div class="app">
        <button class="app-row" aria-expanded={expanded(key)} onclick={() => toggle(key)}>
          <span class="chev" class:down={expanded(key)}>›</span>
          <span class="name">{g.name}{#if g.system}<span class="muted"> · macOS</span>{/if}</span>
          <span class="muted">{g.rows.length} {g.rows.length === 1 ? "server" : "servers"}</span>
          <span class="num">{formatBytes(g.total)}</span>
        </button>
        {#if expanded(key)}
          <table>
            <thead>
              <tr><th>Server</th><th>Run by</th><th>Service</th><th class="num">↓ Received</th><th class="num">↑ Sent</th><th>Last seen</th></tr>
            </thead>
            <tbody>
              {#each g.rows as r (r.ip + r.port + r.protocol)}
                <tr>
                  <td class="server">
                    <span class="host" title={r.host ?? r.ip}>{r.host ?? r.ip}</span>
                    {#if r.host}<span class="ip">{r.ip}</span>{/if}
                  </td>
                  <td>{r.provider ?? ""}</td>
                  <td class="muted">{r.service || `${r.protocol} ${r.port}`}</td>
                  <td class="num">{formatBytes(r.bytesIn)}</td>
                  <td class="num">{formatBytes(r.bytesOut)}</td>
                  <td class="muted">{formatAgo(r.lastSeen)}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      </div>
    {/each}
  {/if}
</section>

<style>
  .card {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 16px 20px;
    display: grid;
    gap: 10px;
    transition: opacity 0.15s;
  }
  .dim {
    opacity: 0.6;
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 16px;
  }
  h2 {
    font-size: 14px;
    margin: 0;
  }
  .explain {
    font-size: 12px;
    color: var(--text-muted);
    margin: 2px 0 0;
  }
  input[type="search"] {
    font: inherit;
    font-size: 13px;
    width: 280px;
    padding: 5px 10px;
    border-radius: 7px;
    border: 1px solid var(--border);
    background: var(--page);
    color: var(--text-primary);
  }
  .app + .app {
    border-top: 1px solid var(--gridline);
  }
  .app-row {
    width: 100%;
    display: grid;
    grid-template-columns: 14px 1fr auto 90px;
    gap: 10px;
    align-items: center;
    padding: 8px 0;
    border: none;
    background: none;
    color: inherit;
    text-align: left;
    font-size: 13px;
  }
  .chev {
    color: var(--text-muted);
    transition: transform 0.15s;
  }
  .chev.down {
    transform: rotate(90deg);
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12px;
    margin: 0 0 10px 24px;
    width: calc(100% - 24px);
    table-layout: fixed;
  }
  th {
    text-align: left;
    color: var(--text-muted);
    font-weight: 500;
    padding: 4px 6px;
    border-bottom: 1px solid var(--gridline);
  }
  th:first-child {
    width: 36%;
  }
  td {
    padding: 5px 6px;
    border-bottom: 1px solid var(--gridline);
  }
  .server {
    display: grid;
    overflow: hidden;
  }
  .host {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ip {
    color: var(--text-muted);
    font-family: ui-monospace, Menlo, monospace;
    font-size: 11px;
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .muted {
    color: var(--text-muted);
    font-size: 12px;
  }
</style>
