<script lang="ts">
  import { cleanupCandidates, revealInFinder, type CandidateGroup } from "$lib/api";
  import { formatAgo, formatBytes } from "$lib/format";
  import { scan } from "$lib/scan.svelte";
  import RiskBadge from "./RiskBadge.svelte";
  import Skeleton from "./Skeleton.svelte";

  let groups = $state<CandidateGroup[]>([]);
  let loaded = $state(false);
  let open = $state<string | null>(null);

  $effect(() => {
    void scan.generation;
    if (!scan.summary) return;
    cleanupCandidates()
      .then((g) => (groups = g))
      .catch(() => (groups = []))
      .finally(() => (loaded = true));
  });

  let total = $derived(groups.reduce((s, g) => s + g.bytes, 0));
  let safe = $derived(groups.filter((g) => g.rule.risk === "safe").reduce((s, g) => s + g.bytes, 0));
  let max = $derived(groups[0]?.bytes ?? 1);
  const home = (p: string) => p.replace(/^\/Users\/[^/]+/, "~");
</script>

{#if !loaded}
  <!-- Holds the card's usual height while candidates load. -->
  <section class="card" aria-busy="true"><Skeleton height={14} width={180} /><div style="height: 12px"></div><Skeleton height={260} /></section>
{:else if groups.length > 0}
  <section class="card">
    <header>
      <h2>Caches & leftovers</h2>
      <p>
        <strong>{formatBytes(total)}</strong> found · <strong>{formatBytes(safe)}</strong> is safe to remove
        · <a href="/clean">Review & clean up →</a>
      </p>
    </header>

    <ul>
      {#each groups as g (g.rule.id)}
        <li>
          <button class="row" aria-expanded={open === g.rule.id} onclick={() => (open = open === g.rule.id ? null : g.rule.id)}>
            <span class="chev" class:down={open === g.rule.id}>›</span>
            <span class="name">
              {g.rule.name}
              <span class="why">{g.rule.why}</span>
            </span>
            <RiskBadge risk={g.rule.risk} />
            <span class="bar"><span class="fill" style:width="{(g.bytes / max) * 100}%"></span></span>
            <span class="size">{formatBytes(g.bytes)}</span>
          </button>
          {#if open === g.rule.id}
            <ul class="items">
              {#each g.items as item (item.id)}
                <li>
                  <span class="path" title={item.path}>{home(item.path)}</span>
                  <span class="muted">{item.lastUsed ? `used ${formatAgo(item.lastUsed)}` : ""}</span>
                  <span class="size">{formatBytes(item.bytes)}</span>
                  <button class="ghost" onclick={() => revealInFinder(item.path)}>Reveal</button>
                </li>
              {/each}
              {#if g.itemCount > g.items.length}
                <li class="muted">and {g.itemCount - g.items.length} smaller items</li>
              {/if}
            </ul>
          {/if}
        </li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  .card {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 18px 20px;
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 16px;
    margin-bottom: 10px;
  }
  h2 {
    font-size: 14px;
    font-weight: 600;
    margin: 0;
  }
  header p {
    margin: 0;
    color: var(--text-secondary);
    font-size: 13px;
  }
  header strong {
    color: var(--text-primary);
  }
  header a {
    color: var(--accent);
    text-decoration: none;
    font-weight: 600;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li {
    border-top: 1px solid var(--gridline);
  }
  .row {
    width: 100%;
    display: grid;
    grid-template-columns: 14px minmax(0, 1fr) 80px 120px 72px;
    align-items: center;
    gap: 12px;
    padding: 9px 0;
    border: none;
    background: none;
    color: inherit;
    text-align: left;
  }
  .row:hover {
    background: var(--border);
  }
  .chev {
    color: var(--text-muted);
    transition: transform 0.15s;
    text-align: center;
  }
  .chev.down {
    transform: rotate(90deg);
  }
  .name {
    display: grid;
    min-width: 0;
    font-size: 13px;
    color: var(--text-primary);
  }
  .why {
    color: var(--text-muted);
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .bar {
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
  .size {
    text-align: right;
    font-variant-numeric: tabular-nums;
    font-size: 13px;
  }
  .items {
    padding: 0 0 8px 26px;
  }
  .items li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 140px 72px 60px;
    gap: 12px;
    align-items: center;
    font-size: 12px;
    padding: 5px 0;
    border-top: none;
  }
  .path {
    color: var(--text-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .muted {
    color: var(--text-muted);
    font-size: 12px;
  }
  .ghost {
    border: 1px solid var(--border);
    background: transparent;
    color: var(--text-secondary);
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 12px;
  }
</style>
