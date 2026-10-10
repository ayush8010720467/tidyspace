<script lang="ts">
  import {
    cleanupHistory,
    moveToTrash,
    openTrash,
    revealInFinder,
    suggestions,
    undoCleanup,
    type CandidateGroup,
    type CleanupEntry,
    type CleanupReport,
    type UndoReport,
  } from "$lib/api";
  import { formatAgo, formatBytes, formatCount } from "$lib/format";
  import { scan } from "$lib/scan.svelte";
  import { settings } from "$lib/settings.svelte";
  import ConfirmDialog from "$lib/components/ConfirmDialog.svelte";
  import RiskBadge from "$lib/components/RiskBadge.svelte";
  import ScanButton from "$lib/components/ScanButton.svelte";
  import Skeleton from "$lib/components/Skeleton.svelte";

  const RANGES = [
    { days: 90, label: "3 months" },
    { days: 180, label: "6 months" },
    { days: 365, label: "1 year" },
  ];

  let staleDays = $state(settings.value?.staleDays ?? 180);
  let groups = $state<CandidateGroup[]>([]);
  let history = $state<CleanupEntry[]>([]);
  let selected = $state(new Set<string>());
  let expanded = $state(new Set<string>());
  let loading = $state(false);
  let loaded = $state(false);
  let error = $state<string | null>(null);
  let confirming = $state(false);
  let busy = $state(false);
  let result = $state<CleanupReport | null>(null);
  let undoResult = $state<UndoReport | null>(null);

  async function load(preselect: boolean) {
    loading = true;
    try {
      [groups, history] = await Promise.all([suggestions(staleDays), cleanupHistory()]);
      // Only "Safe" is ever preselected; Review and Careful are opt-in.
      if (preselect) {
        selected = new Set(
          groups.filter((g) => g.rule.risk === "safe" && !g.rule.manual).flatMap((g) => g.items.map((i) => i.path)),
        );
      } else {
        const visible = new Set(groups.flatMap((g) => g.items.map((i) => i.path)));
        selected = new Set([...selected].filter((p) => visible.has(p)));
      }
      error = null;
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
      loaded = true;
    }
  }

  $effect(() => {
    void scan.generation;
    if (scan.summary) load(true);
  });

  function setRange(days: number) {
    staleDays = days;
    load(false);
  }

  let selectedItems = $derived(groups.flatMap((g) => g.items).filter((i) => selected.has(i.path)));
  let selectedBytes = $derived(selectedItems.reduce((s, i) => s + i.bytes, 0));
  let total = $derived(groups.filter((g) => !g.rule.manual).reduce((s, g) => s + g.bytes, 0));

  function groupState(g: CandidateGroup): "all" | "some" | "none" {
    const n = g.items.filter((i) => selected.has(i.path)).length;
    return n === 0 ? "none" : n === g.items.length ? "all" : "some";
  }

  function toggleGroup(g: CandidateGroup) {
    const next = new Set(selected);
    const on = groupState(g) !== "all";
    for (const i of g.items) on ? next.add(i.path) : next.delete(i.path);
    selected = next;
  }

  function toggleItem(path: string) {
    const next = new Set(selected);
    next.has(path) ? next.delete(path) : next.add(path);
    selected = next;
  }

  function toggleExpanded(id: string) {
    const next = new Set(expanded);
    next.has(id) ? next.delete(id) : next.add(id);
    expanded = next;
  }

  async function confirmMove() {
    busy = true;
    try {
      result = await moveToTrash(selectedItems.map((i) => i.path));
      undoResult = null;
      confirming = false;
      selected = new Set();
      await scan.refresh();
      await load(false);
    } catch (e) {
      error = String(e);
      confirming = false;
    } finally {
      busy = false;
    }
  }

  async function undo(id: number) {
    try {
      undoResult = await undoCleanup(id);
      result = null;
      history = await cleanupHistory();
    } catch (e) {
      error = String(e);
    }
  }

  const home = (p: string) => p.replace(/^\/Users\/[^/]+/, "~");
  const indeterminate = (node: HTMLInputElement, on: boolean) => {
    node.indeterminate = on;
    return { update: (v: boolean) => (node.indeterminate = v) };
  };
</script>

