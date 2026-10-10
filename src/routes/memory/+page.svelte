<script lang="ts">
  import { onMount } from "svelte";
  import {
    launchItems,
    memorySnapshot,
    openLoginItems,
    quitApp,
    revealInFinder,
    type AppUsage,
    type LaunchItem,
    type MemorySnapshot,
    type Pressure,
  } from "$lib/api";
  import { formatAgo, formatBytes } from "$lib/format";
  import CapacityBar from "$lib/components/CapacityBar.svelte";
  import ConfirmDialog from "$lib/components/ConfirmDialog.svelte";
  import StatTile from "$lib/components/StatTile.svelte";
  import Skeleton from "$lib/components/Skeleton.svelte";
  import { toasts } from "$lib/toast.svelte";

  let snap = $state<MemorySnapshot | null>(null);
  let items = $state<LaunchItem[]>([]);
  let error = $state<string | null>(null);
  let confirm = $state<{ app: AppUsage; force: boolean } | null>(null);
  let showAll = $state(false);

  async function refresh() {
    try {
      snap = await memorySnapshot();
      error = null;
    } catch (e) {
      error = String(e);
    }
  }

  onMount(() => {
    refresh();
    launchItems().then((l) => (items = l));
    // Live view: refresh while this page is open (CPU needs two samples anyway).
    const t = setInterval(refresh, 3000);
    return () => clearInterval(t);
  });

  const PRESSURE: Record<Pressure, { label: string; icon: string; tone: string; hint: string }> = {
    normal: { label: "Normal", icon: "✓", tone: "good", hint: "Your Mac has enough memory for what's running." },
    warning: { label: "Under pressure", icon: "!", tone: "warning", hint: "macOS is compressing memory and using the disk. Quitting a heavy app will help." },
    critical: { label: "Critical", icon: "▲", tone: "serious", hint: "Memory is critically low; apps will slow down. Quit apps you aren't using." },
  };

  let segments = $derived.by(() => {
    if (!snap) return [];
    const m = snap.system;
    const free = Math.max(0, m.total - m.used - m.cached);
    return [
      { key: "app", label: "App memory", bytes: m.app, color: "var(--series-1)" },
      { key: "wired", label: "Wired (macOS)", bytes: m.wired, color: "var(--series-2)" },
      { key: "compressed", label: "Compressed", bytes: m.compressed, color: "var(--series-3)" },
      { key: "cached", label: "Cached files", bytes: m.cached, color: "var(--neutral-system)" },
      { key: "free", label: "Free", bytes: free, color: "var(--neutral-free)" },
    ];
  });

  let idle = $derived(snap?.apps.filter((a) => a.idleHeavy) ?? []);
  let visible = $derived(snap ? (showAll ? snap.apps : snap.apps.slice(0, 12)) : []);
  let max = $derived(snap?.apps[0]?.memory ?? 1);

  const KIND: Record<AppUsage["kind"], string> = { app: "App", menuBar: "Menu bar", background: "Background", system: "macOS" };

  function lastUsed(a: AppUsage): string {
    if (a.isActive) return "In use now";
    if (a.lastActive) return `Used ${formatAgo(a.lastActive)}`;
    if (a.kind === "app" && snap) return `Not used since ${formatAgo(Math.max(snap.trackingSince, a.started))}`;
    return "";
  }

  async function quit(app: AppUsage, force: boolean) {
    const r = await quitApp(app.pids, force);
    const text =
      r.signalled > 0
        ? force
          ? `${app.name} was force quit.`
          : `Asked ${app.name} to quit. It may ask you to save first.`
        : `Couldn't quit ${app.name}: ${r.refused.join(", ") || "it may have quit already"}.`;
    toasts.show(text, r.signalled > 0 ? "info" : "error");
    confirm = null;
    setTimeout(refresh, 1500);
  }

  // A GUI app quits politely through macOS (it can ask to save). Background processes
  // and force quits lose unsaved work, so they're confirmed first.
  function requestQuit(app: AppUsage, force: boolean) {
    if (!force && app.kind === "app") quit(app, false);
    else confirm = { app, force };
  }
</script>

