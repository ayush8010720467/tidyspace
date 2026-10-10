<script lang="ts">
  import { onMount } from "svelte";
  import {
    openFullDiskAccess,
    openPrivacySettings,
    privacyOverview,
    revokePermission,
    sensorHistory,
    type GrantRow,
    type PrivacyOverview,
    type SensorSession,
  } from "$lib/api";
  import { formatAgo } from "$lib/format";
  import ConfirmDialog from "$lib/components/ConfirmDialog.svelte";
  import UsageHeatmap from "$lib/components/UsageHeatmap.svelte";
  import UsageTimeline from "$lib/components/UsageTimeline.svelte";
  import Skeleton from "$lib/components/Skeleton.svelte";
  import { toasts } from "$lib/toast.svelte";

  let data = $state<PrivacyOverview | null>(null);
  let week = $state<SensorSession[]>([]);
  let range = $state<"day" | "week">("day");
  let showDenied = $state(false);
  let confirm = $state<GrantRow | null>(null);
  let busy = $state(false);
  let error = $state<string | null>(null);

  async function load() {
    try {
      const now = Date.now() / 1000;
      [data, week] = await Promise.all([privacyOverview(), sensorHistory(now - 7 * 86_400, now + 60)]);
      error = null;
    } catch (e) {
      error = String(e);
    }
  }

  onMount(() => {
    load();
    // "Right now" status follows the 2 s background reading.
    const t = setInterval(load, 4000);
    return () => clearInterval(t);
  });

  let to = $derived(Date.now() / 1000);
  let from = $derived(to - (range === "day" ? 86_400 : 7 * 86_400));
  let timelineSessions = $derived(week.filter((s) => (s.endedAt ?? to) >= from));

  // Sensitive permissions first; then everything else alphabetically.
  const ORDER = ["Camera", "Microphone", "Screen & system audio recording", "Accessibility (control your Mac)", "Input Monitoring", "Full Disk Access"];
  let groups = $derived.by(() => {
    const map = new Map<string, GrantRow[]>();
    for (const g of data?.grants ?? []) {
      if (!showDenied && g.status === "denied") continue;
      if (!map.has(g.serviceLabel)) map.set(g.serviceLabel, []);
      map.get(g.serviceLabel)!.push(g);
    }
    const rank = (l: string) => (ORDER.indexOf(l) === -1 ? 99 : ORDER.indexOf(l));
    return [...map.entries()].sort((a, b) => rank(a[0]) - rank(b[0]) || a[0].localeCompare(b[0]));
  });

  const date = (t: number) => new Date(t * 1000).toLocaleDateString([], { day: "numeric", month: "short", year: "numeric" });
  const STATUS = { allowed: "Allowed", denied: "Denied", limited: "Limited", unknown: "Asked" } as const;

  async function revoke(g: GrantRow) {
    busy = true;
    try {
      const gone = await revokePermission(g.service, g.client);
      toasts.show(
        gone
          ? `${g.appName} no longer has ${g.serviceLabel} access. If it's running, quit and reopen it to be sure.`
          : `macOS didn't confirm the change for ${g.appName}. Opening System Settings so you can turn it off there.`,
        gone ? "info" : "error",
      );
      if (!gone && g.anchor) await openPrivacySettings(g.anchor);
      await load();
    } catch (e) {
      toasts.show(`Couldn't revoke: ${e}`, "error");
    } finally {
      busy = false;
      confirm = null;
    }
  }

  async function allowCameraWatching() {
    // Asking for the camera once makes macOS show TidySpace the cameras; we stop at once.
    try {
      const s = await navigator.mediaDevices.getUserMedia({ video: true });
      s.getTracks().forEach((t) => t.stop());
    } catch {
      await openPrivacySettings("camera");
    }
    setTimeout(load, 2500);
  }

  const verb = { granted: "was given", revoked: "lost", denied: "was denied", limited: "was given limited" };
</script>