<div class="page">
  <header>
    <div>
      <h1>Clean up</h1>
      <p class="sub">Everything goes to the Trash, so you can put it back. Nothing is deleted.</p>
    </div>
    <ScanButton />
  </header>

  {#if error}<p class="error">{error}</p>{/if}

  {#if result}
    <div class="banner" role="status">
      <div>
        <strong>Moved {formatCount(result.moved.length)} items ({formatBytes(result.bytes)}) to the Trash.</strong>
        The space is freed when you empty the Trash.
        {#if result.failed.length > 0}
          <details>
            <summary>{result.failed.length} couldn't be moved</summary>
            <ul>
              {#each result.failed as f (f.path)}<li>{home(f.path)}: {f.reason}</li>{/each}
            </ul>
          </details>
        {/if}
      </div>
      <div class="banner-actions">
        {#if result.cleanupId !== null}
          <button class="btn" onclick={() => undo(result!.cleanupId!)}>Undo</button>
        {/if}
        <button class="btn" onclick={() => openTrash()}>Open Trash</button>
      </div>
    </div>
  {/if}

  {#if undoResult}
    <div class="banner" role="status">
      <div>
        <strong>Put back {formatCount(undoResult.restored.length)} items.</strong>
        Rescan to update the numbers.
        {#if undoResult.failed.length > 0}
          <details open>
            <summary>{undoResult.failed.length} couldn't be put back</summary>
            <ul>
              {#each undoResult.failed as f (f.path)}<li>{home(f.path)}: {f.reason}</li>{/each}
            </ul>
          </details>
        {/if}
      </div>
    </div>
  {/if}

  {#if !scan.loaded}
    <Skeleton height={300} radius={10} />
  {:else if !scan.summary}
    <p class="muted">Scan your Mac first to see what can be cleaned up.</p>
  {:else}
    <div class="toolbar">
      <div class="segmented" role="radiogroup" aria-label="Not used in">
        <span class="seg-label">Not used in</span>
        {#each RANGES as r (r.days)}
          <button role="radio" aria-checked={staleDays === r.days} class:on={staleDays === r.days} onclick={() => setRange(r.days)}>
            {r.label}
          </button>
        {/each}
      </div>
      <div class="selection">
        <span class="sel-label">Selected</span>
        <span class="sel-value">{formatBytes(selectedBytes)}</span>
        <span class="muted">of {formatBytes(total)}</span>
        <button class="btn primary" disabled={selectedItems.length === 0} onclick={() => (confirming = true)}>
          Move to Trash…
        </button>
      </div>
    </div>

    <section class="groups" class:dim={loading}>
      {#each groups as g (g.rule.id)}
        {@const state = groupState(g)}
        <div class="group">
          <div class="group-row">
            {#if g.rule.manual}
              <span class="check-spacer"></span>
            {:else}
              <input
                type="checkbox"
                aria-label="Select all in {g.rule.name}"
                checked={state === "all"}
                use:indeterminate={state === "some"}
                onchange={() => toggleGroup(g)}
              />
            {/if}
            <button class="group-main" aria-expanded={expanded.has(g.rule.id)} onclick={() => toggleExpanded(g.rule.id)}>
              <span class="chev" class:down={expanded.has(g.rule.id)}>›</span>
              <span class="name">
                {g.rule.name}
                <span class="why">{g.rule.why}</span>
              </span>
            </button>
            <RiskBadge risk={g.rule.risk} />
            <span class="count muted">{formatCount(g.itemCount)} {g.itemCount === 1 ? "item" : "items"}</span>
            <span class="size">{formatBytes(g.bytes)}</span>
          </div>

          {#if g.rule.manual}
            <div class="manual">
              <button class="btn" onclick={() => openTrash()}>Open Trash in Finder</button>
            </div>
          {/if}

          {#if expanded.has(g.rule.id) && !g.rule.manual}
            <ul class="items">
              {#each g.items as item (item.path)}
                <li>
                  <input
                    type="checkbox"
                    aria-label="Select {item.path}"
                    checked={selected.has(item.path)}
                    onchange={() => toggleItem(item.path)}
                  />
                  <span class="path" title={item.path}>{home(item.path)}</span>
                  <span class="muted">{item.lastUsed ? `used ${formatAgo(item.lastUsed)}` : ""}</span>
                  <span class="size">{formatBytes(item.bytes)}</span>
                  <button class="ghost" onclick={() => revealInFinder(item.path)}>Reveal</button>
                </li>
              {/each}
              {#if g.itemCount > g.items.length}
                <li class="muted more">and {formatCount(g.itemCount - g.items.length)} smaller items, not shown</li>
              {/if}
            </ul>
          {/if}
        </div>
      {:else}
        {#if !loaded}
          <div aria-busy="true" style="display: grid; gap: 10px; padding: 10px 0">
            {#each Array.from({ length: 8 }) as _, i (i)}<Skeleton height={36} />{/each}
          </div>
        {:else}
          <p class="muted">Nothing to clean up. Nice and tidy.</p>
        {/if}
      {/each}
    </section>

    {#if history.length > 0}
      <section class="history">
        <h2>History</h2>
        <ul>
          {#each history as h (h.id)}
            <li>
              <span>{formatAgo(h.createdAt)}</span>
              <span class="muted">{formatCount(h.items)} items</span>
              <span class="size">{formatBytes(h.bytes)}</span>
              <span class="status muted">
                {#if h.undoneAt}Put back{:else if h.inTrash < h.items}Partly put back{:else}In the Trash{/if}
              </span>
              {#if h.inTrash > 0}
                <button class="ghost visible" onclick={() => undo(h.id)}>Undo</button>
              {:else}
                <span></span>
              {/if}
            </li>
          {/each}
        </ul>
      </section>
    {/if}
  {/if}
</div>

{#if confirming}
  <ConfirmDialog
    title="Move {formatCount(selectedItems.length)} items to the Trash?"
    confirmLabel="Move to Trash"
    {busy}
    oncancel={() => (confirming = false)}
    onconfirm={confirmMove}
  >
    <p><strong>{formatBytes(selectedBytes)}</strong> will go to the Trash. You can put everything back from History on this page.</p>
    <ul class="confirm-list">
      {#each selectedItems.slice(0, 6) as i (i.path)}
        <li><span>{home(i.path)}</span><span>{formatBytes(i.bytes)}</span></li>
      {/each}
    </ul>
    {#if selectedItems.length > 6}<p class="muted">and {formatCount(selectedItems.length - 6)} more</p>{/if}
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
    margin: 0 0 8px;
  }
  .sub {
    margin: 4px 0 0;
    color: var(--text-muted);
    font-size: 13px;
  }
  .toolbar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 16px;
    flex-wrap: wrap;
  }
  .segmented {
    display: flex;
    align-items: center;
    gap: 2px;
    font-size: 13px;
  }
  .seg-label {
    color: var(--text-secondary);
    margin-right: 8px;
  }
  .segmented button {
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-secondary);
    padding: 4px 10px;
  }
  .segmented button:first-of-type {
    border-radius: 6px 0 0 6px;
  }
  .segmented button:last-of-type {
    border-radius: 0 6px 6px 0;
  }
  .segmented button.on {
    background: var(--accent);
    color: var(--accent-ink);
    border-color: transparent;
  }
  .selection {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  .sel-label {
    color: var(--text-secondary);
    font-size: 13px;
  }
  .sel-value {
    font-size: 22px;
    font-weight: 600;
  }
  .selection .btn {
    margin-left: 10px;
    align-self: center;
  }
  .groups {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 4px 16px;
    transition: opacity 0.15s;
  }
  .dim {
    opacity: 0.55;
  }
  .group + .group {
    border-top: 1px solid var(--gridline);
  }
  .group-row {
    display: grid;
    grid-template-columns: 18px minmax(0, 1fr) 80px 80px 76px;
    align-items: center;
    gap: 12px;
    padding: 10px 0;
  }
  .check-spacer {
    width: 14px;
  }
  .group-main {
    display: flex;
    gap: 8px;
    align-items: center;
    border: none;
    background: none;
    color: inherit;
    padding: 0;
    text-align: left;
    min-width: 0;
  }
  .chev {
    color: var(--text-muted);
    transition: transform 0.15s;
    width: 10px;
  }
  .chev.down {
    transform: rotate(90deg);
  }
  .name {
    display: grid;
    min-width: 0;
    font-size: 13px;
  }
  .why {
    color: var(--text-muted);
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .count {
    font-size: 12px;
    text-align: right;
  }
  .size {
    text-align: right;
    font-variant-numeric: tabular-nums;
    font-size: 13px;
  }
  .manual {
    padding: 0 0 10px 30px;
  }
  .items {
    list-style: none;
    margin: 0;
    padding: 0 0 10px 30px;
  }
  .items li {
    display: grid;
    grid-template-columns: 18px minmax(0, 1fr) 140px 76px 60px;
    gap: 12px;
    align-items: center;
    font-size: 12px;
    padding: 4px 0;
  }
  .items li.more {
    display: block;
    padding-left: 30px;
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
  .btn {
    border: 1px solid var(--border);
    background: var(--surface-1);
    color: var(--text-primary);
    border-radius: 7px;
    padding: 6px 14px;
  }
  .btn.primary {
    background: var(--accent);
    color: var(--accent-ink);
    border-color: transparent;
    font-weight: 600;
  }
  .btn:disabled {
    opacity: 0.45;
    cursor: default;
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
  li:hover .ghost,
  .ghost:focus-visible,
  .ghost.visible {
    opacity: 1;
  }
  .banner {
    display: flex;
    justify-content: space-between;
    gap: 16px;
    align-items: flex-start;
    font-size: 13px;
    color: var(--text-secondary);
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-left: 3px solid var(--status-good);
    border-radius: 8px;
    padding: 10px 14px;
  }
  .banner strong {
    color: var(--text-primary);
  }
  .banner ul {
    margin: 6px 0 0;
    padding-left: 18px;
  }
  .banner-actions {
    display: flex;
    gap: 8px;
  }
  .history ul {
    list-style: none;
    margin: 0;
    padding: 0;
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
  }
  .history li {
    display: grid;
    grid-template-columns: 1fr 90px 80px 140px 60px;
    gap: 12px;
    align-items: center;
    padding: 8px 14px;
    font-size: 13px;
  }
  .history li + li {
    border-top: 1px solid var(--gridline);
  }
  .confirm-list {
    list-style: none;
    padding: 0;
    margin: 10px 0;
  }
  .confirm-list li {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 3px 0;
  }
  .confirm-list li span:first-child {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .error {
    color: var(--critical);
  }
</style>