<div class="page">
  <header>
    <h1>Memory</h1>
    {#if snap}
      {@const p = PRESSURE[snap.system.pressure]}
      <span class="pressure {p.tone}"><span class="icon" aria-hidden="true">{p.icon}</span>Memory pressure: {p.label}</span>
    {:else}
      <Skeleton height={16} width={190} />
    {/if}
  </header>

  {#if error}<p class="error">{error}</p>{/if}

  {#if snap}
    {@const m = snap.system}
    <section class="kpis">
      <StatTile hero label="Memory used" value={formatBytes(m.used)} note="of {formatBytes(m.total)} · {PRESSURE[m.pressure].hint}" />
      <StatTile label="Cached files" value={formatBytes(m.cached)} note="handed back instantly when needed" />
      <StatTile label="Swap used" value={formatBytes(m.swapUsed)} note="memory moved to disk" />
    </section>

    <section class="card">
      <h2>What's in memory</h2>
      <p class="explain">A full bar is normal: macOS keeps recently used files in memory to speed things up. Pressure is what matters.</p>
      <CapacityBar {segments} total={m.total} />
    </section>

    {#if idle.length > 0}
      <section class="card suggest">
        <h2>Quit apps you're not using</h2>
        <p class="explain">
          These use a lot of memory and haven't been in front for at least 30 minutes. Quitting them frees about
          <strong>{formatBytes(idle.reduce((s, a) => s + a.memory, 0))}</strong>.
        </p>
        <ul>
          {#each idle as a (a.key)}
            <li>
              <span class="name">{a.name}</span>
              <span class="muted">{lastUsed(a)}</span>
              <span class="num">{formatBytes(a.memory)}</span>
              <button class="btn" onclick={() => requestQuit(a, false)}>Quit</button>
            </li>
          {/each}
        </ul>
      </section>
    {/if}

    <section class="card">
      <div class="section-head">
        <h2>Apps by memory</h2>
        <span class="muted">Updates every 3 seconds</span>
      </div>
      <table>
        <thead>
          <tr><th>App</th><th class="bar-col">Memory</th><th class="num">CPU</th><th>Last used</th><th></th></tr>
        </thead>
        <tbody>
          {#each visible as a (a.key)}
            <tr class:active={a.isActive}>
              <td>
                <div class="name-cell">
                  <span class="name">{a.name}</span>
                  <span class="muted">{KIND[a.kind]}{a.processes > 1 ? ` · ${a.processes} processes` : ""}</span>
                </div>
              </td>
              <td class="bar-col">
                <div class="bar-wrap">
                  <span class="bar"><span class="fill" style:width="{(a.memory / max) * 100}%"></span></span>
                  <span class="num">{formatBytes(a.memory)}</span>
                </div>
              </td>
              <td class="num">{a.cpu.toFixed(a.cpu < 10 ? 1 : 0)}%</td>
              <td class="muted">{lastUsed(a)}</td>
              <td class="actions">
                {#if a.protected}
                  <span class="muted">{a.protected}</span>
                {:else}
                  <button class="btn" onclick={() => requestQuit(a, false)}>Quit</button>
                  <button class="ghost" title="Force quit: unsaved work is lost" onclick={() => requestQuit(a, true)}>Force</button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if snap.apps.length > 12}
        <button class="link" onclick={() => (showAll = !showAll)}>{showAll ? "Show fewer" : `Show all ${snap.apps.length}`}</button>
      {/if}
    </section>

    <section class="card">
      <div class="section-head">
        <h2>Starts automatically</h2>
        <button class="btn" onclick={() => openLoginItems()}>Open Login Items settings</button>
      </div>
      <p class="explain">Background helpers installed by apps. Turn them off in System Settings → General → Login Items.</p>
      {#if items.length === 0}
        <p class="muted">Nothing found.</p>
      {:else}
        <table>
          <tbody>
            {#each items as it (it.plist)}
              <tr>
                <td>
                  <div class="name-cell">
                    <span class="name">{it.label}</span>
                    <span class="muted">{it.program ?? ""}</span>
                  </div>
                </td>
                <td class="muted">{it.scope === "user" ? "You" : it.scope === "allUsers" ? "All users" : "Whole Mac"}</td>
                <td class="muted">{it.running ? "Running" : "Not running"}{it.runAtLoad ? " · starts at login" : ""}{it.keepAlive ? " · restarts itself" : ""}</td>
                <td class="actions"><button class="ghost" onclick={() => revealInFinder(it.plist)}>Reveal</button></td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </section>
  {:else if !error}
    <!-- Same shape as the loaded page: tiles, bar, list. -->
    <section class="kpis" aria-busy="true"><Skeleton height={72} /><Skeleton height={52} /><Skeleton height={52} /></section>
    <section class="card"><Skeleton height={14} width={160} /><div style="height: 12px"></div><Skeleton height={24} /><div style="height: 12px"></div><Skeleton height={40} /></section>
    <section class="card">
      <div style="display: grid; gap: 10px">{#each Array.from({ length: 8 }) as _, i (i)}<Skeleton height={28} />{/each}</div>
    </section>
  {/if}
</div>

{#if confirm}
  <ConfirmDialog
    title="{confirm.force ? 'Force quit' : 'Quit'} {confirm.app.name}?"
    confirmLabel={confirm.force ? "Force Quit" : "Quit"}
    oncancel={() => (confirm = null)}
    onconfirm={() => quit(confirm!.app, confirm!.force)}
  >
    <p>
      {confirm.force
        ? "It stops immediately. Anything unsaved in it is lost."
        : "It's a background process, so it can't ask you to save. Anything it's in the middle of will stop."}
      It frees about <strong>{formatBytes(confirm.app.memory)}</strong>.
    </p>
  </ConfirmDialog>
{/if}

<style>
  .page {
    padding: 28px 32px 40px;
    display: grid;
    gap: 18px;
    max-width: 1080px;
  }
  header {
    display: flex;
    align-items: center;
    gap: 16px;
  }
  h1 {
    font-size: 22px;
    font-weight: 600;
    margin: 0;
  }
  h2 {
    font-size: 14px;
    margin: 0 0 6px;
  }
  .pressure {
    display: inline-flex;
    gap: 6px;
    align-items: center;
    font-size: 13px;
    color: var(--text-secondary);
  }
  .pressure .icon {
    display: inline-grid;
    place-items: center;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    font-size: 9px;
    font-weight: 700;
    color: #0b0b0b;
  }
  .good .icon {
    background: var(--status-good);
    color: #fff;
  }
  .warning .icon {
    background: var(--status-warning);
  }
  .serious .icon {
    background: var(--status-serious);
  }
  .kpis {
    display: grid;
    grid-template-columns: 2fr 1fr 1fr;
    gap: 24px;
    align-items: end;
  }
  .card {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 16px 20px;
  }
  .explain {
    font-size: 12px;
    color: var(--text-muted);
    margin: 0 0 12px;
  }
  .section-head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
  }
  .suggest {
    border-left: 3px solid var(--status-warning);
  }
  .suggest ul {
    list-style: none;
    padding: 0;
    margin: 0;
  }
  .suggest li {
    display: grid;
    grid-template-columns: 1fr 200px 90px 70px;
    gap: 12px;
    align-items: center;
    padding: 6px 0;
    font-size: 13px;
  }
  .suggest li + li {
    border-top: 1px solid var(--gridline);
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
    vertical-align: middle;
  }
  tr:last-child td {
    border-bottom: none;
  }
  tr.active .name {
    font-weight: 600;
  }
  .name-cell {
    display: grid;
    max-width: 320px;
  }
  .name-cell span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .bar-col {
    width: 260px;
  }
  .bar-wrap {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .bar {
    flex: 1;
    height: 6px;
    background: var(--gridline);
    border-radius: 3px;
  }
  .fill {
    display: block;
    height: 100%;
    min-width: 2px;
    background: var(--accent);
    border-radius: 3px;
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    min-width: 64px;
  }
  .actions {
    text-align: right;
    white-space: nowrap;
  }
  .muted {
    color: var(--text-muted);
    font-size: 12px;
  }
  .btn {
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-primary);
    border-radius: 6px;
    padding: 3px 10px;
    font-size: 12px;
  }
  .ghost {
    border: none;
    background: none;
    color: var(--text-muted);
    font-size: 12px;
    opacity: 0;
  }
  tr:hover .ghost,
  .ghost:focus-visible {
    opacity: 1;
  }
  .link {
    border: none;
    background: none;
    color: var(--accent);
    padding: 8px 0 0;
    font-size: 12px;
  }
  .notice {
    font-size: 13px;
    color: var(--text-secondary);
    margin: 0;
  }
  .error {
    color: var(--critical);
  }
</style>
