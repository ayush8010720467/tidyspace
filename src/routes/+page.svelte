<script lang="ts">
  import { openFullDiskAccess } from "$lib/api";
  import { CATEGORIES } from "$lib/categories";
  import { formatAgo, formatBytes, formatCount } from "$lib/format";
  import { scan } from "$lib/scan.svelte";
  import { settings } from "$lib/settings.svelte";
  import CapacityBar from "$lib/components/CapacityBar.svelte";
  import CategoryBars from "$lib/components/CategoryBars.svelte";
  import CleanupCard from "$lib/components/CleanupCard.svelte";
  import ScanButton from "$lib/components/ScanButton.svelte";
  import ScanProgress from "$lib/components/ScanProgress.svelte";
  import StatTile from "$lib/components/StatTile.svelte";
  import Skeleton from "$lib/components/Skeleton.svelte";

  let volume = $derived(scan.volume);
  let summary = $derived(scan.summary);
  let free = $derived(volume ? Math.max(0, volume.total - volume.used) : 0);

  let byCategory = $derived(
    CATEGORIES.map((c) => {
      const t = summary?.categories.find((x) => x.category === c.key);
      return { key: c.key, label: c.label, color: c.color, bytes: t?.bytes ?? 0, files: t?.files ?? 0 };
    }),
  );

  // Whole-disk composition: what we scanned by category, then what we didn't
  // (macOS, system data, other users), then free space.
  let segments = $derived.by(() => {
    if (!volume) return [];
    const scanned = summary?.totalBytes ?? 0;
    const system = Math.max(0, volume.used - scanned);
    return [
      ...(summary ? byCategory : []),
      {
        key: "system",
        label: summary ? "macOS & system data" : "Used",
        color: "var(--neutral-system)",
        bytes: system,
      },
      { key: "free", label: "Free", color: "var(--neutral-free)", bytes: free },
    ];
  });
</script>

<div class="page">
  <header>
    <div>
      <h1>Storage</h1>
      <!-- Always present (empty when there's no scan) so the header never changes height. -->
      <p class="sub">{summary ? `Last scanned ${formatAgo(summary.finishedAt)} · ${formatCount(summary.files)} files` : " "}</p>
    </div>
    <ScanButton />
  </header>

  {#if scan.error}
    <p class="error">{scan.error}</p>
  {/if}

  {#if volume}
    <section class="kpis">
      <StatTile hero label="Available" value={formatBytes(volume.available + volume.purgeable)} />
      <StatTile label="Used" value={formatBytes(volume.used)} note="of {formatBytes(volume.total)}" />
      <StatTile
        label="macOS can free on its own"
        value={formatBytes(volume.purgeable)}
        note="snapshots & evictable iCloud files"
      />
      {#if summary}
        <StatTile label="In your files & apps" value={formatBytes(summary.totalBytes)} />
      {/if}
    </section>

    <section class="card">
      <h2>What's using your disk</h2>
      <CapacityBar {segments} total={volume.total} />
    </section>
  {:else if !scan.loaded}
    <section class="kpis" aria-busy="true">
      <Skeleton height={72} />
      <Skeleton height={52} />
      <Skeleton height={52} />
      <Skeleton height={52} />
    </section>
    <section class="card"><Skeleton height={14} width={180} /><div class="gap"></div><Skeleton height={24} /><div class="gap"></div><Skeleton height={56} /></section>
  {/if}

  <ScanProgress />

  {#if summary}
    <CleanupCard />

    <section class="card">
      <h2>By category</h2>
      <CategoryBars rows={byCategory} />
    </section>

    <!-- Last on the page: it depends on a second, later check, and mustn't push cards down. -->
    {#if summary.denied > 0 && settings.fda === false}
      <div class="notice">
        <span>
          {formatCount(summary.denied)} folders couldn't be read, so some space is counted as system data.
          Grant Full Disk Access for a complete picture.
        </span>
        <button onclick={() => openFullDiskAccess()}>Open Settings</button>
      </div>
    {/if}
  {:else if !scan.loaded}
    <section class="card" aria-busy="true"><Skeleton height={14} width={160} /><div class="gap"></div><Skeleton height={220} /></section>
  {:else if !scan.running}
    <section class="card empty">
      <h2>See what's taking up space</h2>
      <p>
        TidySpace scans your home folder and Applications in about a minute. Nothing leaves your Mac.
      </p>
      <ScanButton />
    </section>
  {/if}
</div>

<style>
  .page {
    padding: 28px 32px 40px;
    display: grid;
    gap: 20px;
    max-width: 1080px;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
  }
  h1 {
    font-size: 22px;
    font-weight: 600;
    margin: 0;
  }
  h2 {
    font-size: 14px;
    font-weight: 600;
    margin: 0 0 14px;
  }
  .gap {
    height: 12px;
  }
  .sub {
    min-height: 1.2em;
    margin: 4px 0 0;
    color: var(--text-muted);
    font-size: 13px;
  }
  .kpis {
    display: grid;
    grid-template-columns: 1.4fr repeat(3, 1fr);
    gap: 24px;
    align-items: end;
  }
  .card {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 18px 20px;
  }
  .empty p {
    color: var(--text-secondary);
    margin: 0 0 16px;
  }
  .notice {
    display: flex;
    gap: 16px;
    align-items: center;
    justify-content: space-between;
    font-size: 13px;
    color: var(--text-secondary);
    border: 1px solid var(--border);
    border-left: 3px solid var(--warning);
    border-radius: 8px;
    padding: 10px 14px;
    background: var(--surface-1);
  }
  .notice button {
    border: 1px solid var(--border);
    background: transparent;
    color: var(--text-primary);
    border-radius: 6px;
    padding: 4px 10px;
    white-space: nowrap;
  }
  .error {
    color: var(--critical);
  }
</style>
