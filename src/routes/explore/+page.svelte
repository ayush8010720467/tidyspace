<script lang="ts">
  import { dirChildren, revealInFinder, type DirListing, type TreeNode } from "$lib/api";
  import { categoryInfo, displayName } from "$lib/categories";
  import { formatAgo, formatBytes, formatCount } from "$lib/format";
  import { scan } from "$lib/scan.svelte";
  import ScanButton from "$lib/components/ScanButton.svelte";
  import ScanProgress from "$lib/components/ScanProgress.svelte";
  import Treemap from "$lib/components/Treemap.svelte";
  import Skeleton from "$lib/components/Skeleton.svelte";

  let dir = $state<number | null>(null);
  let listing = $state<DirListing | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);

  async function load(target: number | null) {
    loading = true;
    try {
      listing = await dirChildren(target);
      dir = target;
      error = null;
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }

  // Reload whenever a scan completes (ids change between scans, so go back to the top).
  $effect(() => {
    void scan.generation;
    load(null);
  });

  function open(n: TreeNode) {
    if (n.kind === "dir" && n.id !== null) load(n.id);
  }

  function pathOf(n: TreeNode): string | null {
    if (n.kind !== "dir" && n.kind !== "file") return null;
    return listing?.fullPath ? `${listing.fullPath}/${n.name}` : n.name;
  }

  const kindLabel = (n: TreeNode) =>
    n.kind === "dir" ? "Folder" : n.kind === "file" ? "File" : "Grouped";
</script>

<div class="page">
  <header>
    <nav class="crumbs" aria-label="Folder path">
      <button class:current={dir === null} onclick={() => load(null)}>All scanned</button>
      {#each listing?.path ?? [] as c, i (c.id)}
        <span class="sep">›</span>
        <button class:current={i === (listing?.path.length ?? 0) - 1} onclick={() => load(c.id)}>
          {displayName(c.name)}
        </button>
      {/each}
    </nav>
    <div class="right">
      {#if listing}<span class="total">{formatBytes(listing.bytes)}</span>{/if}
      <ScanButton />
    </div>
  </header>

  <ScanProgress />
  {#if error}<p class="error">{error}</p>{/if}

  {#if listing && listing.children.length > 0}
    <!-- Hierarchical data → treemap; click a folder to drill in. -->
    <div class="map">
      <Treemap nodes={listing.children} total={listing.bytes} dimmed={loading} onopen={open} />
    </div>

    <!-- Table view: the same items, keyboard-accessible, with exact values. -->
    <table>
      <thead>
        <tr><th>Name</th><th>Kind</th><th class="num">Size</th><th class="share">Share</th><th>Last used</th><th></th></tr>
      </thead>
      <tbody>
        {#each listing.children as n (n.kind + (n.id ?? n.name))}
          {@const path = pathOf(n)}
          <tr class:clickable={n.kind === "dir"} onclick={() => open(n)}>
            <td><div class="name">
              <span class="swatch" style:background={n.kind === "dir" || n.kind === "file" ? categoryInfo(n.category).color : "var(--neutral-other)"}></span>
              {#if n.kind === "dir"}
                <button class="link" onclick={(e) => { e.stopPropagation(); open(n); }}>{displayName(n.name)}</button>
              {:else}
                <span>{n.name}</span>
              {/if}
            </div></td>
            <td class="muted">{kindLabel(n)}{n.kind === "dir" ? ` · ${formatCount(n.files)} files` : ""}</td>
            <td class="num">{formatBytes(n.bytes)}</td>
            <td class="share">
              <span class="share-track"><span class="share-fill" style:width="{(n.bytes / listing.bytes) * 100}%"></span></span>
            </td>
            <td class="muted">{n.lastUsed ? formatAgo(n.lastUsed) : ""}</td>
            <td class="actions">
              {#if path}
                <button class="ghost" onclick={(e) => { e.stopPropagation(); revealInFinder(path); }}>Reveal</button>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {:else if !listing && !error}
    <!-- Map and table at their final size while the first listing loads. -->
    <Skeleton height={430} radius={10} />
    <Skeleton height={240} radius={10} />
  {:else if !scan.running && !loading}
    <div class="empty">
      <p>No scan yet. Scan your Mac to explore what's using space.</p>
      <ScanButton />
    </div>
  {/if}
</div>

<style>
  .page {
    padding: 24px 32px 40px;
    display: grid;
    gap: 16px;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 16px;
  }
  .crumbs {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    flex-wrap: wrap;
  }
  .crumbs button {
    border: none;
    background: none;
    color: var(--text-secondary);
    padding: 3px 6px;
    border-radius: 5px;
    max-width: 220px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .crumbs button:hover {
    background: var(--border);
  }
  .crumbs button.current {
    color: var(--text-primary);
    font-weight: 600;
  }
  .sep {
    color: var(--text-muted);
  }
  .right {
    display: flex;
    align-items: center;
    gap: 14px;
  }
  .total {
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
  }
  .map {
    height: 420px;
    border-radius: 10px;
    overflow: hidden;
    border: 1px solid var(--border);
    background: var(--surface-1);
    padding: 4px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    overflow: hidden;
  }
  th {
    text-align: left;
    color: var(--text-muted);
    font-weight: 500;
    font-size: 12px;
    padding: 8px 12px;
    border-bottom: 1px solid var(--gridline);
  }
  td {
    height: 30px;
    padding: 0 12px;
    border-bottom: 1px solid var(--gridline);
  }
  tr:last-child td {
    border-bottom: none;
  }
  tr.clickable {
    cursor: pointer;
  }
  tbody tr:hover {
    background: var(--border);
  }
  .name {
    display: flex;
    align-items: center;
    gap: 8px;
    max-width: 380px;
    overflow: hidden;
    white-space: nowrap;
  }
  .name span:last-child,
  .link {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .swatch {
    width: 10px;
    height: 10px;
    border-radius: 2px;
    flex: none;
  }
  .link {
    border: none;
    background: none;
    padding: 0;
    color: var(--text-primary);
    text-align: left;
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .share {
    width: 140px;
  }
  .share-track {
    display: block;
    height: 6px;
    background: var(--gridline);
    border-radius: 3px;
  }
  .share-fill {
    display: block;
    height: 100%;
    min-width: 2px;
    background: var(--accent);
    border-radius: 3px;
  }
  .muted {
    color: var(--text-muted);
    white-space: nowrap;
  }
  .actions {
    text-align: right;
  }
  .ghost {
    border: 1px solid var(--border);
    background: transparent;
    color: var(--text-secondary);
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 12px;
    opacity: 0;
  }
  tr:hover .ghost,
  .ghost:focus-visible {
    opacity: 1;
  }
  .empty {
    color: var(--text-secondary);
  }
  .error {
    color: var(--critical);
  }
</style>