<div class="page">
  <header>
    <h1>Privacy</h1>
    <p class="sub">Which apps can use your camera, microphone, screen and files, and when the camera and microphone were actually on.</p>
  </header>

  {#if error}<p class="error">{error}</p>{/if}

  {#if data}
    <section class="now">
      {#each [["camera", "Camera", data.cameraOn], ["microphone", "Microphone", data.micOn]] as [key, label, on] (key)}
        {@const users = data.inUse.filter((u) => u.sensor === key)}
        <div class="chip" class:on>
          <span class="dot" aria-hidden="true"></span>
          <div>
            <strong>{label}: {on ? "in use" : "off"}</strong>
            {#if on}
              <span>{users.map((u) => u.appName + (u.exact ? "" : " (likely)")).join(", ") || "An app"}</span>
            {/if}
          </div>
        </div>
      {/each}
    </section>

    <!-- Status line: makes "why isn't this working" answerable at a glance. -->
    <ul class="status-list">
      <li class:ok={data.monitoring}>
        <span class="mark" aria-hidden="true">{data.monitoring ? "✓" : "!"}</span>
        Microphone monitoring {data.monitoring ? "is running" : "hasn't started yet"}
      </li>
      <li class:ok={data.camerasVisible}>
        <span class="mark" aria-hidden="true">{data.camerasVisible ? "✓" : "!"}</span>
        Camera monitoring {data.camerasVisible ? "is running" : "needs camera access (below)"}
      </li>
      <li class:ok={data.fullAccess}>
        <span class="mark" aria-hidden="true">{data.fullAccess ? "✓" : "!"}</span>
        Permission list {data.fullAccess ? "readable" : "needs Full Disk Access for this copy of TidySpace"}
        <span class="path">{data.appPath}</span>
      </li>
    </ul>

    {#if !data.camerasVisible}
      <div class="hint">
        <span>
          To know when the camera turns on, macOS requires TidySpace to have camera access. TidySpace never turns the camera
          on; it only reads whether it's on.
        </span>
        <button class="btn" onclick={allowCameraWatching}>Allow</button>
      </div>
    {/if}

    <section class="card">
      <div class="head">
        <h2>When the camera and microphone were on</h2>
        <div class="seg" role="radiogroup" aria-label="Period">
          <button role="radio" aria-checked={range === "day"} class:on={range === "day"} onclick={() => (range = "day")}>24 hours</button>
          <button role="radio" aria-checked={range === "week"} class:on={range === "week"} onclick={() => (range = "week")}>7 days</button>
        </div>
      </div>
      <UsageTimeline sessions={timelineSessions} {from} {to} />
    </section>

    <section class="card">
      <h2>Busy hours, last 7 days</h2>
      <UsageHeatmap sessions={week} />
    </section>

    {#if !data.fullAccess}
      <section class="card">
        <h2>Who has which permission</h2>
        <p class="explain">
          macOS keeps its permission list private until TidySpace has Full Disk Access. Turn it on for
          <strong>{data.appPath || "TidySpace"}</strong>. macOS grants access per copy of the app, so if you've moved or
          rebuilt it, remove the old entry and add this one. Camera and microphone tracking above works without it.
        </p>
        {#if data.accessError}<p class="explain">macOS said: {data.accessError}</p>{/if}
        <button class="btn" onclick={() => openFullDiskAccess()}>Open Full Disk Access settings</button>
      </section>
    {:else}
      <section class="card">
        <div class="head">
          <h2>Who has which permission</h2>
          <label class="toggle"><input type="checkbox" bind:checked={showDenied} /> Show denied</label>
        </div>
        <p class="explain">
          Revoking takes effect right away; some apps only notice after they restart. To give a permission, use System
          Settings; macOS reserves that for you.
        </p>
        {#each groups as [label, rows] (label)}
          <div class="group">
            <h3>{label} <span class="count">{rows.filter((r) => r.status === "allowed").length} allowed</span></h3>
            <table>
              <tbody>
                {#each rows as g (g.service + g.client)}
                  <tr>
                    <td class="app">{g.appName}</td>
                    <td><span class="status {g.status}">{STATUS[g.status]}</span></td>
                    <td class="muted">since {date(g.changedAt)}</td>
                    <td class="muted">{g.lastUsed ? `used ${formatAgo(g.lastUsed)}` : ""}</td>
                    <td class="actions">
                      {#if g.client === "si.tidyspace.app"}
                        <span class="muted">This is TidySpace</span>
                      {:else if (g.status === "allowed" || g.status === "limited") && g.canRevoke}
                        <button class="btn" onclick={() => (confirm = g)}>Revoke</button>
                      {/if}
                      {#if g.anchor}<button class="ghost" onclick={() => openPrivacySettings(g.anchor)}>Settings</button>{/if}
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/each}
      </section>

      <section class="card">
        <h2>Recent changes</h2>
        {#if data.events.length === 0}
          <p class="muted">No changes yet.</p>
        {:else}
          <ul class="events">
            {#each data.events as e, i (i)}
              <li>
                <span class="when">{e.imported ? date(e.at) : formatAgo(e.at)}</span>
                <span><strong>{e.appName}</strong> {verb[e.change]} {e.serviceLabel} access{e.imported ? "" : ""}</span>
              </li>
            {/each}
          </ul>
        {/if}
      </section>
    {/if}
  {:else if !error}
    <section class="now" aria-busy="true"><Skeleton height={52} width={260} /><Skeleton height={52} width={260} /></section>
    <Skeleton height={60} />
    <section class="card"><Skeleton height={14} width={260} /><Skeleton height={90} /></section>
    <section class="card"><Skeleton height={14} width={200} /><Skeleton height={150} /></section>
  {/if}
</div>

{#if confirm}
  <ConfirmDialog
    title="Revoke {confirm.serviceLabel} for {confirm.appName}?"
    confirmLabel="Revoke"
    {busy}
    oncancel={() => (confirm = null)}
    onconfirm={() => revoke(confirm!)}
  >
    <p>{confirm.appName} will have to ask again next time it wants {confirm.serviceLabel.toLowerCase()} access. Nothing else about the app changes.</p>
  </ConfirmDialog>
{/if}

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
    margin: 0;
  }
  h3 {
    font-size: 13px;
    margin: 14px 0 4px;
  }
  .sub {
    margin: 4px 0 0;
    color: var(--text-muted);
    font-size: 13px;
  }
  .now {
    display: flex;
    gap: 12px;
  }
  .chip {
    /* Two lines tall even when "off", so turning on doesn't grow the row. */
    min-height: 52px;
    box-sizing: border-box;
    display: flex;
    gap: 10px;
    align-items: center;
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 10px 14px;
    font-size: 13px;
    min-width: 260px;
  }
  .chip div {
    display: grid;
  }
  .chip span:not(.dot) {
    color: var(--text-secondary);
    font-size: 12px;
  }
  .dot {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--baseline);
    flex: none;
  }
  .chip.on .dot {
    background: var(--status-good);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--status-good) 30%, transparent);
  }
  .status-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 4px;
    font-size: 12px;
    color: var(--text-secondary);
  }
  .status-list li {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .mark {
    display: inline-grid;
    place-items: center;
    width: 15px;
    height: 15px;
    border-radius: 50%;
    font-size: 9px;
    font-weight: 700;
    background: var(--status-warning);
    color: #0b0b0b;
  }
  .ok .mark {
    background: var(--status-good);
    color: #fff;
  }
  .path {
    color: var(--text-muted);
    font-family: ui-monospace, Menlo, monospace;
    font-size: 11px;
  }
  .hint {
    display: flex;
    gap: 16px;
    justify-content: space-between;
    align-items: center;
    font-size: 13px;
    color: var(--text-secondary);
    border: 1px solid var(--border);
    border-left: 3px solid var(--accent);
    border-radius: 8px;
    padding: 10px 14px;
    background: var(--surface-1);
  }
  .card {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 16px 20px;
    display: grid;
    gap: 10px;
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  .explain {
    font-size: 12px;
    color: var(--text-muted);
    margin: 0;
  }
  .seg {
    display: flex;
    font-size: 12px;
  }
  .seg button {
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-secondary);
    padding: 3px 10px;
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
  .toggle {
    font-size: 12px;
    color: var(--text-secondary);
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .count {
    color: var(--text-muted);
    font-weight: 400;
    font-size: 12px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
    /* Same columns in every group, so they line up down the page. */
    table-layout: fixed;
  }
  td:nth-child(2) {
    width: 12%;
  }
  td:nth-child(3),
  td:nth-child(4) {
    width: 17%;
  }
  td:nth-child(5) {
    width: 20%;
  }
  td {
    padding: 6px 8px;
    border-top: 1px solid var(--gridline);
  }
  .app {
    width: 34%;
  }
  .status {
    font-size: 12px;
  }
  .status.allowed {
    color: var(--text-primary);
  }
  .status.denied,
  .status.unknown {
    color: var(--text-muted);
  }
  .actions {
    text-align: right;
    white-space: nowrap;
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
    color: var(--accent);
    font-size: 12px;
  }
  .events {
    list-style: none;
    margin: 0;
    padding: 0;
    font-size: 13px;
    display: grid;
    gap: 6px;
  }
  .events li {
    display: grid;
    grid-template-columns: 120px 1fr;
    gap: 12px;
    color: var(--text-secondary);
  }
  .when {
    color: var(--text-muted);
    font-size: 12px;
  }
  .muted {
    color: var(--text-muted);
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
